#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <VideoToolbox/VideoToolbox.h>

typedef void (*RDLiveCallback)(void *, const uint8_t *, size_t, bool);
enum { RDFps = 10 };

// VideoToolbox emits length-prefixed NALs. Each sync sample must also be
// independently decodable by a receiver joining the stream mid-session.
static NSData *annexB(CMSampleBufferRef sample, bool *keyframe) {
    CMFormatDescriptionRef format = CMSampleBufferGetFormatDescription(sample);
    CMBlockBufferRef block = CMSampleBufferGetDataBuffer(sample);
    if (!format || !block) return nil;
    NSArray *attachments = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample, false);
    *keyframe = ![attachments.firstObject[(__bridge NSString *)kCMSampleAttachmentKey_NotSync] boolValue];

    size_t count = 0;
    int prefix = 0;
    if (CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format, 0, NULL, NULL, &count, &prefix)
        || prefix < 1 || prefix > 4) return nil;
    static const uint8_t start[] = {0, 0, 0, 1};
    size_t length = CMBlockBufferGetDataLength(block);
    if (!length) return nil;
    NSMutableData *packet = [NSMutableData dataWithCapacity:length + 128];
    if (*keyframe) {
        for (size_t i = 0; i < count; i++) {
            const uint8_t *bytes;
            size_t size;
            if (CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format, i, &bytes, &size, NULL, NULL))
                return nil;
            [packet appendBytes:start length:sizeof(start)];
            [packet appendBytes:bytes length:size];
        }
    }
    // CMBlockBuffer can be fragmented, even across a NAL length field.
    for (size_t pos = 0; pos < length;) {
        uint8_t header[4];
        if (length - pos < (size_t)prefix || CMBlockBufferCopyDataBytes(block, pos, prefix, header))
            return nil;
        pos += prefix;
        size_t size = 0;
        for (int i = 0; i < prefix; i++) size = (size << 8) | header[i];
        if (!size || size > length - pos) return nil;
        [packet appendBytes:start length:sizeof(start)];
        size_t offset = packet.length;
        [packet increaseLengthBy:size];
        if (CMBlockBufferCopyDataBytes(block, pos, size, (uint8_t *)packet.mutableBytes + offset))
            return nil;
        pos += size;
    }
    return packet;
}

API_AVAILABLE(macos(12.3))
@interface RDLiveWindow : NSObject <SCStreamOutput, SCStreamDelegate> {
    VTCompressionSessionRef _encoder;
    SCStream *_stream;
    dispatch_source_t _timer;
    id _latest;
    int64_t _tick;
    unsigned _pending;
}
@property (nonatomic, readonly) dispatch_queue_t queue;
@property (nonatomic) RDLiveCallback callback;
@property (nonatomic) void *context;
- (void)start:(uint32_t)windowID pid:(int32_t)pid;
- (void)stop;
@end

@implementation RDLiveWindow
- (instancetype)init {
    self = [super init];
    if (self) {
        _queue = dispatch_queue_create("app.rushdino.live-window",
            dispatch_queue_attr_make_with_autorelease_frequency(DISPATCH_QUEUE_SERIAL,
                                                               DISPATCH_AUTORELEASE_FREQUENCY_WORK_ITEM));
    }
    return self;
}

// All state and Rust callbacks are confined to this queue. Late asynchronous
// completions retain the object but cannot access the caller after stop.
- (void)stop {
    _callback = NULL;
    _context = NULL;
    if (_timer) dispatch_source_cancel(_timer);
    _timer = nil;
    [_stream stopCaptureWithCompletionHandler:nil];
    _stream = nil;
    _latest = nil;
    if (_encoder) {
        VTCompressionSessionInvalidate(_encoder);
        CFRelease(_encoder);
        _encoder = NULL;
    }
}

- (void)fail {
    if (_callback) _callback(_context, NULL, 0, false);
    [self stop];
}

- (void)encode {
    // Keep at most two submissions outstanding, including queued completions.
    int64_t tick = _tick++;
    if (!_latest || _pending >= 2) return;
    _pending++;
    OSStatus result = VTCompressionSessionEncodeFrameWithOutputHandler(
        _encoder, (__bridge CVPixelBufferRef)_latest, CMTimeMake(tick, RDFps), CMTimeMake(1, RDFps),
        NULL, NULL, ^(OSStatus status, VTEncodeInfoFlags flags, CMSampleBufferRef sample) {
            id retained = (__bridge id)sample;
            dispatch_async(self.queue, ^{
                if (!self->_callback) return;
                self->_pending--;
                if (status || !retained || (flags & kVTEncodeInfo_FrameDropped)) {
                    [self fail];
                    return;
                }
                bool keyframe;
                NSData *packet = annexB((__bridge CMSampleBufferRef)retained, &keyframe);
                if (!packet) [self fail];
                else self->_callback(self->_context, packet.bytes, packet.length, keyframe);
            });
        });
    if (result) [self fail];
}

- (void)capture:(SCWindow *)window {
    CGSize size = window.frame.size;
    if (size.width < 1 || size.height < 1) {
        [self fail];
        return;
    }
    CGFloat scale = fmin(1., 1600. / fmax(size.width, size.height));
    SCStreamConfiguration *config = [SCStreamConfiguration new];
    config.width = fmax(2, 2 * round(size.width * scale / 2));
    config.height = fmax(2, 2 * round(size.height * scale / 2));
    config.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
    config.minimumFrameInterval = CMTimeMake(1, RDFps);
    config.queueDepth = 4;
    config.showsCursor = NO;
    if (@available(macOS 14.0, *)) config.ignoreShadowsSingleWindow = YES;
    if (@available(macOS 14.2, *)) config.includeChildWindows = NO;

    NSDictionary *spec = @{(__bridge NSString *)kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder: @YES};
    NSDictionary *settings = @{
        (__bridge NSString *)kVTCompressionPropertyKey_RealTime: @YES,
        (__bridge NSString *)kVTCompressionPropertyKey_AllowFrameReordering: @NO,
        (__bridge NSString *)kVTCompressionPropertyKey_ProfileLevel: (__bridge NSString *)kVTProfileLevel_H264_Baseline_AutoLevel,
        (__bridge NSString *)kVTCompressionPropertyKey_ExpectedFrameRate: @(RDFps),
        (__bridge NSString *)kVTCompressionPropertyKey_MaxKeyFrameInterval: @(RDFps),
        (__bridge NSString *)kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration: @1.0,
        (__bridge NSString *)kVTCompressionPropertyKey_AverageBitRate: @2500000,
    };
    if (VTCompressionSessionCreate(NULL, (int32_t)config.width, (int32_t)config.height,
            kCMVideoCodecType_H264, (__bridge CFDictionaryRef)spec, NULL, NULL, NULL, NULL, &_encoder)
        || VTSessionSetProperties(_encoder, (__bridge CFDictionaryRef)settings)
        || VTCompressionSessionPrepareToEncodeFrames(_encoder)) {
        [self fail];
        return;
    }

    SCContentFilter *filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:window];
    SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:config delegate:self];
    if (![stream addStreamOutput:self type:SCStreamOutputTypeScreen sampleHandlerQueue:_queue error:NULL]) {
        [self fail];
        return;
    }
    _stream = stream;
    [stream startCaptureWithCompletionHandler:^(NSError *error) {
        dispatch_async(self.queue, ^{
            if (self->_stream != stream) {
                if (!error) [stream stopCaptureWithCompletionHandler:nil];
            } else if (error) {
                [self fail];
            }
        });
    }];

    // ScreenCaptureKit may stop sending frames entirely on an idle window.
    _timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, _queue);
    dispatch_source_set_timer(_timer, DISPATCH_TIME_NOW, NSEC_PER_SEC / RDFps, NSEC_PER_MSEC);
    dispatch_source_set_event_handler(_timer, ^{ [self encode]; });
    dispatch_resume(_timer);
}

- (void)start:(uint32_t)windowID pid:(int32_t)pid {
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, __unused NSError *error) {
            dispatch_async(self.queue, ^{
                if (!self->_callback) return;
                for (SCWindow *window in content.windows) {
                    if (window.windowID == windowID && window.owningApplication.processID == pid) {
                        [self capture:window];
                        return;
                    }
                }
                [self fail];
            });
        }];
}

- (void)stream:(SCStream *)stream didStopWithError:(__unused NSError *)error {
    dispatch_async(_queue, ^{
        if (self->_stream == stream) [self fail];
    });
}

- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sample ofType:(SCStreamOutputType)type {
    if (stream != _stream || type != SCStreamOutputTypeScreen || !CMSampleBufferIsValid(sample)) return;
    NSArray *attachments = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample, false);
    NSNumber *status = attachments.firstObject[SCStreamFrameInfoStatus];
    if (!status || status.integerValue == SCFrameStatusIdle) return;
    if (status.integerValue == SCFrameStatusStopped) {
        [self fail];
        return;
    }
    _latest = status.integerValue == SCFrameStatusComplete ? (__bridge id)CMSampleBufferGetImageBuffer(sample) : nil;
}
@end

void *rd_live_start(uint32_t window, int32_t pid, void *ctx, RDLiveCallback callback) {
    @autoreleasepool {
        if (@available(macOS 12.3, *)) {
            if (!window || pid <= 0 || !callback || !CGPreflightScreenCaptureAccess()) return NULL;
            RDLiveWindow *live = [RDLiveWindow new];
            live.context = ctx;
            live.callback = callback;
            [live start:window pid:pid];
            return (__bridge_retained void *)live;
        }
        return NULL;
    }
}

// Called once by the owning worker, never from inside its callback.
void rd_live_stop(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        if (@available(macOS 12.3, *)) {
            RDLiveWindow *live = (__bridge_transfer RDLiveWindow *)handle;
            dispatch_sync(live.queue, ^{ [live stop]; });
        }
    }
}

// The command-line benchmark has no GPUI event loop. Its main thread must
// initialize AppKit and run the main queue for ScreenCaptureKit callbacks.
void rd_live_fixture_main(void (*worker)(void)) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0), ^{
            worker();
        });
        [NSApp run];
    }
}
