#import <Foundation/Foundation.h>

// Public SPUStandardUpdaterController selectors. Keep the controller alive
// for the application lifetime, including between scheduled checks.
@protocol SkiffUpdaterController
- (instancetype)initWithStartingUpdater:(BOOL)start
                        updaterDelegate:(id)delegate
                     userDriverDelegate:(id)driver;
- (void)checkForUpdates:(id)sender;
@end

static id<SkiffUpdaterController> controller;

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
    controller = [(id<SkiffUpdaterController>)[updater alloc] initWithStartingUpdater:YES
                                                                   updaterDelegate:nil
                                                                userDriverDelegate:nil];
}

void skiff_check_for_updates(void) {
    [controller checkForUpdates:nil];
}
