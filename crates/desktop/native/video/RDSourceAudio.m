#import "RDSourceAudio.h"

#import <AVFoundation/AVFoundation.h>
#import <QuartzCore/QuartzCore.h>

enum { SampleRate = 48000 };

static void traceAudio(const char *phase) {
#ifndef NDEBUG
    if (getenv("RUSHDINO_VIDEO_TRACE"))
        fprintf(stderr, "video.audio_%s 0 %.6f 0\n", phase, CACurrentMediaTime());
#else
    (void)phase;
#endif
}

@interface RDSourceAudio : NSObject
@property(nonatomic) uint64_t openingKey;
- (instancetype)initWithURL:(NSURL *)url start:(double)start speed:(double)speed
                   duration:(double)duration volume:(double)volume fade:(double)fade;
- (BOOL)prepare:(double)position play:(BOOL)play host:(double)host;
- (BOOL)failed;
- (void)pause;
@end

@implementation RDSourceAudio {
    AVURLAsset *_asset;
    AVAssetTrack *_track;
    AVAssetReader *_reader;
    AVAssetReaderTrackOutput *_output;
    AVSampleBufferAudioRenderer *_renderer;
    AVSampleBufferRenderSynchronizer *_clock;
    dispatch_queue_t _queue;
    double _speed, _volume;
    int64_t _start, _end, _fade, _primed;
    BOOL _failed;
}

- (instancetype)initWithURL:(NSURL *)url start:(double)start speed:(double)speed
                   duration:(double)duration volume:(double)volume fade:(double)fade {
    self = [super init];
    if (!self || !url || !(start >= 0 && duration > 0 && speed >= 0.1 && speed <= 8 &&
                            volume >= 0 && volume <= 4 && fade >= 0) ||
        !isfinite(start + duration * speed) || start + duration * speed >= INT64_MAX / SampleRate)
        return nil;
    _speed = speed;
    _volume = volume;
    _start = llround(start * SampleRate);
    _end = _start + llround(duration * speed * SampleRate);
    _fade = llround(MIN(fade, duration / 2) * speed * SampleRate);
    if (!volume || _end <= _start) return self;

    traceAudio("open");
    _asset = [AVURLAsset URLAssetWithURL:url options:@{
        AVURLAssetReferenceRestrictionsKey: @(AVAssetReferenceRestrictionForbidAll),
    }];
    // The caller is the audio worker. Keep both the video decoder and main
    // run loop out of audio preparation, including for a video with no sound.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    if (!_asset.readable) return nil;
    _track = [_asset tracksWithMediaType:AVMediaTypeAudio].firstObject;
#pragma clang diagnostic pop
    if (!_track) return self;

    if (@available(macOS 11.3, *)) {
        traceAudio("track");
        dispatch_queue_attr_t qos = dispatch_queue_attr_make_with_qos_class(
            DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0);
        _queue = dispatch_queue_create("app.rushdino.source-audio", qos);
        _renderer = [AVSampleBufferAudioRenderer new];
        _renderer.audioTimePitchAlgorithm = AVAudioTimePitchAlgorithmTimeDomain;
        _clock = [AVSampleBufferRenderSynchronizer new];
        [_clock addRenderer:_renderer];
        _clock.delaysRateChangeUntilHasSufficientMediaData = NO;
        _primed = -1;
        traceAudio("renderer");
        // The caller primes at the actual target, which may be a late seek.
        return self;
    }
    return nil;
}

// The reader owns a private copy of interleaved float PCM. Use the original
// media clock for both fade ramps, even on a seek into the middle of a fade.
- (BOOL)enqueue:(CMSampleBufferRef)sample {
    CMTime pts = CMTimeConvertScale(CMSampleBufferGetOutputPresentationTimeStamp(sample),
                                     SampleRate, kCMTimeRoundingMethod_Default);
    if (!CMTIME_IS_NUMERIC(pts)) return NO;
    CMItemCount count = CMSampleBufferGetNumSamples(sample);
    if (!count || pts.value >= _end) return YES;
    count = MIN(count, _end - pts.value);
    if (_fade || _volume != 1) {
        CMBlockBufferRef data = CMSampleBufferGetDataBuffer(sample);
        char *bytes = NULL;
        size_t length = 0;
        if (!data || CMBlockBufferGetDataPointer(data, 0, &length, NULL, &bytes) ||
            length < (size_t)count * 2 * sizeof(float)) return NO;
        float *pcm = (float *)bytes;
        for (CMItemCount i = 0; i < count; ++i) {
            int64_t t = pts.value + i;
            int64_t edge = MIN(t - _start, _end - t);
            float gain = _volume;
            if (_fade && edge < _fade) gain *= (double)MAX(0, edge) / _fade;
            pcm[2 * i] *= gain;
            pcm[2 * i + 1] *= gain;
        }
    }
    // Never schedule samples beyond the edit, even if the UI stalls at a cut.
    if (count < CMSampleBufferGetNumSamples(sample)) {
        CMSampleBufferRef clipped = NULL;
        if (CMSampleBufferCopySampleBufferForRange(NULL, sample, CFRangeMake(0, count), &clipped))
            return NO;
        [_renderer enqueueSampleBuffer:clipped];
        CFRelease(clipped);
    } else {
        [_renderer enqueueSampleBuffer:sample];
    }
    return _renderer.status != AVQueuedSampleBufferRenderingStatusFailed;
}

- (BOOL)readNext {
    CMSampleBufferRef sample = [_output copyNextSampleBuffer];
    if (!sample) {
        _output = nil;
        return _reader.status == AVAssetReaderStatusCompleted;
    }
    BOOL ok = [self enqueue:sample];
    CFRelease(sample);
    return ok;
}

- (BOOL)prime:(int64_t)frame {
    _reader = [[AVAssetReader alloc] initWithAsset:_asset error:NULL];
    _output = [[AVAssetReaderTrackOutput alloc] initWithTrack:_track outputSettings:@{
        AVFormatIDKey: @(kAudioFormatLinearPCM), AVSampleRateKey: @(SampleRate),
        AVNumberOfChannelsKey: @2, AVLinearPCMBitDepthKey: @32, AVLinearPCMIsFloatKey: @YES,
        AVLinearPCMIsNonInterleaved: @NO, AVLinearPCMIsBigEndianKey: @NO,
    }];
    if (!_output || ![_reader canAddOutput:_output]) return NO;
    [_reader addOutput:_output];
    CMTime time = CMTimeMake(frame, SampleRate);
    _reader.timeRange = CMTimeRangeMake(time, CMTimeMake(_end - frame, SampleRate));
    [_clock setRate:0 time:time];
    if (![_reader startReading]) return NO;
    traceAudio("read");
    return [self readNext];
}

- (void)reset {
    [_clock setRate:0 time:kCMTimeInvalid];
    [_renderer stopRequestingMediaData];
    [_renderer flush];
    if (_reader.status == AVAssetReaderStatusReading) [_reader cancelReading];
    _reader = nil;
    _output = nil;
    _primed = -1;
    _failed = NO;
}

// Feed only as much as the renderer requests. Serializing this with reset
// prevents an in-flight buffer from being enqueued after a pause or a seek.
- (void)feed {
    while (_output && _renderer.readyForMoreMediaData) {
        if (![self readNext]) {
            _failed = YES;
            break;
        }
    }
    if (!_output || _failed) [_renderer stopRequestingMediaData];
}

- (BOOL)prepare:(double)position play:(BOOL)play host:(double)host {
    if (!_track) return YES;
    if (!(position >= 0 && isfinite(position) && host >= 0 && isfinite(host))) return NO;
    if (@available(macOS 11.3, *)) {
        int64_t frame = _start + llround(MIN(position * SampleRate * _speed, _end - _start));
        __block BOOL ok = NO;
        dispatch_sync(_queue, ^{
            if (self->_primed != frame) {
                if (self->_reader) [self reset];
                if (frame >= self->_end) {
                    ok = YES;
                    return;
                }
                if (![self prime:frame]) return;
                self->_primed = frame;
            }
            if (self->_renderer.status == AVQueuedSampleBufferRenderingStatusFailed) return;
            ok = YES;
            if (!play) return;
            self->_primed = -1;
            __weak RDSourceAudio *weakSelf = self;
            [self->_renderer requestMediaDataWhenReadyOnQueue:self->_queue usingBlock:^{
                @autoreleasepool {
                    [weakSelf feed];
                }
            }];
            // The synchronizer maps source time to the host clock, including
            // late starts. Speed changes preserve pitch in the renderer.
            [self->_clock setRate:self->_speed time:CMTimeMake(frame, SampleRate)
                       atHostTime:CMTimeMakeWithSeconds(host, NSEC_PER_SEC)];
        });
        return ok;
    }
    return NO;
}

- (BOOL)failed {
    if (!_queue) return NO;
    __block BOOL error;
    dispatch_sync(_queue, ^{
        error = self->_failed || self->_renderer.status == AVQueuedSampleBufferRenderingStatusFailed;
    });
    return error;
}

- (void)pause {
    if (_queue) dispatch_sync(_queue, ^{ [self reset]; });
}
@end

// A single stopped, primed opening can be lent to the next editor. The
// audio worker owns it exclusively before parking and again after checkout.
// Never share a playing voice, callbacks or samples between different edits.
static RDSourceAudio *idleOpening;
static uint64_t idleKey, generation;

static void parkOpening(RDSourceAudio *audio, uint64_t key) {
    uint64_t ticket;
    __attribute__((objc_precise_lifetime)) RDSourceAudio *old;
    @synchronized (RDSourceAudio.class) {
        old = idleOpening;
        idleOpening = audio;
        idleKey = key;
        ticket = ++generation;
    }
    (void)old;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC),
                   dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        @autoreleasepool {
            __attribute__((objc_precise_lifetime)) RDSourceAudio *expired;
            @synchronized (RDSourceAudio.class) {
                if (ticket != generation) return;
                expired = idleOpening;
                idleOpening = nil;
            }
            (void)expired;
        }
    });
}

void *rd_source_audio_new(const char *path, double start, double speed, double duration,
                          double volume, double fade, uint64_t openingKey) {
    @autoreleasepool {
        NSString *file = path ? [NSString stringWithUTF8String:path] : nil;
        if (!file.length) return NULL;
        if (openingKey) {
            RDSourceAudio *hit;
            @synchronized (RDSourceAudio.class) {
                if (idleKey == openingKey) {
                    hit = idleOpening;
                    idleOpening = nil;
                }
            }
            if (hit && ![hit failed]) {
                traceAudio("hit");
                return (__bridge_retained void *)hit;
            }
        }
        RDSourceAudio *audio = [[RDSourceAudio alloc] initWithURL:[NSURL fileURLWithPath:file]
                                                           start:start speed:speed duration:duration
                                                          volume:volume fade:fade];
        audio.openingKey = openingKey;
        return (__bridge_retained void *)audio;
    }
}

bool rd_source_audio_prepare(void *ptr, double position) {
    @autoreleasepool {
        return [(__bridge RDSourceAudio *)ptr prepare:position play:NO host:0];
    }
}

bool rd_source_audio_play(void *ptr, double position, double host) {
    @autoreleasepool {
        return [(__bridge RDSourceAudio *)ptr prepare:position play:YES host:host];
    }
}

bool rd_source_audio_failed(void *ptr) {
    @autoreleasepool {
        return !ptr || [(__bridge RDSourceAudio *)ptr failed];
    }
}

void rd_source_audio_pause(void *ptr) {
    @autoreleasepool {
        [(__bridge RDSourceAudio *)ptr pause];
    }
}

void rd_source_audio_drop(void *ptr, bool keepOpening) {
    @autoreleasepool {
        RDSourceAudio *audio = (__bridge_transfer RDSourceAudio *)ptr;
        [audio pause];
        // Only at teardown, off the UI thread. Never delay a live cut.
        if (keepOpening && audio.openingKey && [audio prepare:0 play:NO host:0])
            parkOpening(audio, audio.openingKey);
    }
}
