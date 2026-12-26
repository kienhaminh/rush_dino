#import "RDVideoView.h"
#import "RDReader.h"
#import "RDSource.h"
#import <AVFoundation/AVFoundation.h>
#import <VideoToolbox/VideoToolbox.h>
#include <pthread.h>

// Load the media services once when a video project is visible in a folder.
// No files are opened, no samples are played and neither session stays alive.
void rd_video_warm(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            @autoreleasepool {
                CMVideoFormatDescriptionRef format = NULL;
                if (!CMVideoFormatDescriptionCreate(NULL, kCMVideoCodecType_H264, 640, 360,
                                                    NULL, &format)) {
                    VTDecompressionSessionRef decoder = NULL;
                    if (!VTDecompressionSessionCreate(NULL, format, NULL, NULL, NULL, &decoder)) {
                        VTDecompressionSessionInvalidate(decoder);
                        CFRelease(decoder);
                    }
                    CFRelease(format);
                }
                if (@available(macOS 11.3, *)) {
                    AVSampleBufferRenderSynchronizer *clock = [AVSampleBufferRenderSynchronizer new];
                    [clock addRenderer:[AVSampleBufferAudioRenderer new]];
                }
                rd_source_warm();
            }
        });
    });
}

void rd_video_priority(bool presenting) {
    pthread_set_qos_class_self_np(presenting ? QOS_CLASS_USER_INTERACTIVE : QOS_CLASS_USER_INITIATED, 0);
}

void *rd_view_new(void) {
    return (__bridge_retained void *)[[RDVideoView alloc] init];
}

void rd_view_drop(void *ptr) {
    if ([NSThread isMainThread]) {
        (void)(__bridge_transfer RDVideoView *)ptr;
    } else {
        dispatch_async(dispatch_get_main_queue(), ^{ (void)(__bridge_transfer RDVideoView *)ptr; });
    }
}

bool rd_present(void *ptr, CVPixelBufferRef picture, double hostTime, bool restart) {
    @autoreleasepool {
        return [(__bridge RDVideoView *)ptr enqueue:picture at:hostTime restart:restart];
    }
}

void *rd_reader_new(const char *path, uint64_t frame) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        return (__bridge_retained void *)[[RDReader alloc] initWithURL:url frame:frame];
    }
}

CF_RETURNS_RETAINED CVPixelBufferRef rd_next(void *ptr) {
    @autoreleasepool {
        return [(__bridge RDReader *)ptr nextFrame];
    }
}

void rd_reader_cancel(void *ptr) {
    [(__bridge RDReader *)ptr cancel];
}

void rd_reader_drop(void *ptr) {
    @autoreleasepool {
        (void)(__bridge_transfer RDReader *)ptr;
    }
}

void rd_frame_drop(CVPixelBufferRef picture) {
    CVPixelBufferRelease(picture);
}

// Only a still (including pause) needs a tightly packed GPUI image.
bool rd_copy(CVPixelBufferRef picture, uint32_t width, uint32_t height, uint8_t *out) {
    if (CVPixelBufferGetWidth(picture) != width || CVPixelBufferGetHeight(picture) != height ||
        CVPixelBufferGetPixelFormatType(picture) != kCVPixelFormatType_32BGRA ||
        CVPixelBufferLockBaseAddress(picture, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess)
        return false;
    const uint8_t *src = CVPixelBufferGetBaseAddress(picture);
    size_t stride = CVPixelBufferGetBytesPerRow(picture);
    for (size_t y = 0; y < height; y++)
        memcpy(out + y * width * 4, src + y * stride, width * 4);
    CVPixelBufferUnlockBaseAddress(picture, kCVPixelBufferLock_ReadOnly);
    return true;
}

bool rd_light(CVPixelBufferRef picture, uint8_t *out) {
    if (CVPixelBufferGetPixelFormatType(picture) != kCVPixelFormatType_32BGRA ||
        CVPixelBufferLockBaseAddress(picture, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess)
        return false;
    const uint8_t *src = CVPixelBufferGetBaseAddress(picture);
    size_t stride = CVPixelBufferGetBytesPerRow(picture);
    size_t width = CVPixelBufferGetWidth(picture), height = CVPixelBufferGetHeight(picture);
    for (size_t y = 0; y < 24; y++) {
        const uint8_t *row = src + (2 * y + 1) * height / 48 * stride;
        for (size_t x = 0; x < 24; x++)
            memcpy(out + (y * 24 + x) * 4, row + (2 * x + 1) * width / 48 * 4, 4);
    }
    CVPixelBufferUnlockBaseAddress(picture, kCVPixelBufferLock_ReadOnly);
    return true;
}
