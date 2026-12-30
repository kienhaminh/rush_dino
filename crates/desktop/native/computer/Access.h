#import "Control.h"

static inline AXUIElementRef element(id object) {
    if (!object || CFGetTypeID((__bridge CFTypeRef)object) != AXUIElementGetTypeID()) return NULL;
    AXUIElementRef ref = (__bridge AXUIElementRef)object;
    return AXUIElementSetMessagingTimeout(ref, 0.15) == kAXErrorSuccess ? ref : NULL;
}

static inline id readAttribute(AXUIElementRef ref, CFStringRef key) {
    CFTypeRef value = NULL;
    if (ref) AXUIElementCopyAttributeValue(ref, key, &value);
    return CFBridgingRelease(value);
}

// AppKit can reject a range starting at zero on an empty AXChildren array.
// Accept this only when a separate count confirms the element is a leaf.
static inline BOOL childrenReadComplete(AXUIElementRef ref, AXError status) {
    if (status == kAXErrorSuccess || status == kAXErrorAttributeUnsupported || status == kAXErrorNoValue)
        return YES;
    CFIndex count = -1;
    return status == kAXErrorIllegalArgument && ref &&
           AXUIElementGetAttributeValueCount(ref, kAXChildrenAttribute, &count) == kAXErrorSuccess && count == 0;
}

static inline pid_t frontPID(void) {
    __block pid_t pid;
    void (^readPID)(void) = ^{
        pid = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    };
    if (NSThread.isMainThread) readPID();
    else dispatch_sync(dispatch_get_main_queue(), readPID);
    return pid;
}

static inline BOOL belongsTo(AXUIElementRef ref, pid_t expected) {
    pid_t pid;
    return ref && AXUIElementGetPid(ref, &pid) == kAXErrorSuccess && pid == expected;
}

static inline NSString *label(id value) {
    if (![value isKindOfClass:NSString.class]) return @"";
    NSString *text = value;
    if (text.length <= 96) return text;
    NSUInteger end = CFStringIsSurrogateHighCharacter([text characterAtIndex:95]) ? 95 : 96;
    return [[text substringToIndex:end] stringByAppendingString:@" …"];
}

// No AXValue, selection, help text, URLs or editable field contents. Omit
// protected subtrees altogether, including when the subrole lookup times out.
static inline NSDictionary *metadata(AXUIElementRef ref) {
    if (!ref) return nil;
    NSString *role = label(readAttribute(ref, kAXRoleAttribute));
    CFTypeRef raw = NULL;
    AXError error = AXUIElementCopyAttributeValue(ref, kAXSubroleAttribute, &raw);
    NSString *subrole = label(CFBridgingRelease(raw));
    if (error != kAXErrorSuccess && error != kAXErrorAttributeUnsupported && error != kAXErrorNoValue) return nil;
    if (!role.length || [role containsString:@"Secure"] || [subrole containsString:@"Secure"]) return nil;
    BOOL field = [role isEqual:@"AXTextField"] || [role isEqual:@"AXTextArea"] || [role isEqual:@"AXComboBox"];
    return @{@"role":role, @"subrole":subrole,
             @"title":field ? @"" : label(readAttribute(ref, kAXTitleAttribute)),
             @"description":field ? @"" : label(readAttribute(ref, kAXDescriptionAttribute))};
}

static inline NSDictionary *describe(AXUIElementRef ref, NSDictionary *front) {
    if (!belongsTo(ref, [front[@"pid"] intValue])) return nil;
    if (!CFEqual(ref, (__bridge CFTypeRef)front[@"window"]) &&
        ![readAttribute(ref, kAXWindowAttribute) isEqual:front[@"window"]]) return nil;
    NSMutableDictionary *info = metadata(ref).mutableCopy;
    if (info) info[@"enabled"] = @([readAttribute(ref, kAXEnabledAttribute) isEqual:@YES]);
    return info;
}

static inline NSString *pressLabel(NSDictionary *info) {
    NSString *value = [info[@"title"] length] ? info[@"title"] : info[@"description"];
    if ([value hasSuffix:@" …"] || ![value stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length ||
        [value lengthOfBytesUsingEncoding:NSUTF8StringEncoding] > 256 ||
        [value rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location != NSNotFound) return nil;
    return value;
}

static inline BOOL canPress(AXUIElementRef ref, NSDictionary *info) {
    if (![info[@"enabled"] boolValue] || [info[@"title"] length] > 96 || [info[@"description"] length] > 96) return NO;
    CFArrayRef names = NULL;
    AXUIElementCopyActionNames(ref, &names);
    NSArray *actions = CFBridgingRelease(names);
    return [actions containsObject:(__bridge NSString *)kAXPressAction];
}
