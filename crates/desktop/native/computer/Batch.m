#import "Batch.h"
#import "Elements.h"
#import "Stream.h"

// Always preserve the count of confirmed steps. A failed or interrupted step
// can have partial effects. The model must inspect the target before retrying.
static NSDictionary *stopped(NSUInteger completed, NSString *reason) {
    return @{@"completed":@(completed), @"ok":@NO, @"stopped":reason};
}

static BOOL validTarget(NSDictionary *step, NSString *window, CGRect display) {
    if (step[@"x"]) {
        CGPoint start = CGPointMake([step[@"x"] intValue], [step[@"y"] intValue]);
        if (!CGRectContainsPoint(display, start) || !RDTargetInWindow(start, window)) return NO;
        if (step[@"end_x"]) {
            CGPoint end = CGPointMake([step[@"end_x"] intValue], [step[@"end_y"] intValue]);
            if (!CGRectContainsPoint(display, end) || !RDTargetInWindow(end, window)) return NO;
        }
    }
    return !(step[@"key"] || step[@"text"]) || RDFocusedInputSafe();
}

NSDictionary *RDBatch(NSDictionary *args, RDInterrupted interrupted) {
    NSUInteger completed = 0;
    NSString *window = RDWindowIdentity();
    if (!window || interrupted()) return stopped(0, @"No active window. Check the Mac.");
    CGDirectDisplayID target = args[@"display_id"] ? [args[@"display_id"] unsignedIntValue] : CGMainDisplayID();
    CGRect display = CGDisplayBounds(target);
    NSTimeInterval started = NSProcessInfo.processInfo.systemUptime;
    @try {
        NSDictionary *error = RDPrime(args, interrupted);
        if (error) return stopped(0, error[@"error"]);
        for (NSDictionary *step in args[@"actions"]) {
            if (interrupted() || ![window isEqual:RDWindowIdentity()] ||
                !CGRectEqualToRect(display, CGDisplayBounds(target)) ||
                !validTarget(step, window, display) || interrupted()) {
                return stopped(completed, @"Window, focus or target changed. Inspect before continuing.");
            }
            // Keep enough time for a final observation before RPC cancellation.
            if (NSProcessInfo.processInfo.systemUptime - started >= 8)
                return stopped(completed, @"Time limit reached. Inspect before continuing.");
            NSDictionary *result = RDPerform(step, interrupted);
            if (result[@"error"]) return stopped(completed, result[@"error"]);
            completed++;
        }
        if (interrupted() || ![window isEqual:RDWindowIdentity()])
            return stopped(completed, @"Window changed or control interrupted.");
        NSDictionary *frame = RDObserve(args, interrupted);
        if (interrupted() || ![window isEqual:RDWindowIdentity()])
            return stopped(completed, @"Observation interrupted or window changed.");
        if (frame[@"error"]) return stopped(completed, frame[@"error"]);
        NSMutableDictionary *result = [frame mutableCopy];
        result[@"completed"] = @(completed);
        result[@"ok"] = @YES;
        result[@"elapsed_ms"] = @(lround((NSProcessInfo.processInfo.systemUptime - started)*1000));
        return result;
    } @finally {
        RDStopStream();
    }
}
