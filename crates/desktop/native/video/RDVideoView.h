#import <AppKit/AppKit.h>
#import <CoreVideo/CoreVideo.h>

/// Create and attach the layer on the main thread. Only enqueue from the
/// serialized playback worker. The system owns presentation after that.
@interface RDVideoView : NSView
- (BOOL)enqueue:(CVPixelBufferRef)buffer at:(double)hostTime restart:(BOOL)restart;
@end
