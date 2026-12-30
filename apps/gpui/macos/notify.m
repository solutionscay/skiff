#import <Foundation/Foundation.h>
#import <UserNotifications/UserNotifications.h>
#import <dispatch/dispatch.h>

typedef void (*SkiffNotifyClick)(uint64_t token);
static SkiffNotifyClick onClick;

// The main queue owns the live requests, including those waiting for permission.
// A replacement shares the identifier, but never the click token or thread UUID.
static NSMutableDictionary<NSString *, UNNotificationRequest *> *live;
static UNUserNotificationCenter *center;
static BOOL asking;
static BOOL answered;

static void removeRequest(NSString *key) {
    [center removePendingNotificationRequestsWithIdentifiers:@[key]];
    [center removeDeliveredNotificationsWithIdentifiers:@[key]];
}

static void clicked(NSString *key, NSString *thread) {
    if (!key || !thread) return;
    dispatch_async(dispatch_get_main_queue(), ^{
        UNNotificationContent *content = live[key].content;
        if (onClick && [content.threadIdentifier isEqualToString:thread]) {
            onClick([content.userInfo[@"token"] unsignedLongLongValue]);
        }
    });
}

// Tauri's desktop plugin uses the older center outside an app bundle or
// when the system rejects a request. Keep that fallback separate from UN.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
@interface SkiffNotifyDelegate : NSObject <UNUserNotificationCenterDelegate, NSUserNotificationCenterDelegate>
@end

@implementation SkiffNotifyDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)sender
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))done {
    done(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList |
         UNNotificationPresentationOptionSound);
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)sender
 didReceiveNotificationResponse:(UNNotificationResponse *)response
          withCompletionHandler:(void (^)(void))done {
    if ([response.actionIdentifier isEqualToString:UNNotificationDefaultActionIdentifier]) {
        UNNotificationRequest *request = response.notification.request;
        clicked(request.identifier, request.content.threadIdentifier);
    }
    done();
}

- (BOOL)userNotificationCenter:(NSUserNotificationCenter *)sender
     shouldPresentNotification:(NSUserNotification *)notification {
    return YES;
}

- (void)userNotificationCenter:(NSUserNotificationCenter *)sender
       didActivateNotification:(NSUserNotification *)notification {
    if (notification.activationType == NSUserNotificationActivationTypeContentsClicked) {
        clicked(notification.identifier, notification.userInfo[@"thread"]);
    }
}
@end

// Both centers hold weak references.
static SkiffNotifyDelegate *delegate;
static NSUserNotificationCenter *fallback;

static void deliverFallback(UNNotificationRequest *request) {
    if (!fallback) {
        fallback = NSUserNotificationCenter.defaultUserNotificationCenter;
        fallback.delegate = delegate;
    }
    NSUserNotification *note = [NSUserNotification new];
    note.identifier = request.identifier;
    note.title = request.content.userInfo[@"fallbackTitle"];
    note.informativeText = request.content.body;
    note.soundName = NSUserNotificationDefaultSoundName;
    note.userInfo = @{@"thread": request.content.threadIdentifier};
    [fallback deliverNotification:note];
}

static void removeFallback(NSString *key) {
    for (NSUserNotification *note in fallback.deliveredNotifications) {
        if ([note.identifier isEqualToString:key]) {
            [fallback removeDeliveredNotification:note];
        }
    }
}
#pragma clang diagnostic pop

void skiff_notify_install(SkiffNotifyClick callback) {
    if (delegate) return;
    onClick = callback;
    delegate = [SkiffNotifyDelegate new];
    live = [NSMutableDictionary new];
    // Asking for the modern center from a bare executable can terminate it.
    NSBundle *app = NSBundle.mainBundle;
    if (app.bundleIdentifier.length && [app.bundlePath hasSuffix:@".app"]) {
        center = UNUserNotificationCenter.currentNotificationCenter;
        center.delegate = delegate;
    }
}

static void deliver(UNNotificationRequest *request) {
    [center addNotificationRequest:request withCompletionHandler:^(NSError *error) {
        dispatch_async(dispatch_get_main_queue(), ^{
            UNNotificationRequest *current = live[request.identifier];
            // A pane can take the keys while the center is adding the request.
            if (!current) {
                removeRequest(request.identifier);
            } else if (current == request && error) {
                NSLog(@"Skiff notification: %@", error.localizedDescription);
                if (![error.domain isEqualToString:UNErrorDomain] ||
                    error.code != UNErrorCodeNotificationsNotAllowed) {
                    deliverFallback(request);
                }
            }
        });
    }];
}

void skiff_notify_show(const char *identifier, uint64_t token, const char *title,
                       const char *subtitle, const char *body, const char *fallbackTitle) {
    NSString *key = @(identifier);
    UNMutableNotificationContent *content = [UNMutableNotificationContent new];
    content.title = @(title);
    content.subtitle = @(subtitle);
    content.body = @(body);
    content.sound = UNNotificationSound.defaultSound;
    content.threadIdentifier = NSUUID.UUID.UUIDString;
    content.userInfo = @{@"token": @(token), @"fallbackTitle": @(fallbackTitle)};
    UNNotificationRequest *request = [UNNotificationRequest requestWithIdentifier:key
                                                                         content:content
                                                                         trigger:nil];
    live[key] = request;
    if (!center) {
        deliverFallback(request);
    } else if (answered) {
        deliver(request);
    } else if (!asking) {
        asking = YES;
        [center requestAuthorizationWithOptions:UNAuthorizationOptionAlert | UNAuthorizationOptionSound
                              completionHandler:^(BOOL granted, NSError *error) {
            dispatch_async(dispatch_get_main_queue(), ^{
                answered = YES;
                if (!granted) {
                    NSLog(@"Skiff notification permission not given");
                    return;
                }
                for (UNNotificationRequest *pending in live.allValues) {
                    deliver(pending);
                }
            });
        }];
    }
}

void skiff_notify_remove(const char *identifier, uint64_t token) {
    NSString *key = @(identifier);
    if ([live[key].content.userInfo[@"token"] unsignedLongLongValue] != token) return;
    [live removeObjectForKey:key];
    removeRequest(key);
    removeFallback(key);
}
