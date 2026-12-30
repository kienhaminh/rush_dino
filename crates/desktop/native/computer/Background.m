// Background actions never inject HID events, activate a process, raise a
// window, set keyboard focus or use the system pasteboard.
#import "Background.h"
#import "Access.h"
#import "Cursor.h"
#import "Stream.h"
#import <Carbon/Carbon.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>

// Only the main queue accesses these. The gateway serializes native calls.
static NSDictionary *listed;
static NSMutableDictionary *positions;
// Keep the guard even after a stale frame or a switch to another target.
static NSMutableSet *liveWindows;
// One-shot AX identities from the last complete live tree. Never serialize them.
static NSDictionary *buttonTree;

void RDClearBackground(void) {
    buttonTree = nil;
    listed = nil;
    positions = nil;
    liveWindows = nil;
}

static CGRect axFrame(AXUIElementRef ref) {
    id pos = readAttribute(ref, kAXPositionAttribute);
    id size = readAttribute(ref, kAXSizeAttribute);
    CGRect rect;
    if (!pos || !size || CFGetTypeID((__bridge CFTypeRef)pos) != AXValueGetTypeID() ||
        CFGetTypeID((__bridge CFTypeRef)size) != AXValueGetTypeID() ||
        !AXValueGetValue((__bridge AXValueRef)pos, kAXValueCGPointType, &rect.origin) ||
        !AXValueGetValue((__bridge AXValueRef)size, kAXValueCGSizeType, &rect.size))
        return CGRectZero;
    return rect;
}

static NSDictionary *geometry(CGRect rect) {
    return @{
        @"x" : @(rect.origin.x),
        @"y" : @(rect.origin.y),
        @"width" : @(rect.size.width),
        @"height" : @(rect.size.height)
    };
}

static NSDictionary *windows(void) {
    NSMutableDictionary *index = [NSMutableDictionary dictionary];
    pid_t front = frontPID();
    NSArray *items = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
    for (NSDictionary *item in items) {
        NSNumber *pid = item[(id)kCGWindowOwnerPID], *number = item[(id)kCGWindowNumber];
        if (!number || pid.intValue <= 0 || pid.intValue == front || pid.intValue == getpid() ||
            [item[(id)kCGWindowLayer] intValue] || ![item[(id)kCGWindowAlpha] doubleValue])
            continue;
        CGRect rect;
        if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)item[(id)kCGWindowBounds],
                                                    &rect) ||
            CGRectIsEmpty(rect))
            continue;
        NSMutableDictionary *entry = geometry(rect).mutableCopy;
        entry[@"window_id"] = number;
        entry[@"pid"] = pid;
        entry[@"app"] = label(item[(id)kCGWindowOwnerName]);
        entry[@"title"] = label(item[(id)kCGWindowName]);
        index[number] = entry;
        if (index.count == 100)
            break;
    }
    return index;
}

// WindowServer IDs and Accessibility objects are different namespaces.
// Refuse ambiguous geometry instead of guessing from the document title.
static NSDictionary *resolve(NSDictionary *entry, RDInterrupted interrupted) {
    pid_t pid = [entry[@"pid"] intValue];
    id app = CFBridgingRelease(AXUIElementCreateApplication(pid));
    // Busy applications may still be processing the preceding press. Allow
    // the window query to settle without ever replaying the press itself.
    AXUIElementRef appRef = element(app);
    if (!appRef || AXUIElementSetMessagingTimeout(appRef, 0.5) != kAXErrorSuccess) return nil;
    NSArray *items = readAttribute(appRef, kAXWindowsAttribute);
    if (![items isKindOfClass:NSArray.class] || items.count > 128)
        return nil;
    id match = nil;
    for (id item in items) {
        if (interrupted())
            return nil;
        AXUIElementRef ref = element(item);
        if (!belongsTo(ref, pid))
            continue;
        CGRect rect = axFrame(ref);
        if (CGRectIsEmpty(rect) || fabs(rect.origin.x - [entry[@"x"] doubleValue]) > 1 ||
            fabs(rect.origin.y - [entry[@"y"] doubleValue]) > 1 ||
            fabs(rect.size.width - [entry[@"width"] doubleValue]) > 1 ||
            fabs(rect.size.height - [entry[@"height"] doubleValue]) > 1)
            continue;
        if (match)
            return nil;
        match = item;
    }
    return match ? @{@"pid" : entry[@"pid"], @"window" : match} : nil;
}

static BOOL writable(AXUIElementRef ref, CFStringRef name) {
    Boolean settable = false;
    return ref && AXUIElementIsAttributeSettable(ref, name, &settable) == kAXErrorSuccess && settable;
}

// Resolve by walking the target's own tree. System-wide hit testing would
// return the operator's covering window. Never descend through a secure field.
API_AVAILABLE(macos(14.0))
static NSDictionary *interact(NSDictionary *target, NSDictionary *entry, NSDictionary *args,
                              NSMutableDictionary *buttons, NSDictionary *expected,
                              RDInterrupted stopped) {
    NSString *op = args[@"operation"];
    BOOL tree = [op isEqual:@"tree"];
    CGPoint point = CGPointMake([args[@"x"] intValue], [args[@"y"] intValue]);
    NSMutableArray *queue = [NSMutableArray arrayWithObject:target[@"window"]];
    NSMutableArray *rows = [NSMutableArray array];
    double deadline = NSProcessInfo.processInfo.systemUptime + 3;
    id match = nil;
    CGRect selected = CGRectZero;
    BOOL truncated = NO;
    for (NSUInteger i = 0; i < queue.count; i++) {
        if (stopped())
            return RDFailure(@"Background control interrupted.");
        if (NSProcessInfo.processInfo.systemUptime >= deadline) {
            truncated = YES;
            break;
        }
        AXUIElementRef ref = element(queue[i]);
        NSDictionary *info = describe(ref, target);
        if (!info)
            continue;
        CGRect rect = axFrame(ref);
        if (!CGRectIsEmpty(rect) && (tree || expected || CGRectContainsPoint(rect, point))) {
            NSString *role = info[@"role"];
            BOOL text = ([role isEqual:@"AXTextField"] || [role isEqual:@"AXTextArea"]) &&
                        writable(ref, kAXSelectedTextAttribute);
            BOOL scroll = [role isEqual:@"AXScrollArea"] && readAttribute(ref, kAXVerticalScrollBarAttribute);
            NSString *name = pressLabel(info);
            BOOL press = name && canPress(ref, info);
            if (tree) {
                NSMutableDictionary *row = geometry(rect).mutableCopy;
                row[@"role"] = role;
                if (name)
                    row[@"label"] = name;
                if (press)
                    row[@"click"] = @YES;
                if (text)
                    row[@"type"] = @YES;
                if (scroll)
                    row[@"scroll"] = @YES;
                if (buttons && press) {
                    // Multiple controls with the same label require a point click.
                    buttons[name] = buttons[name] ? NSNull.null : (id)@{
                        @"element" : queue[i], @"rect" : [NSValue valueWithRect:rect]
                    };
                }
                [rows addObject:row];
            } else if (([op isEqual:@"click"] && press && [name isEqual:args[@"label"]]) ||
                       ([op isEqual:@"type"] && text) || ([op isEqual:@"scroll"] && scroll)) {
                if (match)
                    return RDFailure(@"Ambiguous control. Refresh the background tree.");
                match = queue[i];
                selected = rect;
            }
        }
        CFArrayRef raw = NULL;
        AXError status = AXUIElementCopyAttributeValues(ref, kAXChildrenAttribute, 0, 129 - queue.count, &raw);
        if (!childrenReadComplete(ref, status))
            truncated = YES;
        NSArray *children = CFBridgingRelease(raw);
        for (id child in children) {
            if (queue.count >= 128) {
                truncated = YES;
                break;
            }
            if (element(child) && ![queue containsObject:child])
                [queue addObject:child];
        }
    }
    if (tree)
        return @{@"elements" : rows, @"truncated" : @(truncated)};
    AXUIElementRef ref = element(match);
    NSDictionary *info = ref ? describe(ref, target) : nil;
    if (!info || truncated || !CGRectEqualToRect(selected, axFrame(ref)) || stopped())
        return RDFailure(@"No unique supported background control here. Refresh the tree.");
    if (expected && (![expected[@"element"] isEqual:match] ||
                     !CGRectEqualToRect([expected[@"rect"] rectValue], selected) ||
                     !CGRectContainsPoint(selected, point)))
        return RDFailure(@"Button replaced or moved. Inspect the window before continuing.");
    // The AX traversal can take several seconds. Recheck the window immediately
    // before writing, including changes that do not affect the control frame.
    RDInterrupted stale = ^BOOL {
        return ![entry isEqual:windows()[entry[@"window_id"]]] || stopped() ||
               ([args[@"live"] boolValue] && !RDConsumeWindowFrame(entry, args[@"frame_id"]));
    };
    AXError result;
    if ([op isEqual:@"click"]) {
        if (![pressLabel(info) isEqual:args[@"label"]] || !canPress(ref, info))
            return RDFailure(@"Button changed or unavailable.");
        if (stale())
            return RDFailure(@"Action skipped. Window or frame_id changed. Refresh the background tree.");
        // A press can finish after the short tree-read timeout. Wait for
        // acknowledgement here instead of risking a duplicate press.
        AXUIElementSetMessagingTimeout(ref, 1.0);
        result = AXUIElementPerformAction(ref, kAXPressAction);
    } else if ([op isEqual:@"type"]) {
        if ((![info[@"role"] isEqual:@"AXTextField"] && ![info[@"role"] isEqual:@"AXTextArea"]) ||
            !writable(ref, kAXSelectedTextAttribute))
            return RDFailure(@"Cannot insert here.");
        if (stale())
            return RDFailure(@"Action skipped. Window or frame_id changed. Refresh the background tree.");
        result =
            AXUIElementSetAttributeValue(ref, kAXSelectedTextAttribute, (__bridge CFTypeRef)args[@"text"]);
    } else {
        id bar = readAttribute(ref, kAXVerticalScrollBarAttribute);
        AXUIElementRef slider = element(bar);
        if (!writable(slider, kAXValueAttribute) || !describe(slider, target))
            return RDFailure(@"This window has no writable vertical scroll bar.");
        NSNumber *old = readAttribute(slider, kAXValueAttribute);
        if (![old isKindOfClass:NSNumber.class])
            return RDFailure(@"Cannot read scroll position.");
        NSNumber *next = @(fmin(1, fmax(0, old.doubleValue + [args[@"delta_y"] doubleValue] / 1000.)));
        if (stale())
            return RDFailure(@"Action skipped. Window or frame_id changed. Refresh the background tree.");
        result = AXUIElementSetAttributeValue(slider, kAXValueAttribute, (__bridge CFTypeRef)next);
    }
    return result == kAXErrorSuccess
               ? @{@"ok" : @YES}
               : RDFailure(@"The app could not confirm this action. Check before retrying.");
}

// A desktop-independent filter excludes the foreground app and all overlays.
API_AVAILABLE(macos(14.0))
static NSDictionary *captureWindow(NSDictionary *entry, RDInterrupted stopped) {
    if (!CGPreflightScreenCaptureAccess())
        return RDFailure(@"Allow Screen Recording for window screenshots.");
    dispatch_semaphore_t ready = dispatch_semaphore_create(0);
    __block NSDictionary *result;
    [SCShareableContent
        getShareableContentExcludingDesktopWindows:YES
                               onScreenWindowsOnly:YES
                                 completionHandler:^(SCShareableContent *content, __unused NSError *error) {
                                     for (SCWindow *w in content.windows) {
                                         if (w.windowID != [entry[@"window_id"] unsignedIntValue] ||
                                             w.owningApplication.processID != [entry[@"pid"] intValue])
                                             continue;
                                         CGRect rect = w.frame;
                                         SCStreamConfiguration *config = [SCStreamConfiguration new];
                                         CGFloat scale =
                                             MIN(1., 1600. / MAX(rect.size.width, rect.size.height));
                                         config.width = MAX(1, round(rect.size.width * scale));
                                         config.height = MAX(1, round(rect.size.height * scale));
                                         config.showsCursor = NO;
                                         config.ignoreShadowsSingleWindow = YES;
                                         SCContentFilter *filter =
                                             [[SCContentFilter alloc] initWithDesktopIndependentWindow:w];
                                         [SCScreenshotManager
                                             captureImageWithFilter:filter
                                                      configuration:config
                                                  completionHandler:^(CGImageRef image,
                                                                      __unused NSError *failure) {
                                                      result = RDFrame(0, rect, image);
                                                      dispatch_semaphore_signal(ready);
                                                  }];
                                         return;
                                     }
                                     dispatch_semaphore_signal(ready);
                                 }];
    if (dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) || stopped() ||
        !result || ![entry isEqual:windows()[entry[@"window_id"]]])
        return RDFailure(@"Window changed or capture unavailable.");
    NSMutableDictionary *reply = result.mutableCopy;
    [reply removeObjectForKey:@"display_id"];
    reply[@"window_id"] = entry[@"window_id"];
    return reply;
}

API_AVAILABLE(macos(14.0))
static NSDictionary *background(NSDictionary *args, RDInterrupted interrupted, NSDictionary *expected,
                                RDWindowObservation mode) {
    if ([args[@"action"] isEqual:@"background_windows"]) {
        RDStopStream();
        NSDictionary *items = windows();
        dispatch_sync(dispatch_get_main_queue(), ^{
            if (listed != nil)
                RDHideCursor();
            listed = items;
            liveWindows = [NSMutableSet set];
            positions = [NSMutableDictionary dictionary];
        });
        return @{@"windows" : items.allValues};
    }
    NSNumber *key = args[@"window_id"];
    NSString *op = args[@"operation"];
    BOOL watch = mode == RDWindowWatch;
    if (watch) {
        if (![args[@"live"] isEqual:@YES] ||
            ![key isKindOfClass:NSNumber.class] || ![args[@"frame_id"] isKindOfClass:NSString.class])
            return RDFailure(@"Watch requires a live background window and frame_id.");
        op = @"tree";
    } else {
        RDSelectWindow(key);
    }
    BOOL live = [args[@"live"] boolValue];
    BOOL observe = [op isEqual:@"tree"] || [op isEqual:@"screenshot"];
    BOOL mutate = [op isEqual:@"click"] || [op isEqual:@"type"] || [op isEqual:@"scroll"];
    __block BOOL guarded;
    __block NSDictionary *entry, *cursor;
    dispatch_sync(dispatch_get_main_queue(), ^{
        guarded = [liveWindows containsObject:key];
        entry = listed[key];
        cursor = positions[key];
    });
    pid_t front = frontPID();
    if (!entry || !front || ![entry isEqual:windows()[key]])
        return RDFailure(@"Window is in use, changed or not listed. Refresh background_windows.");
    if (mutate && guarded && !live)
        return RDFailure(@"Action skipped. This window requires live and the latest frame_id.");
    if (live && !CGPreflightScreenCaptureAccess())
        return RDFailure(@"Allow Screen Recording for live window observations.");
    if (live && !observe && !mutate)
        return RDFailure(@"Unsupported live operation.");
    if ([op isEqual:@"cursor_position"])
        return cursor ?: RDFailure(@"No virtual cursor here yet.");
    BOOL realtime = live && [args[@"_realtime"] boolValue];
    pid_t targetPID = [entry[@"pid"] intValue];
    RDInterrupted stopped = ^BOOL {
        if (interrupted() || IsSecureEventInputEnabled()) return YES;
        return !RDBackgroundFocusSafe(front, frontPID(), targetPID, realtime);
    };
    if (stopped())
        return RDFailure(@"Focus changed or secure input is active.");
    if (watch) {
        if (guarded && RDWindowFrameCurrent(entry, args[@"frame_id"])) {
            if ([args[@"_realtime"] boolValue]) return @{@"changed":@NO, @"pid":entry[@"pid"]};
            return @{@"changed" : @NO};
        }
        if (!guarded || !RDWindowFrameChanged(entry, args[@"frame_id"]))
            return RDFailure(@"Window frame is no longer available.");
        args = @{@"operation" : op, @"live" : @YES, @"frame_id" : args[@"frame_id"]};
    }
    // A reviewed live mutation already includes a window observation. If its
    // exact target changed during inference, return only that observation.
    if (live && mutate && guarded && RDWindowFrameChanged(entry, args[@"frame_id"])) {
        NSMutableDictionary *fresh = [RDWindowObserve(entry, RDWindowRead, stopped) mutableCopy];
        if (fresh[@"error"]) return fresh;
        if (![entry isEqual:windows()[key]] || stopped())
            return RDFailure(@"Action skipped. Refresh background_windows.");
        fresh[@"ok"] = @NO;
        fresh[@"action_skipped"] = @"Window changed. Re-evaluate the new image before acting.";
        return fresh;
    }
    BOOL screenshot = [op isEqual:@"screenshot"];
    BOOL move = [op isEqual:@"move"];
    NSDictionary *target = (move || screenshot) ? nil : resolve(entry, stopped);
    if (!move && !screenshot && !target)
        return RDFailure(@"Cannot uniquely identify the background window using Accessibility.");
    NSMutableDictionary *buttons = nil;
    if (live && [op isEqual:@"tree"] && !stopped()) {
        buttons = [NSMutableDictionary dictionary];
        if (!watch) {
            RDPrimeWindow(entry);
            NSMutableArray *chrome = [NSMutableArray array];
            if (realtime) {
                AXUIElementRef win = element(target[@"window"]);
                for (NSString *attribute in @[@"AXCloseButton", @"AXMinimizeButton", @"AXZoomButton"]) {
                    id button = readAttribute(win, (__bridge CFStringRef)attribute);
                    AXUIElementRef ref = element(button);
                    if (ref && belongsTo(ref, targetPID))
                        [chrome addObject:[NSValue valueWithRect:axFrame(ref)]];
                }
            }
            RDWindowChrome(entry, chrome);
        }
    }
    if (!observe) {
        CGPoint point = CGPointMake([args[@"x"] intValue], [args[@"y"] intValue]);
        CGRect rect = CGRectMake([entry[@"x"] doubleValue], [entry[@"y"] doubleValue],
                                 [entry[@"width"] doubleValue], [entry[@"height"] doubleValue]);
        if (!CGRectContainsPoint(rect, point) || stopped())
            return RDFailure(@"Point outside target or interrupted.");
        __block NSTimeInterval travel = 0;
        dispatch_sync(dispatch_get_main_queue(), ^{
            positions[key] = @{@"x" : args[@"x"], @"y" : args[@"y"], @"window_id" : key};
            if ([args[@"show_cursor"] boolValue])
                travel = RDShowCursor(key.unsignedIntValue, point, args[@"_bot_name"] ?: @"Bot");
            else
                RDHideCursor();
        });
        // Only the worker waits. AX validation still runs after the glide.
        if (travel > 0) [NSThread sleepForTimeInterval:travel];
        if (move)
            return stopped() ? RDFailure(@"Focus changed.") : @{@"ok" : @YES};
    }
    NSDictionary *result = screenshot ? (live ? @{} : captureWindow(entry, stopped))
                                      : interact(target, entry, args, buttons, expected, stopped);
    if (stopped())
        return RDFailure(@"Focus changed. Stop and check the last action before continuing.");
    if (result[@"error"]) return result;
    if ([op isEqual:@"click"] && [args[@"show_cursor"] boolValue])
        dispatch_sync(dispatch_get_main_queue(), ^{ RDConfirmClick(key.unsignedIntValue); });
    if (live) {
        if (watch && !RDWindowFrameChanged(entry, args[@"frame_id"]))
            return RDFailure(@"Window frame is no longer available.");
        NSDictionary *frame = RDWindowObserve(entry, (watch || mutate) ? mode : RDWindowRead, stopped);
        if (frame[@"error"] || stopped() || ![entry isEqual:windows()[key]]) {
            if (mutate)
                return RDFailure(@"Action sent, but observation failed. Check the window before retrying.");
            return frame[@"error"] ? frame : RDFailure(@"Window changed. Refresh background_windows.");
        }
        NSMutableDictionary *reply = result.mutableCopy;
        [reply addEntriesFromDictionary:frame];
        if (observe && [args[@"_realtime"] boolValue]) {
            reply[@"app"] = entry[@"app"];
            reply[@"pid"] = entry[@"pid"];
            NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:[entry[@"pid"] intValue]];
            if (app.bundleIdentifier) reply[@"bundle"] = app.bundleIdentifier;
        }
        result = reply;
    }
    if (observe) {
        if (!live) RDStopStream();
        dispatch_sync(dispatch_get_main_queue(), ^{
            if (watch) buttonTree = nil;
            if (buttons && ![result[@"truncated"] boolValue] && result[@"frame_id"])
                buttonTree = @{@"window" : key, @"frame_id" : result[@"frame_id"], @"buttons" : buttons};
            if (live) [liveWindows addObject:key];
            else [liveWindows removeObject:key];
        });
    }
    return result;
}

// Validate the whole plan before the first press. Every step still resolves
// the window and AX button, consumes a live frame and observes the next frame.
API_AVAILABLE(macos(14.0))
static NSDictionary *orderedClicks(NSDictionary *args, NSDictionary *tree, RDInterrupted interrupted) {
    NSArray *labels = args[@"labels"];
    if (![args[@"live"] isEqual:@YES] || ![tree[@"window"] isEqual:args[@"window_id"]] ||
        ![tree[@"frame_id"] isEqual:args[@"frame_id"]] || ![labels isKindOfClass:NSArray.class] ||
        labels.count < 2 || labels.count > 8)
        return RDFailure(@"Ordered clicks require the immediately preceding complete live tree.");
    NSDictionary *buttons = tree[@"buttons"];
    for (id name in labels) {
        if (![name isKindOfClass:NSString.class] || ![buttons[name] isKindOfClass:NSDictionary.class])
            return RDFailure(@"No clicks sent. Each button must be unique in the live tree.");
    }
    pid_t front = frontPID();
    RDInterrupted stopped = ^BOOL { return interrupted() || frontPID() != front; };
    NSMutableDictionary *step = args.mutableCopy;
    [step removeObjectForKey:@"labels"];
    step[@"operation"] = @"click";
    RDWindowObservation finalMode = [args[@"observe"] isEqual:@"after_change"]
        ? RDWindowEndIfChanged : RDWindowEndSequence;
    NSUInteger completed = 0;
    NSMutableDictionary *reply = nil;
    for (NSString *name in labels) {
        NSDictionary *expected = buttons[name];
        CGRect rect = [expected[@"rect"] rectValue];
        step[@"x"] = @(floor(CGRectGetMidX(rect)));
        step[@"y"] = @(floor(CGRectGetMidY(rect)));
        step[@"label"] = name;
        RDWindowObservation mode = completed + 1 == labels.count ? finalMode : RDWindowInSequence;
        reply = [background(step, stopped, expected, mode) mutableCopy];
        if (reply[@"error"] || ![reply[@"ok"] isEqual:@YES] || !reply[@"frame_id"]) {
            if (reply[@"action_skipped"]) {
                reply[@"completed"] = @(completed);
                return reply;
            }
            return RDFailure([NSString stringWithFormat:
                @"Confirmed %lu of %lu presses. Check the window before continuing. %@",
                (unsigned long)completed, (unsigned long)labels.count, reply[@"error"] ?: @"Missing observation."]);
        }
        completed++;
        step[@"frame_id"] = reply[@"frame_id"];
    }
    reply[@"completed"] = @(completed);
    return reply;
}

NSDictionary *RDBackground(NSDictionary *args, RDInterrupted interrupted) {
    // Polls neither consume button identities nor switch or stop the live stream.
    if ([args[@"operation"] isEqual:@"watch"]) {
        if (![args[@"action"] isEqual:@"background"]) return RDFailure(@"Invalid watch request.");
        return background(args, interrupted, nil, RDWindowWatch);
    }
    __block NSDictionary *tree;
    dispatch_sync(dispatch_get_main_queue(), ^{
        tree = buttonTree;
        buttonTree = nil;
    });
    BOOL realtimePress = [args[@"_realtime"] boolValue] && [args[@"operation"] isEqual:@"click"];
    NSDictionary *result = [args[@"operation"] isEqual:@"clicks"]
        ? orderedClicks(args, tree, interrupted)
        : background(args, interrupted, nil, realtimePress ? RDWindowRealtimePress : RDWindowAfterAction);
    if (result[@"error"] || interrupted()) RDStopStream();
    return result;
}
