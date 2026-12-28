#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

/// One pass through a 30 fps editor proxy. Read on a single background thread.
@interface RDReader : NSObject
- (nullable instancetype)initWithURL:(NSURL *)url frame:(uint64_t)frame;
- (nullable CVPixelBufferRef)nextFrame CF_RETURNS_RETAINED;
/// May be called from another thread, including during seek preroll.
- (void)cancel;
@end

NS_ASSUME_NONNULL_END
