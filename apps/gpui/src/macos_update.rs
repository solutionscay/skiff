//! Sparkle owns the update schedule and the native update dialog.
unsafe extern "C" {
    fn skiff_is_test_bundle() -> bool;
    fn skiff_start_updater();
    fn skiff_check_for_updates();
    fn skiff_update_available() -> bool;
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

pub(crate) fn check_for_updates() {
    // SAFETY: GPUI dispatches menu actions on the same main thread.
    unsafe { skiff_check_for_updates() }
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
