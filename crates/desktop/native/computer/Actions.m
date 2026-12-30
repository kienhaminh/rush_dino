#import "Stream.h"
#import "Access.h"
#import "Elements.h"
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <Carbon/Carbon.h>

static NSMutableDictionary *bounds(CGRect rect) {
    return [@{@"x":@(rect.origin.x), @"y":@(rect.origin.y),
              @"width":@(rect.size.width), @"height":@(rect.size.height)} mutableCopy];
}

static NSString *shortText(id value) {
    if (![value isKindOfClass:NSString.class]) return @"";
    NSString *text = value;
    if (text.length <= 256) return text;
    return [text substringToIndex:[text rangeOfComposedCharacterSequenceAtIndex:256].location];
}

// Capture callbacks may outlive the timeout. They own all data they touch and
// never retain the Rust cancellation context.
API_AVAILABLE(macos(14.0))
static NSDictionary *capture(NSDictionary *args) {
    if (!CGPreflightScreenCaptureAccess()) {
        CGRequestScreenCaptureAccess();
        return RDFailure(@"Allow RushDino in Privacy & Security > Screen & System Audio Recording and reopen it.");
    }
    __block NSDictionary *result;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    CGDirectDisplayID target = args[@"display_id"] ? [args[@"display_id"] unsignedIntValue] : CGMainDisplayID();
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, __unused NSError *error) {
        if ([args[@"action"] isEqual:@"list_windows"] && content) {
            NSMutableArray *windows = [NSMutableArray array];
            for (SCWindow *window in content.windows) {
                if (window.windowLayer != 0 || !window.owningApplication || CGRectIsEmpty(window.frame)) continue;
                NSMutableDictionary *entry = bounds(window.frame);
                entry[@"window_id"] = @(window.windowID);
                entry[@"title"] = shortText(window.title);
                entry[@"app"] = shortText(window.owningApplication.applicationName);
                [windows addObject:entry];
                if (windows.count == 100) break;
            }
            result = @{@"windows":windows};
            dispatch_semaphore_signal(done);
            return;
        }
        for (SCDisplay *display in content.displays) {
            if (display.displayID != target) continue;
            CGRect rect = CGDisplayBounds(target);
            CGFloat scale = MIN(1., 1600. / MAX(rect.size.width, rect.size.height));
            SCStreamConfiguration *config = [SCStreamConfiguration new];
            config.width = MAX(1, round(rect.size.width * scale));
            config.height = MAX(1, round(rect.size.height * scale));
            config.showsCursor = YES;
            SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:display excludingWindows:@[]];
            [SCScreenshotManager captureImageWithFilter:filter configuration:config
                                    completionHandler:^(CGImageRef image, __unused NSError *error) {
                result = RDFrame(target, rect, image);
                dispatch_semaphore_signal(done);
            }];
            return;
        }
        result = RDFailure(@"Could not read this display. Check Screen Recording permission and display_id.");
        dispatch_semaphore_signal(done);
    }];
    if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 5*NSEC_PER_SEC)))
        return RDFailure(@"Screen capture timed out.");
    return result ?: RDFailure(@"Unable to capture a bounded screenshot.");
}

static NSDictionary *inspect(CGPoint pt) {
    AXUIElementRef system = AXUIElementCreateSystemWide(), hit = NULL;
    if (!system || IsSecureEventInputEnabled()) {
        if (system) CFRelease(system);
        return RDFailure(@"Inspection unavailable or secure input active.");
    }
    AXUIElementSetMessagingTimeout(system, 0.5);
    AXError error = AXUIElementCopyElementAtPosition(system, pt.x, pt.y, &hit);
    CFRelease(system);
    id target = CFBridgingRelease(hit);
    NSDictionary *info = error == kAXErrorSuccess ? metadata(element(target)) : nil;
    return info ?: RDFailure(@"No accessible, unprotected element at this point.");
}

// Match the exact visible window, not simply the first window of its application.
static NSDictionary *focus(NSNumber *windowID, RDInterrupted interrupted) {
    NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
    for (NSDictionary *window in windows) {
        if (![window[(id)kCGWindowNumber] isEqual:windowID]) continue;
        pid_t pid = [window[(id)kCGWindowOwnerPID] intValue];
        CGRect frame;
        if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)window[(id)kCGWindowBounds], &frame)) break;
        AXUIElementRef app = AXUIElementCreateApplication(pid);
        if (!app) break;
        AXUIElementSetMessagingTimeout(app, 0.3);
        NSArray *list = readAttribute(app,kAXWindowsAttribute);
        CFRelease(app);
        if (![list isKindOfClass:NSArray.class]) break;
        id match = nil;
        for (id candidate in list) {
            if (interrupted()) return RDFailure(@"Focus cancelled.");
            AXUIElementRef item = element(candidate);
            if (!belongsTo(item, pid)) continue;
            AXUIElementSetMessagingTimeout(item, 0.3);
            id origin = readAttribute(item,kAXPositionAttribute), size = readAttribute(item,kAXSizeAttribute);
            CGRect rect;
            if (!origin || !size || CFGetTypeID((__bridge CFTypeRef)origin) != AXValueGetTypeID()
                || CFGetTypeID((__bridge CFTypeRef)size) != AXValueGetTypeID()
                || !AXValueGetValue((__bridge AXValueRef)origin,kAXValueCGPointType,&rect.origin)
                || !AXValueGetValue((__bridge AXValueRef)size,kAXValueCGSizeType,&rect.size)
                || !CGRectEqualToRect(frame,rect)) continue;
            NSString *title = window[(id)kCGWindowName];
            if (title.length && ![readAttribute(item,kAXTitleAttribute) isEqual:title]) continue;
            if (match) return RDFailure(@"Ambiguous windows at the same position.");
            match = candidate;
        }
        if (!match || interrupted()) break;
        NSRunningApplication *process = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        if (![process activateWithOptions:0] || interrupted() ||
            AXUIElementPerformAction((__bridge AXUIElementRef)match,kAXRaiseAction)!=kAXErrorSuccess) break;
        return @{@"window_id":windowID};
    }
    return RDFailure(@"Cannot focus this window. Refresh list_windows.");
}

static BOOL sendEvent(CGEventRef event) {
    if (!event) return NO;
    CGEventSetIntegerValueField(event, kCGEventSourceUserData, RDInputTag);
    CGEventPost(kCGHIDEventTap,event);
    CFRelease(event);
    return YES;
}

static BOOL mouse(CGEventType kind, CGPoint pt, CGMouseButton button, int clicks) {
    CGEventRef event = CGEventCreateMouseEvent(NULL,kind,pt,button);
    if (event && clicks) CGEventSetIntegerValueField(event,kCGMouseEventClickState,clicks);
    return sendEvent(event);
}

static BOOL press(CGKeyCode code, CGEventFlags flags, NSString *text) {
    if (IsSecureEventInputEnabled()) return NO;
    for (int i=0;i<2;i++) {
        CGEventRef event = CGEventCreateKeyboardEvent(NULL,code,i==0);
        if (!event) return NO;
        CGEventSetFlags(event,flags);
        if (text) {
            UniChar chars[2];
            [text getCharacters:chars range:NSMakeRange(0,text.length)];
            CGEventKeyboardSetUnicodeString(event,text.length,chars);
        }
        sendEvent(event);
    }
    return YES;
}

static BOOL keyboard(NSDictionary *args, RDInterrupted interrupted) {
    NSDictionary *target = RDFocusedInput();
    if (!target) return NO;
    NSString *text = args[@"text"];
    if (text) {
        for (NSUInteger i=0;i<text.length;) {
            NSUInteger n = CFStringIsSurrogateHighCharacter([text characterAtIndex:i]) ? 2 : 1;
            if ((i && ![target isEqual:RDFocusedInput()]) || interrupted() || !press(0,0,[text substringWithRange:NSMakeRange(i,n)])) return NO;
            i += n;
            usleep(1500);
        }
        return YES;
    }
    NSDictionary *codes = @{@"a":@0,@"s":@1,@"d":@2,@"f":@3,@"h":@4,@"g":@5,@"z":@6,@"x":@7,
        @"c":@8,@"v":@9,@"b":@11,@"q":@12,@"w":@13,@"e":@14,@"r":@15,@"y":@16,@"t":@17,
        @"1":@18,@"2":@19,@"3":@20,@"4":@21,@"6":@22,@"5":@23,@"9":@25,@"7":@26,@"8":@28,
        @"0":@29,@"o":@31,@"u":@32,@"i":@34,@"p":@35,@"enter":@36,@"l":@37,@"j":@38,
        @"k":@40,@"n":@45,@"m":@46,@"tab":@48,@"space":@49,@"backspace":@51,@"escape":@53,
        @"home":@115,@"pageup":@116,@"delete":@117,@"end":@119,@"pagedown":@121,
        @"left":@123,@"right":@124,@"down":@125,@"up":@126};
    NSArray *keys = [args[@"key"] componentsSeparatedByString:@"+"];
    CGEventFlags flags = 0;
    if ([keys containsObject:@"cmd"]) flags |= kCGEventFlagMaskCommand;
    if ([keys containsObject:@"ctrl"]) flags |= kCGEventFlagMaskControl;
    if ([keys containsObject:@"shift"]) flags |= kCGEventFlagMaskShift;
    if ([keys containsObject:@"alt"]) flags |= kCGEventFlagMaskAlternate;
    NSNumber *code = codes[keys.lastObject];
    return code && !interrupted() && press(code.unsignedShortValue,flags,nil);
}

static BOOL onDisplay(CGPoint pt) {
    uint32_t count = 0;
    CGDirectDisplayID display;
    return CGGetDisplaysWithPoint(pt,1,&display,&count)==kCGErrorSuccess && count;
}

static BOOL pointer(NSString *action, NSDictionary *args, CGPoint pt, RDInterrupted interrupted) {
    CGPoint end = CGPointMake([args[@"end_x"] intValue],[args[@"end_y"] intValue]);
    if ([action isEqual:@"drag"] && !onDisplay(end)) return NO;
    if (interrupted() || !mouse(kCGEventMouseMoved,pt,0,0)) return NO;
    if ([action isEqual:@"move"]) return YES;
    if (interrupted()) return NO;
    if ([action isEqual:@"scroll"]) {
        CGEventRef event = CGEventCreateScrollWheelEvent(NULL,kCGScrollEventUnitPixel,2,
            -[args[@"delta_y"] intValue],-[args[@"delta_x"] intValue]);
        if (event) CGEventSetLocation(event,pt);
        return sendEvent(event);
    }
    if ([action isEqual:@"drag"]) {
        if (!mouse(kCGEventLeftMouseDown,pt,0,1)) return NO;
        CGPoint here = pt;
        int i=1;
        for (;i<=24;i++) {
            usleep(12000);
            if (interrupted()) break;
            here = CGPointMake(pt.x+(end.x-pt.x)*i/24.,pt.y+(end.y-pt.y)*i/24.);
            if (!mouse(kCGEventLeftMouseDragged,here,0,1)) break;
        }
        return mouse(kCGEventLeftMouseUp,here,0,1) && i>24;
    }
    CGMouseButton button = [args[@"button"] isEqual:@"right"] ? kCGMouseButtonRight :
                           [args[@"button"] isEqual:@"middle"] ? kCGMouseButtonCenter : kCGMouseButtonLeft;
    CGEventType down[] = {kCGEventLeftMouseDown,kCGEventRightMouseDown,kCGEventOtherMouseDown};
    for (int i=1;i<=[args[@"count"] intValue];i++) {
        if (interrupted() || !mouse(down[button],pt,button,i) || !mouse(down[button]+1,pt,button,i)) return NO;
    }
    return YES;
}

static NSDictionary *openApp(NSString *name, RDInterrupted interrupted) {
    // Resolve only installed applications, never URLs, paths, documents or arguments.
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    NSURL *url = [workspace URLForApplicationWithBundleIdentifier:name];
    if (!url) {
        NSString *bundle = [name.pathExtension isEqual:@"app"] ? name : [name stringByAppendingPathExtension:@"app"];
        for (NSString *folder in @[@"/Applications",@"/System/Applications",@"/System/Applications/Utilities",
                                   @"/Applications/Utilities",[NSHomeDirectory() stringByAppendingPathComponent:@"Applications"]]) {
            NSString *path = [folder stringByAppendingPathComponent:bundle];
            if ([NSBundle bundleWithPath:path].executableURL) {
                url = [NSURL fileURLWithPath:path];
                break;
            }
        }
    }
    if (!url || interrupted()) return RDFailure(@"Could not find an installed application by this name or bundle ID.");
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    __block BOOL opened = NO;
    [workspace openApplicationAtURL:url configuration:NSWorkspaceOpenConfiguration.configuration
        completionHandler:^(NSRunningApplication *app, __unused NSError *error) {
            opened = app != nil;
            dispatch_semaphore_signal(done);
        }];
    if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 5*NSEC_PER_SEC)) || !opened)
        return RDFailure(@"macOS could not confirm application launch.");
    return @{@"app":name};
}

NSDictionary *RDPerform(NSDictionary *args, RDInterrupted interrupted) {
    NSString *action = args[@"action"];
    if ([action isEqual:@"list_displays"]) {
        CGDirectDisplayID ids[32];
        uint32_t count;
        if (CGGetActiveDisplayList(32,ids,&count) != kCGErrorSuccess) return RDFailure(@"Cannot read display list.");
        NSMutableArray *displays = [NSMutableArray array];
        for (uint32_t i=0;i<count;i++) {
            NSMutableDictionary *display = bounds(CGDisplayBounds(ids[i]));
            display[@"display_id"] = @(ids[i]);
            display[@"main"] = @(ids[i]==CGMainDisplayID());
            [displays addObject:display];
        }
        return @{@"displays":displays};
    }
    if ([action isEqual:@"screenshot"] || [action isEqual:@"list_windows"]) {
        if (@available(macOS 14.0, *)) return capture(args);
        return RDFailure(@"Screen capture requires macOS 14 or later.");
    }
    if ([action isEqual:@"cursor_position"]) {
        CGEventRef event = CGEventCreate(NULL);
        if (!event) return RDFailure(@"Cannot read cursor position.");
        CGPoint pt = CGEventGetLocation(event);
        CFRelease(event);
        return @{@"x":@(round(pt.x)),@"y":@(round(pt.y))};
    }
    if ([action isEqual:@"focus_window"]) return focus(args[@"window_id"],interrupted);
    if ([action isEqual:@"open_app"]) return openApp(args[@"app"],interrupted);
    if ([action isEqual:@"wait"]) {
        for (int ms=[args[@"duration_ms"] intValue];ms>0;ms-=20) {
            if (interrupted()) return RDFailure(@"Wait interrupted.");
            usleep(MIN(ms,20)*1000);
        }
    } else if ([action isEqual:@"key"] || [action isEqual:@"type"]) {
        if (!keyboard(args,interrupted)) return RDFailure(@"Keyboard input interrupted or protected by secure input.");
    } else {
        CGPoint pt = CGPointMake([args[@"x"] intValue],[args[@"y"] intValue]);
        if (!onDisplay(pt)) return RDFailure(@"Point outside active displays.");
        if ([action isEqual:@"inspect"]) return inspect(pt);
        if (![action isEqual:@"move"] && ![action isEqual:@"click"] &&
            ![action isEqual:@"scroll"] && ![action isEqual:@"drag"])
            return RDFailure(@"Unsupported pointer action.");
        if (!pointer(action,args,pt,interrupted)) return RDFailure(@"Invalid endpoint or pointer action interrupted.");
    }
    return @{@"action":action,@"ok":@YES};
}
