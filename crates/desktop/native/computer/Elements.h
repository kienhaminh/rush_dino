#import "Control.h"

NSDictionary *RDElements(NSDictionary *args, RDInterrupted interrupted);
void RDClearElements(void);
NSString *RDWindowIdentity(void);
BOOL RDTargetInWindow(CGPoint point, NSString *window);
BOOL RDFocusedInputSafe(void);
NSDictionary *RDFocusedInput(void);
