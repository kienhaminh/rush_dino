// One lease per Desktop process. All lease and AppKit state stays on the main queue.
// No user input is stored, sent to the server or suppressed.
#import <Carbon/Carbon.h>
#import "Batch.h"
#import "Background.h"
#import "Cursor.h"
#import "Elements.h"
#import "Stream.h"

// Published on the main thread only. Opening a menu bar icon mid-session
// reads the same state as a subscriber that saw the original notification.
static bool controlling;
bool rd_computer_controlling(void) { return controlling; }

static void updateActivity(BOOL active) {
    if (controlling == active) return;
    controlling = active;
    [NSNotificationCenter.defaultCenter postNotificationName:@"RushDinoControlChanged" object:nil];
}

@interface RDComputerControl : NSObject
@property NSStatusItem *indicator;
@property NSStatusItem *resume;
@property NSString *owner;
@property NSTimer *expiry;
@property CFMachPortRef tap;
@property (nonatomic) BOOL paused;
@property (nonatomic) BOOL stopped;
@property NSUInteger generation;
@property BOOL background;
@end

static CGEventRef observe(__unused CGEventTapProxy proxy, CGEventType type, CGEventRef event, void *data) {
    RDComputerControl *control = (__bridge RDComputerControl *)data;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        control.stopped = YES;
        return event;
    }
    if (CGEventGetIntegerValueField(event, kCGEventSourceUserData) == RDInputTag) return event;
    if (type == kCGEventKeyDown && CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) == 53) {
        control.stopped = YES;
    } else if (!control.background && !control.paused) {
        control.paused = YES;
    }
    return event;
}

@implementation RDComputerControl
- (void)releaseLease {
    self.generation++;
    RDStopStream();
    RDClearElements();
    RDClearBackground();
    RDHideCursor();
    self.background = NO;
    self.owner = nil;
    self.paused = NO;
    [self.expiry invalidate];
    self.expiry = nil;
    if (self.tap) {
        CFMachPortInvalidate(self.tap);
        CFRelease(self.tap);
        self.tap = NULL;
    }
    if (self.indicator && !self.stopped) {
        [NSStatusBar.systemStatusBar removeStatusItem:self.indicator];
        self.indicator = nil;
    }
}

- (void)setStopped:(BOOL)stopped {
    _stopped = stopped;
    [self releaseLease];
    if (stopped) self.indicator.button.title = @"Enable RushDino Control";
}

- (void)setPaused:(BOOL)paused {
    self.generation++;
    _paused = paused;
    updateActivity(self.owner && !paused && !self.stopped);
    if (paused) {
        RDStopStream();
        RDClearElements();
    }
    if (paused && !self.resume) {
        self.resume = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
        self.resume.button.title = @"Resume RushDino";
        self.resume.button.target = self;
        self.resume.button.action = @selector(pressed:);
    } else if (!paused && self.resume) {
        [NSStatusBar.systemStatusBar removeStatusItem:self.resume];
        self.resume = nil;
    }
}

- (void)pressed:(id)sender {
    CGEventRef event = NSApp.currentEvent.CGEvent;
    if (!event || CGEventGetIntegerValueField(event, kCGEventSourceUserData) == RDInputTag) return;
    if (self.stopped) self.stopped = NO;
    else if (sender == self.resume.button || sender == self.resume) self.paused = NO;
    else self.stopped = YES;
}

- (NSString *)begin:(NSString *)owner finish:(BOOL)finish background:(BOOL)background watch:(BOOL)watch {
    if (self.stopped) return @"Computer control stopped. Only the operator can enable it in the menu bar.";
    if (self.paused) return @"Operator input paused computer control. Wait for Resume in the menu bar.";
    if (self.owner && ![self.owner isEqual:owner]) return @"Another session controls this Mac.";
    if (watch && (!self.background || ![self.owner isEqual:owner]))
        return @"Watching requires an active background control session.";
    if (finish) {
        [self releaseLease];
        return nil;
    }
    if (self.owner && self.background && !background)
        return @"Background control cannot take over the desktop. Finish this session first.";
    if (!AXIsProcessTrusted()) {
        if (watch) return @"Accessibility is unavailable.";
        static dispatch_once_t prompt;
        dispatch_once(&prompt, ^{
            AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)@{(__bridge NSString *)kAXTrustedCheckOptionPrompt:@YES});
        });
        return @"Allow RushDino in System Settings > Privacy & Security > Accessibility, then reopen it.";
    }
    if (!watch) self.background = background;
    if (!self.owner) {
        CGEventMask mask = CGEventMaskBit(kCGEventMouseMoved) | CGEventMaskBit(kCGEventLeftMouseDragged)
            | CGEventMaskBit(kCGEventRightMouseDragged) | CGEventMaskBit(kCGEventOtherMouseDragged)
            | CGEventMaskBit(kCGEventLeftMouseDown) | CGEventMaskBit(kCGEventRightMouseDown)
            | CGEventMaskBit(kCGEventOtherMouseDown) | CGEventMaskBit(kCGEventKeyDown)
            | CGEventMaskBit(kCGEventScrollWheel) | CGEventMaskBit(kCGEventFlagsChanged);
        self.tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionListenOnly,
                                    mask, observe, (__bridge void *)self);
        if (!self.tap) return @"Allow RushDino in Privacy & Security > Input Monitoring and reopen it to enable Escape to stop.";
        CFRunLoopSourceRef source = CFMachPortCreateRunLoopSource(NULL, self.tap, 0);
        CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
        CFRelease(source);
        self.indicator = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
        self.indicator.button.title = @"Stop RushDino (Esc)";
        self.indicator.button.target = self;
        self.indicator.button.action = @selector(pressed:);
        self.owner = owner;
        self.paused = NO;
    }
    if (!self.indicator.button || !self.indicator.visible || !CGEventTapIsEnabled(self.tap)) {
        [self releaseLease];
        return @"The computer control indicator or Escape key monitor is unavailable.";
    }
    // Polling during inference cannot extend the operator's control lease.
    if (watch) return nil;
    [self.expiry invalidate];
    self.expiry = [NSTimer timerWithTimeInterval:60 repeats:NO block:^(__unused NSTimer *timer) {
        // An idle timer must never silently resume a user-interrupted session.
        if (self.paused) self.stopped = YES;
        else [self releaseLease];
    }];
    [NSRunLoop.mainRunLoop addTimer:self.expiry forMode:NSRunLoopCommonModes];
    return nil;
}
@end

static RDComputerControl *control;

// Video can continue while the model is thinking and no AX action is in
// flight. Re-check the operator's lease before forwarding each frame.
bool rd_computer_realtime_allowed(pid_t target) {
    if (target <= 0 || IsSecureEventInputEnabled() || !CGPreflightScreenCaptureAccess()) return false;
    __block BOOL allowed;
    dispatch_sync(dispatch_get_main_queue(), ^{
        pid_t front = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        allowed = controlling && control.background && control.indicator.visible &&
                  control.tap && CGEventTapIsEnabled(control.tap) && front > 0 && front != target;
    });
    return allowed;
}

bool rd_computer_available(void) {
    if (@available(macOS 14.0, *)) return true;
    return false;
}

// The Rust caller runs on a blocking worker. Never retain context in an async
// completion handler. Check the generation even after Resume so stale work dies.
static NSDictionary *execute(NSString *owner, NSDictionary *args, const void *context,
                             bool (*cancelled)(const void *)) {
    __block NSString *error;
    __block NSUInteger generation;
    BOOL watch = [args[@"operation"] isEqual:@"watch"];
    if (watch && ![args[@"action"] isEqual:@"background"]) return RDFailure(@"Invalid watch request.");
    BOOL finish = [args[@"action"] isEqual:@"finish"];
    BOOL background = [args[@"action"] isEqual:@"background"] || [args[@"action"] isEqual:@"background_windows"];
    dispatch_sync(dispatch_get_main_queue(), ^{
        if (!control) control = [RDComputerControl new];
        if (cancelled(context)) error = @"Computer action cancelled.";
        else error = [control begin:owner finish:finish background:background watch:watch];
        generation = control.generation;
    });
    if (error) return RDFailure(error);
    if (finish) return @{@"finished":@YES};
    RDInterrupted interrupted = ^BOOL{
        BOOL cancelledNow = cancelled(context);
        __block BOOL changed;
        dispatch_sync(dispatch_get_main_queue(), ^{
            BOOL sameLease = generation == control.generation && [control.owner isEqual:owner];
            changed = cancelledNow || !sameLease || !control.tap || !CGEventTapIsEnabled(control.tap);
            if (changed && sameLease) [control releaseLease];
        });
        return changed;
    };
    if (interrupted()) return RDFailure(@"Computer action interrupted.");
    NSString *action = args[@"action"];
    NSDictionary *result;
    if (background) {
        if (@available(macOS 14.0, *)) result = RDBackground(args, interrupted);
        else return RDFailure(@"Background control requires macOS 14 or later.");
    } else if ([action isEqual:@"tree"] || [action isEqual:@"press"]) {
        result = RDElements(args, interrupted);
    } else if ([action isEqual:@"execute"]) {
        RDClearElements();
        if (@available(macOS 14.0, *)) return RDBatch(args, interrupted);
        return RDFailure(@"Batch control requires macOS 14 or later.");
    } else {
        result = RDPerform(args, interrupted);
    }
    if (interrupted()) return RDFailure(@"Computer action interrupted. Check the Mac before continuing.");
    return result;
}

char *rd_computer_execute(const char *owner, const char *json, const void *context,
                          bool (*cancelled)(const void *)) {
    @autoreleasepool {
        @try {
            NSData *data = [NSData dataWithBytes:json length:strlen(json)];
            NSDictionary *args = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
            NSDictionary *result = execute(@(owner), args, context, cancelled);
            NSData *reply = [NSJSONSerialization dataWithJSONObject:result options:0 error:nil];
            return reply ? strndup(reply.bytes, reply.length) : NULL;
        } @catch (NSException *exception) {
            return NULL;
        }
    }
}
void rd_computer_free(char *reply) { free(reply); }
