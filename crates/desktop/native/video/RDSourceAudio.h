#pragma once

#include <stdbool.h>
#include <stdint.h>

// One serial owner per clip. Times are edited seconds except for the source
// trim (original media seconds) and hostStartTime (CACurrentMediaTime).
void *rd_source_audio_new(const char *path, double sourceStartSeconds, double speed,
                          double clipDurationSeconds, double volume, double fadeSeconds,
                          uint64_t openingKey);
bool rd_source_audio_prepare(void *ptr, double clipPositionSeconds);
bool rd_source_audio_play(void *ptr, double clipPositionSeconds, double hostStartTime);
// A later decoder or renderer error can occur while servicing a play request.
bool rd_source_audio_failed(void *ptr);
void rd_source_audio_pause(void *ptr);
void rd_source_audio_drop(void *ptr, bool keepOpening);
