//! Sparkle owns the update schedule and the native update dialog.
unsafe extern "C" {
    fn skiff_start_updater();
    fn skiff_check_for_updates();
}

pub(crate) fn start() {
    // SAFETY: GPUI calls the launch callback on the AppKit main thread.
    unsafe { skiff_start_updater() }
}

pub(crate) fn check_for_updates() {
    // SAFETY: GPUI dispatches menu actions on the same main thread.
    unsafe { skiff_check_for_updates() }
}
