#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>

// Same layout as gpui::Rgba and Layout in timeline/head.rs.
typedef struct { float r, g, b, a; } RDColor;
typedef struct {
    double x, y, width, height, top;
    double from, to, start, duration;
    RDColor accent, surface;
} RDHeadLayout;

static NSColor *color(RDColor c) {
    return [NSColor colorWithSRGBRed:c.r green:c.g blue:c.b alpha:c.a];
}

// NativeView replaces the pixels behind it and blocks mouse events. A sublayer
// leaves GPUI's timeline intact, including its drag and scroll hit testing.
@interface RDPlayhead : NSObject {
    CALayer *_clip;
    CALayer *_line;
    CAShapeLayer *_cap;
    RDHeadLayout _last;
    BOOL _trace;
}
- (instancetype)initWithRoot:(CALayer *)root;
- (void)show:(RDHeadLayout)p;
- (void)detach;
@end

@implementation RDPlayhead
- (instancetype)initWithRoot:(CALayer *)root {
    self = [super init];
    if (!self || !root) return nil;
    _clip = [CALayer layer];
    _clip.masksToBounds = YES;
    _clip.geometryFlipped = !root.geometryFlipped;
    _line = [CALayer layer];
    _line.anchorPoint = CGPointMake(0.5, 0);
    _cap = [CAShapeLayer layer];
    // Match the 12 by 14 grip with its one-point inner border.
    CGMutablePathRef path = CGPathCreateMutable();
    CGPathMoveToPoint(path, NULL, 6, 0.5);
    CGPathAddArcToPoint(path, NULL, 11.5, 0.5, 11.5, 8, 2.5);
    CGPathAddArcToPoint(path, NULL, 11.5, 13.5, 6, 13.5, 5.5);
    CGPathAddArcToPoint(path, NULL, 0.5, 13.5, 0.5, 8, 5.5);
    CGPathAddArcToPoint(path, NULL, 0.5, 0.5, 6, 0.5, 2.5);
    CGPathCloseSubpath(path);
    _cap.path = path;
    CGPathRelease(path);
    _cap.frame = CGRectMake(-5, 0, 12, 14);
    [_line addSublayer:_cap];
    [_clip addSublayer:_line];
    [root addSublayer:_clip];
#ifndef NDEBUG
    _trace = getenv("RUSHDINO_VIDEO_TRACE") != NULL;
#endif
    return self;
}

- (void)show:(RDHeadLayout)p {
    CALayer *root = _clip.superlayer;
    double y = root.geometryFlipped ? p.y : CGRectGetHeight(root.bounds) - p.y - p.height;
    CGRect frame = CGRectMake(p.x, y, p.width, p.height);
    BOOL unchanged = !memcmp(&_last, &p, sizeof(p));
    if (_trace && unchanged) {
        CALayer *shown = _line.presentationLayer;
        if (shown) {
            double now = CACurrentMediaTime();
            double t = fmin(1, fmax(0, (now - p.start) / p.duration));
            fprintf(stderr, "video.head %.6f %.3f %.3f\n", now, shown.position.x,
                    p.from + (p.to - p.from) * t);
        }
    }
    if (unchanged && CGRectEqualToRect(_clip.frame, frame) &&
        _cap.contentsScale == root.contentsScale) return;

    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    _clip.frame = frame;
    _line.bounds = CGRectMake(0, 0, 2, p.height - p.top);
    _line.position = CGPointMake(p.to, p.top);
    _cap.contentsScale = root.contentsScale;
    _cap.fillColor = _line.backgroundColor = color(p.accent).CGColor;
    _cap.strokeColor = color(p.surface).CGColor;
    // Keep the original host-time origin across late paints, zoom and scroll.
    CABasicAnimation *move = [CABasicAnimation animationWithKeyPath:@"position.x"];
    move.fromValue = @(p.from);
    move.toValue = @(p.to);
    move.beginTime = [_line convertTime:p.start fromLayer:nil];
    move.duration = p.duration;
    move.fillMode = kCAFillModeBackwards;
    move.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionLinear];
    [_line addAnimation:move forKey:@"play"];
    [CATransaction commit];
    _last = p;
}

- (void)detach {
    [_clip removeFromSuperlayer];
}
@end

void *rd_playhead_new(void *view) {
    return (__bridge_retained void *)[[RDPlayhead alloc] initWithRoot:((__bridge NSView *)view).layer];
}

void rd_playhead_show(void *head, const RDHeadLayout *layout) {
    [(__bridge RDPlayhead *)head show:*layout];
}

void rd_playhead_drop(void *head) {
    [(__bridge_transfer RDPlayhead *)head detach];
}
