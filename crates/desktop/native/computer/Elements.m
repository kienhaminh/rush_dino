#import "Elements.h"
#import "Access.h"
#import <Carbon/Carbon.h>

// Never hold this lock during an AX request or main-queue dispatch. In particular,
// the operator can invalidate a snapshot while a slow application is responding.
@interface RDElementCache : NSObject
@end
@implementation RDElementCache
@end

static NSDictionary *snapshot;
static NSUInteger generation;
static id lastWindow;
static NSString *identity;

void RDClearElements(void) {
    @synchronized (RDElementCache.class) {
        generation++;
        snapshot = nil;
        lastWindow = nil;
        identity = nil;
    }
}

// Compare retained AX objects by equality. A title, frame or hash can identify
// multiple windows in the same application.
static NSDictionary *frontWindow(BOOL includeFocus) {
    pid_t pid = frontPID();
    if (pid <= 0) return nil;
    id app = CFBridgingRelease(AXUIElementCreateApplication(pid));
    AXUIElementRef ref = element(app);
    id window = readAttribute(ref, kAXFocusedWindowAttribute);
    if (!belongsTo(element(window), pid)) return nil;
    id focus = includeFocus ? readAttribute(ref, kAXFocusedUIElementAttribute) : window;
    if (!belongsTo(element(focus), pid) || frontPID() != pid) return nil;
    return @{@"pid":@(pid), @"window":window, @"focus":focus};
}

NSString *RDWindowIdentity(void) {
    NSDictionary *front = frontWindow(NO);
    @synchronized (RDElementCache.class) {
        if (!front || ![front[@"window"] isEqual:lastWindow]) {
            lastWindow = front[@"window"];
            identity = front ? [NSString stringWithFormat:@"%@-%@", front[@"pid"], NSUUID.UUID.UUIDString] : nil;
        }
        return identity;
    }
}

static double now(void) { return NSProcessInfo.processInfo.systemUptime; }

static NSDictionary *tree(NSUInteger version, RDInterrupted interrupted) {
    const NSUInteger limit = 96;
    double deadline = now() + 2;
    NSDictionary *front = frontWindow(YES);
    if (!front) return RDFailure(@"Cannot identify a focused window and control.");
    NSMutableArray *queue = [NSMutableArray arrayWithObject:front[@"window"]];
    NSMutableArray *parents = [NSMutableArray arrayWithObject:NSNull.null];
    NSMutableArray *rows = [NSMutableArray array];
    NSMutableDictionary *targets = [NSMutableDictionary dictionary];
    BOOL truncated = NO;
    for (NSUInteger i = 0; i < queue.count; i++) {
        if (interrupted()) return RDFailure(@"Tree interrupted.");
        if (now() >= deadline) { truncated = YES; break; }
        AXUIElementRef ref = element(queue[i]);
        NSDictionary *info = describe(ref, front);
        if (!info) { truncated = YES; continue; }
        NSMutableDictionary *row = info.mutableCopy;
        if (i) row[@"parent"] = parents[i];
        NSString *actionLabel = pressLabel(info);
        if (i && actionLabel && canPress(ref, info)) {
            row[@"label"] = actionLabel;
            NSString *token = NSUUID.UUID.UUIDString;
            targets[token] = @{@"element":queue[i], @"info":info};
            row[@"element_id"] = token;
        }
        NSNumber *index = @(rows.count);
        [rows addObject:row];

        // Ask for one extra entry to detect truncation without fetching the
        // entire child array of a large table or browser document.
        CFArrayRef raw = NULL;
        AXError error = AXUIElementCopyAttributeValues(ref, kAXChildrenAttribute, 0, limit - queue.count + 1, &raw);
        NSArray *children = CFBridgingRelease(raw);
        if (!childrenReadComplete(ref, error))
            truncated = YES;
        for (id child in children) {
            if (queue.count >= limit) { truncated = YES; break; }
            if (!element(child) || [queue containsObject:child]) continue;
            [queue addObject:child];
            [parents addObject:index];
        }
    }
    if (!rows.count || ![front isEqual:frontWindow(YES)] || interrupted() || IsSecureEventInputEnabled())
        return RDFailure(@"Window or focus unavailable or changed. Refresh tree.");
    @synchronized (RDElementCache.class) {
        if (generation != version) return RDFailure(@"Tree expired.");
        snapshot = @{@"front":front, @"targets":targets, @"expires":@(now() + 30)};
    }
    return @{@"elements":rows, @"truncated":@(truncated)};
}

NSDictionary *RDElements(NSDictionary *args, RDInterrupted interrupted) {
    NSUInteger version;
    NSDictionary *previous;
    @synchronized (RDElementCache.class) {
        version = ++generation;
        previous = snapshot;
        snapshot = nil;
    }
    if (interrupted() || IsSecureEventInputEnabled()) return RDFailure(@"Interrupted or secure input active.");
    if ([args[@"action"] isEqual:@"tree"]) return tree(version, interrupted);
    NSString *token = args[@"element_id"];
    if (![args[@"action"] isEqual:@"press"] || ![token isKindOfClass:NSString.class])
        return RDFailure(@"Expected press with an element_id from tree.");
    NSDictionary *target = previous[@"targets"][token];
    NSDictionary *front = previous[@"front"];
    AXUIElementRef ref = element(target[@"element"]);
    if (!ref || ![pressLabel(target[@"info"]) isEqual:args[@"label"]] || now() >= [previous[@"expires"] doubleValue] ||
        ![target[@"info"] isEqual:describe(ref, front)] || !canPress(ref, target[@"info"]) ||
        ![front isEqual:frontWindow(YES)] || interrupted() || IsSecureEventInputEnabled())
        return RDFailure(@"Invalid or stale control, changed focus or secure input. Refresh tree.");
    @synchronized (RDElementCache.class) {
        if (version != generation) return RDFailure(@"Control expired. Refresh tree.");
    }
    if (AXUIElementPerformAction(ref, kAXPressAction) != kAXErrorSuccess)
        return RDFailure(@"Could not confirm press. Check the window before retrying.");
    return @{@"action":@"press", @"ok":@YES};
}

// A pointer event addressed to a different (possibly overlapping) window
// would change focus before the next step can notice. Check both drag ends.
BOOL RDTargetInWindow(CGPoint point, NSString *window) {
    AXUIElementRef system = AXUIElementCreateSystemWide(), hit = NULL;
    if (!system) return NO;
    AXUIElementSetMessagingTimeout(system, 0.15);
    AXError status = AXUIElementCopyElementAtPosition(system, point.x, point.y, &hit);
    CFRelease(system);
    if (status != kAXErrorSuccess || !hit) return NO;
    id target = CFBridgingRelease(hit);
    id parent = readAttribute(element(target), kAXWindowAttribute);
    @synchronized (RDElementCache.class) {
        return [identity isEqual:window] && ([target isEqual:lastWindow] || [parent isEqual:lastWindow]);
    }
}

NSDictionary *RDFocusedInput(void) {
    NSDictionary *front = frontWindow(YES);
    AXUIElementRef focus = element(front[@"focus"]);
    if (!focus || IsSecureEventInputEnabled() || !describe(focus, front)) return nil;
    return front;
}

BOOL RDFocusedInputSafe(void) {
    return RDFocusedInput() != nil;
}
