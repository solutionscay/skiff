//! Only GitHub's fixed GPUI channel and the matching versioned GPUI asset.
//! Never surface HTTP errors or redirect URLs in UI or logs.
mod native;
pub(super) use native::Install;

use std::{
    fs::{self, File, Permissions},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{digest, signature};
use semver::Version;
use url::Url;

const RELEASES: &str = "https://github.com/solutionscay/skiff/releases/download";
const MANIFEST: &str = "gpui-channel/latest-gpui.json";
const MAX_PACKAGE: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Package {
    Deb,
    Rpm,
    AppImage,
    Archive,
}

impl Package {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::AppImage => "AppImage",
            Self::Archive => "tar.gz",
        }
    }

    pub fn native(self) -> bool {
        matches!(self, Self::Deb | Self::Rpm)
    }

    pub fn installed() -> Result<Self> {
        let exe = std::env::current_exe()?;
        ensure!(exe.ends_with("lib/skiff-gpui/skiff-gpui"));
        let prefix = exe.ancestors().nth(3).unwrap();
        ensure!(prefix.join("bin/skiff-gpui").is_file());
        if prefix == Path::new("/usr") {
            return native::installed(env!("CARGO_PKG_VERSION"));
        }
        if crate::launch::is_appimage(&exe) {
            return Ok(Self::AppImage);
        }
        Ok(Self::Archive)
    }
}

#[derive(Clone)]
pub(super) struct Offer {
    pub version: Version,
    pub package: Package,
    url: String,
    name: String,
    sha256: [u8; 32],
}

/// The body and its length, when the server gives one.
fn get(url: &str, seconds: u64) -> Result<(impl Read, Option<u64>)> {
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .https_only(true)
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(seconds))
        .build();
    let mut response = agent.get(url).call()?;
    // GitHub serves release bytes via one temporary CDN URL. Do not let
    // the HTTP client follow arbitrary redirects, even from that CDN.
    if matches!(response.status(), 301 | 302 | 303 | 307 | 308) {
        let location = Url::parse(response.header("Location").unwrap_or_default())?;
        ensure!(
            location.scheme() == "https"
                && location.host_str() == Some("release-assets.githubusercontent.com")
                && location.port().is_none()
                && location.username().is_empty()
                && location.password().is_none()
                && location
                    .path()
                    .starts_with("/github-production-release-asset/")
        );
        response = agent.get(location.as_str()).call()?;
    }
    ensure!(response.status() == 200);
    let length = response
        .header("Content-Length")
        .and_then(|length| length.parse().ok());
    Ok((response.into_reader(), length))
}

fn small(url: &str, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    get(url, 20)?.0.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit);
    Ok(bytes)
}

pub(super) fn public_key() -> Option<[u8; 32]> {
    let encoded = include_bytes!("../../updater.pub").as_slice();
    let encoded = encoded.strip_suffix(b"\n").unwrap_or(encoded);
    let encoded = encoded.strip_suffix(b"\r").unwrap_or(encoded);
    STANDARD.decode(encoded).ok()?.try_into().ok()
}

pub(super) fn check(key: [u8; 32], package: Package) -> Result<Option<Offer>> {
    let url = format!("{RELEASES}/{MANIFEST}");
    let bytes = small(&url, 64 * 1024)?;
    let sig = small(&format!("{url}.sig"), 256)?;
    verified_offer(&key, &bytes, &sig, package)
}

fn verified_offer(key: &[u8], bytes: &[u8], sig: &[u8], package: Package) -> Result<Option<Offer>> {
    let signature = STANDARD.decode(std::str::from_utf8(sig)?.trim())?;
    ensure!(
        signature::UnparsedPublicKey::new(&signature::ED25519, key)
            .verify(bytes, &signature)
            .is_ok()
    );

    let feed: serde_json::Value = serde_json::from_slice(bytes)?;
    let version = Version::parse(feed["version"].as_str().unwrap_or_default())?;
    ensure!(version.pre.is_empty() && version.build.is_empty());
    if version <= Version::parse(env!("CARGO_PKG_VERSION"))? {
        return Ok(None);
    }
    let ext = package.extension();
    let asset = &feed["linux"]["x86_64"][ext];
    let name = format!("skiff-gpui-{version}-linux-x86_64.{ext}");
    let url = format!("{RELEASES}/gpui-v{version}/{name}");
    ensure!(asset["url"].as_str() == Some(url.as_str()));
    let hex = asset["sha256"].as_str().unwrap_or_default();
    ensure!(hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
    let mut sha256 = [0; 32];
    for (index, byte) in sha256.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16)?;
    }
    Ok(Some(Offer {
        version,
        package,
        url,
        name,
        sha256,
    }))
}

impl Offer {
    /// The release notes of this version on GitHub.
    pub fn notes_url(&self) -> String {
        format!(
            "https://github.com/solutionscay/skiff/releases/tag/gpui-v{}",
            self.version
        )
    }

    fn verify(&self, source: impl Read, dest: impl Write) -> Result<()> {
        self.copy_verified(source, dest, |_| {})
    }

    /// `seen` gets the byte count after each block.
    fn copy_verified(
        &self,
        mut source: impl Read,
        mut dest: impl Write,
        mut seen: impl FnMut(u64),
    ) -> Result<()> {
        let mut hash = digest::Context::new(&digest::SHA256);
        let mut buffer = [0; 65536];
        let mut total = 0;
        loop {
            let n = source.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(total <= MAX_PACKAGE);
            hash.update(&buffer[..n]);
            dest.write_all(&buffer[..n])?;
            seen(total);
        }
        ensure!(total > 0 && hash.finish().as_ref() == self.sha256);
        Ok(())
    }

    fn downloaded_file(&self, path: &Path) -> Result<File> {
        ensure!(path.file_name() == Some(self.name.as_ref()));
        if !self.package.native() {
            ensure!(path.is_file());
            return Ok(File::open(path)?);
        }
        ensure!(path.is_absolute());
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        ensure!(file.metadata()?.is_file());
        Ok(file)
    }

    /// Reuse a previous automatic download only after verifying it against
    /// today's signed offer. Installation still requires a click.
    pub fn automatic_download(&self) -> Result<PathBuf> {
        const LAST: &str = "desktop_update_file";
        if let Some(path) = crate::store::get(LAST).map(PathBuf::from)
            && self
                .downloaded_file(&path)
                .is_ok_and(|file| self.verify(file, std::io::sink()).is_ok())
        {
            return Ok(path);
        }
        let path = self.download(|_, _| {})?;
        if let Some(name) = path.to_str() {
            crate::store::set(LAST, Some(name));
        }
        Ok(path)
    }

    /// `seen` gets the bytes so far and the length, when the server gives one.
    pub fn download(&self, mut seen: impl FnMut(u64, Option<u64>)) -> Result<PathBuf> {
        let downloads = dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .ok_or_else(|| anyhow::anyhow!("Downloads"))?;
        fs::create_dir_all(&downloads)?;
        let folder = tempfile::Builder::new()
            .prefix("Skiff-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(downloads)?;
        let mut file = tempfile::NamedTempFile::new_in(folder.path())?;
        let (body, length) = get(&self.url, 300)?;
        self.copy_verified(body, &mut file, |done| seen(done, length))?;
        file.as_file().sync_all()?;
        let path = folder.path().join(&self.name);
        file.persist_noclobber(&path)?;
        let _ = folder.keep();
        Ok(path)
    }

    pub fn open(&self, path: &Path) -> Result<()> {
        ensure!(Package::installed()? == self.package);
        self.verify(self.downloaded_file(path)?, std::io::sink())?;
        let target = path.parent().ok_or_else(|| anyhow::anyhow!("Downloads"))?;
        ensure!(
            Command::new("/usr/bin/xdg-open")
                .arg(target)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success()
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    #[test]
    fn only_the_signed_gpui_upgrade_and_its_exact_bytes_are_accepted() {
        let generated = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let signer = Ed25519KeyPair::from_pkcs8(generated.as_ref()).unwrap();
        let key = signer.public_key().as_ref();
        let sign = |bytes: &[u8]| STANDARD.encode(signer.sign(bytes).as_ref());
        let newer = Version::parse(env!("CARGO_PKG_VERSION")).unwrap().major + 1;
        let url = format!("{RELEASES}/gpui-v{newer}.0.0/skiff-gpui-{newer}.0.0-linux-x86_64.deb");
        let payload = b"package";
        let hash: String = digest::digest(&digest::SHA256, payload)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut feed = serde_json::json!({
            "version": format!("{newer}.0.0"),
            "linux": {"x86_64": {"deb": {"url": url, "sha256": hash}}}
        });
        let bytes = format!("{feed}\n");
        let signature = sign(bytes.as_bytes());
        let verify = |data: &str, sig: &str| {
            verified_offer(key, data.as_bytes(), sig.as_bytes(), Package::Deb)
        };
        assert!(verify(bytes.trim_end(), &signature).is_err());
        let offer = verify(&bytes, &signature).unwrap().unwrap();
        offer.verify(&payload[..], std::io::sink()).unwrap();
        assert!(offer.verify(&b"other"[..], std::io::sink()).is_err());
        let wrong = bytes.replace("/gpui-v", "/tauri-v");
        assert!(verify(&wrong, &sign(wrong.as_bytes())).is_err());
        feed["version"] = "0.0.0".into();
        let old = feed.to_string();
        assert!(verify(&old, &sign(old.as_bytes())).unwrap().is_none());
    }
}
