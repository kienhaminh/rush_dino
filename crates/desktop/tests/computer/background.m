#import "Access.h"
#import <unistd.h>
extern char *rd_computer_execute(const char *, const char *, const void *, bool (*)(const void *));
extern void rd_computer_free(char *);
static bool cancelled(__unused const void *ctx) { return false; }
static int samples, apps, wins, keys, mov, activations, panel, missing;
static CGPoint base;
static pid_t pid;
static id front, win, focus;
static void check(void) {
    pid_t cur = frontPID();
    id w = readAttribute(element(front), kAXFocusedWindowAttribute);
    id f = readAttribute(element(front), kAXFocusedUIElementAttribute);
    CGEventRef e = CGEventCreate(NULL);
    CGPoint pt = CGEventGetLocation(e);
    CFRelease(e);
    if (!samples) {
        pid = cur;
        win = w;
        focus = f;
        base = pt;
    }
    samples++;
    apps += (pid != cur);
    wins += win != w && ![win isEqual:w];
    missing += !f;
    keys += focus && f && ![focus isEqual:f];
    mov += !CGPointEqualToPoint(pt, base);
    for (NSWindow *item in NSApp.windows)
        if (item.visible && [NSStringFromClass(item.class) isEqual:@"RDCursorPanel"])
            panel++;
}
static NSDictionary *run(NSDictionary *args) {
    NSMutableData *data = [[NSJSONSerialization dataWithJSONObject:args options:0 error:NULL] mutableCopy];
    [data appendBytes:"" length:1];
    char *r = rd_computer_execute("bg-live", data.bytes, NULL, cancelled);
    if (!r) {
        puts("ffi failed");
        exit(3);
    }
    NSDictionary *out = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:r length:strlen(r)]
                                                        options:0
                                                          error:NULL];
    rd_computer_free(r);
    if (out[@"error"])
        printf("error %s: %s\n", [args[@"operation"] ?: args[@"action"] UTF8String],
               [out[@"error"] UTF8String]);
    return out;
}
static NSDictionary *call(NSNumber *num, NSString *op, NSDictionary *options) {
    NSMutableDictionary *a = [@{
        @"action" : @"background",
        @"window_id" : num,
        @"operation" : op,
        @"show_cursor" : @YES,
        @"_bot_name" : @"Dino Test"
    } mutableCopy];
    [a addEntriesFromDictionary:options];
    return run(a);
}
#import <AppKit/AppKit.h>
@interface Receiver : NSObject
@end
@implementation Receiver
- (void)hit:(NSButton *)sender {
    sender.title = @"Received";
}
@end
static void fixture(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSWindow *w =
            [[NSPanel alloc] initWithContentRect:NSMakeRect(80, 140, 220, 100)
                                       styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskNonactivatingPanel
                                         backing:NSBackingStoreBuffered
                                           defer:NO];
        w.level = 0;
        w.hidesOnDeactivate = NO;
        w.title = @"RDButton";
        static Receiver *obj;
        obj = [Receiver new];
        NSButton *b = [NSButton buttonWithTitle:@"Increment" target:obj action:@selector(hit:)];
        b.frame = NSMakeRect(30, 25, 160, 50);
        [w.contentView addSubview:b];
        dispatch_async(dispatch_get_main_queue(), ^{
            [w orderFrontRegardless];
        });
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
            exit(0);
        });
        [NSApp run];
    }
}
static BOOL test(NSString *file) {
    NSWorkspaceOpenConfiguration *cfg = [NSWorkspaceOpenConfiguration configuration];
    cfg.activates = NO;
    cfg.createsNewApplicationInstance = YES;
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    __block int proc = 0;
    [NSWorkspace.sharedWorkspace openApplicationAtURL:[NSURL fileURLWithPath:file]
                                        configuration:cfg
                                    completionHandler:^(NSRunningApplication *app, __unused NSError *err) {
                                        proc = app.processIdentifier;
                                        dispatch_semaphore_signal(sem);
                                    }];
    if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC)) || !proc)
        return NO;
    usleep(700000);
    NSArray *rows = run(@{@"action" : @"background_windows"})[@"windows"];

    for (NSDictionary *row in rows) {
        if ([row[@"pid"] intValue] != proc || ![row[@"title"] isEqual:@"RDButton"])
            continue;
        NSNumber *num = row[@"window_id"];
        for (NSDictionary *el in call(num, @"tree", @{})[@"elements"]) {
            if (![el[@"label"] isEqual:@"Increment"] || ![el[@"click"] boolValue])
                continue;
            NSDictionary *pt = @{
                @"x" : @([el[@"x"] intValue] + [el[@"width"] intValue] / 2),
                @"y" : @([el[@"y"] intValue] + [el[@"height"] intValue] / 2),
                @"label" : @"Increment"
            };
            if (![call(num, @"click", pt)[@"ok"] boolValue])
                return NO;
            usleep(550000);
            for (NSDictionary *item in call(num, @"tree", @{})[@"elements"])
                if ([item[@"label"] isEqual:@"Received"])
                    return YES;
            return NO;
        }
    }
    return NO;
}
int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc < 2 || [NSBundle.mainBundle.bundleIdentifier isEqual:@"test.RushDino.RDProbe"]) {
            fixture();
            return 0;
        }
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSString *file = @(argv[1]).stringByStandardizingPath;
        dispatch_async(dispatch_get_main_queue(), ^{
            // Start only after the mouse has settled. Any movement during the
            // measurement below still fails the run.
            NSTimeInterval deadline = NSProcessInfo.processInfo.systemUptime + 30;
            while (CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateCombinedSessionState,
                                                          kCGEventMouseMoved) < 2) {
                if (NSProcessInfo.processInfo.systemUptime >= deadline) {
                    puts("Incomplete. The mouse was active before the measurement.");
                    exit(77);
                }
                [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.1]];
            }
            front = CFBridgingRelease(AXUIElementCreateApplication(frontPID()));
            check();
            [NSWorkspace.sharedWorkspace.notificationCenter
                addObserverForName:NSWorkspaceDidActivateApplicationNotification
                            object:nil
                             queue:NSOperationQueue.mainQueue
                        usingBlock:^(__unused NSNotification *n) {
                            activations++;
                        }];
            [NSTimer scheduledTimerWithTimeInterval:0.01
                                            repeats:YES
                                              block:^(__unused NSTimer *t) {
                                                  check();
                                              }];
            dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                BOOL success = test(file);
                run(@{@"action" : @"finish"});
                usleep(250000);
                dispatch_async(dispatch_get_main_queue(), ^{
                    check();
                    printf("button_verified=%d has_window=%d has_element=%d samples=%d app_changes=%d "
                           "activations=%d window_changes=%d "
                           "missing_element_samples=%d focused_element_changes=%d mouse_changes=%d "
                           "visible_marker_samples=%d\n",
                           success, win != nil, focus != nil, samples, apps, activations, wins, missing, keys,
                           mov, panel);
                    if (!success || !panel || apps || activations || wins || keys || mov)
                        exit(1);
                    if (!win || missing) {
                        puts("Incomplete. The front app did not expose a focused window and element.");
                        exit(77);
                    }
                    exit(0);
                });
            });
        });
        [NSApp run];
    }
}
