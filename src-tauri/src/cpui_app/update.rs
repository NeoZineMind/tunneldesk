//! Windows updates use the same pinned signing key as Tauri. The signed payload
//! binds the installer digest to its product, version and architecture.
use super::{Desk, Event, Job, Sink};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use reqwest::{redirect, Client, Url};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::sync::oneshot;

const RELEASES: &str = "https://github.com/NeoZineMind/tunneldesk/releases";
const MAX_INSTALLER: usize = 128 * 1024 * 1024;
const MAX_METADATA: usize = 64 * 1024;
pub(super) const VERSION: &str = env!("CARGO_PKG_VERSION");

fn arch() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("x64"),
        ("windows", "aarch64") => Ok("arm64"),
        _ => anyhow::bail!("仅支持 Windows x64 和 ARM64 自动更新"),
    }
}

#[derive(Deserialize)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Release {
    product: String,
    pub version: String,
    arch: String,
    pub size: usize,
    sha256: String,
}

fn public_key() -> Result<String> {
    let config: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json"))?;
    Ok(config["plugins"]["updater"]["pubkey"]
        .as_str()
        .context("缺少更新公钥")?
        .to_owned())
}

fn verify(key: &str, signature: &str, bytes: &[u8]) -> Result<()> {
    let decode = |s: &str| -> Result<_> { Ok(String::from_utf8(STANDARD.decode(s.trim())?)?) };
    let key = PublicKey::decode(&decode(key)?)?;
    let signature = Signature::decode(&decode(signature)?)?;
    key.verify(bytes, &signature, true)?;
    Ok(())
}

impl Release {
    fn signed(data: &[u8], key: &str, target: &str) -> Result<Self> {
        ensure!(data.len() <= MAX_METADATA, "更新信息过大");
        let envelope: Envelope = serde_json::from_slice(data).context("无法解析更新信息")?;
        let payload = STANDARD
            .decode(envelope.payload)
            .context("更新信息编码无效")?;
        verify(key, &envelope.signature, &payload).context("更新签名校验失败")?;
        let release: Self = serde_json::from_slice(&payload).context("更新信息格式无效")?;
        release.validate(target)?;
        Ok(release)
    }

    fn validate(&self, target: &str) -> Result<Version> {
        ensure!(
            self.product == "tunneldesk-cpui" && self.arch == target,
            "更新与当前应用或架构不符"
        );
        let version = Version::parse(&self.version).context("更新版本号无效")?;
        ensure!(
            version.pre.is_empty() && version.build.is_empty(),
            "仅允许更新到正式版"
        );
        ensure!(
            (1..=MAX_INSTALLER).contains(&self.size)
                && self.sha256.len() == 64
                && self.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "更新文件信息无效"
        );
        Ok(version)
    }

    fn newer(&self) -> Result<bool> {
        Ok(self.validate(arch()?)? > Version::parse(VERSION)?)
    }

    fn url(&self) -> String {
        // Never consume an executable URL or argument from the network.
        format!(
            "{RELEASES}/download/v{0}/tunneldesk-v{0}-windows-{1}-setup.exe",
            self.version, self.arch
        )
    }

    fn verify_installer(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() == self.size && format!("{:x}", Sha256::digest(bytes)) == self.sha256,
            "安装包校验失败，请重新下载"
        );
        Ok(())
    }
}

fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
            )
        )
}

async fn download(
    url: &str,
    limit: usize,
    timeout: u64,
    mut progress: impl FnMut(usize),
) -> Result<Vec<u8>> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let url = Url::parse(url)?;
    ensure!(allowed(&url), "更新地址无效");
    let client = Client::builder()
        .https_only(true)
        .user_agent(concat!("TunnelDesk/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(timeout))
        .redirect(redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !allowed(attempt.url()) {
                attempt.error("invalid update redirect")
            } else {
                attempt.follow()
            }
        }))
        .build()?;
    let mut response = client
        .get(url)
        .send()
        .await
        .context("无法连接到 GitHub，请检查网络后重试")?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "GitHub 下载失败（{}）",
        response.status()
    );
    if let Some(n) = response.content_length() {
        ensure!(n <= limit as u64, "更新文件超出预期大小");
    }
    let mut data = Vec::new();
    let mut percent = 0;
    while let Some(chunk) = response.chunk().await.context("下载中断，请重试")? {
        ensure!(chunk.len() <= limit - data.len(), "更新文件超出预期大小");
        data.extend_from_slice(&chunk);
        let p = data.len() * 100 / limit;
        if p != percent {
            percent = p;
            progress(percent);
        }
    }
    Ok(data)
}

pub(super) async fn check() -> Result<Option<Release>> {
    let target = arch()?;
    let url = format!("{RELEASES}/latest/download/cpui-windows-{target}.json");
    let data = download(&url, MAX_METADATA, 25, |_| {}).await?;
    let release = Release::signed(&data, &public_key()?, target)?;
    Ok(release.newer()?.then_some(release))
}

pub(super) async fn install(
    release: Release,
    sink: &Sink,
    cancel: oneshot::Receiver<()>,
) -> Result<()> {
    ensure!(release.newer()?, "当前已是最新版本");
    let url = release.url();
    let bytes = tokio::select! {
        biased;
        _ = cancel => anyhow::bail!("更新已取消"),
        result = download(&url, release.size, 300, |p| sink.send(Event::Download(p))) => result?,
    };
    release.verify_installer(&bytes)?;
    launch(&release, &bytes)
}

#[cfg(windows)]
fn launch(release: &Release, bytes: &[u8]) -> Result<()> {
    use std::{
        fs::OpenOptions,
        io::{Read, Write},
        os::windows::fs::OpenOptionsExt,
        process::Command,
    };
    let dir = tempfile::Builder::new()
        .prefix("TunnelDesk-update-")
        .tempdir()?;
    let mut file = tempfile::Builder::new()
        .suffix(".exe")
        .tempfile_in(dir.path())?;
    file.write_all(bytes)?;
    file.flush()?;
    let path = file.into_temp_path();
    // Recheck the on-disk file while preventing writes and replacement through
    // CreateProcess. The app exits only once Windows has mapped the installer.
    let mut guard = OpenOptions::new().read(true).share_mode(1).open(&path)?;
    let mut disk = Vec::new();
    (&mut guard)
        .take(release.size as u64 + 1)
        .read_to_end(&mut disk)?;
    release.verify_installer(&disk)?;
    Command::new(&path)
        .current_dir(dir.path())
        .args(["/P", "/UPDATE", "/R"])
        .spawn()
        .context("无法启动安装程序，请重试")?;
    Ok(())
}

#[cfg(not(windows))]
fn launch(_: &Release, _: &[u8]) -> Result<()> {
    anyhow::bail!("仅支持 Windows 自动更新")
}

#[derive(Default)]
pub(super) struct Updates {
    pub checking: bool,
    pub available: Option<Release>,
    pub status: String,
    pub cancel: Option<oneshot::Sender<()>>,
    pub percent: usize,
}

impl Desk {
    pub(super) fn check_updates(&mut self) {
        if self.updates.checking || self.updates.cancel.is_some() {
            return;
        }
        if self.tx.send(Job::CheckUpdate).is_ok() {
            self.updates.checking = true;
        } else {
            self.error("后台服务不可用，请重新打开应用");
        }
    }

    pub(super) fn update_checked(&mut self, result: Result<Option<Release>, String>) {
        self.updates.checking = false;
        self.updates.status = match result {
            Ok(release) => {
                self.updates.available = release;
                if self.updates.available.is_some() {
                    String::new()
                } else {
                    "已是最新版本".into()
                }
            }
            Err(e) => e,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpui_app::Action;

    fn example() -> Release {
        Release {
            product: "tunneldesk-cpui".into(),
            version: "999.0.0".into(),
            arch: arch().unwrap().into(),
            size: 3,
            sha256: format!("{:x}", Sha256::digest(b"abc")),
        }
    }

    #[test]
    fn accepts_only_newer_stable_windows_installers() {
        let mut release = example();
        assert!(release.newer().unwrap());
        assert_eq!(
            release.url(),
            format!(
                "{RELEASES}/download/v999.0.0/tunneldesk-v999.0.0-windows-{}-setup.exe",
                arch().unwrap()
            )
        );
        for version in ["0.0.1", VERSION] {
            release.version = version.into();
            assert!(!release.newer().unwrap());
        }
        for version in ["999.0.0-rc.1", "999.0.0+build", "../payload", ""] {
            release.version = version.into();
            assert!(release.newer().is_err());
        }
        let mut release = example();
        release.sha256 = "z".repeat(64);
        assert!(release.newer().is_err());
        release = example();
        assert!(release.validate("other").is_err());
        release.size = MAX_INSTALLER + 1;
        assert!(release.newer().is_err());
        release = example();
        release.product.clear();
        assert!(release.newer().is_err());
        assert!(Release::signed(b"{}", &public_key().unwrap(), "x64").is_err());
    }

    #[test]
    fn rejects_unsigned_substitutions_and_untrusted_redirects() {
        let release = example();
        assert!(release.verify_installer(b"abc").is_ok());
        assert!(release.verify_installer(b"abd").is_err());
        assert!(release.verify_installer(b"ab").is_err());
        assert!(allowed(&Url::parse(&release.url()).unwrap()));
        for url in [
            "http://github.com",
            "https://github.com.example.org",
            "https://github.com:8443",
            "https://example.com@github.com",
        ] {
            assert!(!allowed(&Url::parse(url).unwrap()));
        }
    }

    #[test]
    fn update_check_is_independent_of_saves_and_installation_requires_idle_state() {
        let (mut desk, jobs) = Desk::new();
        desk.loaded = true;
        desk.draft.dirty = true;
        desk.check_updates();
        desk.check_updates();
        assert!(matches!(jobs.try_recv(), Ok(Job::CheckUpdate)));
        assert!(jobs.try_recv().is_err());
        assert!(!desk.busy);
        desk.update_checked(Ok(Some(example())));
        desk.request(Action::Install(Box::new(example())));
        assert!(matches!(desk.pending, Some(Action::Install(_))));
        assert!(jobs.try_recv().is_err());
        desk.pending = None;
        desk.draft.dirty = false;
        desk.view.status.running = true;
        desk.request(Action::Install(Box::new(example())));
        assert!(jobs.try_recv().is_err());
        desk.view.status.running = false;
        desk.request(Action::Install(Box::new(example())));
        assert!(matches!(jobs.try_recv(), Ok(Job::Install(..))));
        assert!(desk.busy && desk.updates.cancel.is_some());
    }

    #[tokio::test]
    async fn cancellation_stops_before_download_or_execution() {
        let (desk, _) = Desk::new();
        let (tx, rx) = oneshot::channel();
        tx.send(()).unwrap();
        let result = install(example(), &desk.sink, rx).await;
        assert_eq!(result.unwrap_err().to_string(), "更新已取消");
    }

    // Invoked explicitly by CI after signing. The key override only exists in the
    // test binary, and lets development exercise the protocol with a disposable key.
    #[test]
    #[ignore = "requires signed Windows release files"]
    fn verify_signed_windows_artifacts() -> Result<()> {
        use std::{env, fs, path::PathBuf};
        let dir = PathBuf::from(env::var("CPUI_ARTIFACT_DIR")?);
        let target = env::var("CPUI_ARTIFACT_ARCH")?;
        let key = match env::var("CPUI_TEST_PUBLIC_KEY") {
            Ok(path) => fs::read_to_string(path)?,
            Err(_) => public_key()?,
        };
        let metadata = fs::read(dir.join(format!("cpui-windows-{target}.json")))?;
        let release = Release::signed(&metadata, &key, &target)?;
        assert_eq!(release.version, VERSION);
        let name = format!("tunneldesk-v{VERSION}-windows-{target}-setup.exe");
        let mut data = fs::read(dir.join(&name))?;
        release.verify_installer(&data)?;
        let sig = fs::read_to_string(dir.join(format!("{name}.sig")))?;
        verify(&key, &sig, &data)?;
        data[0] ^= 1;
        assert!(verify(&key, &sig, &data).is_err());
        assert!(release.verify_installer(&data).is_err());
        assert!(Release::signed(&metadata, &key, "wrong-arch").is_err());
        let mut envelope: serde_json::Value = serde_json::from_slice(&metadata)?;
        envelope["payload"] = STANDARD.encode(b"{}").into();
        assert!(Release::signed(&serde_json::to_vec(&envelope)?, &key, &target).is_err());
        Ok(())
    }

    // Read-only post-release check. Exercises the production client, public CDN
    // redirects, both architectures and the original Tauri upgrade path.
    #[tokio::test]
    #[ignore = "requires the current version to be published on GitHub"]
    async fn verify_published_windows_updates() -> Result<()> {
        let latest = download(
            &format!("{RELEASES}/latest/download/latest.json"),
            MAX_METADATA,
            30,
            |_| {},
        )
        .await?;
        let latest: serde_json::Value = serde_json::from_slice(&latest)?;
        let key = public_key()?;
        assert_eq!(latest["version"], format!("v{VERSION}"));
        for (target, cpu) in [("x64", "x86_64"), ("arm64", "aarch64")] {
            let metadata = download(
                &format!("{RELEASES}/latest/download/cpui-windows-{target}.json"),
                MAX_METADATA,
                30,
                |_| {},
            )
            .await?;
            let release = Release::signed(&metadata, &key, target)?;
            assert_eq!(release.version, VERSION);
            let bytes = download(&release.url(), release.size, 120, |_| {}).await?;
            release.verify_installer(&bytes)?;
            for suffix in ["", "-nsis"] {
                let entry = &latest["platforms"][format!("windows-{cpu}{suffix}")];
                assert_eq!(entry["url"], release.url());
                verify(
                    &key,
                    entry["signature"].as_str().context("missing signature")?,
                    &bytes,
                )?;
            }
        }
        assert!(check().await?.is_none());
        Ok(())
    }
}
