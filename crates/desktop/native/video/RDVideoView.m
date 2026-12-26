#import "RDVideoView.h"
#import <AVFoundation/AVFoundation.h>
#import <QuartzCore/QuartzCore.h>

@implementation RDVideoView {
    AVSampleBufferDisplayLayer *_video;
    CMVideoFormatDescriptionRef _format;
    double _last;
    BOOL _trace;
    unsigned _samples;
}

- (instancetype)init {
    self = [super initWithFrame:NSZeroRect];
    if (!self) return nil;
    _video = [AVSampleBufferDisplayLayer layer];
    if (!_video) return nil;
    _video.videoGravity = AVLayerVideoGravityResizeAspect;
    self.layer = _video;
    self.wantsLayer = YES;
#ifndef NDEBUG
    _trace = getenv("RUSHDINO_VIDEO_TRACE") != NULL;
#endif
    return self;
}

- (void)dealloc {
    if (_format) CFRelease(_format);
}

- (NSView *)hitTest:(NSPoint)point {
    return nil;
}

// Local proxies are already decoded. Use the host clock shared with the audio
// worker so a stall in the app cannot starve the compositor of scheduled frames.
- (BOOL)enqueue:(CVPixelBufferRef)buffer at:(double)hostTime restart:(BOOL)restart {
    if (!_format || !CMVideoFormatDescriptionMatchesImageBuffer(_format, buffer)) {
        if (_format) CFRelease(_format);
        _format = NULL;
        if (CMVideoFormatDescriptionCreateForImageBuffer(NULL, buffer, &_format)) return NO;
    }
    // A previous piece can return late after its preloaded successor took over.
    if (!restart && hostTime <= _last) return YES;
    const BOOL still = hostTime == 0;
    if (still) hostTime = CACurrentMediaTime();
    CMSampleTimingInfo timing = {CMTimeMake(1, 30), CMTimeMakeWithSeconds(hostTime, 1000000000),
                                 kCMTimeInvalid};
    CMSampleBufferRef sample = NULL;
    if (CMSampleBufferCreateReadyWithImageBuffer(NULL, buffer, _format, &timing, &sample)) return NO;
    if (still) {
        CFArrayRef attachments = CMSampleBufferGetSampleAttachmentsArray(sample, true);
        CFDictionarySetValue((CFMutableDictionaryRef)CFArrayGetValueAtIndex(attachments, 0),
                             kCMSampleAttachmentKey_DisplayImmediately, kCFBooleanTrue);
    }
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    // Starting another position invalidates any frames left by a paused stream.
    // Never flush on a scheduled handoff to the following playback window.
    id<AVQueuedSampleBufferRendering> renderer = _video;
    if (@available(macOS 14.0, *)) renderer = _video.sampleBufferRenderer;
    if (restart) [renderer flush];
    [renderer enqueueSampleBuffer:sample];
    CFRelease(sample);
    _last = hostTime;
    if (_trace && still) fprintf(stderr, "video.still %u %.6f %.6f\n", _samples, CACurrentMediaTime(), hostTime);
    if (_trace && !still) fprintf(stderr, "video.enqueued %u %.6f %.6f\n", ++_samples, CACurrentMediaTime(), hostTime);
    if (_trace && !still && _samples % 30 == 0) {
        if (@available(macOS 14.4, *)) {
            [_video.sampleBufferRenderer loadVideoPerformanceMetricsWithCompletionHandler:^(AVVideoPerformanceMetrics *stats) {
                if (stats) fprintf(stderr, "video.metrics %ld %.6f %ld %ld %.6f\n",
                    (long)stats.totalNumberOfFrames, CACurrentMediaTime(),
                    (long)stats.numberOfDroppedFrames, (long)stats.numberOfCorruptedFrames,
                    stats.totalAccumulatedFrameDelay);
            }];
        }
    }
    if (@available(macOS 14.0, *)) return _video.sampleBufferRenderer.status != AVQueuedSampleBufferRenderingStatusFailed;
    return _video.status != AVQueuedSampleBufferRenderingStatusFailed;
#pragma clang diagnostic pop
}

@end
