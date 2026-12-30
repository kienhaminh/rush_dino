// Isolated Calculator probe. One digit per line, no HID or foreground fallback.
#import "Access.h"
#import "Background.h"
#import "Stream.h"
#import <unistd.h>

static void emit(NSDictionary *row) {
    NSData *data = [NSJSONSerialization dataWithJSONObject:row options:0 error:NULL];
    fwrite(data.bytes, 1, data.length, stdout);
    puts("");
    fflush(stdout);
}

static NSString *display(pid_t pid) {
    id app = CFBridgingRelease(AXUIElementCreateApplication(pid));
    NSArray *windows = readAttribute(element(app), kAXWindowsAttribute);
    if (windows.count != 1) return nil;
    NSMutableArray *nodes = windows.mutableCopy;
    for (NSUInteger i = 0; i < nodes.count && i < 120; i++) {
        AXUIElementRef ref = element(nodes[i]);
        if (!belongsTo(ref, pid)) continue;
        NSString *role = readAttribute(ref, kAXRoleAttribute);
        if ([role isEqual:@"AXButton"]) continue;
        if ([role isEqual:@"AXStaticText"] || [role isEqual:@"AXTextField"]) {
            NSString *value = label(readAttribute(ref, kAXValueAttribute));
            if (value.length && [value rangeOfCharacterFromSet:
                [NSCharacterSet characterSetWithCharactersInString:@"0123456789.,  "].invertedSet].location == NSNotFound)
                return value;
        }
        [nodes addObjectsFromArray:readAttribute(ref, kAXChildrenAttribute) ?: @[]];
    }
    return nil;
}

static CGPoint pointerPosition(void) {
    CGEventRef event = CGEventCreate(NULL);
    CGPoint point = CGEventGetLocation(event);
    CFRelease(event);
    return point;
}

static int run(NSRunningApplication *app) {
    pid_t pid = app.processIdentifier;
    RDInterrupted stop = ^BOOL {
        pid_t current = frontPID();
        return app.terminated || !current || current == pid;
    };
    NSNumber *window = nil;
    NSDictionary *tree = nil;
    for (int i = 0; !tree[@"frame_id"] && i < 45 && !stop(); i++) {
        usleep(100000);
        for (NSDictionary *row in RDBackground(@{@"action":@"background_windows"}, stop)[@"windows"])
            if ([row[@"pid"] intValue] == pid) window = row[@"window_id"];
        if (window) tree = RDBackground(@{@"window_id":window, @"operation":@"tree", @"live":@YES, @"_realtime":@YES}, stop);
    }
    if (!window) {
        emit(RDFailure(@"No isolated background Calculator window."));
        return 1;
    }

    NSString *frame = tree[@"frame_id"];
    if (!frame) {
        emit(RDFailure(tree[@"error"] ?: @"No live frame."));
        return 1;
    }
    emit(@{@"window":window, @"pid":@(pid)});
    char *line = NULL;
    size_t capacity = 0;
    ssize_t n;
    while ((n = getline(&line, &capacity, stdin)) != -1) @autoreleasepool {
        if (n == 2 && line[1] == '\n') n--;
        if (n == 1 && line[0] == '!') {
            NSDictionary *watch = RDBackground(@{@"action":@"background", @"operation":@"watch",
                @"window_id":window, @"live":@YES, @"frame_id":frame, @"_realtime":@YES}, stop);
            if (watch[@"error"]) {
                emit(RDFailure(watch[@"error"]));
                break;
            }
            emit(@{@"current":@([watch[@"changed"] isEqual:@NO]), @"display":display(pid) ?: NSNull.null});
            continue;
        }
        if (n == 1 && line[0] == '?') {
            // Reading a fresh tree starts a new decision. Never rebind during a click.
            tree = RDBackground(@{@"window_id":window, @"operation":@"tree", @"live":@YES, @"_realtime":@YES}, stop);
            frame = tree[@"frame_id"];
            if (!frame) {
                emit(RDFailure(tree[@"error"] ?: @"Missing observation."));
                break;
            }
            NSMutableDictionary *state = tree.mutableCopy;
            if ([state[@"pid"] intValue] != pid || ![state[@"bundle"] isEqual:app.bundleIdentifier]) {
                emit(RDFailure(@"Window ownership changed."));
                break;
            }
            state[@"display"] = display(pid) ?: NSNull.null;
            emit(state);
            continue;
        }
        if (n != 1 || line[0] < '0' || line[0] > '9') {
            emit(RDFailure(@"Expected one digit."));
            continue;
        }
        NSString *digit = [NSString stringWithFormat:@"%c", line[0]];
        NSDictionary *button = nil;
        for (NSDictionary *item in tree[@"elements"]) {
            if (![item[@"label"] isEqual:digit] || ![item[@"click"] boolValue]) continue;
            if (button) {
                button = nil;
                break;
            }
            button = item;
        }
        if (!button || stop()) {
            emit(RDFailure(@"No unique digit button or focus changed."));
            break;
        }
        NSTimeInterval start = NSProcessInfo.processInfo.systemUptime;
        NSDictionary *result = RDBackground(@{
            @"operation":@"click", @"window_id":window, @"frame_id":frame, @"live":@YES, @"_realtime":@YES,
            @"label":digit, @"x":@([button[@"x"] intValue] + [button[@"width"] intValue] / 2),
            @"y":@([button[@"y"] intValue] + [button[@"height"] intValue] / 2)
        }, stop);
        double ms = (NSProcessInfo.processInfo.systemUptime - start) * 1000;
        frame = result[@"frame_id"];
        if (!frame || ![result[@"ok"] boolValue]) {
            emit(RDFailure(result[@"error"] ?: result[@"action_skipped"] ?: @"Missing observation."));
            break;
        }
        emit(@{@"ok":@YES, @"ms":@(ms), @"display":display(pid) ?: NSNull.null});
    }
    free(line);
    return n == -1 ? 0 : 1;
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSWorkspaceOpenConfiguration *config = NSWorkspaceOpenConfiguration.configuration;
        config.activates = NO;
        config.createsNewApplicationInstance = YES;
        config.addsToRecentItems = NO;
        NSURL *url = [NSURL fileURLWithPath:@"/System/Applications/Calculator.app"];
        NSArray *existing = NSWorkspace.sharedWorkspace.runningApplications;
        pid_t front = frontPID();
        __block unsigned samples = 0, mouseMoves = 0, focusChanges = 0, targetFront = 0;
        __block pid_t targetPID = 0;
        CGPoint startPoint = pointerPosition();
        NSTimer *monitor = [NSTimer scheduledTimerWithTimeInterval:0.02 repeats:YES block:^(__unused NSTimer *timer) {
            samples++;
            mouseMoves += !CGPointEqualToPoint(pointerPosition(), startPoint);
            pid_t current = frontPID();
            focusChanges += current != front;
            targetFront += targetPID > 0 && current == targetPID;
        }];
        [NSWorkspace.sharedWorkspace openApplicationAtURL:url configuration:config
            completionHandler:^(NSRunningApplication *app, NSError *error) {
                if (!app || ![app.bundleIdentifier isEqual:@"com.apple.calculator"] ||
                    [existing containsObject:app]) {
                    emit(RDFailure(error.localizedDescription ?: @"No fresh Calculator instance."));
                    exit(1);
                }
                targetPID = app.processIdentifier;
                dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                    int status = run(app);
                    RDStopStream();
                    dispatch_async(dispatch_get_main_queue(), ^{
                        [monitor invalidate];
                        fprintf(stderr, "samples=%u pointer_different=%u front_app_different=%u target_front=%u\n",
                            samples, mouseMoves, focusChanges, targetFront);
                        [app terminate];
                        exit(status);
                    });
                });
            }];
        [NSApp run];
    }
    return 1;
}
