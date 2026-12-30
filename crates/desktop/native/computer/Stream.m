#import "Stream.h"
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <mach/mach_time.h>

// Keep the original IOSurface alive through ARC. Never encode intermediate frames.
API_AVAILABLE(macos(14.0))
@interface RDFrames : NSObject <SCStreamOutput, SCStreamDelegate>
@property SCStream *stream;
@property SCContentFilter *filter;
@property SCStreamConfiguration *config;
@property CGDirectDisplayID target;
@property CGRect rect;
@property NSDictionary *window;
@property size_t titleRows;
@property NSString *frameID;
@property NSString *invalidatedID;
@property id baseline;
@property id sequenceStart;
@property id latest;
@property NSTimeInterval firstSample;
@property NSTimeInterval lastChange;
@property NSTimeInterval actionStarted;
@property uint64_t displayTime;
@property NSString *error;
- (void)start;
- (void)stop;
@end

// Synchronize publication, teardown and sample delivery. Never call the Rust
// interruption block under this lock: it synchronously consults the main queue.
API_AVAILABLE(macos(14.0))
static RDFrames *active;
static BOOL comparePixels(CVPixelBufferRef a, CVPixelBufferRef b, BOOL allowCaret, size_t titleRows);

@implementation RDFrames
- (void)stop {
    SCStream *stream = self.stream;
    self.stream = nil;
    self.latest = nil;
    self.firstSample = 0;
    self.baseline = nil;
    self.sequenceStart = nil;
    self.frameID = nil;
    self.invalidatedID = nil;
    [stream stopCaptureWithCompletionHandler:nil];
}

- (void)start {
    SCStream *stream = [[SCStream alloc] initWithFilter:self.filter configuration:self.config delegate:self];
    dispatch_queue_t queue = dispatch_queue_create("app.rushdino.frames", DISPATCH_QUEUE_SERIAL);
    if (![stream addStreamOutput:self type:SCStreamOutputTypeScreen sampleHandlerQueue:queue error:NULL]) {
        self.error = @"Cannot attach the screen capture output.";
        return;
    }
    self.stream = stream;
    [stream startCaptureWithCompletionHandler:^(NSError *error) {
        @synchronized(RDFrames.class) {
            // stopCapture may have raced startup while permission was changing.
            if (self.stream != stream) {
                if (!error) [stream stopCaptureWithCompletionHandler:nil];
            } else if (error) {
                self.error = @"Could not start screen capture. Check Screen Recording permission.";
            }
        }
    }];
}

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    @synchronized(RDFrames.class) {
        if (self.stream == stream) self.error = @"Screen capture stopped unexpectedly.";
    }
}

- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)sample ofType:(SCStreamOutputType)type {
    if (type != SCStreamOutputTypeScreen || !CMSampleBufferIsValid(sample)) return;
    NSArray *attachments = (__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample, false);
    NSDictionary *info = attachments.firstObject;
    NSNumber *status = info[SCStreamFrameInfoStatus];
    if (!status) return;
    @synchronized(RDFrames.class) {
        if (self.stream != stream) return;
        if (status.integerValue == SCFrameStatusComplete) {
            CVPixelBufferRef pixels = CMSampleBufferGetImageBuffer(sample);
            if (!pixels || CVPixelBufferGetPixelFormatType(pixels) != kCVPixelFormatType_32BGRA) {
                self.error = @"Invalid screen capture format.";
                return;
            }
            if (self.window) {
                if (!self.firstSample) self.firstSample = NSProcessInfo.processInfo.systemUptime;
                // A transient dialog can disappear before the model responds.
                // Compare against the issued frame while a decision is pending
                // and against the previous sample while waiting for UI updates.
                id reference = self.frameID ? self.baseline : self.latest;
                if (!comparePixels((__bridge CVPixelBufferRef)reference, pixels, YES, self.titleRows)) {
                    // Keep tracking animation for the next read without losing
                    // the invalidation if the original view returns.
                    if (self.frameID) self.invalidatedID = self.frameID;
                    self.frameID = nil;
                    self.lastChange = reference ? NSProcessInfo.processInfo.systemUptime : self.firstSample;
                }
            }
            self.latest = (__bridge id)pixels;
        } else if (status.integerValue != SCFrameStatusIdle) {
            self.frameID = nil;
            self.invalidatedID = nil;
            self.lastChange = NSProcessInfo.processInfo.systemUptime;
            self.latest = nil;
            return;
        }
        self.displayTime = [info[SCStreamFrameInfoDisplayTime] unsignedLongLongValue];
    }
}
@end

void RDStopStream(void) {
    if (@available(macOS 14.0, *)) {
        @synchronized(RDFrames.class) {
            [active stop];
            active = nil;
        }
    }
}

// An inactive window can switch tone curves without changing its contents.
// Require a coherent shift across all four quadrants, not just a small delta
// near the proposed control. Both BGRA buffers are already locked by the caller.
static BOOL globalToneShift(CVPixelBufferRef a, CVPixelBufferRef b, size_t titleRows) {
    size_t w = CVPixelBufferGetWidth(a), h = CVPixelBufferGetHeight(a);
    if (!titleRows || w < 128 || h < 128) return NO;
    size_t counts[4] = {0};
    int direction = 0;
    for (size_t y = 0; y < h; y++) {
        const uint8_t *l = CVPixelBufferGetBaseAddress(a) + y * CVPixelBufferGetBytesPerRow(a);
        const uint8_t *r = CVPixelBufferGetBaseAddress(b) + y * CVPixelBufferGetBytesPerRow(b);
        if (!memcmp(l, r, w * 4)) continue;
        for (size_t x = 0; x < w; x++, l += 4, r += 4) {
            BOOL shifted = NO;
            for (int i = 0; i < 3; i++) {
                int d = r[i] - l[i];
                if (abs(d) <= 6) continue;
                if (abs(d) > 13 || direction * d < 0) return NO;
                direction = d > 0 ? 1 : -1;
                shifted = YES;
            }
            if (shifted) counts[(y >= h / 2) * 2 + (x >= w / 2)]++;
        }
    }
    for (int i = 0; i < 4; i++)
        if (counts[i] < MAX(32, w * h / 4000)) return NO;
    return YES;
}

static BOOL comparePixels(CVPixelBufferRef a, CVPixelBufferRef b, BOOL allowCaret, size_t titleRows) {
    if (!a || !b) return NO;
    if (a == b) return YES;
    size_t width = CVPixelBufferGetWidth(a), height = CVPixelBufferGetHeight(a);
    if (width != CVPixelBufferGetWidth(b) || height != CVPixelBufferGetHeight(b)) return NO;
    if (CVPixelBufferLockBaseAddress(a, kCVPixelBufferLock_ReadOnly)) return NO;
    BOOL equal = NO;
    if (!CVPixelBufferLockBaseAddress(b, kCVPixelBufferLock_ReadOnly)) {
        const uint8_t *left = CVPixelBufferGetBaseAddress(a), *right = CVPixelBufferGetBaseAddress(b);
        equal = left && right;
        size_t minX = width, maxX = 0, firstY = height;
        for (size_t y = 0; equal && y < height; y++) {
            if (memcmp(left, right, width * 4)) {
                if (!allowCaret) {
                    equal = NO;
                    break;
                }
                // Ignore only one caret-sized vertical strip when validating a
                // target. Post-action observations still report exact changes.
                for (size_t x = 0; x < width; x++) {
                    // ScreenCaptureKit dithers 8-bit colors even on a static
                    // window. Ignore sub-visual RGB noise and unused alpha here.
                    const uint8_t *aPixel = left + 4 * x, *bPixel = right + 4 * x;
                    int delta = MAX(abs(aPixel[0] - bPixel[0]),
                                    MAX(abs(aPixel[1] - bPixel[1]), abs(aPixel[2] - bPixel[2])));
                    // Inactive macOS title controls and their surround can
                    // pulse by 7 levels. Use the AX bounds, never a fixed strip.
                    if (delta <= (y < titleRows ? 10 : 6)) continue;
                    firstY = MIN(firstY, y);
                    minX = MIN(minX, x);
                    maxX = MAX(maxX, x);
                    if (maxX - minX >= 3 || y - firstY >= 40) {
                        equal = NO;
                        break;
                    }
                }
            }
            left += CVPixelBufferGetBytesPerRow(a);
            right += CVPixelBufferGetBytesPerRow(b);
        }
        if (!equal && allowCaret && titleRows) equal = globalToneShift(a, b, titleRows);
        CVPixelBufferUnlockBaseAddress(b, kCVPixelBufferLock_ReadOnly);
    }
    CVPixelBufferUnlockBaseAddress(a, kCVPixelBufferLock_ReadOnly);
    return equal;
}

static BOOL samePixels(CVPixelBufferRef a, CVPixelBufferRef b) {
    return comparePixels(a, b, NO, 0);
}

NSDictionary *RDFrame(CGDirectDisplayID target, CGRect rect, CGImageRef image) {
    if (!image) return RDFailure(@"Missing screen frame.");
    NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithCGImage:image];
    NSData *data = [bitmap representationUsingType:NSBitmapImageFileTypeJPEG
                                        properties:@{NSImageCompressionFactor:@0.78}];
    if (!data.length || data.length > 2 * 1024 * 1024)
        return RDFailure(@"Unable to capture a bounded screenshot.");
    NSNumber *width = @(CGImageGetWidth(image)), *height = @(CGImageGetHeight(image));
    return @{@"display_id":@(target), @"x":@(rect.origin.x), @"y":@(rect.origin.y),
        @"width":@(rect.size.width), @"height":@(rect.size.height),
        @"image_width":width, @"image_height":height,
        @"__rushdino_tool_image":@{@"mime_type":@"image/jpeg", @"width":width,
            @"height":height, @"data_base64":[data base64EncodedStringWithOptions:0]}};
}

static NSDictionary *observation(CGDirectDisplayID target, CGRect rect, CVPixelBufferRef baseline,
                                 CVPixelBufferRef pixels) {
    if (baseline && samePixels(baseline, pixels))
        return @{@"display_id":@(target), @"changed":@NO};
    if (CVPixelBufferLockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly))
        return RDFailure(@"Could not read the screen frame.");
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    size_t stride = CVPixelBufferGetBytesPerRow(pixels), height = CVPixelBufferGetHeight(pixels);
    CGDataProviderRef provider = CGDataProviderCreateWithData(NULL, CVPixelBufferGetBaseAddress(pixels),
                                                              stride * height, NULL);
    CGImageRef image = CGImageCreate(CVPixelBufferGetWidth(pixels), height, 8, 32, stride, space,
        kCGBitmapByteOrder32Little | kCGImageAlphaNoneSkipFirst, provider, NULL, false, kCGRenderingIntentDefault);
    NSDictionary *result = RDFrame(target, rect, image);
    CGImageRelease(image);
    CGDataProviderRelease(provider);
    CGColorSpaceRelease(space);
    CVPixelBufferUnlockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly);
    if (!baseline || result[@"error"]) return result;
    NSMutableDictionary *reply = result.mutableCopy;
    reply[@"changed"] = @YES;
    return reply;
}

API_AVAILABLE(macos(14.0))
static NSDictionary *waitForFrame(RDFrames *frames, uint64_t since, RDInterrupted interrupted) {
    NSTimeInterval start = NSProcessInfo.processInfo.systemUptime;
    BOOL restarted = NO;
    while (!interrupted()) {
        NSTimeInterval elapsed = NSProcessInfo.processInfo.systemUptime - start;
        @synchronized(RDFrames.class) {
            if (active != frames) break;
            if (frames.error) return RDFailure(frames.error);
            if (frames.latest && (!since || frames.displayTime >= since)) return nil;
            if (elapsed >= 5) return RDFailure(@"Screen capture timed out.");
            // A quiet display may stop emitting even idle samples. Get a fresh
            // first frame instead of treating missing updates as equality.
            if (since && !restarted && elapsed >= 0.35) {
                id baseline = frames.baseline;
                [frames stop];
                frames.baseline = baseline;
                [frames start];
                restarted = YES;
                since = 0;
            }
        }
        [NSThread sleepForTimeInterval:0.01];
    }
    return RDFailure(@"Computer observation interrupted.");
}

API_AVAILABLE(macos(14.0))
static void configure(RDFrames *frames) {
    CGSize size = frames.rect.size;
    CGFloat scale = MIN(1., 1600. / MAX(size.width, size.height));
    SCStreamConfiguration *config = [SCStreamConfiguration new];
    config.width = MAX(1, round(size.width * scale));
    config.height = MAX(1, round(size.height * scale));
    config.pixelFormat = kCVPixelFormatType_32BGRA;
    config.colorSpaceName = kCGColorSpaceSRGB;
    config.minimumFrameInterval = CMTimeMake(1, frames.window ? 30 : 15);
    config.queueDepth = 5;
    config.showsCursor = !frames.window;
    config.ignoreShadowsSingleWindow = frames.window != nil;
    config.capturesAudio = NO;
    frames.config = config;
}

NSDictionary *RDPrime(NSDictionary *args, RDInterrupted interrupted) {
    if (interrupted()) return RDFailure(@"Computer observation interrupted.");
    if (!CGPreflightScreenCaptureAccess()) {
        CGRequestScreenCaptureAccess();
        return RDFailure(@"Allow RushDino in Privacy & Security > Screen & System Audio Recording and reopen it.");
    }
    RDFrames *frames = [RDFrames new];
    frames.target = args[@"display_id"] ? [args[@"display_id"] unsignedIntValue] : CGMainDisplayID();
    frames.rect = CGDisplayBounds(frames.target);
    @synchronized(RDFrames.class) {
        if (active) return RDFailure(@"Another screen observation is active.");
        active = frames;
    }
    if (interrupted()) {
        RDStopStream();
        return RDFailure(@"Computer observation interrupted.");
    }
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, __unused NSError *error) {
        @synchronized(RDFrames.class) {
            if (active != frames) return;
            for (SCDisplay *display in content.displays) {
                if (display.displayID != frames.target || CGRectIsEmpty(frames.rect)) continue;
                configure(frames);
                frames.filter = [[SCContentFilter alloc] initWithDisplay:display excludingWindows:@[]];
                [frames start];
                return;
            }
            frames.error = @"Could not read this display. Check Screen Recording permission and display_id.";
        }
    }];
    NSDictionary *failure = waitForFrame(frames, 0, interrupted);
    @synchronized(RDFrames.class) {
        if (failure) {
            if (active == frames) RDStopStream();
            return failure;
        }
        if (!frames.latest || frames.error) {
            if (active == frames) RDStopStream();
            return RDFailure(frames.error ?: @"Screen capture became unavailable.");
        }
        if ([args[@"observe"] isEqual:@"after_change"]) frames.baseline = frames.latest;
    }
    return nil;
}

NSDictionary *RDObserve(NSDictionary *args, RDInterrupted interrupted) {
    RDFrames *frames;
    @synchronized(RDFrames.class) { frames = active; }
    uint64_t since = mach_absolute_time();
    if (!frames) {
        if ([args[@"observe"] isEqual:@"after_change"]) return RDFailure(@"Missing pre-action screen observation.");
        NSDictionary *failure = RDPrime(args, interrupted);
        if (failure) return failure;
        @synchronized(RDFrames.class) { frames = active; }
        since = 0;
    }
    if (!frames) return RDFailure(@"Computer observation interrupted.");
    NSDictionary *failure = waitForFrame(frames, since, interrupted);
    id pixels, baseline;
    @synchronized(RDFrames.class) {
        pixels = frames.latest;
        baseline = frames.baseline;
        if (active == frames) RDStopStream();
    }
    if (failure) return failure;
    if (frames.error) return RDFailure(frames.error);
    if (!pixels || interrupted()) return RDFailure(@"Computer observation interrupted.");
    if (!CGRectEqualToRect(frames.rect, CGDisplayBounds(frames.target)))
        return RDFailure(@"Display layout changed during capture.");
    return observation(frames.target, frames.rect, (__bridge CVPixelBufferRef)baseline, (__bridge CVPixelBufferRef)pixels);
}

void RDSelectWindow(NSNumber *windowID) {
    @synchronized(RDFrames.class) {
        if (active.window && ![active.window[@"window_id"] isEqual:windowID]) RDStopStream();
    }
}

BOOL RDWindowFrameCurrent(NSDictionary *entry, NSString *frameID) {
    @synchronized(RDFrames.class) {
        return active.latest && !active.error && [active.window isEqual:entry] &&
               [active.frameID isEqual:frameID];
    }
}

BOOL RDWindowFrameChanged(NSDictionary *entry, NSString *frameID) {
    @synchronized(RDFrames.class) {
        return active.latest && !active.error && [active.window isEqual:entry] &&
               [active.invalidatedID isEqual:frameID];
    }
}

BOOL RDConsumeWindowFrame(NSDictionary *entry, NSString *frameID) {
    if (!CGPreflightScreenCaptureAccess()) return NO;
    @synchronized(RDFrames.class) {
        if (!active || active.error || ![active.window isEqual:entry] ||
            ![active.frameID isEqual:frameID]) return NO;
        active.frameID = nil;
        active.actionStarted = NSProcessInfo.processInfo.systemUptime;
        return comparePixels((__bridge CVPixelBufferRef)active.baseline,
                             (__bridge CVPixelBufferRef)active.latest, YES, active.titleRows);
    }
}

API_AVAILABLE(macos(14.0))
static void startWindow(RDFrames *frames) {
    NSDictionary *entry = frames.window;
    frames.rect = CGRectMake([entry[@"x"] doubleValue], [entry[@"y"] doubleValue],
                             [entry[@"width"] doubleValue], [entry[@"height"] doubleValue]);
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, __unused NSError *error) {
        @synchronized(RDFrames.class) {
            if (active != frames) return;
            for (SCWindow *window in content.windows) {
                if (window.windowID != [entry[@"window_id"] unsignedIntValue] ||
                    window.owningApplication.processID != [entry[@"pid"] intValue]) continue;
                configure(frames);
                frames.filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:window];
                [frames start];
                return;
            }
            frames.error = @"Window unavailable. Refresh background_windows.";
        }
    }];
}

// Start capture asynchronously so the AX walk and ScreenCaptureKit setup
// overlap. Only a reviewed tree or screenshot may start a window stream.
void RDPrimeWindow(NSDictionary *entry) {
    if (!CGPreflightScreenCaptureAccess()) return;
    @synchronized(RDFrames.class) {
        if ([active.window isEqual:entry]) return;
        RDStopStream();
        active = [RDFrames new];
        active.window = entry;
        startWindow(active);
    }
}

void RDWindowChrome(NSDictionary *entry, NSArray<NSValue *> *buttons) {
    @synchronized(RDFrames.class) {
        if (![active.window isEqual:entry]) return;
        CGRect rect = active.rect;
        CGFloat scale = MIN(1., 1600. / MAX(rect.size.width, rect.size.height));
        size_t rows = 0;
        for (NSValue *value in buttons) {
            CGRect b = value.rectValue;
            if (CGRectIsEmpty(b) || b.size.width > 24 || b.size.height > 24 ||
                !CGRectContainsRect(rect, b) || CGRectGetMaxY(b) > rect.origin.y + 40) continue;
            size_t bottom = (size_t)ceil((CGRectGetMaxY(b) - rect.origin.y) * scale);
            rows = MAX(rows, bottom);
        }
        active.titleRows = rows;
    }
}

API_AVAILABLE(macos(14.0))
static BOOL windowSettled(RDFrames *frames, RDWindowObservation mode, BOOL starting,
                          NSTimeInterval now, NSTimeInterval elapsed) {
    // An idle sample alone does not prove the app has processed an AX mutation.
    BOOL afterAction = mode != RDWindowRead && mode != RDWindowWatch;
    BOOL pending = afterAction && frames.lastChange <= frames.actionStarted;
    // A streamed press can arrive as quickly as the next local sequence step.
    // Also let transitions finish when replacing an invalidated observation.
    BOOL transition = mode == RDWindowInSequence || mode == RDWindowRealtimePress || frames.invalidatedID;
    // The sharing indicator may animate again a second after capture starts.
    BOOL settling = starting && frames.lastChange > frames.firstSample;
    if (settling && now - frames.firstSample < 1.2) pending = YES;
    double limit = settling ? 1.45 : starting ? 0.35 : (transition ? 0.45 : 0.12);
    double quiet = starting ? 0.18 : (transition ? 0.14 : 1.0 / 30.0);
    return elapsed >= limit || (!pending && now - frames.lastChange >= quiet);
}

NSDictionary *RDWindowObserve(NSDictionary *entry, RDWindowObservation mode, RDInterrupted interrupted) {
    if (interrupted()) return RDFailure(@"Window observation interrupted.");
    if (!CGPreflightScreenCaptureAccess())
        return RDFailure(@"Allow Screen Recording for live window observations.");
    RDFrames *frames;
    BOOL watch = mode == RDWindowWatch;
    BOOL afterAction = mode != RDWindowRead && !watch;
    if (mode == RDWindowRead) RDPrimeWindow(entry);
    BOOL starting, refreshing;
    @synchronized(RDFrames.class) {
        if (![active.window isEqual:entry])
            return RDFailure(@"Window capture stopped. Check the action before retrying.");
        frames = active;
        if (watch && (!frames.invalidatedID || !frames.baseline))
            return RDFailure(@"Window frame is no longer available.");
        starting = !frames.baseline;
        refreshing = frames.invalidatedID != nil;
    }
    // Wait for a post-action sample before testing stability. A static window
    // can stop producing samples, so measure quiet time on the host clock.
    uint64_t since = afterAction ? mach_absolute_time() : 0;
    NSDictionary *failure = watch ? nil : waitForFrame(frames, since, interrupted);
    if (failure) return failure;
    if (starting || afterAction || refreshing) {
        NSTimeInterval start = NSProcessInfo.processInfo.systemUptime;
        while (YES) {
            if (interrupted()) return RDFailure(@"Window observation interrupted.");
            @synchronized(RDFrames.class) {
                if (active != frames || frames.error || !frames.latest)
                    return RDFailure(@"Window capture stopped.");
                NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
                if (windowSettled(frames, mode, starting, now, now - start))
                    break;
            }
            [NSThread sleepForTimeInterval:0.01];
        }
    }
    id pixels, baseline;
    @synchronized(RDFrames.class) {
        pixels = frames.latest;
        if (mode == RDWindowInSequence && !frames.sequenceStart)
            frames.sequenceStart = frames.baseline;
        baseline = afterAction ? frames.baseline : nil;
        if (mode == RDWindowEndIfChanged) baseline = frames.sequenceStart;
        if (mode != RDWindowInSequence) frames.sequenceStart = nil;
        if (frames.error || !pixels || (afterAction && !baseline))
            return RDFailure(frames.error ?: @"Window observation unavailable.");
    }
    // The model never saw the intermediate frames. For after_change compare
    // the final observation with the initial tree, not the penultimate press.
    NSMutableDictionary *reply = [NSMutableDictionary dictionary];
    if (mode != RDWindowInSequence) {
        CVPixelBufferRef previous = mode == RDWindowEndSequence ? NULL : (__bridge CVPixelBufferRef)baseline;
        [reply addEntriesFromDictionary:observation(0, frames.rect, previous, (__bridge CVPixelBufferRef)pixels)];
    }
    if (reply[@"error"]) return reply;
    [reply removeObjectForKey:@"display_id"];
    reply[@"window_id"] = entry[@"window_id"];
    if (watch) reply[@"changed"] = @YES;
    @synchronized(RDFrames.class) {
        if (active != frames || frames.error || !frames.latest || (watch && !frames.invalidatedID))
            return RDFailure(@"Window capture stopped.");
        frames.baseline = pixels;
        frames.invalidatedID = nil;
        frames.frameID = [[NSUUID.UUID.UUIDString componentsSeparatedByString:@"-"] lastObject];
        reply[@"frame_id"] = frames.frameID;
        reply[@"required_for_next_click_type_or_scroll"] =
            @{@"live" : @YES, @"frame_id" : frames.frameID};
    }
    return reply;
}
