//! Sparkle schedules and installs updates. Skiff owns the confirmation.
use crate::{
    Workspace,
    i18n::{fill, tr},
    ui::{Act, Confirm},
};
use std::ffi::{CStr, c_char};

unsafe extern "C" {
    fn skiff_is_test_bundle() -> bool;
    fn skiff_start_updater();
    fn skiff_check_for_updates() -> bool;
    fn skiff_update_result(failed: *mut bool) -> *const c_char;
    fn skiff_update_reply(install: bool);
    fn skiff_update_available() -> bool;
    fn skiff_update_checking() -> bool;
    fn skiff_update_preferences(checks: *mut bool, downloads: *mut bool) -> bool;
    fn skiff_set_update_preference(checks: bool, on: bool) -> bool;
}

pub(crate) fn is_test_bundle() -> bool {
    // SAFETY: Only reads the main bundle's identifier. No objects cross the bridge.
    unsafe { skiff_is_test_bundle() }
}

pub(crate) fn start() {
    // SAFETY: GPUI calls the launch callback on the AppKit main thread.
    unsafe { skiff_start_updater() }
}

pub(crate) fn update_available() -> bool {
    // SAFETY: The menu and workspace refresh read the delegate on the main thread.
    unsafe { skiff_update_available() }
}

pub(crate) fn checking() -> bool {
    // SAFETY: The menu reads the driver on the AppKit thread.
    unsafe { skiff_update_checking() }
}

pub(crate) fn reply(install: bool) {
    // SAFETY: Kit dispatches the confirmation on the AppKit thread.
    unsafe { skiff_update_reply(install) }
}

impl Workspace {
    pub(crate) fn check_for_updates(&mut self) {
        // SAFETY: Menu and badge actions run on the AppKit thread.
        if unsafe { skiff_check_for_updates() } {
            self.poll_update();
        } else {
            self.error = Some(tr("gpui.unavailable").into());
        }
    }

    pub(crate) fn poll_update(&mut self) -> bool {
        if !self.foreground || self.confirm.is_some() {
            return false;
        }
        let mut failed = false;
        // SAFETY: The workspace refresh runs on the AppKit thread. Copy the
        // driver's UTF-8 string before returning to the event loop.
        let result = unsafe { skiff_update_result(&mut failed) };
        if failed {
            self.error = Some(tr("update.failed").into());
            return true;
        }
        if result.is_null() {
            return false;
        }
        // SAFETY: A non-null result is a NUL-terminated NSString UTF8String.
        let version = unsafe { CStr::from_ptr(result) }.to_string_lossy();
        if version.is_empty() {
            self.cli_notice = Some(tr("update.latestTitle").into());
        } else {
            self.confirm = Some(Confirm {
                title: fill(tr("update.title"), &[("version", &version)]),
                body: tr("update.restarts").into(),
                action: tr("update.install").into(),
                act: Act::InstallUpdate,
            });
        }
        true
    }
}

pub(crate) fn preferences() -> (bool, bool, bool) {
    let (mut checks, mut downloads) = (false, false);
    // SAFETY: Settings renders on the main thread. The bridge only writes during this call.
    let available = unsafe { skiff_update_preferences(&mut checks, &mut downloads) };
    (available, checks, downloads)
}

pub(crate) fn set_preference(checks: bool, on: bool) -> bool {
    // SAFETY: Settings dispatches switch changes on the main thread.
    unsafe { skiff_set_update_preference(checks, on) }
}
