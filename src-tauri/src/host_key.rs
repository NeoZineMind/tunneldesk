//! The trust store lives outside profile exports, settings and backup restores.
use std::{collections::BTreeMap, io::ErrorKind, path::Path, sync::Arc, time::Duration};

use russh::client;
use ssh_key::{HashAlg, PublicKey};
#[cfg(feature = "tauri-ui")]
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::config;
use crate::error::{AppError, AppResult};
use crate::model::SshSettings;

pub(crate) trait Prompt: Send + Sync {
    fn confirm(
        &self,
        title: &str,
        action: &str,
        body: String,
    ) -> tokio::sync::oneshot::Receiver<bool>;
}

#[cfg(feature = "tauri-ui")]
impl Prompt for tauri::AppHandle {
    fn confirm(
        &self,
        title: &str,
        action: &str,
        body: String,
    ) -> tokio::sync::oneshot::Receiver<bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.dialog()
            .message(body)
            .title(title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                action.into(),
                "取消".into(),
            ))
            .show(move |accepted| {
                let _ = tx.send(accepted);
            });
        rx
    }
}

type Pins = BTreeMap<String, String>;
static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn endpoint(ssh: &SshSettings) -> String {
    format!("[{}]:{}", ssh.host.trim().to_ascii_lowercase(), ssh.port)
}

fn read(path: &Path) -> AppResult<Pins> {
    match std::fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Pins::new()),
        Err(e) => Err(e.into()),
    }
}

fn remember(path: &Path, address: &str, previous: Option<&str>, current: &str) -> AppResult<()> {
    let _guard = WRITE
        .lock()
        .map_err(|_| AppError::Message("指纹存储不可用".into()))?;
    let mut pins = read(path)?;
    let saved = pins.get(address).map(String::as_str);
    if saved == Some(current) {
        return Ok(());
    }
    if saved != previous {
        return Err(AppError::Message("已保存的指纹发生变化，请重新核对".into()));
    }
    pins.insert(address.to_owned(), current.to_owned());
    config::write_json_atomic(path.to_path_buf(), &pins)
}

pub(crate) struct ClientHandler(pub(crate) Option<String>);

impl client::Handler for ClientHandler {
    type Error = AppError;

    async fn check_server_key(&mut self, key: &PublicKey) -> AppResult<bool> {
        let actual = key.fingerprint(HashAlg::Sha256).to_string();
        match self.0.as_deref() {
            // A discovery handshake never proceeds to authentication.
            None => Err(AppError::PresentedKey(actual)),
            Some(pin) if pin == actual => Ok(true),
            Some(pin) => Err(AppError::HostKey(format!(
                "SSH 主机指纹已变化，已阻止认证。原指纹 {pin}，当前 {actual}。请联系管理员核实后在隧道页重新核对指纹"
            ))),
        }
    }
}

pub(crate) async fn discover(ssh: &SshSettings) -> AppResult<String> {
    let result = tokio::time::timeout(
        Duration::from_secs(12),
        client::connect(
            Arc::new(client::Config::default()),
            (ssh.host.trim(), ssh.port),
            ClientHandler(None),
        ),
    )
    .await
    .map_err(|_| AppError::Ssh("获取 SSH 指纹超时".into()))?;
    match result {
        Err(AppError::PresentedKey(key)) => Ok(key),
        Err(error) => Err(error),
        Ok(_) => Err(AppError::HostKey("未取得 SSH 指纹".into())),
    }
}

// Only a manual action can prompt. Rotation additionally requires the dedicated
// verification button. Authentication always verifies the key again on its own socket.
pub(crate) async fn resolve(
    ssh: &SshSettings,
    app: Option<&dyn crate::host_key::Prompt>,
    review: bool,
) -> AppResult<String> {
    let address = endpoint(ssh);
    let path = config::app_dir()?.join("known_hosts.json");
    let previous = read(&path)?.remove(&address);
    if let Some(pin) = &previous {
        if !review {
            return Ok(pin.clone());
        }
    }
    let app = app.ok_or_else(|| {
        AppError::HostKey(format!(
            "尚未确认 {address} 的 SSH 指纹，请在隧道页手动核对后再启动"
        ))
    })?;
    let actual = discover(ssh).await?;
    if previous.as_ref() == Some(&actual) {
        return Ok(actual);
    }
    let (title, action, intro) = match &previous {
        Some(old) => (
            "警告：SSH 服务器身份发生变化",
            "已核实，替换指纹",
            format!("可能存在连接劫持风险。\n原指纹\n{old}\n"),
        ),
        None => (
            "首次连接 SSH 服务器",
            "已核实，信任此主机",
            "本机尚未信任此服务器。".into(),
        ),
    };
    let body = format!("{address}\n{intro}\n当前指纹\n{actual}\n\n请通过独立渠道向管理员核对指纹。无法确认时请取消。");
    let rx = app.confirm(title, action, body);
    if rx.await != Ok(true) {
        return Err(AppError::HostKey("未确认服务器身份，已取消连接".into()));
    }
    remember(&path, &address, previous.as_deref(), &actual)?;
    Ok(actual)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_scoped_by_host_and_port_and_cannot_be_silently_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("known_hosts.json");
        let mut ssh = SshSettings {
            host: "DB.EXAMPLE".into(),
            ..Default::default()
        };
        let addr = endpoint(&ssh);
        remember(&path, &addr, None, "one").unwrap();
        ssh.host = "db.example".into();
        assert_eq!(read(&path).unwrap()[&endpoint(&ssh)], "one");
        ssh.port = 2222;
        assert!(!read(&path).unwrap().contains_key(&endpoint(&ssh)));
        assert!(remember(&path, &addr, None, "two").is_err());
        remember(&path, &addr, Some("one"), "two").unwrap();
        assert!(remember(&path, &addr, Some("one"), "three").is_err());
        assert_eq!(read(&path).unwrap()[&addr], "two");
        std::fs::write(&path, b"bad").unwrap();
        assert!(read(&path).is_err());
    }
}
