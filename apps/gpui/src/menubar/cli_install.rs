//! Only the confirmed Help action writes a link. Never reclaim a command,
//! even a broken link or a different installation of Skiff.
use crate::{i18n::local, launch::Mode};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs, io,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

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

// Also check common shell locations missing from a desktop launcher's PATH.
// Do not run an unknown command to identify it.
fn existing(
    bundled: &Path,
    target: &Path,
    dirs: impl Iterator<Item = PathBuf>,
) -> Result<Option<PathBuf>> {
    let mut current = None;
    for dir in dirs {
        let dest = dir.join("skiff");
        // skiffd prepends its private bin folder in a pane. It does not
        // put the command on PATH in an external shell.
        if dest == bundled || dest == target {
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

pub(super) fn install(bundled: PathBuf) -> Result<PathBuf> {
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

    let current = existing(&bundled, &target, dirs.into_iter())?;
    #[cfg(target_os = "linux")]
    if target != bundled {
        persist(&bundled, &target)?;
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
