//! A pinch on Linux does nothing. WebKitGTK's own zoom gesture scales the
//! whole page, apart from the app's zoom; here the web view drops it. On
//! macOS WKWebView's magnification is off by default, and the page drops
//! the Ctrl+wheel WebKit sends for a pinch (`platform/noPinch.ts`).

use gtk::glib::translate::from_glib_none;
use gtk::prelude::*;
use tauri::WebviewWindow;

/// Where WebKitGTK keeps its zoom gesture on the web view (GTK 3).
const ZOOM_GESTURE: &str = "wk-view-zoom-gesture";

pub(crate) fn install(window: &WebviewWindow) -> tauri::Result<()> {
    window.with_webview(|wv| {
        let view: gtk::Widget = wv.inner().upcast();
        // A touchscreen pinch: the gesture gets no events.
        // SAFETY: WebKitGTK stores a GtkGesture under this key and owns it
        // for the web view's life; from_glib_none takes its own reference.
        if let Some(ptr) = unsafe { view.data::<gtk::ffi::GtkGesture>(ZOOM_GESTURE) } {
            let gesture: gtk::Gesture = unsafe { from_glib_none(ptr.as_ptr()) };
            gesture.set_propagation_phase(gtk::PropagationPhase::None);
        }
        // A touchpad pinch: GTK 3 emits `event` before the gesture runs, so
        // stopping it here keeps it from the gesture too.
        view.connect_event(|_, event| {
            if event.event_type() == gtk::gdk::EventType::TouchpadPinch {
                gtk::glib::Propagation::Stop
            } else {
                gtk::glib::Propagation::Proceed
            }
        });
    })
}
