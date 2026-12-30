#import "Control.h"

// Batch calls run serially on a worker. The main queue can stop a batch at any time.
NSDictionary *RDPrime(NSDictionary *args, RDInterrupted interrupted) API_AVAILABLE(macos(14.0));
NSDictionary *RDObserve(NSDictionary *args, RDInterrupted interrupted) API_AVAILABLE(macos(14.0));
void RDStopStream(void);
NSDictionary *RDFrame(CGDirectDisplayID target, CGRect rect, CGImageRef image);

void RDPrimeWindow(NSDictionary *entry) API_AVAILABLE(macos(14.0));
void RDWindowChrome(NSDictionary *entry, NSArray<NSValue *> *buttons) API_AVAILABLE(macos(14.0));

typedef NS_ENUM(NSUInteger, RDWindowObservation) {
    RDWindowRead, RDWindowWatch, RDWindowAfterAction, RDWindowRealtimePress,
    RDWindowInSequence, RDWindowEndSequence, RDWindowEndIfChanged
};

// A live observation authorizes one mutation of the same background window.
NSDictionary *RDWindowObserve(NSDictionary *entry, RDWindowObservation mode, RDInterrupted interrupted)
    API_AVAILABLE(macos(14.0));
BOOL RDConsumeWindowFrame(NSDictionary *entry, NSString *frameID) API_AVAILABLE(macos(14.0));
BOOL RDWindowFrameCurrent(NSDictionary *entry, NSString *frameID) API_AVAILABLE(macos(14.0));
// Only a visual change on the same uninterrupted stream permits a refresh.
BOOL RDWindowFrameChanged(NSDictionary *entry, NSString *frameID) API_AVAILABLE(macos(14.0));
void RDSelectWindow(NSNumber *windowID) API_AVAILABLE(macos(14.0));
