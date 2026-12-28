#import "RDReader.h"

#import <AVFoundation/AVFoundation.h>
#import <VideoToolbox/VideoToolbox.h>
#include <stdatomic.h>

// H.264 can reorder up to 16 pictures. The usual ultrafast proxy has no B-frames.
enum { PictureSlots = 17 };

@implementation RDReader {
    AVAssetReader *_reader;
    AVAssetReaderTrackOutput *_track;
    VTDecompressionSessionRef _decoder;
    atomic_bool _cancelled;
    int64_t _next;
    CVPixelBufferRef _pictures[PictureSlots];
}

- (instancetype)initWithURL:(NSURL *)url frame:(uint64_t)frame {
    self = [super init];
    if (!self || frame >= INT64_MAX) return nil;
    atomic_init(&_cancelled, false);

    AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url options:nil];
    // Local files only. Opening the track synchronously stays on the decode worker.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    AVAssetTrack *video = [asset tracksWithMediaType:AVMediaTypeVideo].firstObject;
#pragma clang diagnostic pop
    if (!video) return nil;
    _reader = [[AVAssetReader alloc] initWithAsset:asset error:NULL];
    _track = [[AVAssetReaderTrackOutput alloc] initWithTrack:video outputSettings:nil];
    _track.alwaysCopiesSampleData = NO;
    if (!_track || ![_reader canAddOutput:_track]) return nil;
    [_reader addOutput:_track];
    _next = (int64_t)frame;
    _reader.timeRange = CMTimeRangeMake(CMTimeMake(_next, 30), kCMTimePositiveInfinity);
    return [_reader startReading] ? self : nil;
}

- (void)cancel {
    // AVAssetReader forbids cancelReading concurrent with copyNextSampleBuffer.
    atomic_store(&_cancelled, true);
}

- (void)dealloc {
    if (_reader.status == AVAssetReaderStatusReading) [_reader cancelReading];
    if (_decoder) {
        VTDecompressionSessionInvalidate(_decoder);
        CFRelease(_decoder);
    }
    for (int i = 0; i < PictureSlots; i++) CVPixelBufferRelease(_pictures[i]);
}

- (BOOL)openDecoder:(CMFormatDescriptionRef)format {
    if (!format || CMFormatDescriptionGetMediaSubType(format) != kCMVideoCodecType_H264) return NO;
    NSDictionary *spec = @{
        (__bridge NSString *)kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder: @YES,
    };
    NSDictionary *pixels = @{
        (__bridge NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA),
        (__bridge NSString *)kCVPixelBufferMetalCompatibilityKey: @YES,
        (__bridge NSString *)kCVPixelBufferIOSurfacePropertiesKey: @{},
    };
    return VTDecompressionSessionCreate(NULL, format, (__bridge CFDictionaryRef)spec,
                                        (__bridge CFDictionaryRef)pixels, NULL, &_decoder) == noErr;
}

- (BOOL)decode:(CMSampleBufferRef)sample {
    // The MP4 reader emits range markers and starts at the preceding sync sample.
    if (!CMSampleBufferGetNumSamples(sample)) return YES;
    if (!_decoder && ![self openDecoder:CMSampleBufferGetFormatDescription(sample)]) return NO;
    // Use movie time (after MP4 edit lists), not the raw decode timeline.
    CMTime time = CMTimeConvertScale(CMSampleBufferGetOutputPresentationTimeStamp(sample),
                                     30, kCMTimeRoundingMethod_Default);
    if (!CMTIME_IS_NUMERIC(time)) return NO;
    int64_t frame = time.value;
    if (frame >= _next && frame - _next >= PictureSlots) return NO;

    // Decode seek dependencies without converting them to BGRA. With async and
    // temporal processing disabled, VideoToolbox finishes the callback inline.
    BOOL preroll = frame < _next;
    __block CVPixelBufferRef picture = NULL;
    OSStatus result = VTDecompressionSessionDecodeFrameWithOutputHandler(
        _decoder, sample, preroll ? kVTDecodeFrame_DoNotOutputFrame : 0, NULL,
        ^(OSStatus status, __unused VTDecodeInfoFlags flags, CVImageBufferRef image,
          __unused CMTime pts, __unused CMTime duration) {
            if (status == noErr && image) picture = CVPixelBufferRetain(image);
        });
    if (result != noErr || preroll) {
        CVPixelBufferRelease(picture);
        return result == noErr;
    }
    if (!picture) return NO;
    size_t slot = frame % PictureSlots;
    CVPixelBufferRelease(_pictures[slot]);
    _pictures[slot] = picture;
    return YES;
}

- (CVPixelBufferRef)nextFrame {
    size_t slot = _next % PictureSlots;
    while (!atomic_load(&_cancelled)) {
        if (_pictures[slot]) {
            CVPixelBufferRef picture = _pictures[slot];
            _pictures[slot] = NULL;
            _next++;
            return picture;
        }
        CMSampleBufferRef sample = [_track copyNextSampleBuffer];
        if (!sample) return NULL;
        BOOL ok = [self decode:sample];
        CFRelease(sample);
        if (!ok) return NULL;
    }
    return NULL;
}

@end
