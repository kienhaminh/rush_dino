#import "Elements.h"
#import <Carbon/Carbon.h>
static NSString *window=@"win", *focus=@"button", *name=@"ok";
static BOOL secure;
static int presses;
static AXError attr(AXUIElementRef element, CFStringRef key, CFTypeRef *out) {
    id item=(__bridge id)element;
    id val=@"";
    assert(!CFEqual(key,kAXValueAttribute));
    if(CFEqual(key,kAXFocusedWindowAttribute)||CFEqual(key,kAXWindowAttribute)) val=window;
    if(CFEqual(key,kAXFocusedUIElementAttribute)) val=focus;
    if(CFEqual(key,kAXRoleAttribute)) val=[item isEqual:window]?@"AXWindow":@"AXButton";
    if(CFEqual(key,kAXRoleAttribute)&&[item isEqual:@"field"]) val=@"AXTextField";
    if(CFEqual(key,kAXSubroleAttribute)&&[item isEqual:@"busy"]) return kAXErrorCannotComplete;
    if(CFEqual(key,kAXSubroleAttribute)&&[item isEqual:@"password"]) val=@"AXSecureTextField";
    if(CFEqual(key,kAXEnabledAttribute)) val=@YES;
    if(CFEqual(key,kAXTitleAttribute)){ assert(![item isEqual:@"password"]); val=name; }
    *out=CFBridgingRetain(val); return 0;
}
#define IsSecureEventInputEnabled() secure
#define AXUIElementGetTypeID() CFStringGetTypeID()
static AXError mockTimeout(__unused AXUIElementRef ref, __unused float timeout) { return kAXErrorSuccess; }
#define AXUIElementSetMessagingTimeout mockTimeout
#define AXUIElementGetPid(x,y) (*(y)=42, kAXErrorSuccess)
#define AXUIElementCreateApplication(x) CFBridgingRetain(@"app")
static CFIndex childCount;
static AXError countError;
#define AXUIElementGetAttributeValueCount(a,b,c) (*(c)=childCount,countError)
#define AXUIElementCopyAttributeValue attr
#define AXUIElementCopyAttributeValues(a,b,c,d,e) (*(e)=(CFArrayRef)CFBridgingRetain((@[@"button",@"password"])),0)
#define AXUIElementCopyActionNames(a,b) ((void)(a),*(b)=(CFArrayRef)CFBridgingRetain(@[@"AXPress"]))
#define AXUIElementPerformAction(a,b) (presses++,0)
// Stand in for NSWorkspace and AX. No call touches a real app.
@interface FakeWorkspace : NSObject
+ (instancetype)sharedWorkspace;
- (instancetype)frontmostApplication;
- (pid_t)processIdentifier;
@end
@implementation FakeWorkspace
+ (instancetype)sharedWorkspace { return [self new]; }
- (instancetype)frontmostApplication { return self; }
- (pid_t)processIdentifier { return 42; }
@end
#define NSWorkspace FakeWorkspace
#import "Elements.m"

static NSDictionary *request(void) {
    NSDictionary *tree=RDElements(@{@"action":@"tree"},^BOOL{return NO;});
    assert([tree[@"elements"] count]==2);
    return @{@"action":@"press",@"label":tree[@"elements"][1][@"label"],@"element_id":tree[@"elements"][1][@"element_id"]};
}
int main(void){ @autoreleasepool {
    RDInterrupted go=^BOOL{return NO;};
    AXUIElementRef button=element(focus);
    assert(childrenReadComplete(button,kAXErrorIllegalArgument));
    childCount=1; assert(!childrenReadComplete(button,kAXErrorIllegalArgument));
    childCount=0; countError=kAXErrorCannotComplete;
    assert(!childrenReadComplete(button,kAXErrorIllegalArgument));
    countError=kAXErrorSuccess;
    assert(!childrenReadComplete(button,kAXErrorCannotComplete));
    NSString *first=RDWindowIdentity();
    assert(RDFocusedInputSafe());
    NSDictionary *input = RDFocusedInput();
    focus=@"password"; assert(!RDFocusedInputSafe());
    focus=@"busy"; assert(!RDFocusedInputSafe());
    focus=@"field"; assert(![input isEqual:RDFocusedInput()]);
    assert([metadata(element(focus))[@"title"] isEqual:@""]);
    secure=YES; assert(!RDFocusedInputSafe()); secure=NO;
    focus=@"button"; assert([input isEqual:RDFocusedInput()]);
    assert([first isEqual:RDWindowIdentity()]);
    NSDictionary *args=request();
    assert(RDElements(args,go)[@"ok"]);
    assert(RDElements(args,go)[@"error"]);
    args=request(); focus=@"new"; assert(RDElements(args,go)[@"error"]);
    args=request(); window=@"other"; assert(RDElements(args,go)[@"error"]);
    assert(![first isEqual:RDWindowIdentity()]);
    args=request(); name=@"cancel"; assert(RDElements(args,go)[@"error"]);
    args=request(); RDClearElements(); assert(RDElements(args,go)[@"error"]);
    args=request(); secure=YES; assert(RDElements(args,go)[@"error"]); secure=NO;
    assert(RDElements(args,go)[@"error"]);
    args=request(); request(); assert(RDElements(args,go)[@"error"]);
    NSMutableDictionary *bad=request().mutableCopy; bad[@"label"]=@"wrong"; assert(RDElements(bad,go)[@"error"]);
    bad=request().mutableCopy; [bad removeObjectForKey:@"label"]; assert(RDElements(bad,go)[@"error"]);
    name=@""; assert(!RDElements(@{@"action":@"tree"},go)[@"elements"][1][@"element_id"]);
    assert(presses==1);
    puts("Simulated AX checks passed");
}}
