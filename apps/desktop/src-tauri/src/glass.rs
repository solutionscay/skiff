//! macOS: the desktop behind the window, through the system's own blur.
//!
//! The material is `underWindowBackground`, "the material to show under a
//! window's background" (NSVisualEffectView.Material). It blurs and calms what
//! is behind the window, and it turns solid by itself when the person chose
//! Reduce transparency. The page puts the theme's tint over it.
//!
//! The window is changed only when the glass goes on or off, so a window with
//! no glass stays the opaque one that Tauri made.

use std::sync::atomic::{AtomicU8, Ordering};

use objc2::{class, msg_send, runtime::AnyObject};
use objc2_foundation::NSString;
use tauri::{
    window::{Color, Effect, EffectState, EffectsBuilder},
    AppHandle, Manager,
};

const OFF: u8 = 0;
const LIGHT: u8 = 1;
const DARK: u8 = 2;
static NOW: AtomicU8 = AtomicU8::new(OFF);

pub(crate) fn set(app: &AppHandle, on: bool, dark: bool) {
    let next = match (on, dark) {
        (false, _) => OFF,
        (true, false) => LIGHT,
        (true, true) => DARK,
    };
    if NOW.swap(next, Ordering::SeqCst) == next {
        return;
    }
    let Some(window) = app.get_webview_window("main") else {
        NOW.store(OFF, Ordering::SeqCst);
        return;
    };
    if on {
        // The web view draws no ground of its own: the page's own colors are the tint.
        let _ = window.set_background_color(Some(Color(0, 0, 0, 0)));
    }
    let win = window.clone();
    let _ = window.run_on_main_thread(move || {
        let Ok(ptr) = win.ns_window() else { return };
        let ns = ptr.cast::<AnyObject>();
        if ns.is_null() {
            return;
        }
        // SAFETY: `ns` is this window's live NSWindow, and this is the main thread.
        unsafe {
            // The material follows the window's appearance: the theme's, not the system's. nil: the system's.
            let appearance: *mut AnyObject = match next {
                OFF => std::ptr::null_mut(),
                _ => {
                    let name = NSString::from_str(if next == DARK { "NSAppearanceNameDarkAqua" } else { "NSAppearanceNameAqua" });
                    msg_send![class!(NSAppearance), appearanceNamed: &*name]
                }
            };
            let _: () = msg_send![ns, setAppearance: appearance];
            let ground: *mut AnyObject = if on { msg_send![class!(NSColor), clearColor] } else { msg_send![class!(NSColor), windowBackgroundColor] };
            let _: () = msg_send![ns, setOpaque: !on];
            let _: () = msg_send![ns, setBackgroundColor: ground];
        }
    });
    let effects = on.then(|| EffectsBuilder::new().effect(Effect::UnderWindowBackground).state(EffectState::Active).build());
    let _ = window.set_effects(effects);
}
