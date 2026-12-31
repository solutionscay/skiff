#import <Foundation/Foundation.h>

@protocol SkiffUpdater
@property(nonatomic) BOOL automaticallyChecksForUpdates;
@property(nonatomic) BOOL automaticallyDownloadsUpdates;
@end

// Public SPUStandardUpdaterController selectors. Keep the controller alive
// for the application lifetime, including between scheduled checks.
@protocol SkiffUpdaterController
@property(nonatomic, readonly) id<SkiffUpdater> updater;
- (instancetype)initWithStartingUpdater:(BOOL)start
                        updaterDelegate:(id)delegate
                     userDriverDelegate:(id)driver;
- (void)checkForUpdates:(id)sender;
@end

// Sparkle's gentle reminders leave presentation to the badge. The standard
// controller still owns the alert when the person asks for it.
@interface SkiffUpdateReminder : NSObject
@property(nonatomic) BOOL available;
@end

@implementation SkiffUpdateReminder
- (BOOL)supportsGentleScheduledUpdateReminders {
    return YES;
}

- (void)updater:(id)updater didFindValidUpdate:(id)item {
    // Includes updates Sparkle downloads silently for installation on quit.
    self.available = YES;
}

- (BOOL)standardUserDriverShouldHandleShowingScheduledUpdate:(id)item
                                        andInImmediateFocus:(BOOL)focus {
    return NO;
}

- (void)standardUserDriverWillHandleShowingUpdate:(BOOL)handledBySparkle
                                       forUpdate:(id)item
                                           state:(id)state {
    self.available = !handledBySparkle;
}

- (void)standardUserDriverDidReceiveUserAttentionForUpdate:(id)item {
    self.available = NO;
}

- (void)standardUserDriverWillFinishUpdateSession {
    self.available = NO;
}
@end

static id<SkiffUpdaterController> controller;
static SkiffUpdateReminder *reminder;

_Bool skiff_update_available(void) {
    return reminder.available;
}

_Bool skiff_is_test_bundle(void) {
    return [NSBundle.mainBundle.bundleIdentifier isEqualToString:@"com.solutionscay.skiff.gpui.test"];
}

void skiff_start_updater(void) {
    NSBundle *app = NSBundle.mainBundle;
    if (controller || ![app.bundleIdentifier isEqualToString:@"com.solutionscay.skiff.gpui"]) {
        return;
    }
    NSURL *url = [app.privateFrameworksURL URLByAppendingPathComponent:@"Sparkle.framework"];
    NSBundle *framework = [NSBundle bundleWithURL:url];
    Class updater = [framework classNamed:@"SPUStandardUpdaterController"];
    if (!updater) {
        NSLog(@"Skiff could not load Sparkle");
        return;
    }
    reminder = [SkiffUpdateReminder new];
    controller = [(id<SkiffUpdaterController>)[updater alloc] initWithStartingUpdater:YES
                                                                   updaterDelegate:reminder
                                                                userDriverDelegate:reminder];
}

void skiff_check_for_updates(void) {
    [controller checkForUpdates:nil];
}

// Sparkle persists both choices. Automatic downloads include installation
// when the application quits. Leave the bundle defaults alone on launch.
_Bool skiff_update_preferences(_Bool *checks, _Bool *downloads) {
    id<SkiffUpdater> updater = controller.updater;
    *checks = updater.automaticallyChecksForUpdates;
    *downloads = updater.automaticallyDownloadsUpdates;
    return updater != nil;
}

_Bool skiff_set_update_preference(_Bool checks, _Bool on) {
    id<SkiffUpdater> updater = controller.updater;
    if (!updater) return 0;
    if (checks) {
        updater.automaticallyChecksForUpdates = on;
        return updater.automaticallyChecksForUpdates == on;
    }
    updater.automaticallyDownloadsUpdates = on;
    return updater.automaticallyDownloadsUpdates == on;
}
