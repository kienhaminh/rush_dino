#import "Control.h"

// Realtime AX presses remain bound to the background PID when the operator
// switches between other applications. Never follow focus to the target.
static inline BOOL RDBackgroundFocusSafe(pid_t initial, pid_t current, pid_t target, BOOL realtime) {
    return initial > 0 && current > 0 && target > 0 && initial != target &&
           current != target && (realtime || current == initial);
}

NSDictionary *RDBackground(NSDictionary *args, RDInterrupted interrupted) API_AVAILABLE(macos(14.0));
void RDClearBackground(void);
