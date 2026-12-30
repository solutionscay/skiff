//! Keep GPUI objects out of Notification Center callbacks. Only a live wait
//! owns a route, and the workspace checks that route again on the UI thread.
use std::{
    collections::HashMap,
    ffi::{CString, c_char},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use super::Target;

unsafe extern "C" {
    fn skiff_notify_install(callback: extern "C" fn(u64));
    fn skiff_notify_show(
        id: *const c_char,
        token: u64,
        title: *const c_char,
        subtitle: *const c_char,
        body: *const c_char,
        fallback_title: *const c_char,
    );
    fn skiff_notify_remove(id: *const c_char, token: u64);
}

type Click = (async_channel::Sender<Target>, Target);
static CLICKS: LazyLock<Mutex<HashMap<u64, Click>>> = LazyLock::new(Default::default);

pub(super) struct Shown {
    id: CString,
    token: u64,
}

pub(super) fn install() {
    // SAFETY: installation runs on the AppKit thread and the callback lives for the process.
    unsafe { skiff_notify_install(clicked) }
}

pub(super) fn show(
    request: String,
    title: &str,
    subtitle: &str,
    body: &str,
    fallback_title: &str,
    target: Target,
    clicks: async_channel::Sender<Target>,
) -> Option<Shown> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = CString::new(request).ok()?;
    let title = CString::new(title).ok()?;
    let subtitle = CString::new(subtitle).ok()?;
    let body = CString::new(body).ok()?;
    let fallback_title = CString::new(fallback_title).ok()?;
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    CLICKS.lock().ok()?.insert(token, (clicks, target));
    // SAFETY: the bridge copies these strings before returning.
    unsafe {
        skiff_notify_show(
            id.as_ptr(),
            token,
            title.as_ptr(),
            subtitle.as_ptr(),
            body.as_ptr(),
            fallback_title.as_ptr(),
        )
    };
    Some(Shown { id, token })
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Ok(mut clicks) = CLICKS.lock() {
            clicks.remove(&self.token);
        }
        // SAFETY: the request id remains valid through the call.
        unsafe { skiff_notify_remove(self.id.as_ptr(), self.token) };
    }
}

extern "C" fn clicked(token: u64) {
    if let Some((tx, target)) = CLICKS.lock().ok().and_then(|mut map| map.remove(&token)) {
        let _ = tx.try_send(target);
    }
}
