#import "RDSource.h"

#import <AVFoundation/AVFoundation.h>
#import <CoreImage/CoreImage.h>
#import <ImageIO/ImageIO.h>
#import <VideoToolbox/VideoToolbox.h>
#include <stdatomic.h>

static NSURL *sourceURL(const char *path) {
    return [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
}

// Core Image contexts are thread safe. Reuse compiled GPU kernels across cuts,
// without caching intermediate surfaces for successive frames of a movie.
static CIContext *renderContext(void) {
    static CIContext *context;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        context = [CIContext contextWithOptions:@{
            kCIContextUseSoftwareRenderer: @NO,
            kCIContextCacheIntermediates: @NO,
            kCIContextWorkingColorSpace: NSNull.null,
        }];
    });
    return context;
}

static CIImage *centerImage(CIImage *image, CGRect canvas, BOOL fill) {
    CGRect src = image.extent;
    CGFloat x = canvas.size.width / src.size.width, y = canvas.size.height / src.size.height;
    CGFloat scale = fill ? MAX(x, y) : MIN(x, y);
    CGFloat dx = CGRectGetMidX(canvas) - scale * CGRectGetMidX(src);
    CGFloat dy = CGRectGetMidY(canvas) - scale * CGRectGetMidY(src);
    return [image imageByApplyingTransform:CGAffineTransformMake(scale, 0, 0, scale, dx, dy)];
}

static CIImage *frameImage(CIImage *image, CGRect canvas, BOOL fill) {
    image = centerImage(image, canvas, fill);
    CIImage *black = [CIImage imageWithColor:CIColor.blackColor];
    return [[image imageByCompositingOverImage:black] imageByCroppingToRect:canvas];
}

// Prepare the same YUV-to-BGRA graph as an unrotated camera frame. The
// small scratch buffers have no user data and are never queued for display.
void rd_source_warm(void) {
    NSDictionary *attrs = @{
        (__bridge NSString *)kCVPixelBufferMetalCompatibilityKey: @YES,
        (__bridge NSString *)kCVPixelBufferIOSurfacePropertiesKey: @{},
    };
    CVPixelBufferRef src = NULL, dst = NULL;
    if (CVPixelBufferCreate(NULL, 128, 72, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                            (__bridge CFDictionaryRef)attrs, &src)) return;
    if (!CVPixelBufferCreate(NULL, 64, 36, kCVPixelFormatType_32BGRA,
                             (__bridge CFDictionaryRef)attrs, &dst)) {
        CGRect canvas = CGRectMake(0, 0, 64, 36);
        CIImage *image = frameImage([CIImage imageWithCVPixelBuffer:src], canvas, NO);
        CIRenderDestination *dest = [[CIRenderDestination alloc] initWithPixelBuffer:dst];
        [renderContext() prepareRender:image fromRect:canvas toDestination:dest atPoint:CGPointZero error:NULL];
        CVPixelBufferRelease(dst);
    }
    CVPixelBufferRelease(src);
}

// The editor's eq filter changes luma and chroma independently. Contrast
// therefore changes only the luma term, even when saturation stays neutral.
static NSDictionary *colorMatrix(RDSourceSpec spec, CMFormatDescriptionRef format) {
    if (!spec.exposure && !spec.contrast && !spec.saturation) return nil;
    CFTypeRef matrix = format ? CMFormatDescriptionGetExtension(format, kCMFormatDescriptionExtension_YCbCrMatrix) : NULL;
    BOOL hd = matrix && CFEqual(matrix, kCMFormatDescriptionYCbCrMatrix_ITU_R_709_2);
    double saturation = 1 + spec.saturation / 100;
    double contrast = 1 + spec.contrast / 100;
    double r = (contrast - saturation) * (hd ? 0.2126 : 0.299);
    double g = (contrast - saturation) * (hd ? 0.7152 : 0.587);
    double b = (contrast - saturation) * (hd ? 0.0722 : 0.114);
    // Video-range Y spans 16...235. Contrast pivots around 128.
    double bias = (255 * spec.exposure / 100 + 112 * (1 - contrast)) / 219;
    return @{
        @"inputRVector": [CIVector vectorWithX:r + saturation Y:g Z:b W:0],
        @"inputGVector": [CIVector vectorWithX:r Y:g + saturation Z:b W:0],
        @"inputBVector": [CIVector vectorWithX:r Y:g Z:b + saturation W:0],
        @"inputBiasVector": [CIVector vectorWithX:bias Y:bias Z:bias W:0],
    };
}

// Sample cursors use media time. MP4 edit lists commonly shift it by two
// B-frames. Convert both the query and the result through the track segment.
static CMTime sampleTime(AVAssetTrack *video, CMTime time, BOOL trim) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    CMTimeMapping map = [video segmentForTrackTime:time].timeMapping;
#pragma clang diagnostic pop
    if (!CMTIMERANGE_IS_VALID(map.source)) return kCMTimeInvalid;
    CMTime media = CMTimeMapTimeFromRangeToRange(time, map.target, map.source);
    AVSampleCursor *cursor = [video makeSampleCursorWithPresentationTimeStamp:media];
    if (!cursor) return kCMTimeInvalid;
    if (trim) {
        // setpts=PTS-STARTPTS rebases on the first sample inside the trim.
        while (CMTimeCompare(cursor.presentationTimeStamp, media) < 0) {
            if (![cursor stepInPresentationOrderByCount:1]) return kCMTimeInvalid;
        }
    } else if (!cursor.currentSampleSyncInfo.sampleIsFullSync) {
        // AVAssetReader can stamp the preceding B-frame with the range start.
        // Keep one sample of pre-roll unless we can start on a keyframe.
        [cursor stepInPresentationOrderByCount:-1];
    }
    return CMTimeMapTimeFromRangeToRange(cursor.presentationTimeStamp, map.source, map.target);
}

// Keep only the decoder, never an edited frame, a reader position or a layer.
// A lease is exclusive until rd_source_drop, even after cancellation.
@interface RDDecoder : NSObject {
@public
    uint64_t key;
    AVURLAsset *asset;
    AVAssetTrack *video;
    VTDecompressionSessionRef session;
    atomic_bool decodeError;
}
@end

@implementation RDDecoder
- (void)dealloc {
    if (session) {
        VTDecompressionSessionInvalidate(session);
        CFRelease(session);
    }
}
@end

// One idle session bounds the hardware and surface cost even for 4K clips.
// Retire it on a worker after inactivity. Neither a pending timer nor a
// previous lease may hold on to a replaced or newly returned session.
static RDDecoder *idleDecoder;
static uint64_t generation;

static RDDecoder *takeDecoder(uint64_t key, NSURL *url) {
    @synchronized (RDDecoder.class) {
        if (!key || !idleDecoder || idleDecoder->key != key || ![idleDecoder->asset.URL isEqual:url]) return nil;
        RDDecoder *decoder = idleDecoder;
        idleDecoder = nil;
        return decoder;
    }
}

static void returnDecoder(RDDecoder *decoder) {
    uint64_t ticket;
    __attribute__((objc_precise_lifetime)) RDDecoder *previous;
    @synchronized (RDDecoder.class) {
        previous = idleDecoder;
        idleDecoder = decoder;
        ticket = ++generation;
    }
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC),
                   dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        @autoreleasepool {
            __attribute__((objc_precise_lifetime)) RDDecoder *expired;
            @synchronized (RDDecoder.class) {
                if (ticket != generation) return;
                expired = idleDecoder;
                idleDecoder = nil;
            }
            (void)expired;
        }
    });
    (void)previous;
}

static void reuseTrace(const char *event, uint64_t frame) {
#ifndef NDEBUG
    if (getenv("RUSHDINO_VIDEO_TRACE"))
        fprintf(stderr, "video.reuse %llu %.6f %s\n", frame, CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock())), event);
#else
    (void)event;
    (void)frame;
#endif
}

typedef struct {
    CMTime media;
    double time;
    CVPixelBufferRef picture;
} RDDecodedSample;

@interface RDStill : NSObject
@property(nonatomic) uint64_t first, end;
@property(nonatomic, strong) CIImage *image;
@end
@implementation RDStill
@end

@interface RDSource : NSObject
@end

@implementation RDSource {
    RDSourceSpec _spec;
    uint64_t _frame, _end;
    atomic_bool _cancelled;
    unsigned _preroll;
    RDDecoder *_decoder;
    AVSampleCursor *_cursor;
    RDDecodedSample _pending[8];
    unsigned _count;
    BOOL _compressed, _started;
    AVAssetReader *_reader;
    AVAssetReaderTrackOutput *_output;
    CVPixelBufferRef _picture, _lookahead;
    double _nextTime, _cutEnd;
    NSDictionary *_color;
    BOOL _eof;
    CGRect _canvas;
    CGAffineTransform _orientation;
    NSMutableArray<RDStill *> *_overlays;
    CVPixelBufferPoolRef _pool;
}

- (instancetype)initWithURL:(NSURL *)url spec:(RDSourceSpec)spec frame:(uint64_t)frame {
    self = [super init];
    if (!self || !spec.width || !spec.height || !isfinite(spec.start) || spec.start < 0 ||
        !(spec.speed >= 0.1 && spec.speed <= 8) || !(spec.duration > 0 && spec.duration < (double)INT64_MAX / 30.0))
        return nil;
    atomic_init(&_cancelled, false);
    _end = llround(spec.duration * 30);
    if (frame >= _end) return nil;
    _frame = frame;
    _spec = spec;
    _canvas = CGRectMake(0, 0, spec.width, spec.height);
    _overlays = [NSMutableArray array];

    _decoder = takeDecoder(spec.cache_key, url);
    if (!_decoder) {
        _decoder = [RDDecoder new];
        _decoder->key = spec.cache_key;
        atomic_init(&_decoder->decodeError, false);
        _decoder->asset = [AVURLAsset URLAssetWithURL:url options:@{
            AVURLAssetReferenceRestrictionsKey: @(AVAssetReferenceRestrictionForbidAll),
        }];
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        _decoder->video = [_decoder->asset tracksWithMediaType:AVMediaTypeVideo].firstObject;
    }
    AVAssetTrack *video = _decoder->video;
    if (!video) return nil;
    CMTimeRange range = video.timeRange;
    CGAffineTransform t = video.preferredTransform;
    CMFormatDescriptionRef format = (__bridge CMFormatDescriptionRef)video.formatDescriptions.firstObject;
    _color = colorMatrix(spec, format);
    CMTimeScale scale = video.naturalTimeScale;
    // Use the track cursor to reorder ordinary camera streams. Leave complex
    // edit lists and format changes to AVFoundation's built-in decoder.
    BOOL simple = spec.cache_key && format && video.formatDescriptions.count == 1 &&
                  video.segments.count == 1 && !video.segments.firstObject.empty;
    CMTimeMapping map = simple ? video.segments.firstObject.timeMapping : kCMTimeMappingInvalid;
#pragma clang diagnostic pop
    double length = CMTimeGetSeconds(range.duration);
    if (!isfinite(length) || spec.start + spec.duration * spec.speed > length + 0.002) return nil;
    // Track matrices use a top-left origin. centerImage supplies the translation.
    _orientation = CGAffineTransformMake(t.a, -t.b, -t.c, t.d, 0, 0);
    _spec.start += CMTimeGetSeconds(range.start);
    _cutEnd = _spec.start + spec.duration * spec.speed;
    if (spec.start > 0) {
        CMTime first = sampleTime(video, CMTimeMakeWithSeconds(_spec.start, scale), YES);
        _spec.start = CMTimeGetSeconds(first);
        if (!isfinite(_spec.start) || _spec.start >= _cutEnd) return nil;
    }
    CMTime from = [self seekTime];
    if (!CMTIME_IS_NUMERIC(from)) return nil;
    if (simple && [self prepareDecoder:format from:from mapping:map]) return self;
    return [self openFrom:from compressed:NO] ? self : nil;
}

- (BOOL)prepareDecoder:(CMFormatDescriptionRef)format from:(CMTime)from mapping:(CMTimeMapping)map {
    FourCharCode codec = CMFormatDescriptionGetMediaSubType(format);
    if (codec != kCMVideoCodecType_H264 && codec != kCMVideoCodecType_HEVC) return NO;
    if (@available(macOS 10.15, *)) {
        if (CMFormatDescriptionGetExtension(format, kCMFormatDescriptionExtension_ContainsAlphaChannel) == kCFBooleanTrue)
            return NO;
    }
    CFTypeRef transfer = CMFormatDescriptionGetExtension(format, kCMFormatDescriptionExtension_TransferFunction);
    if (transfer && (CFEqual(transfer, kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ) ||
                     CFEqual(transfer, kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG))) return NO;
    CMTime media = CMTimeMapTimeFromRangeToRange(from, map.target, map.source);
    if (CMTIME_IS_NUMERIC(media)) _cursor = [_decoder->video makeSampleCursorWithPresentationTimeStamp:media];
    BOOL reuse = _decoder->session != NULL;
    if (_cursor && !reuse) {
        CMVideoDimensions size = CMVideoFormatDescriptionGetDimensions(format);
        // Let Core Image scale camera YUV directly. The exported frame
        // still has to be BGRA for snapshots and the display bridge.
        BOOL full = CMFormatDescriptionGetExtension(format, kCMFormatDescriptionExtension_FullRangeVideo)
                    == kCFBooleanTrue;
        OSType type = !full && (int64_t)size.width * size.height >= 1920 * 1080 ?
            kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange : kCVPixelFormatType_32BGRA;
        NSDictionary *settings = [self outputSettings:type];
        if (VTDecompressionSessionCreate(NULL, format, NULL, (__bridge CFDictionaryRef)settings,
                                         NULL, &_decoder->session)) return NO;
    }
    if (!_cursor || !_decoder->session || ![self openFrom:from compressed:YES]) return NO;
    reuseTrace(reuse ? "hit" : "new", _frame);
    return YES;
}

- (CMTime)seekTime {
    double seek = fmin(_cutEnd - 1e-6, _spec.start + _frame * _spec.speed / 30.0);
    CMTime from = seek > 0 ? sampleTime(_decoder->video, CMTimeMakeWithSeconds(seek, 1000000000), NO) : kCMTimeZero;
    return CMTIME_IS_NUMERIC(from) ? CMTimeMaximum(kCMTimeZero, from) : kCMTimeInvalid;
}

- (NSDictionary *)outputSettings:(OSType)type {
    return @{
        (__bridge NSString *)kCVPixelBufferPixelFormatTypeKey: @(type),
        (__bridge NSString *)kCVPixelBufferMetalCompatibilityKey: @YES,
        (__bridge NSString *)kCVPixelBufferIOSurfacePropertiesKey: @{},
    };
}

- (BOOL)openFrom:(CMTime)from compressed:(BOOL)compressed {
    if (_reader.status == AVAssetReaderStatusReading) [_reader cancelReading];
    if (!CMTIME_IS_NUMERIC(from)) return NO;
    _reader = [[AVAssetReader alloc] initWithAsset:_decoder->asset error:NULL];
    NSDictionary *settings = compressed ? nil : [self outputSettings:kCVPixelFormatType_32BGRA];
    _output = [[AVAssetReaderTrackOutput alloc] initWithTrack:_decoder->video outputSettings:settings];
    if (!_output || ![_reader canAddOutput:_output]) return NO;
    _output.alwaysCopiesSampleData = NO;
    [_reader addOutput:_output];
    _reader.timeRange = CMTimeRangeMake(from, kCMTimePositiveInfinity);
    if (![_reader startReading]) return NO;
    _compressed = compressed;
    return YES;
}

- (void)cancel {
    // AVAssetReader forbids cancelReading concurrently with copyNextSampleBuffer.
    atomic_store(&_cancelled, true);
}

- (void)dealloc {
    if (_reader.status == AVAssetReaderStatusReading) [_reader cancelReading];
    CVPixelBufferRelease(_picture);
    CVPixelBufferRelease(_lookahead);
    for (unsigned i = 0; i < _count; i++) CVPixelBufferRelease(_pending[i].picture);
    if (_compressed && [self finishPreroll] && _reader.status != AVAssetReaderStatusFailed)
        returnDecoder(_decoder);
    CVPixelBufferPoolRelease(_pool);
}

- (BOOL)addImage:(NSURL *)url first:(uint64_t)first end:(uint64_t)end {
    if (first >= end) return NO;
    CGImageSourceRef source = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
    if (!source) return NO;
    NSString *type = (__bridge NSString *)CGImageSourceGetType(source);
    BOOL still = CGImageSourceGetCount(source) == 1 &&
        [@[@"public.png", @"public.jpeg", @"org.webmproject.webp"] containsObject:type];
    NSDictionary *options = @{
        (__bridge NSString *)kCGImageSourceCreateThumbnailFromImageAlways: @YES,
        (__bridge NSString *)kCGImageSourceCreateThumbnailWithTransform: @YES,
        (__bridge NSString *)kCGImageSourceThumbnailMaxPixelSize: @(MAX(_spec.width, _spec.height)),
    };
    CGImageRef bitmap = still ? CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options) : NULL;
    CFRelease(source);
    if (!bitmap) return NO;
    RDStill *overlay = [RDStill new];
    overlay.first = first;
    overlay.end = end;
    overlay.image = centerImage([CIImage imageWithCGImage:bitmap], _canvas, NO);
    CGImageRelease(bitmap);
    if (!overlay.image) return NO;
    [_overlays addObject:overlay];
    return YES;
}

// Compressed samples arrive in decode order. Match their media timestamps
// against the presentation cursor, then use the track's output timestamps
// for the edit. A missing sample or excessive reorder depth falls back.
- (BOOL)readCompressed {
    if (!_cursor) {
        if (_count) return NO;
        _eof = YES;
        return YES;
    }
    CMTime wanted = _cursor.presentationTimeStamp;
    while (!atomic_load(&_cancelled)) {
        for (unsigned i = 0; i < _count; i++) {
            if (CMTimeCompare(_pending[i].media, wanted)) continue;
            _lookahead = _pending[i].picture;
            _nextTime = _pending[i].time;
            _pending[i] = _pending[--_count];
            if (![_cursor stepInPresentationOrderByCount:1]) _cursor = nil;
            return YES;
        }
        if (_count == sizeof(_pending) / sizeof(*_pending)) return NO;
        CMSampleBufferRef sample = [_output copyNextSampleBuffer];
        if (!sample) return NO;
        if (!CMSampleBufferGetNumSamples(sample)) {
            CFRelease(sample); // Empty trim marker.
            continue;
        }
        BOOL ok = [self decodeSample:sample];
        CFRelease(sample);
        if (!ok) return NO;
    }
    return NO;
}

// Preroll frames have no consumer. Batch them to keep the hardware busy
// during a seek, and drain before displaying, switching or lending a session.
- (BOOL)finishPreroll {
    if (_preroll) {
        _preroll = 0;
        if (VTDecompressionSessionWaitForAsynchronousFrames(_decoder->session)) return NO;
    }
    return !atomic_load(&_decoder->decodeError);
}

- (BOOL)decodeSample:(CMSampleBufferRef)sample {
    if (CMSampleBufferGetNumSamples(sample) != 1) return NO;
    NSArray *attachments = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample, false);
    NSDictionary *info = attachments.firstObject;
    if (!_started && [info[(__bridge id)kCMSampleAttachmentKey_NotSync] boolValue]) return NO;
    _started = YES;
    BOOL hidden = [info[(__bridge id)kCMSampleAttachmentKey_DoNotDisplay] boolValue];
    if (hidden) {
        RDDecoder *decoder = _decoder;
        VTDecodeFrameFlags flags = kVTDecodeFrame_DoNotOutputFrame | kVTDecodeFrame_EnableAsynchronousDecompression;
        OSStatus result = VTDecompressionSessionDecodeFrameWithOutputHandler(
            _decoder->session, sample, flags, NULL,
            ^(OSStatus status, VTDecodeInfoFlags info, CVImageBufferRef image, CMTime pts, CMTime duration) {
                (void)info;
                (void)image;
                (void)pts;
                (void)duration;
                if (status) atomic_store(&decoder->decodeError, true);
            });
        if (result) return NO;
        return ++_preroll < 24 || [self finishPreroll];
    }
    if (![self finishPreroll]) return NO;
    // No asynchronous or temporal decode flags. The handler has finished
    // before this call returns, including on the last frame before a seek.
    __block CVPixelBufferRef picture = NULL;
    OSStatus result = VTDecompressionSessionDecodeFrameWithOutputHandler(
        _decoder->session, sample, 0, NULL,
        ^(OSStatus status, VTDecodeInfoFlags flags, CVImageBufferRef image, CMTime pts, CMTime duration) {
            (void)flags;
            (void)pts;
            (void)duration;
            if (!status && image) picture = CVPixelBufferRetain(image);
        });
    if (result || !picture) return NO;
    CMTime media = CMSampleBufferGetPresentationTimeStamp(sample);
    double time = CMTimeGetSeconds(CMSampleBufferGetOutputPresentationTimeStamp(sample));
    _pending[_count++] = (RDDecodedSample){media, time, picture};
    return CMTIME_IS_NUMERIC(media) && isfinite(time);
}

// Decoded samples arrive in presentation order, even for B-frames. Keep one
// lookahead because a variable-rate sample's decode duration can be misleading.
- (BOOL)advance {
    double boundary = fmin(_cutEnd, _spec.start + (_frame + 0.5) * _spec.speed / 30.0);
    while (!atomic_load(&_cancelled)) {
        if (_eof) return _picture != NULL;
        if (!_lookahead && _compressed) {
            if ([self readCompressed]) {
                if (_eof) return _picture != NULL;
            } else {
                if (atomic_load(&_cancelled)) return NO;
                reuseTrace("fallback", _frame);
                [self finishPreroll];
                _compressed = NO;
                while (_count) CVPixelBufferRelease(_pending[--_count].picture);
                if (![self openFrom:[self seekTime] compressed:NO]) return NO;
                CVPixelBufferRelease(_picture);
                _picture = NULL;
            }
        }
        if (!_lookahead) {
            CMSampleBufferRef sample = [_output copyNextSampleBuffer];
            if (!sample) {
                _eof = _reader.status == AVAssetReaderStatusCompleted;
                return _eof && _picture;
            }
            _nextTime = CMTimeGetSeconds(CMSampleBufferGetOutputPresentationTimeStamp(sample));
            _lookahead = CVPixelBufferRetain(CMSampleBufferGetImageBuffer(sample));
            CFRelease(sample);
            if (!_lookahead || !isfinite(_nextTime)) return NO;
        }
        // fps=30 rounds a halfway timestamp up to the following edited frame.
        if (_picture && _nextTime >= boundary - 1e-9) return YES;
        CVPixelBufferRelease(_picture);
        _picture = _lookahead;
        _lookahead = NULL;
    }
    return NO;
}

- (CVPixelBufferRef)render:(CIImage *)image CF_RETURNS_RETAINED {
    if (!_pool) {
        NSDictionary *attributes = @{
            (__bridge NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA),
            (__bridge NSString *)kCVPixelBufferWidthKey: @(_spec.width),
            (__bridge NSString *)kCVPixelBufferHeightKey: @(_spec.height),
            (__bridge NSString *)kCVPixelBufferMetalCompatibilityKey: @YES,
            (__bridge NSString *)kCVPixelBufferIOSurfacePropertiesKey: @{},
        };
        if (CVPixelBufferPoolCreate(NULL, NULL, (__bridge CFDictionaryRef)attributes, &_pool)) return NULL;
    }
    CVPixelBufferRef result = NULL;
    if (CVPixelBufferPoolCreatePixelBuffer(NULL, _pool, &result)) return NULL;
    CIRenderDestination *dest = [[CIRenderDestination alloc] initWithPixelBuffer:result];
    CIRenderTask *task = [renderContext() startTaskToRender:image toDestination:dest error:NULL];
    if (![task waitUntilCompletedAndReturnError:NULL]) {
        CVPixelBufferRelease(result);
        return NULL;
    }
    return result;
}

- (CVPixelBufferRef)nextFrame CF_RETURNS_RETAINED {
    if (_frame >= _end || ![self advance]) return NULL;
    uint64_t index = _frame++;
    BOOL transform = CVPixelBufferGetWidth(_picture) != _spec.width ||
                     CVPixelBufferGetHeight(_picture) != _spec.height ||
                     !CGAffineTransformIsIdentity(_orientation);
    CIImage *image = nil;
    if (transform || _color || CVPixelBufferGetPixelFormatType(_picture) != kCVPixelFormatType_32BGRA) {
        image = [CIImage imageWithCVPixelBuffer:_picture];
        if (transform) {
            image = [image imageByApplyingTransform:_orientation];
            image = frameImage(image, _canvas, _spec.fill);
        }
        if (_color) image = [image imageByApplyingFilter:@"CIColorMatrix" withInputParameters:_color];
    }
    for (RDStill *overlay in _overlays) {
        if (index < overlay.first || index >= overlay.end) continue;
        if (!image) image = [CIImage imageWithCVPixelBuffer:_picture];
        image = [overlay.image imageByCompositingOverImage:image];
    }
    return image ? [self render:image] : CVPixelBufferRetain(_picture);
}
@end

void *rd_source_new(const char *path, const RDSourceSpec *spec, uint64_t frame) {
    @autoreleasepool {
        if (!path || !spec) return NULL;
        return (__bridge_retained void *)[[RDSource alloc] initWithURL:sourceURL(path) spec:*spec frame:frame];
    }
}

bool rd_source_overlay(void *ptr, const char *path, uint64_t first, uint64_t end) {
    @autoreleasepool {
        return path && [(__bridge RDSource *)ptr addImage:sourceURL(path) first:first end:end];
    }
}

CVPixelBufferRef rd_source_next(void *ptr) {
    @autoreleasepool {
        return [(__bridge RDSource *)ptr nextFrame];
    }
}

void rd_source_cancel(void *ptr) {
    @autoreleasepool {
        [(__bridge RDSource *)ptr cancel];
    }
}

void rd_source_drop(void *ptr) {
    @autoreleasepool {
        if ([NSThread isMainThread]) {
            dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                @autoreleasepool { (void)(__bridge_transfer RDSource *)ptr; }
            });
        } else {
            (void)(__bridge_transfer RDSource *)ptr;
        }
    }
}
