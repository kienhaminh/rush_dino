#import <AppKit/AppKit.h>

// Main queue only. Coordinates are global Quartz points, with y increasing down.
NSTimeInterval RDShowCursor(CGWindowID window, CGPoint globalPoint, NSString *botName);
void RDConfirmClick(CGWindowID window);
void RDHideCursor(void);
