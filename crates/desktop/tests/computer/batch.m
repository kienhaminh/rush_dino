// Exercise the production scheduler without posting input or opening a capture.
#import "Elements.h"
#import "Stream.h"
#import "Batch.h"
static NSUInteger calls, stops;
static BOOL changedWindow, targetValid = YES, secure, failed;
static NSString *window = @"original";

NSString *RDWindowIdentity(void) { return window; }
BOOL RDTargetInWindow(__unused CGPoint point, NSString *expected) {
    return targetValid && [window isEqual:expected];
}
BOOL RDFocusedInputSafe(void) { return !secure; }
NSDictionary *RDPrime(__unused NSDictionary *args, __unused RDInterrupted interrupted) {
    return failed ? RDFailure(@"No capture") : nil;
}
NSDictionary *RDObserve(__unused NSDictionary *args, __unused RDInterrupted interrupted) {
    return @{@"changed": @NO};
}
void RDStopStream(void) { stops++; }
NSDictionary *RDPerform(__unused NSDictionary *args, __unused RDInterrupted interrupted) {
    calls++;
    if (changedWindow) window = @"different";
    return @{@"ok": @YES};
}
#define CGDisplayBounds(id) CGRectMake(0,0,(id)*100,100)
#import "../../native/computer/Batch.m"

static void check(NSUInteger expected, BOOL cancel) {
    calls = 0;
    stops = 0;
    NSDictionary *args = @{@"display_id":@1, @"actions":@[
        @{@"action":@"click", @"x":@10, @"y":@12},
        @{@"action":@"type", @"text":@"hello"}
    ]};
    NSDictionary *result = RDBatch(args, ^BOOL{ return cancel && calls > 0; });
    assert(calls == expected && [result[@"completed"] unsignedIntegerValue] == expected);
    assert(stops == 1 && [result[@"ok"] boolValue] == (expected == 2));
}

int main(void) {
    @autoreleasepool {
        check(2, NO);
        check(1, YES);
        failed = YES;
        check(0, NO);
        failed = NO;
        targetValid = NO;
        check(0, NO);
        targetValid = YES;
        secure = YES;
        check(1, NO);
        secure = NO;
        changedWindow = YES;
        check(1, NO);
        puts("Batch interruption and target checks passed");
    }
}
