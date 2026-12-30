// Pure pixel and stream callback tests. Never starts a live screen capture.
#import "Stream.h"
#import "Background.h"
static BOOL permitted = YES;
#define CGPreflightScreenCaptureAccess() permitted
#import "Stream.m"
static CVPixelBufferRef make(size_t align) {
    CVPixelBufferRef pixel;
    assert(!CVPixelBufferCreate(NULL,1600,900,kCVPixelFormatType_32BGRA,(__bridge CFDictionaryRef)@{(__bridge id)kCVPixelBufferBytesPerRowAlignmentKey:@(align)}, &pixel));
    CVPixelBufferLockBaseAddress(pixel,0);
    for (int y=0;y<900;y++){
        uint32_t *row=CVPixelBufferGetBaseAddress(pixel)+y*CVPixelBufferGetBytesPerRow(pixel);
        for (int x=0;x<1600;x++) row[x]=0xff000000 | (x%256)<<16 | (y%256)<<8 | (x+y)%256;
    }
    CVPixelBufferUnlockBaseAddress(pixel,0);
    return pixel;
}
@interface FakeStream : NSObject
@end
@implementation FakeStream
- (void)stopCaptureWithCompletionHandler:(__unused id)handler {}
@end
static void deliver(RDFrames *frames, SCStream *stream, CVPixelBufferRef buffer, NSInteger status, uint64_t tick) {
    CMVideoFormatDescriptionRef desc=NULL;
    assert(!CMVideoFormatDescriptionCreateForImageBuffer(NULL,buffer,&desc));
    CMSampleBufferRef sample=NULL;
    CMSampleTimingInfo timing={kCMTimeInvalid,kCMTimeZero,kCMTimeInvalid};
    assert(!CMSampleBufferCreateReadyWithImageBuffer(NULL,buffer,desc,&timing,&sample));
    NSArray *arr=(__bridge NSArray *)CMSampleBufferGetSampleAttachmentsArray(sample,true);
    NSMutableDictionary *dict=arr.firstObject;
    dict[SCStreamFrameInfoStatus]=@(status);
    dict[SCStreamFrameInfoDisplayTime]=@(tick);
    [frames stream:stream didOutputSampleBuffer:sample ofType:SCStreamOutputTypeScreen];
    CFRelease(sample);
    CFRelease(desc);
}
// Match the existing single-screenshot path in Actions.m. Its input is a
// CGImage from ScreenCaptureKit, so construct the fixture outside the timer.
static void benchmark(CVPixelBufferRef a, CVPixelBufferRef b, BOOL changed) {
    CVPixelBufferLockBaseAddress(b, kCVPixelBufferLock_ReadOnly);
    size_t stride = CVPixelBufferGetBytesPerRow(b);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGDataProviderRef source = CGDataProviderCreateWithData(NULL, CVPixelBufferGetBaseAddress(b), stride * 900, NULL);
    CGImageRef image = CGImageCreate(1600, 900, 8, 32, stride, space,
        kCGBitmapByteOrder32Little | kCGImageAlphaNoneSkipFirst, source, NULL, false, kCGRenderingIntentDefault);
    assert(image);
    NSMutableArray *samples[] = {[NSMutableArray new], [NSMutableArray new]};
    NSUInteger lengths[2] = {0};
    for (int round = 0; round < 55; round++) {
        for (int i = 0; i < 2; i++) @autoreleasepool {
            int mode = (round + i) % 2;
            double start = NSProcessInfo.processInfo.systemUptime;
            if (mode == 0) {
                lengths[0] = [RDFrame(12, CGRectMake(-1920,200,1920,1080), image)[@"__rushdino_tool_image"][@"data_base64"] length];
                assert(lengths[0]);
            } else {
                NSDictionary *d = observation(12, CGRectMake(-1920,200,1920,1080), a, b);
                if (changed) assert([d[@"x"] intValue] == -1920 && [d[@"image_width"] intValue] == 1600);
                lengths[1] = [d[@"__rushdino_tool_image"][@"data_base64"] length];
                assert([d[@"changed"] isEqual:@(changed)] && (lengths[1] > 0) == changed);
            }
            double ms = (NSProcessInfo.processInfo.systemUptime - start) * 1000;
            if (round >= 5) [samples[mode] addObject:@(ms)];
        }
    }
    for (int i = 0; i < 2; i++) {
        [samples[i] sortUsingSelector:@selector(compare:)];
        double median = ([samples[i][24] doubleValue] + [samples[i][25] doubleValue]) / 2;
        printf("%s %s median_ms=%.3f p95_ms=%.3f base64_bytes=%lu\n", changed ? "changed" : "unchanged",
               i ? "after_change" : "single", median, [samples[i][47] doubleValue], lengths[i]);
    }
    CGImageRelease(image);
    CGDataProviderRelease(source);
    CGColorSpaceRelease(space);
    CVPixelBufferUnlockBaseAddress(b, kCVPixelBufferLock_ReadOnly);
}

static void settling(void) {
    RDFrames *frames = [RDFrames new];
    frames.actionStarted = 10;
    frames.lastChange = 10;
    // A post-press idle sample is insufficient. Bound even endless animations.
    assert(!windowSettled(frames, RDWindowRealtimePress, NO, 10.20, 0.20));
    assert(windowSettled(frames, RDWindowRealtimePress, NO, 10.46, 0.46));
    frames.lastChange = 10.02;
    assert(windowSettled(frames, RDWindowAfterAction, NO, 10.08, 0.08));
    assert(!windowSettled(frames, RDWindowRealtimePress, NO, 10.08, 0.08));
    frames.lastChange = 10.10;
    assert(!windowSettled(frames, RDWindowRealtimePress, NO, 10.18, 0.18));
    assert(windowSettled(frames, RDWindowRealtimePress, NO, 10.25, 0.25));
    frames.invalidatedID = @"old";
    assert(!windowSettled(frames, RDWindowRead, NO, 10.18, 0.01));
    assert(windowSettled(frames, RDWindowRead, NO, 10.25, 0.01));
}

static void liveWindow(CVPixelBufferRef a, CVPixelBufferRef b) {
    RDInterrupted go = ^BOOL { return NO; };
    NSDictionary *entry = @{@"window_id":@27, @"pid":@42};
    RDFrames *frames = [RDFrames new];
    active = frames;
    frames.window = entry;
    frames.rect = CGRectMake(-1920, 200, 1920, 1080);
    configure(frames);
    assert(frames.config.width == 1600 && frames.config.height == 900);
    assert(!frames.config.showsCursor && frames.config.ignoreShadowsSingleWindow);
    SCStream *stream = (SCStream *)[FakeStream new];
    frames.stream = stream;
    deliver(frames, stream, b, SCFrameStatusComplete, 1);
    deliver(frames, stream, a, SCFrameStatusComplete, 2);
    NSDictionary *tree = RDWindowObserve(entry, RDWindowRead, go);
    assert([tree[@"window_id"] isEqual:@27] && !tree[@"display_id"]);
    assert([tree[@"x"] intValue] == -1920 && [tree[@"image_width"] intValue] == 1600);
    assert(tree[@"__rushdino_tool_image"] && frames.baseline == (__bridge id)a);
    assert(RDWindowFrameCurrent(entry, tree[@"frame_id"]));
    assert(!RDWindowFrameCurrent(entry, @"wrong"));
    assert(!RDWindowFrameCurrent(@{@"window_id":@28}, tree[@"frame_id"]));
    assert(RDWindowObserve(entry, RDWindowWatch, go)[@"error"]);
    assert(!RDConsumeWindowFrame(entry, nil));
    assert(!RDConsumeWindowFrame(entry, @"wrong"));
    assert(!RDConsumeWindowFrame(@{@"window_id":@27}, tree[@"frame_id"]));
    // A widely scattered one-level RGB change is compositor noise.
    CVPixelBufferLockBaseAddress(b, 0);
    *(uint8_t *)CVPixelBufferGetBaseAddress(b) ^= 1;
    CVPixelBufferUnlockBaseAddress(b, 0);
    assert(comparePixels(a, b, YES, 0) && !samePixels(a, b));
    // Test scaled button bounds on a display with a negative origin.
    RDWindowChrome(entry, @[[NSValue valueWithRect:CGRectMake(-1896, 224, 12, 12)]]);
    assert(frames.titleRows == 30);
    CVPixelBufferLockBaseAddress(b, 0);
    uint8_t *control = CVPixelBufferGetBaseAddress(b) + 20 * CVPixelBufferGetBytesPerRow(b) + 20 * 4;
    for (int x = 0; x < 6; x++) control[4*x] += 7;
    CVPixelBufferUnlockBaseAddress(b, 0);
    assert(!comparePixels(a, b, YES, 0));
    assert(comparePixels(a, b, YES, frames.titleRows) && !samePixels(a, b));
    CVPixelBufferLockBaseAddress(b, 0);
    for (int x = 0; x < 6; x++) control[4*x] += 20;
    CVPixelBufferUnlockBaseAddress(b, 0);
    assert(!comparePixels(a,b,YES,frames.titleRows));
    CVPixelBufferLockBaseAddress(b, 0);
    for (int x = 0; x < 6; x++) control[4*x] -= 27;
    CVPixelBufferUnlockBaseAddress(b, 0);
    // A broad tone shift is tolerated only on a realtime window. A single
    // opposite or high-contrast change must still invalidate the whole frame.
    CVPixelBufferLockBaseAddress(b, 0);
    for(int y=50;y<900;y+=10) {
        uint8_t *row = CVPixelBufferGetBaseAddress(b) + y * CVPixelBufferGetBytesPerRow(b);
        for(int x=0;x<1600;x+=10) if(row[4*x]<240) row[4*x]+=12;
    }
    CVPixelBufferUnlockBaseAddress(b, 0);
    assert(comparePixels(a,b,YES,frames.titleRows) && comparePixels(b,a,YES,frames.titleRows));
    assert(!comparePixels(a,b,YES,0) && !samePixels(a,b));
    CVPixelBufferLockBaseAddress(b, 0);
    control[0] -= 8;
    CVPixelBufferUnlockBaseAddress(b, 0);
    assert(!comparePixels(a,b,YES,frames.titleRows));
    CVPixelBufferLockBaseAddress(b, 0);
    control[0] += 22;
    CVPixelBufferUnlockBaseAddress(b, 0);
    assert(!comparePixels(a,b,YES,frames.titleRows));
    CVPixelBufferLockBaseAddress(b, 0);
    control[0] -= 14;
    for(int y=50;y<900;y+=10) {
        uint8_t *row = CVPixelBufferGetBaseAddress(b) + y * CVPixelBufferGetBytesPerRow(b);
        for(int x=0;x<1600;x+=10) if((x+y)%256<240) row[4*x]-=12;
    }
    CVPixelBufferUnlockBaseAddress(b, 0);
    RDWindowChrome(entry, nil);
    // The same seven-level change below the title bar is still significant.
    CVPixelBufferLockBaseAddress(b, 0);
    uint8_t *content = CVPixelBufferGetBaseAddress(b) + 60 * CVPixelBufferGetBytesPerRow(b) + 20 * 4;
    for (int x = 0; x < 6; x++) content[4*x] += 7;
    CVPixelBufferUnlockBaseAddress(b, 0);
    assert(!comparePixels(a,b,YES,30));
    CVPixelBufferLockBaseAddress(b, 0);
    for (int x = 0; x < 6; x++) content[4*x] -= 7;
    CVPixelBufferUnlockBaseAddress(b, 0);
    // A narrow, high-contrast blinking caret is tolerated too.
    CVPixelBufferLockBaseAddress(b, 0);
    *(uint8_t *)CVPixelBufferGetBaseAddress(b) ^= 128;
    CVPixelBufferUnlockBaseAddress(b, 0);
    deliver(frames, stream, b, SCFrameStatusComplete, 3);
    permitted = NO;
    assert(!RDConsumeWindowFrame(entry, tree[@"frame_id"]));
    permitted = YES;
    assert(RDConsumeWindowFrame(entry, tree[@"frame_id"]));
    assert(!RDWindowFrameCurrent(entry, tree[@"frame_id"]));
    assert(!RDConsumeWindowFrame(entry, tree[@"frame_id"]));
    deliver(frames, stream, b, SCFrameStatusIdle, UINT64_MAX);
    NSDictionary *changed = RDWindowObserve(entry, RDWindowAfterAction, go);
    assert([changed[@"changed"] boolValue] && changed[@"__rushdino_tool_image"]);
    assert(RDConsumeWindowFrame(entry, changed[@"frame_id"]));
    NSDictionary *same = RDWindowObserve(entry, RDWindowAfterAction, go);
    assert([same[@"changed"] isEqual:@NO] && !same[@"__rushdino_tool_image"]);
    assert(same[@"frame_id"] && ![same[@"frame_id"] isEqual:changed[@"frame_id"]]);
    assert(RDConsumeWindowFrame(entry, same[@"frame_id"]));
    NSDictionary *middle = RDWindowObserve(entry, RDWindowInSequence, go);
    assert(!middle[@"__rushdino_tool_image"] && RDConsumeWindowFrame(entry, middle[@"frame_id"]));
    same = RDWindowObserve(entry, RDWindowEndSequence, go);
    assert(same[@"__rushdino_tool_image"] && same[@"frame_id"]);
    assert(RDConsumeWindowFrame(entry, same[@"frame_id"]));
    middle = RDWindowObserve(entry, RDWindowInSequence, go);
    assert(RDConsumeWindowFrame(entry, middle[@"frame_id"]));
    same = RDWindowObserve(entry, RDWindowEndIfChanged, go);
    assert([same[@"changed"] isEqual:@NO] && !same[@"__rushdino_tool_image"]);
    assert(!frames.sequenceStart);
    // Changes across the window must invalidate the pending action.
    CVPixelBufferLockBaseAddress(a, 0);
    uint8_t *last = CVPixelBufferGetBaseAddress(a) + 899 * CVPixelBufferGetBytesPerRow(a) + 1599 * 4;
    *last ^= 128;
    CVPixelBufferUnlockBaseAddress(a, 0);
    deliver(frames, stream, a, SCFrameStatusComplete, 4);
    assert(!frames.frameID);
    // Even if the original view returns, the earlier decision is stale.
    frames.lastChange = 0;
    deliver(frames, stream, b, SCFrameStatusComplete, 5);
    assert(frames.lastChange > 0);
    assert(RDWindowFrameChanged(entry, same[@"frame_id"]));
    assert(!RDWindowFrameChanged(entry, @"wrong"));
    assert(!RDWindowFrameChanged(@{@"window_id":@28}, same[@"frame_id"]));
    assert(!RDConsumeWindowFrame(entry, same[@"frame_id"]));
    assert(!RDWindowFrameCurrent(entry, same[@"frame_id"]));
    assert(RDWindowObserve(entry, RDWindowWatch, ^BOOL { return YES; })[@"error"]);
    NSDictionary *fresh = RDWindowObserve(entry, RDWindowWatch, go);
    assert([fresh[@"changed"] boolValue] && fresh[@"__rushdino_tool_image"]);
    assert(RDWindowFrameCurrent(entry, fresh[@"frame_id"]));
    assert(!RDWindowFrameChanged(entry, same[@"frame_id"]));
    assert(fresh[@"frame_id"] && frames.baseline == (__bridge id)b);
    deliver(frames, stream, a, SCFrameStatusBlank, 6);
    deliver(frames, stream, b, SCFrameStatusComplete, 7);
    assert(!RDWindowFrameChanged(entry, fresh[@"frame_id"]));
    assert(!RDConsumeWindowFrame(entry, fresh[@"frame_id"]));
    RDSelectWindow(@27);
    assert(active == frames);
    RDSelectWindow(@28);
    assert(!active && !frames.baseline && !frames.latest && !frames.frameID);
    assert(RDWindowObserve(entry, RDWindowWatch, go)[@"error"] && !active);
    assert(RDWindowObserve(entry, RDWindowAfterAction, go)[@"error"]);
}

int main() { @autoreleasepool {
    assert(RDBackgroundFocusSafe(1,2,3,YES));
    assert(!RDBackgroundFocusSafe(1,2,3,NO));
    assert(!RDBackgroundFocusSafe(1,3,3,YES));
    assert(!RDBackgroundFocusSafe(1,0,3,YES));
    CVPixelBufferRef a=make(64), b=make(1024);
    assert(samePixels(a,b));
    benchmark(a, b, NO);
    CVPixelBufferLockBaseAddress(b,0);
    uint8_t *pixel=CVPixelBufferGetBaseAddress(b)+899*CVPixelBufferGetBytesPerRow(b)+1599*4;
    *pixel ^= 1;
    CVPixelBufferUnlockBaseAddress(b,0);
    assert(!samePixels(a,b));
    benchmark(a, b, YES);
    RDFrames *frames=[RDFrames new];
    active=frames;
    SCStream *stream=(SCStream *)[FakeStream new];
    frames.stream=stream;
    deliver(frames,stream,a,SCFrameStatusComplete,1);
    assert(frames.latest==(__bridge id)a);
    deliver(frames,stream,b,SCFrameStatusIdle,2);
    assert(frames.latest==(__bridge id)a && frames.displayTime==2);
    deliver(frames,stream,b,SCFrameStatusBlank,3);
    assert(!frames.latest);
    deliver(frames,stream,a,SCFrameStatusComplete,4);
    assert(!waitForFrame(frames,4,^BOOL{return NO;}));
    __block int calls=0;
    assert(waitForFrame(frames,5,^BOOL{return ++calls>1;})[@"error"]);
    frames.baseline=(__bridge id)b;
    assert(waitForFrame(frames,0,^BOOL{return YES;})[@"error"]);
    RDStopStream();
    deliver(frames,stream,b,SCFrameStatusComplete,6);
    assert(!frames.latest && !frames.baseline && !active);
    assert(RDPrime(@{},^BOOL{return YES;})[@"error"]);
    settling();
    liveWindow(a, b);
    CVPixelBufferRelease(a); CVPixelBufferRelease(b);
} }
