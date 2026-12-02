//! A pinch on Linux. WebKitGTK's own zoom gesture scales the whole page,
//! apart from the app's zoom. Here the web view drops that gesture, and a
//! touchpad pinch goes to the page as `skiff:pinch`, which the page turns
//! into Ctrl+wheel where a view zooms (see `platform/pinch.ts`). WebKit on
//! macOS sends a pinch as Ctrl+wheel itself, with its magnification off.

use std::cell::Cell;
use std::rc::Rc;

use gtk::glib::translate::from_glib_none;
use gtk::prelude::*;
use serde::Serialize;
use tauri::{Emitter, WebviewWindow};

/// Where WebKitGTK keeps its zoom gesture on the web view (GTK 3).
const ZOOM_GESTURE: &str = "wk-view-zoom-gesture";

/// One step of a pinch: the scale since the last step, at a point in the page.
#[derive(Clone, Serialize)]
struct Pinch {
    ratio: f64,
    x: f64,
    y: f64,
}

pub(crate) fn install(window: &WebviewWindow) -> tauri::Result<()> {
    let target = window.clone();
    window.with_webview(move |wv| {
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
        let last = Rc::new(Cell::new(1.0));
        view.connect_event(move |_, event| {
            let Some(pinch) = event.downcast_ref::<gtk::gdk::EventTouchpadPinch>() else {
                return gtk::glib::Propagation::Proceed;
            };
            let scale = pinch.scale();
            if pinch.as_ref().phase == gtk::gdk::ffi::GDK_TOUCHPAD_GESTURE_PHASE_BEGIN as i8 {
                last.set(1.0);
            } else if scale > 0.0 && last.get() > 0.0 && scale != last.get() {
                let (x, y) = pinch.position();
                let _ = target.emit_to(target.label(), "skiff:pinch", Pinch { ratio: scale / last.get(), x, y });
                last.set(scale);
            }
            gtk::glib::Propagation::Stop
        });
    })
}
