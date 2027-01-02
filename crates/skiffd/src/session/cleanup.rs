//! Signal the PTY group and remember descendants that have left it.
use super::away::proc;
use serde::{Deserialize, Serialize};
use skiff_core::session::now_ms;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

#[cfg(target_os = "linux")]
fn started(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

#[cfg(target_os = "macos")]
fn started(pid: u32) -> Option<u64> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as i32;
    let n = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (n == size).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Pending {
    leader: u32,
    deadline: u64,
    members: BTreeMap<u32, u64>,
}

impl Pending {
    pub fn capture(leader: u32) -> Option<Self> {
        let mut pending = Self {
            leader,
            deadline: 0,
            members: BTreeMap::new(),
        };
        pending.members.insert(leader, started(leader)?);
        Some(pending)
    }

    // Before reaping the leader, keep job-control groups and reparented jobs
    // that still belong to its POSIX session. Only a known member can identify
    // the session after its leader exits and its PID becomes reusable.
    pub fn refresh(&mut self) {
        self.members
            .retain(|&pid, birth| started(pid) == Some(*birth));
        if self.members.is_empty() {
            return;
        }
        let tree = proc::children();
        if self
            .members
            .keys()
            .any(|&pid| unsafe { libc::getsid(pid as i32) } == self.leader as i32)
        {
            for &pid in tree.values().flatten() {
                if unsafe { libc::getsid(pid as i32) } == self.leader as i32 {
                    if let Some(birth) = started(pid) {
                        self.members.insert(pid, birth);
                    }
                }
            }
        }
        let mut stack: Vec<_> = self.members.keys().copied().collect();
        while let Some(pid) = stack.pop() {
            for &child in tree.get(&pid).into_iter().flatten() {
                if let std::collections::btree_map::Entry::Vacant(entry) = self.members.entry(child)
                {
                    if let Some(birth) = started(child) {
                        entry.insert(birth);
                        stack.push(child);
                    }
                }
            }
        }
    }

    pub(super) fn signal(&mut self, signal: i32) {
        self.refresh();
        // A member still in the group pins the group ID against reuse.
        if self.members.iter().any(|(&pid, birth)| {
            started(pid) == Some(*birth)
                && unsafe { libc::getpgid(pid as i32) } == self.leader as i32
        }) {
            unsafe { libc::kill(-(self.leader as i32), signal) };
        }
        for (&pid, &birth) in self.members.iter().rev() {
            if started(pid) == Some(birth) {
                unsafe { libc::kill(pid as i32, signal) };
            }
        }
    }
}

pub(super) type Queue = Arc<Mutex<Vec<Pending>>>;

pub(super) fn remove(queue: &Queue, mut job: Pending) {
    job.deadline = now_ms() + 3000;
    job.signal(libc::SIGHUP);
    schedule(queue, vec![job]);
}

pub(super) fn schedule(queue: &Queue, jobs: Vec<Pending>) {
    if jobs.is_empty() {
        return;
    }
    let mut pending = queue.lock().unwrap();
    let running = !pending.is_empty();
    pending.extend(jobs);
    if running {
        return;
    }
    let queue = queue.clone();
    std::thread::spawn(move || loop {
        let mut jobs = queue.lock().unwrap();
        let now = now_ms();
        jobs.retain_mut(|job| {
            if job.deadline > now {
                return true;
            }
            job.signal(libc::SIGKILL);
            false
        });
        let Some(next) = jobs.iter().map(|job| job.deadline).min() else {
            return;
        };
        drop(jobs);
        std::thread::sleep(Duration::from_millis(next.saturating_sub(now).min(3000)));
    });
}
