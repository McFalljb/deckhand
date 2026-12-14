// deckhand-core serve's few Cocoa calls (src/coremain/serve.odin): App Nap held off while output
// flows or a job runs (platform.activity), the Trash, and notifications while no window is
// attached (Deckhand Core's own banners). Never linked into src/core.
#import <Foundation/Foundation.h>
#import <UserNotifications/UserNotifications.h>
#include <stdint.h>
#include <string.h>

static id core_activity;

void dh_core_activity(int on) {
    if (on && !core_activity) {
        core_activity = [[NSProcessInfo processInfo] beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep reason:@"Deckhand Core: a job runs or a terminal has output"];
    } else if (!on && core_activity) {
        [[NSProcessInfo processInfo] endActivity:core_activity];
        core_activity = nil;
    }
}

// Moves path to the Trash: 1 = moved. where (where_len bytes, NUL-terminated) gets the path the
// Trash put it at ("" when it did not say or it does not fit): restore_path brings it back.
int dh_core_trash(const char *path, char *where, int where_len) {
    @autoreleasepool {
        if (where && where_len > 0) where[0] = 0;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        NSURL *put = nil;
        if (![[NSFileManager defaultManager] trashItemAtURL:url resultingItemURL:&put error:nil]) return 0;
        const char *p = put.isFileURL ? put.fileSystemRepresentation : NULL;
        if (where && p && (int)strlen(p) < where_len) memcpy(where, p, strlen(p) + 1);
        return 1;
    }
}

static BOOL core_launch_bundle_id(NSString *bundleId) {
    @try {
        NSTask *task = [[NSTask alloc] init];
        task.executableURL = [NSURL fileURLWithPath:@"/usr/bin/open"];
        task.arguments = @[@"-b", bundleId];
        task.standardInput = [NSFileHandle fileHandleWithNullDevice];
        task.standardOutput = [NSFileHandle fileHandleWithNullDevice];
        task.standardError = [NSFileHandle fileHandleWithNullDevice];
        if (![task launchAndReturnError:nil]) return NO;
        [task waitUntilExit];
        return task.terminationStatus == 0;
    } @catch (NSException *ex) {
        (void)ex;
        return NO;
    }
}

// When no GUI window is attached and the user clicks a banner posted by Deckhand Core,
// bring up Deckhand.app so they land right in their workspace.
// Deckhand's shipped bundle ID is dev.deckhand.app (scripts/bundle-app.sh), with the pre-flip
// dev.pi-desk.app as fallback (an older bundle still installed).
@interface DHCoreNoteDelegate : NSObject <UNUserNotificationCenterDelegate>
@end
@implementation DHCoreNoteDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))handler {
    handler(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
didReceiveNotificationResponse:(UNNotificationResponse *)response
         withCompletionHandler:(void (^)(void))completionHandler {
    NSString *actionId = response.actionIdentifier ?: @"";
    if (![actionId isEqualToString:UNNotificationDismissActionIdentifier]) {
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            if (!core_launch_bundle_id(@"dev.deckhand.app")) {
                core_launch_bundle_id(@"dev.pi-desk.app");
            }
        });
    }
    if (completionHandler) completionHandler();
}
@end

static void core_note_ensure_delegate(void) {
    if (NSBundle.mainBundle.bundleIdentifier == nil) return;
    static BOOL installed;
    static DHCoreNoteDelegate *delegate;
    if (installed) return;
    installed = YES;
    UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
    delegate = [DHCoreNoteDelegate new]; // center keeps it weakly
    center.delegate = delegate;
}

// Installs Deckhand Core's UNUserNotificationCenterDelegate at startup (without prompting
// for notification authorization until a banner is actually posted).
void dh_core_notify_init(void) {
    @autoreleasepool {
        core_note_ensure_delegate();
    }
}

// A banner from Deckhand Core (no window attached) with thread grouping and metadata,
// asking for permission once. 0: not shown (a bare binary has no bundle to post as).
int dh_core_notify_rich(const char *title, const char *body, uint64_t session_id, uint64_t tab_id, const char *kind, const char *job_id) {
    @autoreleasepool {
        if (NSBundle.mainBundle.bundleIdentifier == nil) return 0;
        core_note_ensure_delegate();
        UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
        static BOOL asked;
        if (!asked) {
            asked = YES;
            [center requestAuthorizationWithOptions:(UNAuthorizationOptionAlert | UNAuthorizationOptionSound)
                                  completionHandler:^(BOOL granted, NSError *error) {}];
        }
        UNMutableNotificationContent *content = [UNMutableNotificationContent new];
        content.title = [NSString stringWithUTF8String:(title ? title : "")] ?: @"";
        content.body = [NSString stringWithUTF8String:(body ? body : "")] ?: @"";
        BOOL is_job = (job_id && job_id[0]) || (kind && strcmp(kind, "job") == 0);
        BOOL is_atlas = (kind && strcmp(kind, "atlas") == 0);
        if (session_id != 0) {
            content.threadIdentifier = [NSString stringWithFormat:@"deckhand.session.%llu", (unsigned long long)session_id];
        } else if (is_job) {
            content.threadIdentifier = @"deckhand.jobs";
        } else if (is_atlas) {
            content.threadIdentifier = @"deckhand.atlas";
        } else {
            content.threadIdentifier = @"deckhand.general";
        }
        NSMutableDictionary *info = [NSMutableDictionary dictionary];
        if (session_id != 0) info[@"session_id"] = @(session_id);
        if (tab_id != 0) info[@"tab_id"] = @(tab_id);
        if (kind && kind[0]) info[@"kind"] = [NSString stringWithUTF8String:kind] ?: @"";
        if (job_id && job_id[0]) info[@"job_id"] = [NSString stringWithUTF8String:job_id] ?: @"";
        if (info.count > 0) content.userInfo = info;
        UNNotificationRequest *req = [UNNotificationRequest requestWithIdentifier:[[NSUUID UUID] UUIDString] content:content trigger:nil];
        [center addNotificationRequest:req withCompletionHandler:nil];
        return 1;
    }
}

int dh_core_notify(const char *title, const char *body) {
    return dh_core_notify_rich(title, body, 0, 0, "", "");
}
