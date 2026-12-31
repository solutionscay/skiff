//! Settings and state owned by this account. Never chmod an existing parent.
use std::{
    fs::{DirBuilder, File, Permissions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};

pub fn create_dir_all(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

fn parent(path: &Path) -> io::Result<&Path> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    create_dir_all(dir)?;
    Ok(dir)
}

/// Locks need a stable inode across replacements of the data file.
pub fn open_lock(path: &Path) -> io::Result<File> {
    parent(path)?;
    open_private(path)
}

fn open_private(path: &Path) -> io::Result<File> {
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(io::Error::other("expected a regular file with one link"));
    }
    if meta.mode() & 0o077 != 0 {
        file.set_permissions(Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

/// SQLite owns the inode and journal. Never replace a database or open and
/// close an extra descriptor on a private database with active POSIX locks.
pub fn prepare_database(path: &Path) -> io::Result<()> {
    match path.metadata() {
        Ok(meta) if meta.permissions().mode() & 0o077 == 0 => Ok(()),
        Ok(_) => open_private(&path.canonicalize()?).map(drop),
        Err(e) if e.kind() == io::ErrorKind::NotFound => match create(path, []) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            result => result,
        },
        Err(e) => Err(e),
    }
}

/// Stage beside the destination so publication is a single rename. NamedTempFile
/// creates exclusively and removes its own temporary file on any failure.
pub fn stage(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o600))
        .tempfile_in(parent(path)?)?;
    file.write_all(bytes.as_ref())?;
    Ok(file)
}

pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    stage(path, bytes)?.persist(path)?;
    Ok(())
}

/// For migration and imports, a competing writer wins.
pub fn create(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    stage(path, bytes)?.persist_noclobber(path)?;
    Ok(())
}
