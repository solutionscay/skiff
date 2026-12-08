//! For tests only: a script a test writes and then runs.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes `bytes` to `path` as an executable (mode 755), from a child process.
///
/// A test that writes a script itself and then runs it can fail with ETXTBSY
/// ("Text file busy"). Another thread can fork while the write fd is open,
/// and the child keeps a copy of that fd until it execs. A rename does not
/// help: that fd still points to the same file. Here only `sh` opens the
/// file for writing, and it exits before this returns. So no process that
/// this one forks can hold a write fd to the file.
pub fn write_executable(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) {
    let path = path.as_ref();
    let mut child = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    child.stdin.take().expect("piped").write_all(bytes.as_ref()).unwrap();
    let status = child.wait().unwrap();
    assert!(status.success(), "write {}: sh exited {status}", path.display());
}
