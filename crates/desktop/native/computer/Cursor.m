#import "Cursor.h"

// Mirror chat/avatar.rs's UTF-16 seed and the default BOT_AVATAR_COLORS light
// fills. This AppKit panel lives outside the GPUI view tree.
static NSColor *cursorColor(NSString *name) {
    static const unsigned colors[] = {0x343642, 0x935F45, 0xC14E55, 0xAF602E, 0x957014, 0x3C8356,
                                      0x228284, 0x5E6AD2, 0x8659B7, 0xB65385, 0x697689, 0x867356};
    uint32_t seed = 2166136261u;
    for (NSUInteger i = 0; i < name.length; i++)
        seed = (seed ^ [name characterAtIndex:i]) * 16777619u;
    unsigned rgb = colors[[name.lowercaseString isEqual:@"main"] ? 7 : (seed >> 8) % 12];
    return [NSColor colorWithSRGBRed:(rgb >> 16) / 255.0
                               green:((rgb >> 8) & 255) / 255.0
                                blue:(rgb & 255) / 255.0
                               alpha:1];
}

static NSString *initials(NSString *name) {
    NSCharacterSet *spaces = NSCharacterSet.whitespaceAndNewlineCharacterSet;
    NSString *first = nil, *last = nil;
    for (NSString *word in [name componentsSeparatedByCharactersInSet:spaces]) {
        if (!word.length)
            continue;
        NSString *letter = [word substringWithRange:[word rangeOfComposedCharacterSequenceAtIndex:0]];
        if (!first)
            first = letter;
        else
            last = letter;
    }
    return [(first ?: @"B") stringByAppendingString:last ?: @""].uppercaseString;
}

@interface RDCursorPanel : NSPanel
@end
@implementation RDCursorPanel
- (BOOL)canBecomeKeyWindow {
    return NO;
}
- (BOOL)canBecomeMainWindow {
    return NO;
}
@end

@interface RDCursorView : NSView
@property(copy) NSString *name;
@property BOOL left, up;
@property CGFloat pulse;
@end

@implementation RDCursorView
- (BOOL)isFlipped {
    return YES;
}
- (void)drawRect:(NSRect)dirty {
    NSRectFillUsingOperation(dirty, NSCompositingOperationClear);
    NSColor *color = cursorColor(self.name);
    if (self.pulse > 0) {
        CGFloat r = 15 - 10 * self.pulse;
        NSPoint tip = NSMakePoint(self.left ? 44 : 16, self.up ? 48 : 16);
        NSBezierPath *ring = [NSBezierPath bezierPathWithOvalInRect:NSMakeRect(tip.x-r, tip.y-r, 2*r, 2*r)];
        [[NSColor.whiteColor colorWithAlphaComponent:self.pulse] setStroke];
        ring.lineWidth = 4;
        [ring stroke];
        [[color colorWithAlphaComponent:self.pulse] setStroke];
        ring.lineWidth = 2;
        [ring stroke];
    }
    [color setFill];
    [NSColor.whiteColor setStroke];
    // assets/icons/cursor-fill.svg, mirrored at the target's lower/right edges.
    NSPoint points[] = {{5, 3}, {5, 18.5}, {9.2, 14.6}, {11.9, 20.4}, {14.6, 19.2}, {12, 13.5}, {17.7, 13.5}};
    NSBezierPath *arrow = [NSBezierPath bezierPath];
    for (NSUInteger i = 0; i < sizeof(points) / sizeof(*points); i++) {
        CGFloat x = 16 + (points[i].x - 5) * 20 / 24;
        CGFloat y = 16 + (points[i].y - 3) * 20 / 24;
        NSPoint p =
            NSMakePoint(self.left ? NSWidth(self.bounds) - x : x, self.up ? NSHeight(self.bounds) - y : y);
        if (i)
            [arrow lineToPoint:p];
        else
            [arrow moveToPoint:p];
    }
    [arrow closePath];
    arrow.lineJoinStyle = NSLineJoinStyleRound;
    arrow.lineWidth = 2.6;
    [arrow stroke];
    [arrow fill];

    NSRect badge = NSMakeRect(self.left ? 14 : 26, self.up ? 14 : 30, 20, 20);
    NSBezierPath *circle = [NSBezierPath bezierPathWithOvalInRect:badge];
    [circle fill];
    [circle stroke];
    NSDictionary *attributes = @{
        NSFontAttributeName : [NSFont systemFontOfSize:10 weight:NSFontWeightBold],
        NSForegroundColorAttributeName : NSColor.whiteColor
    };
    NSString *letters = initials(self.name);
    NSSize size = [letters sizeWithAttributes:attributes];
    CGFloat scale = MIN(1, 17 / MAX(1, size.width));
    NSAffineTransform *transform = [NSAffineTransform transform];
    [transform translateXBy:NSMidX(badge) yBy:NSMidY(badge)];
    [transform scaleBy:scale];
    [transform concat];
    [letters drawAtPoint:NSMakePoint(-size.width / 2, -size.height / 2) withAttributes:attributes];
}
@end

static RDCursorPanel *panel;
static NSTimer *watch, *motion;
static CGWindowID owner;
static CGPoint destination;
static CGRect ownerFrame;

static CGRect markerAt(CGRect frame, CGPoint point) {
    BOOL left = point.x + 44 > CGRectGetMaxX(frame);
    BOOL up = point.y + 48 > CGRectGetMaxY(frame);
    return CGRectMake(point.x - (left ? 44 : 16), point.y - (up ? 48 : 16), 60, 64);
}

static void placeCursor(CGPoint point) {
    CGRect marker = markerAt(ownerFrame, point);
    RDCursorView *view = (RDCursorView *)panel.contentView;
    view.left = point.x - marker.origin.x > 30;
    view.up = point.y - marker.origin.y > 32;
    view.needsDisplay = YES;
    [panel setFrameOrigin:NSMakePoint(marker.origin.x,
        CGDisplayBounds(CGMainDisplayID()).size.height - CGRectGetMaxY(marker))];
}

static void animate(NSTimeInterval duration, void (^draw)(CGFloat)) {
    [motion invalidate];
    NSTimeInterval start = NSProcessInfo.processInfo.systemUptime;
    draw(0);
    motion = [NSTimer timerWithTimeInterval:1.0 / 60 repeats:YES block:^(NSTimer *timer) {
        CGFloat t = MIN(1, (NSProcessInfo.processInfo.systemUptime - start) / duration);
        draw(t);
        if (t >= 1) [timer invalidate];
    }];
    [NSRunLoop.mainRunLoop addTimer:motion forMode:NSRunLoopCommonModes];
}

void RDConfirmClick(CGWindowID window) {
    if (!panel.visible || owner != window) return;
    RDCursorView *view = (RDCursorView *)panel.contentView;
    placeCursor(destination);
    BOOL reduced = NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion;
    animate(0.2, ^(CGFloat t) {
        view.pulse = reduced && t < 1 ? 0.75 : 1 - t;
        view.needsDisplay = YES;
    });
}

void RDHideCursor(void) {
    [motion invalidate];
    motion = nil;
    owner = 0;
    [watch invalidate];
    watch = nil;
    [panel orderOut:nil];
}

// The on-screen list is front to back. Fail closed if any other window
// at our level overlaps the marker or the target is off Space, minimized or foreground.
static CGRect targetFrame(CGWindowID target, CGRect marker) {
    pid_t front = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    if (!front || !target)
        return CGRectNull;
    NSArray *windows =
        CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
    for (NSDictionary *info in windows) {
        CGWindowID number = [info[(id)kCGWindowNumber] unsignedIntValue];
        if (number == panel.windowNumber || [info[(id)kCGWindowAlpha] doubleValue] <= 0)
            continue;
        CGRect frame;
        NSDictionary *bounds = info[(id)kCGWindowBounds];
        if (!bounds || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)bounds, &frame))
            return CGRectNull;
        if (number == target) {
            pid_t owner = [info[(id)kCGWindowOwnerPID] intValue];
            if (owner <= 0 || owner == front || [info[(id)kCGWindowLayer] intValue] != 0)
                return CGRectNull;
            return frame;
        }
        // Higher levels stay above this normal-level panel. In particular,
        // Notification Center reports a transparent display-sized window.
        if ([info[(id)kCGWindowLayer] intValue] == NSNormalWindowLevel &&
            CGRectIntersectsRect(frame, marker))
            return CGRectNull;
    }
    return CGRectNull;
}

NSTimeInterval RDShowCursor(CGWindowID window, CGPoint globalPoint, NSString *botName) {
    BOOL continuing = panel.visible && owner == window && [((RDCursorView *)panel.contentView).name isEqual:botName];
    CGPoint from = destination;
    [motion invalidate];
    [watch invalidate];
    CGRect frame = targetFrame(window, CGRectNull);
    CGRect marker = markerAt(frame, globalPoint);
    if (!CGRectContainsPoint(frame, globalPoint) || !CGRectEqualToRect(frame, targetFrame(window, marker))) {
        RDHideCursor();
        return 0;
    }
    CGFloat dx = globalPoint.x - from.x, dy = globalPoint.y - from.y;
    CGRect path = CGRectUnion(marker, markerAt(frame, from));
    BOOL glide = continuing && CGRectEqualToRect(frame, ownerFrame) && hypot(dx, dy) > 2 && !NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion &&
                 CGRectContainsRect(frame, path) && CGRectEqualToRect(frame, targetFrame(window, path));
    NSRect rect = marker;
    rect.origin.y = CGDisplayBounds(CGMainDisplayID()).size.height - CGRectGetMaxY(marker);
    if (!panel) {
        panel = [[RDCursorPanel alloc]
            initWithContentRect:rect
                      styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                        backing:NSBackingStoreBuffered
                          defer:NO];
        panel.level = NSNormalWindowLevel;
        panel.floatingPanel = NO;
        panel.ignoresMouseEvents = YES;
        panel.hidesOnDeactivate = NO;
        panel.opaque = NO;
        panel.hasShadow = NO;
        panel.backgroundColor = NSColor.clearColor;
        panel.excludedFromWindowsMenu = YES;
        panel.animationBehavior = NSWindowAnimationBehaviorNone;
        panel.collectionBehavior =
            NSWindowCollectionBehaviorTransient | NSWindowCollectionBehaviorIgnoresCycle;
        panel.contentView =
            [[RDCursorView alloc] initWithFrame:NSMakeRect(0, 0, rect.size.width, rect.size.height)];
    }
    RDCursorView *view = (RDCursorView *)panel.contentView;
    ownerFrame = frame;
    owner = window;
    destination = globalPoint;
    view.pulse = 0;
    view.name = botName.length ? botName : @"Bot";
    view.needsDisplay = YES;
    NSTimeInterval duration = glide ? MIN(0.22, 0.09 + hypot(dx, dy) / 1800) : 0;
    if (glide) {
        animate(duration, ^(CGFloat t) {
            CGFloat remaining = 1 - t * t * (3 - 2 * t);
            placeCursor(CGPointMake(globalPoint.x - dx * remaining, globalPoint.y - dy * remaining));
        });
    } else {
        placeCursor(globalPoint);
    }
    [panel orderWindow:NSWindowAbove relativeTo:window];

    NSTimeInterval deadline = NSProcessInfo.processInfo.systemUptime + 2;
    watch = [NSTimer timerWithTimeInterval:0.1
                                   repeats:YES
                                     block:^(__unused NSTimer *timer) {
                                         if (NSProcessInfo.processInfo.systemUptime >= deadline ||
                                             !CGRectEqualToRect(frame, targetFrame(window, marker)))
                                             RDHideCursor();
                                     }];
    [NSRunLoop.mainRunLoop addTimer:watch forMode:NSRunLoopCommonModes];
    return duration;
}
