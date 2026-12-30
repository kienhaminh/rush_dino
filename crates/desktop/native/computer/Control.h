#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>

typedef BOOL (^RDInterrupted)(void);
static const int64_t RDInputTag = 0x524443554143;
static inline NSDictionary *RDFailure(NSString *why) { return @{@"error":why}; }
NSDictionary *RDPerform(NSDictionary *args, RDInterrupted interrupted);
