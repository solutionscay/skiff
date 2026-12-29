//! Counts of the window's work. `SKIFF_GPUI_PERF=1` prints them to stderr once
//! a second: updates from skiffd, the bytes of output in them, the redraws
//! the updates asked for, and the frames drawn.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub static UPDATES: AtomicU64 = AtomicU64::new(0);
pub static BYTES: AtomicU64 = AtomicU64::new(0);
pub static REDRAWS: AtomicU64 = AtomicU64::new(0);
pub static FRAMES: AtomicU64 = AtomicU64::new(0);

pub fn add(counter: &AtomicU64, n: usize) {
    counter.fetch_add(n as u64, Relaxed);
}

/// Start the printer when the environment asks for it. With no ask, no thread runs.
pub fn start() {
    if std::env::var_os("SKIFF_GPUI_PERF").is_none_or(|v| v != "1") {
        return;
    }
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            eprintln!(
                "perf: updates {} bytes {} redraws {} frames {}",
                UPDATES.swap(0, Relaxed),
                BYTES.swap(0, Relaxed),
                REDRAWS.swap(0, Relaxed),
                FRAMES.swap(0, Relaxed),
            );
        }
    });
}
