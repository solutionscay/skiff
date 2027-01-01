//! Only the system authorization agent may ask for credentials. Both the
//! metadata reader and the installer receive the same sealed inode as fd 0.
//! pkexec closes higher descriptors and changes the working directory.
use std::{
    fs::{self, File, Permissions},
    io::{Read, Seek},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::{Command, Output, Stdio},
    time::Duration,
};

use anyhow::{Result, bail, ensure};
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};

use super::{MAX_PACKAGE, Offer, Package};

const APP: &str = "/usr/lib/skiff-gpui/skiff-gpui";
const DPKG_QUERY: &str = "/usr/bin/dpkg-query";
const DPKG: &str = "/usr/bin/dpkg";
const RPM: &str = "/usr/bin/rpm";
const INPUT: &str = "/proc/self/fd/0";
const RPM_FORMAT: &str = "--queryformat=%{NAME} %{EPOCHNUM} %{VERSION} %{RELEASE} %{ARCH}";

#[derive(Debug, PartialEq)]
pub(crate) enum Install {
    Installed,
    Cancelled,
    Authorization,
    Invalid,
    Failed,
    Unconfirmed,
}

fn trusted(path: &str) -> Result<()> {
    let meta = fs::metadata(path)?;
    ensure!(
        meta.is_file() && meta.uid() == 0 && meta.mode() & 0o022 == 0 && meta.mode() & 0o111 != 0
    );
    Ok(())
}

fn system(program: &str) -> Result<Command> {
    trusted(program)?;
    let mut cmd = Command::new(program);
    cmd.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}

fn matches_output(output: &Output, expected: &str) -> bool {
    output.status.success() && output.stdout == expected.as_bytes()
}

fn rpm_identity(version: &str) -> String {
    format!("skiff-gpui 0 {version} 1 x86_64")
}

pub(super) fn installed(version: &str) -> Result<Package> {
    trusted(APP)?;
    trusted("/usr/bin/skiff-gpui")?;
    if let Ok(mut query) = system(DPKG_QUERY)
        && matches_output(
            &query.args(["-S", APP]).output()?,
            &format!("skiff-gpui: {APP}\n"),
        )
        && matches_output(
            &system(DPKG_QUERY)?
                .args([
                    "-W",
                    "-f=${Status} ${Package} ${Version} ${Architecture}",
                    "skiff-gpui",
                ])
                .output()?,
            &format!("install ok installed skiff-gpui {version} amd64"),
        )
    {
        return Ok(Package::Deb);
    }
    if let Ok(mut query) = system(RPM)
        && matches_output(
            &query.args(["-q", RPM_FORMAT, "-f", APP]).output()?,
            &rpm_identity(version),
        )
    {
        return Ok(Package::Rpm);
    }
    bail!("unknown system package")
}

impl Offer {
    fn stage(&self, path: &Path) -> Result<File> {
        ensure!(self.package.native());
        let source = self.downloaded_file(path)?;
        let mut file = File::from(memfd_create(
            "skiff-update",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?);
        file.set_permissions(Permissions::from_mode(0o600))?;
        ensure!(std::io::copy(&mut source.take(MAX_PACKAGE + 1), &mut file)? <= MAX_PACKAGE);
        fcntl_add_seals(
            &file,
            SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
        )?;
        file.rewind()?;
        self.verify(&file, std::io::sink())?;
        file.rewind()?;
        Ok(file)
    }

    pub(crate) fn install(&self, path: &Path) -> Install {
        self.install_with(path, &System)
    }

    fn install_with(&self, path: &Path, installer: &impl Installer) -> Install {
        let Ok(file) = self.stage(path) else {
            return Install::Invalid;
        };
        let version = self.version.to_string();
        let (reader, args, expected) = match self.package {
            Package::Deb => (
                "/usr/bin/dpkg-deb",
                [
                    "--showformat=${Package} ${Version} ${Architecture}",
                    "--show",
                    INPUT,
                ],
                format!("skiff-gpui {version} amd64"),
            ),
            Package::Rpm => (RPM, ["-qp", RPM_FORMAT, INPUT], rpm_identity(&version)),
            _ => return Install::Invalid,
        };
        match installer.inspect(reader, &args, &file) {
            Ok(output) if matches_output(&output, &expected) => {}
            Ok(_) => return Install::Invalid,
            Err(_) => return Install::Failed,
        }
        if installer.current().ok() != Some(self.package) {
            return Install::Unconfirmed;
        }
        let args: &[&str] = match self.package {
            Package::Deb => &[DPKG, "--refuse-downgrade", "--install", INPUT],
            Package::Rpm => &[RPM, "--upgrade", INPUT],
            _ => return Install::Invalid,
        };
        match installer.run(args, file) {
            Ok(Some(127)) => Install::Authorization,
            Ok(Some(126)) => Install::Cancelled,
            Ok(Some(0)) if installer.confirm(&version).ok() == Some(self.package) => {
                Install::Installed
            }
            Ok(Some(0)) => Install::Unconfirmed,
            _ => Install::Failed,
        }
    }

    pub(crate) fn restart(&self) -> Result<()> {
        ensure!(self.package.native() && installed(&self.version.to_string())? == self.package);
        // current_exe may now name a deleted inode. Start the new client as
        // the installed app: it manages the shared skiffd, so it can reload
        // it onto the new bundle or restart it. A private test socket stays
        // private: the new client inherits SKIFF_SOCKET.
        let mut client = Command::new(APP);
        client.env_remove("APPIMAGE").env_remove("SKIFF_HOST_BIN");
        let mut child = client.spawn()?;
        std::thread::sleep(Duration::from_secs(1));
        ensure!(child.try_wait()?.is_none());
        Ok(())
    }
}

trait Installer {
    fn current(&self) -> Result<Package>;
    fn inspect(&self, reader: &str, args: &[&str], file: &File) -> Result<Output>;
    fn run(&self, args: &[&str], file: File) -> Result<Option<i32>>;
    fn confirm(&self, version: &str) -> Result<Package>;
}

struct System;

impl Installer for System {
    fn current(&self) -> Result<Package> {
        Package::installed()
    }

    fn inspect(&self, reader: &str, args: &[&str], file: &File) -> Result<Output> {
        Ok(system(reader)?
            .args(args)
            .stdin(file.try_clone()?)
            .output()?)
    }

    fn run(&self, args: &[&str], file: File) -> Result<Option<i32>> {
        trusted(args[0])?;
        let status = system("/usr/bin/pkexec")?
            .arg("--disable-internal-agent")
            .args(args)
            .stdin(file)
            .stdout(Stdio::null())
            .status()?;
        Ok(status.code())
    }

    fn confirm(&self, version: &str) -> Result<Package> {
        installed(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::digest::{SHA256, digest};
    use std::{cell::Cell, io::Write, os::unix::process::ExitStatusExt, process::ExitStatus};

    struct Fake<'a> {
        package: Package,
        path: &'a Path,
        code: i32,
        confirmed: bool,
        calls: Cell<usize>,
    }

    impl Installer for Fake<'_> {
        fn current(&self) -> Result<Package> {
            Ok(self.package)
        }

        fn inspect(&self, reader: &str, args: &[&str], file: &File) -> Result<Output> {
            assert_eq!(args.last(), Some(&INPUT));
            assert_eq!(file.metadata()?.mode() & 0o777, 0o600);
            let identity = match reader {
                "/usr/bin/dpkg-deb" => "skiff-gpui 1.2.3 amd64",
                RPM => "skiff-gpui 0 1.2.3 1 x86_64",
                _ => panic!("unexpected metadata reader"),
            };
            Ok(Output {
                status: ExitStatus::from_raw(0),
                stdout: identity.into(),
                stderr: vec![],
            })
        }

        fn run(&self, args: &[&str], mut file: File) -> Result<Option<i32>> {
            self.calls.set(self.calls.get() + 1);
            match self.package {
                Package::Deb => assert_eq!(
                    args,
                    [
                        "/usr/bin/dpkg",
                        "--refuse-downgrade",
                        "--install",
                        "/proc/self/fd/0"
                    ]
                ),
                Package::Rpm => assert_eq!(args, ["/usr/bin/rpm", "--upgrade", "/proc/self/fd/0"]),
                _ => panic!("unexpected installer"),
            }
            // Replace the download during authorization. Only sealed bytes
            // should reach the installer, even through a writable descriptor.
            fs::remove_file(self.path)?;
            fs::write(self.path, b"replacement")?;
            assert!(file.write_all(b"other").is_err());
            assert!(file.set_len(0).is_err());
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            assert_eq!(bytes, b"package");
            Ok(Some(self.code))
        }

        fn confirm(&self, version: &str) -> Result<Package> {
            assert_eq!(self.code, 0);
            assert_eq!(version, "1.2.3");
            ensure!(self.confirmed);
            Ok(self.package)
        }
    }

    #[test]
    fn native_install_requires_verified_bytes_and_confirmed_success() -> Result<()> {
        let folder = tempfile::tempdir()?;
        for package in [Package::Deb, Package::Rpm] {
            let mut offer = Offer {
                version: "1.2.3".parse()?,
                package,
                name: format!("skiff-gpui-1.2.3-linux-x86_64.{}", package.extension()),
                url: String::new(),
                sha256: digest(&SHA256, b"package").as_ref().try_into().unwrap(),
            };
            let path = folder.path().join(&offer.name);
            let mut fake = Fake {
                package,
                path: &path,
                code: 0,
                confirmed: true,
                calls: Cell::new(0),
            };
            for (code, confirmed, expected) in [
                (0, true, Install::Installed),
                (126, false, Install::Cancelled),
                (127, false, Install::Authorization),
                (1, false, Install::Failed),
                (0, false, Install::Unconfirmed),
            ] {
                fs::write(&path, b"package")?;
                fake.code = code;
                fake.confirmed = confirmed;
                fake.calls.set(0);
                assert_eq!(offer.install_with(&path, &fake), expected);
                assert_eq!(offer.install_with(&path, &fake), Install::Invalid);
                assert_eq!(fake.calls.get(), 1);
            }
            fs::write(&path, b"package")?;
            fake.package = Package::Archive;
            assert_eq!(offer.install_with(&path, &fake), Install::Unconfirmed);
            offer.version = "1.2.4".parse()?;
            assert_eq!(offer.install_with(&path, &fake), Install::Invalid);
            assert_eq!(fake.calls.get(), 1);
        }
        Ok(())
    }
}
