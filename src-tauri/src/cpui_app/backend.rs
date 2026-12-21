use std::path::PathBuf;
use std::sync::{mpsc, Arc, OnceLock};
use std::time::Duration;

use super::{
    mapping::{ListenerRequest, ListenerResult},
    update::{self, Release},
    workspace::Workspace,
};
use crate::{
    commands as api, config, host_key, hosts,
    model::*,
    monitor,
    profile_transfer::{self, TunnelMapping},
    startup,
    state::AppState,
};
use anyhow::{ensure, Result};
use cpui::Waker;
use tokio::sync::oneshot;

pub(super) struct Secret {
    pub id: String,
    pub passphrase: bool,
    pub value: String,
}

pub(super) enum Job {
    Load(bool),
    Save(Box<Workspace>, Option<Secret>),
    Start(Option<StartMode>),
    Retry,
    Stop,
    Preflight,
    Repair,
    Test(String),
    Review(String),
    Probe(String),
    RemoveSecret(String, bool),
    Listener(ListenerRequest),
    Logs,
    OpenLogs,
    Backup,
    Restore(String, String),
    DeleteBackup(String),
    Export(PathBuf),
    Import(ProfilesFile, Vec<TunnelMapping>),
    Login(bool),
    CheckUpdate,
    Install(Box<Release>, oneshot::Receiver<()>),
    Quit,
}

pub(super) struct Question {
    pub title: String,
    pub action: String,
    pub body: String,
    pub reply: oneshot::Sender<bool>,
}

pub(super) enum Event {
    Ready(Box<Snapshot>),
    Committed(Box<Workspace>),
    Status(Box<AppStatus>),
    Live(Vec<ServiceStatus>),
    Prompt(Question),
    Issues(Vec<StartupIssue>),
    Listener(ListenerResult),
    Logs(Vec<LogEntry>),
    Login(Result<bool, String>),
    CheckDue,
    Checked(Result<Option<Release>, String>),
    Download(usize),
    Done(Result<String, String>),
    #[cfg(windows)]
    TrayTheme(bool),
    Show,
    AskQuit,
    Quit,
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub data: Workspace,
    pub status: AppStatus,
    pub backups: Vec<ConfigBackupInfo>,
    pub credentials: Vec<(String, bool, bool)>,
}

#[derive(Clone)]
pub(super) struct Sink {
    pub tx: mpsc::Sender<Event>,
    pub wake: Arc<OnceLock<Waker>>,
}

impl Sink {
    pub fn send(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            if let Some(w) = self.wake.get() {
                w.wake();
            }
        }
    }
}
impl host_key::Prompt for Sink {
    fn confirm(&self, title: &str, action: &str, body: String) -> oneshot::Receiver<bool> {
        let (reply, rx) = oneshot::channel();
        self.send(Event::Prompt(Question {
            title: title.into(),
            action: action.into(),
            body,
            reply,
        }));
        rx
    }
}

struct Worker {
    state: Arc<AppState>,
    sink: Sink,
    current: Workspace,
    loaded: bool,
    cleanup_pending: bool,
}

fn command<T>(r: Result<T, String>) -> Result<T> {
    r.map_err(anyhow::Error::msg)
}

impl Worker {
    fn running(&self) -> bool {
        self.state
            .tunnels
            .lock()
            .map(|t| !t.is_empty())
            .unwrap_or(true)
    }

    fn refresh(&mut self) -> Result<()> {
        self.publish(Workspace::load()?)
    }

    fn publish(&mut self, data: Workspace) -> Result<()> {
        // Keep the persisted revision authoritative even when status or
        // backup enumeration fails after writing the configuration.
        monitor::configure(&data.settings.behavior);
        self.current = data.clone();
        let status = command(api::get_status_for_state(&self.state))?;
        let backups = command(api::list_config_backups())?;
        let credentials = data
            .settings
            .tunnels
            .iter()
            .map(|t| {
                let has = |pass| {
                    crate::credential::has_secret(&crate::credential::secret_key(&t.id, pass))
                };
                (t.id.clone(), has(false), has(true))
            })
            .collect();
        self.loaded = true;
        self.sink.send(Event::Ready(Box::new(Snapshot {
            data,
            status,
            backups,
            credentials,
        })));
        Ok(())
    }

    fn status(&self, status: AppStatus) {
        self.sink.send(Event::Status(Box::new(status)));
    }

    async fn perform(&mut self, job: Job) -> Result<String> {
        use Job::*;
        let state = self.state.clone();
        if matches!(job, Quit) {
            if self.running() || self.cleanup_pending {
                self.cleanup_pending = self.current.settings.behavior.cleanup_on_exit;
                command(api::shutdown(&state, self.cleanup_pending).await)?;
            }
            self.sink.send(Event::Quit);
            return Ok(String::new());
        }
        if matches!(job, Stop) {
            self.cleanup_pending = true;
            self.status(command(api::stop_profile_for_core(&state).await)?);
            self.cleanup_pending = false;
            return Ok("服务已停止，受管 hosts 映射已清理".into());
        }
        if matches!(
            job,
            Load(_) | Save(..) | Restore(..) | Import(..) | Repair | Login(_) | RemoveSecret(..)
        ) {
            ensure!(!self.running(), "请先停止当前环境");
        }
        if !matches!(job, Load(_) | Logs | OpenLogs | Probe(_) | Repair) {
            ensure!(self.loaded, "请先加载有效配置");
            self.current.check(&config::app_dir()?)?;
        }
        match job {
            Install(release, cancel) => {
                ensure!(
                    !self.running() && !self.cleanup_pending,
                    "请先停止环境并完成清理"
                );
                update::install(*release, &self.sink, cancel).await?;
                self.sink.send(Event::Quit);
                Ok(String::new())
            }
            Load(first) => {
                self.refresh()?;
                let behavior = &self.current.settings.behavior;
                if first && behavior.auto_repair_on_start && hosts::can_write_hosts() {
                    hosts::remove_block_without_elevation()?;
                    self.status(command(api::get_status_for_state(&state))?);
                }
                if first && behavior.auto_start_profile && self.current.profile().enabled {
                    let status =
                        command(api::start_profile_with_mode(&state, None, false, None).await)?;
                    self.status(status);
                }
                let sink = self.sink.clone();
                tokio::task::spawn_blocking(move || {
                    #[cfg(windows)]
                    if first && !cfg!(debug_assertions) {
                        if let Err(e) = startup::migrate_windows_launch_at_login() {
                            tracing::warn!("Startup migration failed: {e}");
                        }
                    }
                    sink.send(Event::Login(
                        startup::launch_at_login_enabled_checked().map_err(|e| e.to_string()),
                    ))
                });
                Ok(String::new())
            }
            Save(mut next, secret) => {
                next.save(&self.current, &config::app_dir()?)?;
                let result =
                    secret.map(|s| api::save_tunnel_password(s.id, s.value, Some(s.passphrase)));
                let mut message = String::from("配置已保存");
                if let Err(e) = self.publish(*next) {
                    self.sink
                        .send(Event::Committed(Box::new(self.current.clone())));
                    message.push_str(&format!("，状态或备份列表刷新失败，请手动刷新。{e}"));
                }
                if let Some(Err(e)) = result {
                    anyhow::bail!("{message}。凭据写入失败，输入已保留，请重试。{e}")
                }
                Ok(message)
            }
            Start(_) | Retry => {
                ensure!(self.current.profile().enabled, "当前环境已停用");
                let retry = matches!(job, Retry);
                let mode = if let Start(m) = job {
                    m
                } else {
                    Some(StartMode::Partial)
                };
                let status = command(
                    api::start_profile_with_mode(&state, mode, retry, Some(&self.sink)).await,
                )?;
                self.status(status);
                Ok(String::new())
            }
            Preflight => {
                let issues = command(api::check_profile_start_for_core(&state).await)?;
                let count = issues.len();
                self.sink.send(Event::Issues(issues));
                Ok(if count == 0 {
                    "未发现本地监听冲突".into()
                } else {
                    format!("发现 {count} 项监听问题")
                })
            }
            Test(id) => {
                command(api::test_ssh_for_core(&self.sink, id).await)?;
                Ok("SSH 身份验证成功".into())
            }
            Review(id) => Ok(format!(
                "已核对指纹  {}",
                command(api::review_host_key_for_core(&self.sink, &state, id).await)?
            )),
            Probe(id) => {
                let result = command(api::test_service_for_core(&state, id).await)?;
                self.status(command(api::get_status_for_state(&state))?);
                Ok(result.message)
            }
            Repair => {
                command(api::repair_hosts_for_core(&state).await)?;
                self.cleanup_pending = false;
                self.status(command(api::get_status_for_state(&state))?);
                Ok("已清理 TunnelDesk 的 hosts 映射".into())
            }
            RemoveSecret(id, pass) => {
                command(api::delete_tunnel_password(id, Some(pass)))?;
                self.refresh()?;
                Ok("已从系统凭据库删除".into())
            }
            Logs => {
                if let Some(log) = command(api::read_logs(Some(1000), None).await)? {
                    self.sink.send(Event::Logs(log.entries));
                }
                Ok(String::new())
            }
            OpenLogs => {
                command(api::open_log_dir())?;
                Ok(String::new())
            }
            Backup => {
                config::create_config_backup()?;
                self.refresh()?;
                Ok("备份已创建".into())
            }
            DeleteBackup(id) => {
                command(api::delete_config_backup(id))?;
                self.refresh()?;
                Ok("备份已删除".into())
            }
            Restore(id, rev) => {
                config::restore_config_backup_checked(id, Some(&rev))?;
                self.refresh()?;
                Ok("已恢复备份，原配置已另存".into())
            }
            Export(path) => {
                command(api::export_profiles(
                    path.to_string_lossy().into_owned(),
                    vec![self.current.profile().id.clone()],
                ))?;
                Ok("已导出当前环境的服务配置".into())
            }
            Import(file, mappings) => {
                profile_transfer::apply_loaded(file, mappings)?;
                self.refresh()?;
                Ok("已导入服务配置".into())
            }
            Login(enabled) => {
                let old = startup::launch_at_login_enabled_checked()?;
                startup::set_launch_at_login(enabled)?;
                let change = (|| -> Result<()> {
                    ensure!(
                        startup::launch_at_login_enabled_checked()? == enabled,
                        "登录启动状态未生效"
                    );
                    let mut next = self.current.clone();
                    next.settings.behavior.launch_at_login = enabled;
                    next.save(&self.current, &config::app_dir()?)
                })();
                if let Err(err) = change {
                    let rollback = startup::set_launch_at_login(old);
                    self.sink.send(Event::Login(
                        startup::launch_at_login_enabled_checked().map_err(|e| e.to_string()),
                    ));
                    if let Err(e) = rollback {
                        anyhow::bail!("{err}，还原登录启动失败。{e}")
                    }
                    return Err(err);
                }
                self.sink.send(Event::Login(Ok(enabled)));
                self.refresh()?;
                Ok("已更新系统登录启动项".into())
            }
            Quit | Stop | Listener(_) | CheckUpdate => unreachable!(),
        }
    }
}

pub(super) fn spawn(
    sink: Sink,
    rx: mpsc::Receiver<Job>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(3)
        .build()?;
    std::thread::Builder::new()
        .name("tunneldesk-core".into())
        .spawn(move || {
            let state = Arc::new(AppState::default());
            let observed = state.clone();
            runtime.spawn(async move {
                monitor::watch(&observed, |count| {
                    tokio::task::spawn_blocking(move || {
                        if let Err(error) = notify_rust::Notification::new()
                            .summary("TunnelDesk 连接异常")
                            .body(&format!("{count} 个服务连续 3 次检测失败，请检查连接。"))
                            .show()
                        {
                            tracing::warn!("Notification failed: {error}");
                        }
                    });
                })
                .await;
            });
            if cfg!(all(windows, not(debug_assertions))) {
                let updates = sink.clone();
                runtime.spawn(async move {
                    loop {
                        updates.send(Event::CheckDue);
                        tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
                    }
                });
            }
            let mut worker = Worker {
                state,
                sink,
                current: Workspace::default(),
                loaded: false,
                cleanup_pending: false,
            };
            loop {
                let request = if worker.running() {
                    rx.recv_timeout(Duration::from_secs(2))
                } else {
                    rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                };
                match request {
                    // Listener feedback never owns the busy indicator or
                    // completes a pending save. Only the current form uses it.
                    Ok(Job::CheckUpdate) => {
                        let sink = worker.sink.clone();
                        runtime.spawn(async move {
                            sink.send(Event::Checked(
                                update::check().await.map_err(|e| e.to_string()),
                            ));
                        });
                    }
                    Ok(Job::Listener(request)) => {
                        let sink = worker.sink.clone();
                        runtime.spawn(async move {
                            sink.send(Event::Listener(request.run().await));
                        });
                    }
                    Ok(job) => {
                        let quit = matches!(job, Job::Quit | Job::Install(..));
                        let result = runtime.block_on(worker.perform(job));
                        if quit && result.is_ok() {
                            break;
                        }
                        if result.is_err()
                            && worker.loaded
                            && (worker.running() || worker.cleanup_pending)
                        {
                            if let Ok(status) = api::get_status_for_state(&worker.state) {
                                worker.status(status);
                            }
                        }
                        worker
                            .sink
                            .send(Event::Done(result.map_err(|e| e.to_string())));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if let Ok(rows) = api::live_services_for_core(&worker.state) {
                            worker.sink.send(Event::Live(rows));
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        if worker.running() {
                            let _ = runtime.block_on(worker.perform(Job::Quit));
                        }
                        break;
                    }
                }
            }
            runtime.shutdown_timeout(Duration::from_secs(2));
        })
}
