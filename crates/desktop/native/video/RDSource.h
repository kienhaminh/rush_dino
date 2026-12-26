#pragma once

#include <CoreVideo/CoreVideo.h>
#include <stdbool.h>
#include <stdint.h>

typedef struct {
    double start, speed, duration;
    double exposure, saturation, contrast;
    uint32_t width, height, fill;
    uint64_t cache_key; // Local file revision, or zero to disable decoder reuse.
} RDSourceSpec;

// Prepare the GPU path once on the background media initialization queue.
void rd_source_warm(void);

// Times in seconds. All frame indices are relative to the edited clip at 30 fps.
void *rd_source_new(const char *path, const RDSourceSpec *spec, uint64_t frame);
// Register stills in layer order before decoding. The end frame is exclusive.
bool rd_source_overlay(void *ptr, const char *path, uint64_t first, uint64_t end);
CVPixelBufferRef rd_source_next(void *ptr) CF_RETURNS_RETAINED;
// Only cancellation may race the reader. Drop after both threads finish.
void rd_source_cancel(void *ptr);
void rd_source_drop(void *ptr);
