//! The time zone and the clock that times show in, as Settings › Appearance
//! sets them. The zone is the process's `TZ`, so every local time the
//! client formats follows it. Stored times stay UTC.
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

unsafe extern "C" {
    /// Reads `TZ` again, as the C library does it.
    fn tzset();
}

/// The clock: true for "2:05 PM", false for "14:05".
static HOUR12: AtomicBool = AtomicBool::new(true);
/// The `TZ` the process started with. The outer `None`: not read yet.
static SYSTEM_TZ: Mutex<Option<Option<String>>> = Mutex::new(None);

pub fn hour12() -> bool {
    HOUR12.load(Ordering::Relaxed)
}

fn set_tz(zone: Option<&str>) {
    // SAFETY: the client sets `TZ` only on the window's thread, and `tzset`
    // reads it at once.
    unsafe {
        match zone {
            Some(z) => std::env::set_var("TZ", z),
            None => std::env::remove_var("TZ"),
        }
        tzset();
    }
}

/// Applies `[appearance] time_zone` and `clock`. `None`: the system's zone,
/// and the clock of the current app language.
pub fn apply(zone: Option<&str>, clock: Option<&str>) {
    let system = SYSTEM_TZ
        .lock()
        .unwrap()
        .get_or_insert_with(|| std::env::var("TZ").ok())
        .clone();
    set_tz(zone.filter(|z| valid(z)).or(system.as_deref()));
    let hour12 = match clock {
        Some("12") => true,
        Some("24") => false,
        _ => crate::i18n::hour12(),
    };
    HOUR12.store(hour12, Ordering::Relaxed);
}

/// The zone has a file in the system's zone data.
pub fn valid(zone: &str) -> bool {
    zone == "UTC"
        || (!zone.contains("..")
            && std::path::Path::new("/usr/share/zoneinfo")
                .join(zone)
                .is_file())
}

/// The system's zone: "America/Panama".
pub fn system_zone() -> String {
    if let Some(Some(tz)) = SYSTEM_TZ.lock().unwrap().as_ref()
        && valid(tz)
    {
        return tz.clone();
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| {
            let text = p.display().to_string();
            text.split_once("zoneinfo/").map(|x| x.1.to_owned())
        })
        .or_else(|| {
            std::fs::read_to_string("/etc/timezone")
                .ok()
                .map(|t| t.trim().to_owned())
        })
        .filter(|z| !z.is_empty())
        .unwrap_or_else(|| "UTC".into())
}

/// The zones to choose from, sorted, with UTC.
pub fn zones() -> Vec<String> {
    let mut out = vec!["UTC".to_owned()];
    for file in ["zone1970.tab", "zone.tab"] {
        let Ok(text) = std::fs::read_to_string(format!("/usr/share/zoneinfo/{file}")) else {
            continue;
        };
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            if let Some(zone) = line.split('\t').nth(2) {
                out.push(zone.to_owned());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The UTC offset of each zone now: "UTC+01:00", "UTC". The process's zone is put back after.
pub fn offsets(zones: &[String]) -> Vec<String> {
    let now = std::env::var("TZ").ok();
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as libc::time_t);
    let out = zones
        .iter()
        .map(|zone| {
            set_tz(Some(zone));
            // SAFETY: `tm` is plain data, and `localtime_r` fills it.
            let off = unsafe {
                let mut tm: libc::tm = std::mem::zeroed();
                libc::localtime_r(&secs, &mut tm);
                tm.tm_gmtoff
            };
            if off == 0 {
                return "UTC".to_owned();
            }
            let (sign, abs) = if off < 0 { ('-', -off) } else { ('+', off) };
            format!("UTC{sign}{:02}:{:02}", abs / 3600, abs % 3600 / 60)
        })
        .collect();
    set_tz(now.as_deref());
    out
}
