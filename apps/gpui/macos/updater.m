#import <Foundation/Foundation.h>

// Public Sparkle 2.8.1 selectors and SPUUserUpdateChoice values. The framework
// lives in the signed app only. Local builds do not need the SDK.
@protocol SkiffUpdater
@property(nonatomic) BOOL automaticallyChecksForUpdates;
@property(nonatomic) BOOL automaticallyDownloadsUpdates;
@property(nonatomic, readonly) BOOL sessionInProgress;
- (instancetype)initWithHostBundle:(NSBundle *)host applicationBundle:(NSBundle *)app
                        userDriver:(id)driver delegate:(id)delegate;
- (BOOL)startUpdater:(NSError **)error;
- (void)checkForUpdatesInBackground;
@end

@protocol SkiffPermission
- (instancetype)initWithAutomaticUpdateChecks:(BOOL)checks sendSystemProfile:(BOOL)profile;
@end

@protocol SkiffItem
@property(nonatomic, readonly) NSString *displayVersionString;
- (BOOL)isInformationOnlyUpdate;
@end

enum { Install = 1, Dismiss = 2, NoUpdateError = 1001 };
typedef void (^Choice)(NSInteger);

// SPUUserDriver and SPUUpdaterDelegate run on the AppKit thread. Only a
// request from Help or the badge can open Skiff's confirmation.
@interface SkiffUpdateDriver : NSObject
@property(nonatomic) BOOL available;
@property(nonatomic) BOOL requested;
@property(nonatomic) BOOL installing;
@property(nonatomic) BOOL failed;
@property(nonatomic, copy) NSString *version;
@property(nonatomic, copy) Choice choose;
@property(nonatomic, copy) void (^relaunch)(void);
@end

@implementation SkiffUpdateDriver
- (void)showUpdateFoundWithAppcastItem:(id<SkiffItem>)item state:(id)state reply:(Choice)reply {
    self.available = !item.isInformationOnlyUpdate;
    if (!self.requested || !self.available) {
        // Release the scheduled session so the next hourly check can run.
        reply(Dismiss);
        return;
    }
    self.version = item.displayVersionString;
    self.choose = reply;
}

// With automatic downloads Sparkle may prepare installation without ever
// calling showUpdateFound. Keep its install-on-quit behavior and offer the
// same immediate relaunch from the badge.
- (BOOL)updater:(id)sender willInstallUpdateOnQuit:(id<SkiffItem>)item
                          immediateInstallationBlock:(void (^)(void))install {
    self.version = item.displayVersionString;
    self.available = YES;
    self.relaunch = install;
    return YES;
}

- (void)showReadyToInstallAndRelaunch:(Choice)reply {
    // The person already chose Install and relaunch before the download.
    reply(self.installing ? Install : Dismiss);
}

- (void)updater:(id)sender didFinishUpdateCycleForUpdateCheck:(NSInteger)check error:(NSError *)error {
    if (error) {
        self.available = NO;
        self.failed = error.code != NoUpdateError && (self.requested || self.installing);
    }
    self.installing = NO;
    self.choose = nil;
    self.relaunch = nil;
    self.version = nil;
}

// SUEnableAutomaticChecks supplies the initial setting. Never ask twice.
- (BOOL)updaterShouldPromptForPermissionToCheckForUpdates:(id)sender { return NO; }
- (void)showUpdatePermissionRequest:(id)request reply:(void (^)(id))reply {
    id response = [NSClassFromString(@"SUUpdatePermissionResponse") alloc];
    reply([response initWithAutomaticUpdateChecks:NO sendSystemProfile:NO]);
}
- (void)showUserInitiatedUpdateCheckWithCancellation:(void (^)(void))cancel { cancel(); }
- (void)showUpdateReleaseNotesWithDownloadData:(id)data {}
- (void)showUpdateReleaseNotesFailedToDownloadWithError:(NSError *)error {}
- (void)showUpdateNotFoundWithError:(NSError *)error acknowledgement:(void (^)(void))ack { ack(); }
- (void)showUpdaterError:(NSError *)error acknowledgement:(void (^)(void))ack { ack(); }
- (void)showDownloadInitiatedWithCancellation:(void (^)(void))cancel {}
- (void)showDownloadDidReceiveExpectedContentLength:(uint64_t)length {}
- (void)showDownloadDidReceiveDataOfLength:(uint64_t)length {}
- (void)showDownloadDidStartExtractingUpdate {}
- (void)showExtractionReceivedProgress:(double)progress {}
- (void)showInstallingUpdateWithApplicationTerminated:(BOOL)terminated
                         retryTerminatingApplication:(void (^)(void))retry {}
- (void)showUpdateInstalledAndRelaunched:(BOOL)relaunched acknowledgement:(void (^)(void))ack { ack(); }
- (void)dismissUpdateInstallation {}
@end

static id<SkiffUpdater> updater;
static SkiffUpdateDriver *driver;

_Bool skiff_update_available(void) {
    return driver.available && !driver.requested;
}

_Bool skiff_update_checking(void) {
    return driver.requested;
}

_Bool skiff_is_test_bundle(void) {
    return [NSBundle.mainBundle.bundleIdentifier isEqualToString:@"com.solutionscay.skiff.gpui.test"];
}

void skiff_start_updater(void) {
    NSBundle *app = NSBundle.mainBundle;
    if (updater || ![app.bundleIdentifier isEqualToString:@"com.solutionscay.skiff.gpui"]) {
        return;
    }
    NSURL *url = [app.privateFrameworksURL URLByAppendingPathComponent:@"Sparkle.framework"];
    Class cls = [[NSBundle bundleWithURL:url] classNamed:@"SPUUpdater"];
    driver = [SkiffUpdateDriver new];
    updater = [(id<SkiffUpdater>)[cls alloc] initWithHostBundle:app applicationBundle:app
                                                   userDriver:driver delegate:driver];
    NSError *error = nil;
    if (![updater startUpdater:&error]) {
        NSLog(@"Skiff could not start Sparkle: %@", error);
        updater = nil;
    }
}

_Bool skiff_check_for_updates(void) {
    if (!updater || driver.installing) return 0;
    if (driver.requested) return 1;
    driver.requested = YES;
    if (!updater.sessionInProgress && !driver.version) {
        [updater checkForUpdatesInBackground];
    }
    return 1;
}

// Return a pending result once. NULL means no change, "" means up to date.
const char *skiff_update_result(_Bool *failed) {
    *failed = driver.failed;
    if (driver.failed) {
        driver.failed = NO;
        driver.requested = NO;
        return NULL;
    }
    if (!driver.requested || (!driver.version && updater.sessionInProgress)) return NULL;
    driver.requested = NO;
    return driver.version ? driver.version.UTF8String : "";
}

void skiff_update_reply(_Bool install) {
    Choice choose = driver.choose;
    driver.choose = nil;
    if (install && (choose || driver.relaunch)) {
        driver.installing = YES;
        driver.available = NO;
        if (choose) choose(Install);
        else driver.relaunch();
    } else if (choose) {
        choose(Dismiss);
    }
}

// Sparkle persists both choices. Automatic downloads include installation
// when the application quits. Leave the bundle defaults alone on launch.
_Bool skiff_update_preferences(_Bool *checks, _Bool *downloads) {
    *checks = updater.automaticallyChecksForUpdates;
    *downloads = updater.automaticallyDownloadsUpdates;
    return updater != nil;
}

_Bool skiff_set_update_preference(_Bool checks, _Bool on) {
    if (!updater) return 0;
    if (checks) {
        updater.automaticallyChecksForUpdates = on;
        return updater.automaticallyChecksForUpdates == on;
    }
    updater.automaticallyDownloadsUpdates = on;
    return updater.automaticallyDownloadsUpdates == on;
}
