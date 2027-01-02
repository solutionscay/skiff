//! Only the confirmed Help action writes a link. On macOS it can
//! replace the Classic and broken links named in the dialog.
use crate::{i18n::local, launch::Mode};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs, io,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

#[cfg(any(target_os = "macos", test))]
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

#[cfg(target_os = "macos")]
const COMMANDS: [&str; 2] = ["/usr/local/bin/skiff", "/opt/homebrew/bin/skiff"];

fn executable(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub(super) fn source(mode: Mode) -> Option<PathBuf> {
    if !cfg!(any(target_os = "linux", target_os = "macos"))
        || cfg!(debug_assertions)
        || mode != Mode::Installed
    {
        return None;
    }
    let exe = env::current_exe().ok()?;
    #[cfg(target_os = "linux")]
    if !exe.ends_with("lib/skiff-gpui/skiff-gpui")
        || !executable(&exe.ancestors().nth(3)?.join("bin/skiff-gpui"))
    {
        return None;
    }
    #[cfg(target_os = "macos")]
    if !exe.ends_with("Contents/MacOS/skiff-gpui")
        || exe.ancestors().nth(3)?.extension()? != "app"
        || crate::macos_update::is_test_bundle()
        || exe.starts_with("/Volumes")
        || exe.iter().any(|part| part == "AppTranslocation")
    {
        return None;
    }
    let cli = exe.with_file_name("skiff");
    executable(&cli).then_some(cli)
}

fn search_path() -> impl Iterator<Item = PathBuf> {
    env::var_os("PATH")
        .into_iter()
        .flat_map(|path| env::split_paths(&path).collect::<Vec<_>>())
}

pub(super) fn on_path(dest: &Path) -> bool {
    search_path().any(|dir| dest.parent() == Some(dir.as_path()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Replacement {
    pub(super) path: PathBuf,
    target: PathBuf,
    identity: (u64, u64),
    pub(super) broken: bool,
}

#[cfg(any(target_os = "macos", test))]
fn replaceable(path: &Path) -> Option<Replacement> {
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_symlink() {
        return None;
    }
    let target = path.read_link().ok()?;
    let broken = link_state(path, &target)?;
    Some(Replacement {
        path: path.into(),
        target,
        identity: (metadata.dev(), metadata.ino()),
        broken,
    })
}

// Relative targets still refer to the original bin directory after staging.
#[cfg(any(target_os = "macos", test))]
fn link_state(path: &Path, target: &Path) -> Option<bool> {
    match path.parent()?.join(target).canonicalize() {
        Ok(real) if real.ends_with("Skiff.app/Contents/MacOS/skiff") => Some(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(true),
        _ => None,
    }
}

pub(super) fn replacements() -> Vec<Replacement> {
    #[cfg(target_os = "macos")]
    return COMMANDS
        .into_iter()
        .filter_map(|path| replaceable(Path::new(path)))
        .collect();
    #[cfg(not(target_os = "macos"))]
    Vec::new()
}

// Also check common shell locations missing from a desktop launcher's PATH.
// Do not run an unknown command to identify it.
fn existing(
    bundled: &Path,
    target: &Path,
    dirs: impl Iterator<Item = PathBuf>,
    replacements: &[Replacement],
) -> Result<Option<PathBuf>> {
    let mut current = None;
    for dir in dirs {
        let dest = dir.join("skiff");
        // skiffd prepends its private bin folder in a pane. It does not
        // put the command on PATH in an external shell.
        if dest == bundled || dest == target || replacements.iter().any(|link| link.path == dest) {
            continue;
        }
        match dest.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| dest.display().to_string()),
            Ok(_) if fs::read_link(&dest).is_ok_and(|link| link == target) => {
                current.get_or_insert(dest);
            }
            Ok(_) => bail!(
                "{} {}",
                local(
                    "A file or link already exists at",
                    "Ya existe un archivo o enlace en",
                    "文件或链接已存在于"
                ),
                dest.display()
            ),
        }
    }
    Ok(current)
}

pub(super) fn install(bundled: PathBuf, replacements: Vec<Replacement>) -> Result<PathBuf> {
    let user = dirs::home_dir()
        .filter(|p| p.is_absolute())
        .context("HOME")?
        .join(".local/bin");
    let local_bin = PathBuf::from("/usr/local/bin");
    let mut dirs = vec![user.clone(), local_bin.clone(), PathBuf::from("/usr/bin")];
    #[cfg(target_os = "macos")]
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.extend(search_path());

    #[cfg(target_os = "linux")]
    let target = if crate::launch::is_appimage(&bundled) {
        dirs::data_dir()
            .filter(|p| p.is_absolute())
            .context("XDG_DATA_HOME")?
            .join("skiff-gpui/bin/skiff")
    } else {
        bundled.clone()
    };
    #[cfg(not(target_os = "linux"))]
    let target = bundled.clone();

    let current = existing(&bundled, &target, dirs.into_iter(), &replacements)?;
    #[cfg(target_os = "linux")]
    if target != bundled {
        persist(&bundled, &target)?;
    }
    #[cfg(target_os = "macos")]
    if let Some(first) = replacements.first() {
        for link in &replacements {
            replace_mac(&target, link).with_context(|| link.path.display().to_string())?;
        }
        return Ok(first.path.clone());
    }
    if let Some(path) = current {
        return Ok(path);
    }

    #[cfg(target_os = "macos")]
    return install_mac(&target, &local_bin, &user);
    #[cfg(not(target_os = "macos"))]
    {
        fs::create_dir_all(&user)?;
        let dest = user.join("skiff");
        symlink(target, &dest).with_context(|| dest.display().to_string())?;
        Ok(dest)
    }
}

// start_shared normally stages the watcher CLI. An existing daemon skips
// that step. Publish a complete executable without replacing anything.
#[cfg(target_os = "linux")]
fn persist(bundled: &Path, target: &Path) -> Result<()> {
    match target.symlink_metadata() {
        Ok(_) => {
            ensure!(
                executable(target) && fs::read(target)? == fs::read(bundled)?,
                "{} {}",
                local("Different file at", "Archivo distinto en", "文件不同："),
                target.display()
            );
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let dir = target.parent().context("skiff-gpui/bin")?;
            fs::create_dir_all(dir)?;
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            io::copy(&mut fs::File::open(bundled)?, &mut tmp)?;
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o755))?;
            tmp.persist_noclobber(target)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(target_os = "macos")]
fn install_mac(target: &Path, bin: &Path, user: &Path) -> Result<PathBuf> {
    for dir in [bin, Path::new("/opt/homebrew/bin"), user] {
        let dest = dir.join("skiff");
        if dir != bin && !on_path(&dest) {
            continue;
        }
        match symlink(target, &dest) {
            Ok(()) => return Ok(dest),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) =>
            {
                ()
            }
            Err(e) => return Err(e.into()),
        }
    }

    // Finder may omit /usr/local/bin from PATH. Pass the bundle path as
    // data, and never force ln to replace a name created during the prompt.
    let dest = bin.join("skiff");
    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(r#"on run argv
            set src to quoted form of (item 1 of argv)
            do shell script ("/bin/mkdir -p /usr/local/bin && /bin/ln -s " & src & " /usr/local/bin/") with administrator privileges
        end run"#)
        .arg(target)
        .output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    ensure!(fs::read_link(&dest)? == target, "{}", dest.display());
    Ok(dest)
}

// Pin both directories. Only remove the verified link inside the private
// directory. Never recursively clean up a directory that may hold user data.
#[cfg(any(target_os = "macos", test))]
struct Staged {
    bin: fs::File,
    private: fs::File,
    directory: PathBuf,
}

#[cfg(any(target_os = "macos", test))]
impl Staged {
    fn take(dest: &Path) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags, RenameFlags, openat, renameat_with};

        let parent = dest.parent().expect("command directory");
        let bin = fs::File::open(parent)?;
        let directory = tempfile::Builder::new()
            .prefix(".skiff-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(parent)?
            .keep();
        let private = fs::File::from(openat(
            &bin,
            directory.file_name().unwrap(),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let staged = Self {
            bin,
            private,
            directory,
        };
        let meta = staged.private.metadata()?;
        // SAFETY: geteuid takes no arguments and cannot fail.
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // NOREPLACE maps to RENAME_EXCL on macOS. No fallible step follows
        // the move until finish can either restore or report the backup.
        renameat_with(
            &staged.bin,
            "skiff",
            &staged.private,
            "skiff",
            RenameFlags::NOREPLACE,
        )?;
        Ok(staged)
    }

    fn finish(self, target: &Path, link: &Replacement) -> Result<()> {
        use rustix::fs::{
            AtFlags, RenameFlags, readlinkat, renameat_with, statat, symlinkat, unlinkat,
        };
        let install = || -> Result<()> {
            let meta = statat(&self.private, "skiff", AtFlags::SYMLINK_NOFOLLOW)?;
            let moved = readlinkat(&self.private, "skiff", Vec::new())?;
            ensure!(
                (meta.st_dev as u64, meta.st_ino as u64) == link.identity
                    && moved.as_bytes() == link.target.as_os_str().as_bytes()
                    && link_state(&link.path, &link.target) == Some(link.broken),
                "{}",
                link.path.display()
            );
            // symlinkat fails if another installer claimed the name.
            symlinkat(target, &self.bin, "skiff")?;
            Ok(())
        };
        let backup = self.directory.join("skiff");
        let retained = || {
            crate::i18n::fill(
                crate::i18n::tr("installCli.backup"),
                &[("path", &backup.to_string_lossy())],
            )
        };
        if let Err(error) = install() {
            renameat_with(
                &self.private,
                "skiff",
                &self.bin,
                "skiff",
                RenameFlags::NOREPLACE,
            )
            .with_context(retained)?;
            return Err(error);
        }
        unlinkat(&self.private, "skiff", AtFlags::empty()).with_context(retained)?;
        Ok(())
    }
}

#[cfg(any(target_os = "macos", test))]
impl Drop for Staged {
    fn drop(&mut self) {
        // rmdir fails safely if the backup is still present.
        let _ = rustix::fs::unlinkat(
            &self.bin,
            self.directory.file_name().unwrap(),
            rustix::fs::AtFlags::REMOVEDIR,
        );
    }
}

#[cfg(any(target_os = "macos", test))]
fn replace_mac(target: &Path, link: &Replacement) -> Result<()> {
    ensure!(
        replaceable(&link.path).as_ref() == Some(link),
        "{}",
        link.path.display()
    );
    match Staged::take(&link.path) {
        Ok(entry) => entry.finish(target, link),
        // Elevate only if staging failed before anything moved.
        #[cfg(target_os = "macos")]
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => elevate(link),
        Err(e) => Err(e.into()),
    }
}

#[cfg(target_os = "macos")]
const HELPER: &str = "--replace-bundled-cli-link";

// Encode the raw link bytes so AppleScript cannot normalize or interpret them.
#[cfg(target_os = "macos")]
fn snapshot(link: &Replacement) -> Result<String> {
    Ok(serde_json::to_string(&(
        link.identity,
        link.broken,
        link.target.as_os_str().as_bytes(),
    ))?)
}

#[cfg(target_os = "macos")]
fn elevate(link: &Replacement) -> Result<()> {
    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(
            r#"on run argv
            set cmd to ""
            repeat with valueArg in argv
                set cmd to cmd & " " & quoted form of (contents of valueArg)
            end repeat
            do shell script cmd with administrator privileges
        end run"#,
        )
        .arg(env::current_exe()?)
        .arg(HELPER)
        .arg(&link.path)
        .arg(snapshot(link)?)
        .output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

// Dispatch before launch::prepare so the privileged process starts no UI,
// daemon or Host. Derive the source from this bundle and allow only known bins.
#[cfg(target_os = "macos")]
pub(crate) fn run_cli_helper() -> Option<Result<()>> {
    let mut args = env::args_os().skip(1);
    if args.next()? != HELPER {
        return None;
    }
    Some((|| {
        // SAFETY: geteuid takes no arguments and cannot fail.
        ensure!(
            unsafe { libc::geteuid() } == 0,
            "administrator privileges required"
        );
        let path = PathBuf::from(args.next().context("missing command")?);
        let expected = args.next().context("missing link")?;
        ensure!(
            args.next().is_none() && COMMANDS.iter().any(|p| path.as_os_str() == *p),
            "invalid command"
        );
        let target = source(Mode::Installed).context("missing bundled command")?;
        let link = replaceable(&path).with_context(|| path.display().to_string())?;
        ensure!(expected == snapshot(&link)?.as_str(), "{}", path.display());
        Staged::take(&path)?.finish(&target, &link)
    })())
}

#[cfg(test)]
#[test]
fn only_classic_and_dangling_links_are_replaceable() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("skiff");
    let gpui = tmp.path().join("gpui");
    fs::File::create(&gpui).unwrap();
    let classic = Path::new("Skiff.app/Contents/MacOS/skiff");
    let other = Path::new("OtherSkiff.app/Contents/MacOS/skiff");
    for path in [classic, other] {
        let file = tmp.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::File::create(file).unwrap();
    }

    for path in [classic, Path::new("missing")] {
        symlink(path, &dest).unwrap();
        let link = replaceable(&dest).unwrap();
        assert_eq!(link.broken, path != classic);
        replace_mac(&gpui, &link).unwrap();
        assert_eq!(dest.read_link().unwrap(), gpui);
        fs::remove_file(&dest).unwrap();
    }

    // The command changes while the dialog is open.
    symlink(classic, &dest).unwrap();
    let confirmed = replaceable(&dest).unwrap();
    fs::remove_file(&dest).unwrap();
    symlink(other, &dest).unwrap();
    assert!(replace_mac(&gpui, &confirmed).is_err());
    assert_eq!(dest.read_link().unwrap(), other);
    fs::remove_file(&dest).unwrap();
    fs::File::create(&dest).unwrap();
    assert!(replace_mac(&gpui, &confirmed).is_err());
    assert!(dest.symlink_metadata().unwrap().is_file());
}

#[cfg(test)]
#[test]
fn raced_file_is_restored_or_retained_without_clobbering_a_new_command() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("skiff");
    let target = tmp.path().join("gpui");
    for occupied in [false, true] {
        symlink("missing", &dest).unwrap();
        let confirmed = replaceable(&dest).unwrap();
        // A regular file arrives after the last check but before the move.
        fs::remove_file(&dest).unwrap();
        let original = fs::File::create(&dest).unwrap();
        let staged = Staged::take(&dest).unwrap();
        let backup = staged.directory.join("skiff");
        let newer = occupied.then(|| fs::File::create(&dest).unwrap());
        let error = staged.finish(&target, &confirmed).unwrap_err();
        let saved = if let Some(newer) = newer {
            assert_eq!(
                dest.symlink_metadata().unwrap().ino(),
                newer.metadata().unwrap().ino()
            );
            assert!(format!("{error:#}").contains(backup.to_str().unwrap()));
            backup
        } else {
            assert_eq!(
                backup
                    .parent()
                    .unwrap()
                    .symlink_metadata()
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::NotFound
            );
            dest.clone()
        };
        assert_eq!(
            saved.symlink_metadata().unwrap().ino(),
            original.metadata().unwrap().ino()
        );
        fs::remove_file(&dest).unwrap();
    }
}
