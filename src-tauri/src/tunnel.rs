use std::collections::HashMap;
use std::future::Future;
use std::io::{self, ErrorKind};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use crate::credential::Login;
use crate::host_key::ClientHandler;
use russh::client;
use tokio::io::copy_bidirectional;
use tokio::net::TcpStream;
use tokio::sync::{broadcast, Mutex};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{sleep, timeout, Instant};
use tracing::{error, info, warn};

use crate::error::{AppError, AppResult};
use crate::listener_diagnostics::BoundListeners;
use crate::model::{
    AuthMethod, ServiceConfig, ServiceState, ServiceStatus, SshSettings, StartupIssue,
    StartupIssueKind, TunnelConfig,
};

pub(crate) type SharedServiceStatuses = Arc<RwLock<HashMap<String, ServiceStatus>>>;

const SSH_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const FORWARDING_PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(5);

pub struct TunnelRuntime {
    stop_txs: Vec<broadcast::Sender<()>>,
    listener_tasks: HashMap<String, JoinHandle<()>>,
    services: Vec<ServiceConfig>,
    owns_ssh: bool,
    ssh: Arc<SshSessionManager>,
    service_statuses: SharedServiceStatuses,
}

impl TunnelRuntime {
    pub fn services(&self) -> &[ServiceConfig] {
        &self.services
    }

    pub async fn retain_services(&mut self, allowed: &std::collections::HashSet<String>) {
        let removed = self
            .services
            .iter()
            .filter(|service| !allowed.contains(&service.id))
            .map(|service| service.id.clone())
            .collect::<Vec<_>>();
        for id in removed {
            if let Some(task) = self.listener_tasks.remove(&id) {
                task.abort();
                let _ = task.await;
            }
            self.service_statuses
                .write()
                .unwrap_or_else(|error| error.into_inner())
                .remove(&id);
        }
        self.services
            .retain(|service| allowed.contains(&service.id));
    }

    pub fn absorb(&mut self, other: Self) {
        self.listener_tasks.extend(other.listener_tasks);
        self.services.extend(other.services);
        self.stop_txs.extend(other.stop_txs);
    }

    pub fn resources(&self) -> (Arc<SshSessionManager>, SharedServiceStatuses) {
        (Arc::clone(&self.ssh), Arc::clone(&self.service_statuses))
    }
    pub(crate) fn probes(&self) -> impl Iterator<Item = Probe> + '_ {
        self.services.iter().map(|service| Probe {
            service: service.clone(),
            ssh: self.ssh.clone(),
            statuses: self.service_statuses.clone(),
            listener_failed: self
                .listener_tasks
                .get(&service.id)
                .is_none_or(JoinHandle::is_finished),
        })
    }

    pub fn service_statuses(&self) -> Vec<ServiceStatus> {
        let guard = match self.service_statuses.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        self.services
            .iter()
            .filter_map(|s| guard.get(&s.id).cloned())
            .collect()
    }

    pub async fn stop(self) {
        for sender in self.stop_txs {
            let _ = sender.send(());
        }
        for (_, task) in self.listener_tasks {
            task.abort();
            let _ = task.await;
        }
        if self.owns_ssh {
            self.ssh.stop().await;
        }
    }
}

type SshHandle = Arc<client::Handle<ClientHandler>>;

pub(crate) struct SshSessionManager {
    settings: SshSettings,
    login: Login,
    current: Mutex<Option<SshHandle>>,
    stopped: AtomicBool,
}

impl SshSessionManager {
    async fn new(settings: SshSettings, login: Login) -> AppResult<Self> {
        let handle = Arc::new(
            with_ssh_timeout(
                "SSH connection",
                SSH_CONNECT_TIMEOUT,
                connect_and_authenticate(&settings, &login),
            )
            .await?,
        );
        Ok(Self {
            settings,
            login,
            current: Mutex::new(Some(handle)),
            stopped: AtomicBool::new(false),
        })
    }

    async fn current_handle(&self) -> AppResult<SshHandle> {
        if self.is_stopped() {
            return Err(AppError::Message(String::from("Tunnel is stopped")));
        }

        let mut guard = self.current.lock().await;
        if self.is_stopped() {
            return Err(AppError::Message(String::from("Tunnel is stopped")));
        }

        if let Some(handle) = guard.as_ref() {
            if !handle.is_closed() {
                return Ok(Arc::clone(handle));
            }

            info!("SSH session is closed; reconnecting");
            *guard = None;
        }

        let handle = self.reconnect_locked().await?;
        *guard = Some(Arc::clone(&handle));
        Ok(handle)
    }

    async fn mark_stale(&self, observed: &SshHandle, reason: &str) {
        let mut guard = self.current.lock().await;
        let is_current = guard
            .as_ref()
            .map(|current| Arc::ptr_eq(current, observed))
            .unwrap_or(false);

        if is_current {
            info!(reason = %reason, "Marking SSH session stale");
            *guard = None;
        }
    }

    async fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let handle = { self.current.lock().await.take() };
        if let Some(handle) = handle {
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "TunnelDesk stopped", "")
                .await;
        }
    }

    async fn reconnect_locked(&self) -> AppResult<SshHandle> {
        let mut attempt = 0_u32;

        loop {
            if self.is_stopped() {
                return Err(AppError::Message(String::from("Tunnel is stopped")));
            }

            attempt += 1;
            match with_ssh_timeout(
                "SSH connection",
                SSH_CONNECT_TIMEOUT,
                connect_and_authenticate(&self.settings, &self.login),
            )
            .await
            {
                Ok(handle) => {
                    if self.is_stopped() {
                        let _ = handle
                            .disconnect(russh::Disconnect::ByApplication, "TunnelDesk stopped", "")
                            .await;
                        return Err(AppError::Message(String::from("Tunnel is stopped")));
                    }

                    info!(attempt, "SSH reconnect succeeded");
                    return Ok(Arc::new(handle));
                }
                Err(error @ AppError::HostKey(_)) => return Err(error),
                Err(error) => {
                    let delay = reconnect_delay(attempt);
                    warn!(
                        attempt,
                        retry_in_seconds = delay.as_secs(),
                        error = %error,
                        "SSH reconnect failed; retrying"
                    );
                    self.wait_for_retry_delay(delay).await;
                }
            }
        }
    }

    async fn wait_for_retry_delay(&self, delay: Duration) {
        let started = Instant::now();
        let poll_interval = Duration::from_millis(250);

        while !self.is_stopped() {
            let elapsed = started.elapsed();
            if elapsed >= delay {
                break;
            }

            let remaining = delay.saturating_sub(elapsed);
            let sleep_for = if remaining < poll_interval {
                remaining
            } else {
                poll_interval
            };
            sleep(sleep_for).await;
        }
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

pub async fn test_ssh(settings: &SshSettings, login: Login) -> AppResult<()> {
    let handle = with_ssh_timeout(
        "SSH connection",
        SSH_CONNECT_TIMEOUT,
        connect_and_authenticate(settings, &login),
    )
    .await?;
    handle
        .disconnect(
            russh::Disconnect::ByApplication,
            "TunnelDesk test finished",
            "",
        )
        .await
        .map_err(|error| AppError::Ssh(error.to_string()))?;
    Ok(())
}

pub async fn start(
    tunnel: TunnelConfig,
    mut listeners: BoundListeners,
    login: Option<Login>,
    existing: Option<(Arc<SshSessionManager>, SharedServiceStatuses)>,
) -> AppResult<(TunnelRuntime, Vec<StartupIssue>)> {
    let enabled_services = listeners
        .iter()
        .map(|(service, _)| service.clone())
        .collect::<Vec<_>>();
    let owns_ssh = existing.is_none();
    let (ssh_manager, service_statuses) = match existing {
        Some(resources) => resources,
        None => (
            Arc::new(
                SshSessionManager::new(
                    tunnel.ssh.clone(),
                    login.ok_or_else(|| AppError::HostKey("缺少已确认的 SSH 身份".into()))?,
                )
                .await?,
            ),
            initial_service_statuses(&enabled_services),
        ),
    };
    let tunnel_id = tunnel.id.clone();
    service_statuses
        .write()
        .unwrap_or_else(|error| error.into_inner())
        .extend(
            initial_service_statuses(&enabled_services)
                .read()
                .unwrap_or_else(|error| error.into_inner())
                .clone(),
        );
    preflight_services(
        &tunnel_id,
        &enabled_services,
        Arc::clone(&ssh_manager),
        Arc::clone(&service_statuses),
    )
    .await;
    let issues = {
        let statuses = service_statuses
            .read()
            .unwrap_or_else(|error| error.into_inner());
        enabled_services
            .iter()
            .filter_map(|service| {
                let status = statuses.get(&service.id)?;
                (!matches!(status.state, ServiceState::Healthy)).then(|| {
                    StartupIssue::for_service(
                        service,
                        StartupIssueKind::ForwardingError,
                        status.message.clone(),
                    )
                })
            })
            .collect::<Vec<_>>()
    };
    listeners.retain(|(service, _)| !issues.iter().any(|issue| issue.service_id == service.id));
    let services = listeners
        .iter()
        .map(|(service, _)| service.clone())
        .collect();
    let (stop_tx, _) = broadcast::channel(1);
    let mut listener_tasks = HashMap::new();

    for (service, listener) in listeners {
        let ssh = Arc::clone(&ssh_manager);
        let service_statuses = Arc::clone(&service_statuses);
        let tunnel_id = tunnel_id.clone();
        let mut stop_rx = stop_tx.subscribe();

        let service_id = service.id.clone();
        let task = tokio::spawn(async move {
            let service_name = service.name.clone();
            info!(
                "listening for {} on {} -> {}:{}",
                service.name,
                service.listener_address(),
                service.domain,
                service.port
            );
            loop {
                tokio::select! {
                    _ = stop_rx.recv() => {
                        info!("stopping listener for {service_name}");
                        break;
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _)) => {
                                let ssh = Arc::clone(&ssh);
                                let service_statuses = Arc::clone(&service_statuses);
                                let service = service.clone();
                                let tunnel_id = tunnel_id.clone();
                                tokio::spawn(async move {
                                    let service_id = service.id.clone();
                                    let service_name = service.name.clone();
                                    let domain = service.domain.clone();
                                    let port = service.port;
                                    if let Err(error) = forward_connection(
                                        stream,
                                        ssh,
                                        service,
                                        service_statuses,
                                    )
                                    .await
                                    {
                                        error!(
                                            tunnel_id = %tunnel_id,
                                            service_id = %service_id,
                                            service_name = %service_name,
                                            domain = %domain,
                                            port,
                                            error = %error,
                                            "Forwarding failed"
                                        );
                                    }
                                });
                            }
                            Err(error) => {
                                error!("listener accept failed: {error}");
                                break;
                            }
                        }
                    }
                }
            }
        });
        listener_tasks.insert(service_id, task);
    }

    Ok((
        TunnelRuntime {
            stop_txs: vec![stop_tx],
            listener_tasks,
            services,
            owns_ssh,
            ssh: ssh_manager,
            service_statuses,
        },
        issues,
    ))
}

fn initial_service_statuses(services: &[ServiceConfig]) -> SharedServiceStatuses {
    Arc::new(RwLock::new(
        services
            .iter()
            .map(|service| {
                (
                    service.id.clone(),
                    ServiceStatus {
                        metrics: Default::default(),
                        service_id: service.id.clone(),
                        state: ServiceState::Checking,
                        message: String::from("Checking SSH forwarding"),
                    },
                )
            })
            .collect(),
    ))
}

fn update_service_status(
    statuses: &SharedServiceStatuses,
    service_id: &str,
    state: ServiceState,
    message: String,
) {
    let mut guard = match statuses.write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(status) = guard.get_mut(service_id) {
        if matches!(state, ServiceState::Healthy) {
            status.metrics.consecutive_failures = 0;
        }
        status.state = state;
        status.message = message;
    }
}

pub(crate) struct Probe {
    pub service: ServiceConfig,
    ssh: Arc<SshSessionManager>,
    statuses: SharedServiceStatuses,
    listener_failed: bool,
}

impl Probe {
    pub async fn run(self) -> AppResult<(ServiceStatus, bool)> {
        let stopped = || AppError::Message("服务已停止".into());
        let lock = self
            .statuses
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&self.service.id)
            .ok_or_else(stopped)?
            .metrics
            .checking
            .clone();
        let _guard = lock
            .try_lock()
            .map_err(|_| AppError::Message("服务正在检测中".into()))?;
        if self.ssh.is_stopped() {
            return Err(stopped());
        }
        let started = Instant::now();
        let result = if self.listener_failed {
            Err(AppError::Message(
                "本地监听已结束，请重新启动当前环境".into(),
            ))
        } else {
            preflight_service(&self.ssh, &self.service).await
        };
        if self.ssh.is_stopped() {
            return Err(stopped());
        }
        let healthy = result.is_ok();
        let (state, message) = match result {
            Ok(()) => (ServiceState::Healthy, "SSH 转发可达".to_owned()),
            Err(error) => {
                let message = if self.listener_failed || matches!(error, AppError::HostKey(_)) {
                    error.to_string()
                } else if self
                    .ssh
                    .current
                    .try_lock()
                    .is_ok_and(|s| s.as_ref().is_some_and(|h| !h.is_closed()))
                {
                    format!("远端服务不可达或转发被拒绝：{error}")
                } else {
                    format!("SSH 连接中断，等待重连：{error}")
                };
                (ServiceState::Error, message)
            }
        };
        let mut statuses = self.statuses.write().unwrap_or_else(|e| e.into_inner());
        let status = statuses.get_mut(&self.service.id).ok_or_else(stopped)?;
        if !Arc::ptr_eq(&status.metrics.checking, &lock) {
            return Err(stopped());
        }
        let alert = status.metrics.record(healthy, started.elapsed());
        status.state = state;
        status.message = message;
        Ok((status.clone(), alert))
    }
}

async fn preflight_services(
    tunnel_id: &str,
    services: &[ServiceConfig],
    ssh: Arc<SshSessionManager>,
    statuses: SharedServiceStatuses,
) {
    let started = Instant::now();
    let mut tasks = JoinSet::new();

    for service in services.iter().cloned() {
        let ssh = Arc::clone(&ssh);
        let statuses = Arc::clone(&statuses);
        let tunnel_id = tunnel_id.to_string();
        tasks.spawn(async move {
            let id=service.id.clone();
            let probe=Probe{service,ssh,statuses,listener_failed:false};
            if let Ok((status,_))=probe.run().await {
                if matches!(status.state, ServiceState::Error) {
                    error!(tunnel_id=%tunnel_id, service_id=%id, error=%status.message, "SSH forwarding preflight failed");
                }
            }
        });
    }

    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result {
            error!(error = %error, "SSH forwarding preflight task failed");
        }
    }

    info!(
        tunnel_id,
        service_count = services.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "SSH forwarding preflight completed"
    );
}

async fn preflight_service(ssh: &SshSessionManager, service: &ServiceConfig) -> AppResult<()> {
    let (_, channel) = with_ssh_timeout(
        "SSH forwarding preflight",
        FORWARDING_PREFLIGHT_TIMEOUT,
        open_forward_channel(ssh, service, "127.0.0.1"),
    )
    .await?;

    // Channel::close awaits the bounded session command queue and can stall startup when
    // several preflight channels finish together. ChannelStream performs the same close as a
    // best-effort background task when dropped, so a confirmed channel never blocks startup.
    drop(channel.into_stream());
    Ok(())
}

async fn with_ssh_timeout<T, F>(operation: &str, duration: Duration, future: F) -> AppResult<T>
where
    F: Future<Output = AppResult<T>>,
{
    match timeout(duration, future).await {
        Ok(result) => result,
        Err(_) => Err(AppError::Ssh(format!(
            "{operation} timed out after {} ms",
            duration.as_millis()
        ))),
    }
}

pub(crate) fn service_socket_addr(service: &ServiceConfig) -> AppResult<SocketAddr> {
    let local_ip = service.local_ip.parse::<IpAddr>().map_err(|_| {
        AppError::Message(format!(
            "Local IP must be a valid loopback address for {}: {}",
            service.name, service.local_ip
        ))
    })?;
    Ok(SocketAddr::new(local_ip, service.listener_port()))
}

pub(crate) fn listener_bind_error(
    service: &ServiceConfig,
    address: &str,
    error: io::Error,
) -> AppError {
    let prefix = format!(
        "Cannot start local listener for service \"{}\" on {address}: {error}",
        service.name
    );
    let message = match error.kind() {
        ErrorKind::AddrInUse => format!(
            "{prefix}. Another process is already using that listener, or a wildcard listener is using TCP port {}.",
            service.listener_port()
        ),
        ErrorKind::AddrNotAvailable => format!(
            "{prefix}. The local IP is not available on this machine. Use a loopback address such as 127.77.0.10."
        ),
        ErrorKind::PermissionDenied if cfg!(target_os = "windows") || is_windows_socket_permission_error(&error) => format!("{prefix}. {}", listener_permission_hint(service.listener_port())),
        ErrorKind::PermissionDenied => format!("{prefix}. Permission to bind this local TCP listener was denied. Check port permissions and security policy."),
        _ if is_windows_socket_permission_error(&error) => {
            format!("{prefix}. {}", listener_permission_hint(service.listener_port()))
        }
        _ => prefix,
    };

    AppError::Message(message)
}

fn is_windows_socket_permission_error(error: &io::Error) -> bool {
    error.raw_os_error() == Some(10013)
}

fn listener_permission_hint(port: u16) -> String {
    format!(
        "Windows denied this socket (WSAEACCES/os error 10013). This often means TCP port {port} is in an excluded/reserved range created by Hyper-V, WSL, Docker, VPN, or endpoint security. Check with: netsh interface ipv4 show excludedportrange protocol=tcp"
    )
}

async fn connect_and_authenticate(
    settings: &SshSettings,
    login: &Login,
) -> AppResult<client::Handle<ClientHandler>> {
    let config = client::Config {
        keepalive_interval: Some(Duration::from_secs(settings.server_alive_interval)),
        keepalive_max: settings.server_alive_count_max as usize,
        ..Default::default()
    };

    let mut handle = client::connect(
        Arc::new(config),
        (settings.host.trim(), settings.port),
        ClientHandler(Some(login.fingerprint.clone())),
    )
    .await?;

    let user = settings.username.as_str();
    match settings.auth_method {
        AuthMethod::Password => {
            let password = login
                .secret
                .as_deref()
                .ok_or_else(|| AppError::Credential("请先保存 SSH 密码".into()))?;
            if !handle
                .authenticate_password(user, password)
                .await?
                .success()
            {
                return Err(AppError::Ssh("SSH 密码认证失败".into()));
            }
        }
        AuthMethod::PrivateKey => {
            let path = settings.identity_file.clone();
            let passphrase = login.secret.clone();
            let key = tokio::task::spawn_blocking(move || {
                russh::keys::load_secret_key(path, passphrase.as_deref())
            })
            .await
            .map_err(|_| AppError::Ssh("读取私钥失败".into()))?
            .map_err(|_| AppError::Ssh("无法读取私钥，请检查文件路径、格式和私钥口令".into()))?;
            let hash = handle.best_supported_rsa_hash().await?.flatten();
            let identity = russh::keys::PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            if !handle
                .authenticate_publickey(user, identity)
                .await?
                .success()
            {
                return Err(AppError::Ssh(
                    "服务器拒绝了此私钥，请核对用户及公钥授权".into(),
                ));
            }
        }
        AuthMethod::Agent => {
            use russh::keys::agent::client::AgentClient;
            #[cfg(windows)]
            let agent = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await;
            #[cfg(unix)]
            let agent = AgentClient::connect_env().await;
            let agent = agent.map_err(|_| {
                AppError::Ssh("无法连接 OpenSSH Agent，请检查系统代理服务或 SSH_AUTH_SOCK".into())
            })?;
            authenticate_agent(&mut handle, user, agent).await?;
        }
    }
    Ok(handle)
}

async fn authenticate_agent<S: russh::keys::agent::client::AgentStream + Unpin + Send + 'static>(
    handle: &mut client::Handle<ClientHandler>,
    user: &str,
    mut agent: russh::keys::agent::client::AgentClient<S>,
) -> AppResult<()> {
    let keys = agent
        .request_identities()
        .await
        .map_err(|_| AppError::Ssh("无法读取 SSH Agent 公钥列表".into()))?;
    if keys.is_empty() {
        return Err(AppError::Ssh("SSH Agent 中没有已加载的密钥".into()));
    }
    let hash = handle.best_supported_rsa_hash().await?.flatten();
    for key in keys {
        let result = handle
            .authenticate_publickey_with(user, key.public_key().into_owned(), hash, &mut agent)
            .await
            .map_err(|_| AppError::Ssh("SSH Agent 签名失败，请检查密钥是否已解锁".into()))?;
        if result.success() {
            return Ok(());
        }
    }
    Err(AppError::Ssh("服务器拒绝了 SSH Agent 提供的密钥".into()))
}

async fn forward_connection(
    inbound: TcpStream,
    ssh: Arc<SshSessionManager>,
    service: ServiceConfig,
    service_statuses: SharedServiceStatuses,
) -> AppResult<()> {
    let originator = inbound
        .peer_addr()
        .map(|addr| addr.ip().to_string())
        .unwrap_or_else(|_| String::from("127.0.0.1"));
    let (handle, channel) = match open_forward_channel(&ssh, &service, &originator).await {
        Ok(forwarding) => {
            update_service_status(
                &service_statuses,
                &service.id,
                ServiceState::Healthy,
                String::from("SSH forwarding is available"),
            );
            forwarding
        }
        Err(error) => {
            update_service_status(
                &service_statuses,
                &service.id,
                ServiceState::Error,
                error.to_string(),
            );
            return Err(error);
        }
    };
    let traffic = service_statuses
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&service.id)
        .map(|s| s.metrics.traffic.clone())
        .ok_or_else(|| AppError::Message("服务已停止".into()))?;
    let mut inbound = crate::metrics::Metered::new(inbound, traffic);
    let mut outbound = channel.into_stream();
    match copy_bidirectional(&mut inbound, &mut outbound).await {
        Ok(_) => Ok(()),
        Err(error) => {
            if should_reconnect_io_error(&error) {
                ssh.mark_stale(&handle, &error.to_string()).await;
            }
            let error = AppError::Io(error);
            update_service_status(
                &service_statuses,
                &service.id,
                ServiceState::Error,
                error.to_string(),
            );
            Err(error)
        }
    }
}

async fn open_forward_channel(
    ssh: &SshSessionManager,
    service: &ServiceConfig,
    originator: &str,
) -> AppResult<(SshHandle, russh::Channel<client::Msg>)> {
    let handle = ssh.current_handle().await?;
    match open_forward_channel_once(&handle, service, originator).await {
        Ok(channel) => Ok((handle, channel)),
        Err(error) if should_reconnect_ssh_error(&error) => {
            warn!(
                service_id = %service.id,
                service_name = %service.name,
                error = %error,
                "SSH channel open failed on current session; reconnecting"
            );
            ssh.mark_stale(&handle, &error.to_string()).await;

            let handle = ssh.current_handle().await?;
            match open_forward_channel_once(&handle, service, originator).await {
                Ok(channel) => Ok((handle, channel)),
                Err(error) => {
                    if should_reconnect_ssh_error(&error) {
                        ssh.mark_stale(&handle, &error.to_string()).await;
                    }
                    Err(AppError::Ssh(error.to_string()))
                }
            }
        }
        Err(error) => Err(AppError::Ssh(error.to_string())),
    }
}

async fn open_forward_channel_once(
    handle: &client::Handle<ClientHandler>,
    service: &ServiceConfig,
    originator: &str,
) -> Result<russh::Channel<client::Msg>, russh::Error> {
    handle
        .channel_open_direct_tcpip(
            service.domain.clone(),
            u32::from(service.port),
            originator.to_string(),
            0,
        )
        .await
}

fn should_reconnect_ssh_error(error: &russh::Error) -> bool {
    match error {
        russh::Error::Disconnect
        | russh::Error::HUP
        | russh::Error::ConnectionTimeout
        | russh::Error::KeepaliveTimeout
        | russh::Error::InactivityTimeout
        | russh::Error::SendError => true,
        russh::Error::IO(error) => should_reconnect_io_error(error),
        russh::Error::ChannelOpenFailure(_) => false,
        _ => false,
    }
}

fn should_reconnect_io_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::BrokenPipe
            | ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionReset
            | ErrorKind::TimedOut
            | ErrorKind::UnexpectedEof
    )
}

fn reconnect_delay(attempt: u32) -> Duration {
    let exponent = attempt.saturating_sub(1).min(5);
    Duration::from_secs((1_u64 << exponent).min(30))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct EchoServer;
    impl russh::server::Handler for EchoServer {
        type Error = russh::Error;
        async fn auth_publickey(
            &mut self,
            _: &str,
            _: &ssh_key::PublicKey,
        ) -> Result<russh::server::Auth, Self::Error> {
            Ok(russh::server::Auth::Accept)
        }
        async fn auth_password(
            &mut self,
            _: &str,
            _: &str,
        ) -> Result<russh::server::Auth, Self::Error> {
            Ok(russh::server::Auth::Accept)
        }
        async fn channel_open_direct_tcpip(
            &mut self,
            _: russh::Channel<russh::server::Msg>,
            host: &str,
            port: u32,
            _: &str,
            _: u32,
            _: &mut russh::server::Session,
        ) -> Result<bool, Self::Error> {
            Ok(host != "denied.example" && (host != "first.example" || port == 9200))
        }
        async fn data(
            &mut self,
            channel: russh::ChannelId,
            data: &[u8],
            session: &mut russh::server::Session,
        ) -> Result<(), Self::Error> {
            session.data(channel, data.to_vec())?;
            Ok(())
        }
    }

    async fn echo_through(port: u16) {
        timeout(Duration::from_secs(5), async {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            stream.write_all(b"ping").await.unwrap();
            let mut reply = [0; 4];
            stream.read_exact(&mut reply).await.unwrap();
            assert_eq!(&reply, b"ping");
        })
        .await
        .expect("SSH forwarding should respond");
    }

    #[tokio::test]
    async fn ssh_discovery_and_pinned_private_key_login_on_loopback() {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut ssh = SshSettings {
            host: "127.0.0.1".into(),
            port: socket.local_addr().unwrap().port(),
            username: "test".into(),
            auth_method: AuthMethod::PrivateKey,
            ..Default::default()
        };
        let key = |seed| {
            ssh_key::PrivateKey::new(
                ssh_key::private::KeypairData::Ed25519(
                    ssh_key::private::Ed25519Keypair::from_seed(&[seed; 32]),
                ),
                "local-test",
            )
            .unwrap()
        };
        let host = key(15);
        let expected = host
            .public_key()
            .fingerprint(ssh_key::HashAlg::Sha256)
            .to_string();
        let config = Arc::new(russh::server::Config {
            keys: vec![host],
            ..Default::default()
        });
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = socket.accept().await {
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(session) = russh::server::run_stream(config, socket, EchoServer).await
                    {
                        let _ = session.await;
                    }
                });
            }
        });
        let fingerprint = crate::host_key::discover(&ssh).await.unwrap();
        assert_eq!(fingerprint, expected);
        let mismatch = test_ssh(
            &ssh,
            Login {
                fingerprint: "different".into(),
                secret: None,
            },
        )
        .await;
        assert!(matches!(mismatch, Err(AppError::HostKey(_))));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test_key");
        ssh.identity_file = path.to_string_lossy().into_owned();
        let user = key(23);
        russh::keys::encode_pkcs8_pem(&user, std::fs::File::create(&path).unwrap()).unwrap();
        let login = |secret| Login {
            fingerprint: fingerprint.clone(),
            secret,
        };
        test_ssh(&ssh, login(None)).await.unwrap();
        russh::keys::encode_pkcs8_pem_encrypted(
            &user,
            b"test-only",
            2048,
            std::fs::File::create(&path).unwrap(),
        )
        .unwrap();
        let err = test_ssh(&ssh, login(Some("invalid-test".into())))
            .await
            .unwrap_err();
        assert!(!err.to_string().contains("invalid-test"));
        test_ssh(&ssh, login(Some("test-only".into())))
            .await
            .unwrap();

        // Exercise the signing protocol without accessing the user's system agent.
        let (local, remote) = tokio::io::duplex(65536);
        let agent_server = tokio::spawn(russh::keys::agent::server::serve(
            futures_util::stream::iter([Ok(remote)]),
            (),
        ));
        let mut agent = russh::keys::agent::client::AgentClient::connect(local);
        agent.add_identity(&user, &[]).await.unwrap();
        let mut handle = client::connect(
            Arc::new(client::Config::default()),
            (ssh.host.as_str(), ssh.port),
            ClientHandler(Some(fingerprint.clone())),
        )
        .await
        .unwrap();
        tokio::time::timeout(
            Duration::from_secs(5),
            authenticate_agent(&mut handle, &ssh.username, agent),
        )
        .await
        .unwrap()
        .unwrap();
        agent_server.await.unwrap().unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn real_ssh_retry_reuses_session_and_failed_retry_preserves_active_forwarding() {
        let server_socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_port = server_socket.local_addr().unwrap().port();
        // A deterministic key belongs only to this isolated loopback test server.
        let key = ssh_key::PrivateKey::new(
            ssh_key::private::KeypairData::Ed25519(ssh_key::private::Ed25519Keypair::from_seed(
                &[7; 32],
            )),
            "test",
        )
        .unwrap();
        let fingerprint = key
            .public_key()
            .fingerprint(ssh_key::HashAlg::Sha256)
            .to_string();
        let config = Arc::new(russh::server::Config {
            keys: vec![key],
            ..Default::default()
        });
        let accepts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let accept_count = Arc::clone(&accepts);
        let server = tokio::spawn(async move {
            loop {
                let (socket, _) = server_socket.accept().await.unwrap();
                accept_count.fetch_add(1, Ordering::SeqCst);
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    let _ = russh::server::run_stream(config, socket, EchoServer)
                        .await
                        .unwrap()
                        .await;
                });
            }
        });
        let tunnel = TunnelConfig {
            ssh: SshSettings {
                host: "127.0.0.1".into(),
                port: server_port,
                username: "test".into(),
                ..SshSettings::default()
            },
            ..TunnelConfig::default()
        };
        async fn bind(id: &str, domain: &str) -> (ServiceConfig, tokio::net::TcpListener) {
            let listener =
                crate::listener_diagnostics::bind_listener("127.0.0.1:0".parse().unwrap())
                    .await
                    .unwrap();
            let service = ServiceConfig {
                id: id.into(),
                name: id.into(),
                domain: domain.into(),
                local_ip: "127.0.0.1".into(),
                port: listener.local_addr().unwrap().port(),
                ..service()
            };
            (service, listener)
        }
        let (mut first, listener) = bind("first", "first.example").await;
        let first_port = first.port;
        first.local_port = Some(first_port);
        first.port = 9200;
        assert_eq!(
            service_socket_addr(&first).unwrap(),
            listener.local_addr().unwrap()
        );
        let first = (first, listener);
        let (mut runtime, issues) = start(
            tunnel.clone(),
            vec![first],
            Some(Login {
                fingerprint,
                secret: Some("test".into()),
            }),
            None,
        )
        .await
        .unwrap();
        assert!(issues.is_empty());
        echo_through(first_port).await;
        let mut probe = runtime.probes().next().unwrap();
        probe.service.domain = "denied.example".into();
        let (failed, _) = probe.run().await.unwrap();
        assert!(matches!(failed.state, ServiceState::Error));
        assert!(failed.message.contains("远端"));
        let (restored, _) = runtime.probes().next().unwrap().run().await.unwrap();
        assert!(matches!(restored.state, ServiceState::Healthy));
        assert_eq!(restored.metrics.consecutive_failures, 0);
        assert!(restored.metrics.checked_at.is_some());
        assert!(restored.metrics.latency_ms.is_some());
        assert_eq!(
            serde_json::to_value(&restored).unwrap()["metrics"]["uploadedBytes"],
            4
        );

        let denied = bind("denied", "denied.example").await;
        let denied_port = denied.0.port;
        let (failed_retry, issues) = start(
            tunnel.clone(),
            vec![denied],
            None,
            Some(runtime.resources()),
        )
        .await
        .unwrap();
        assert_eq!(issues.len(), 1);
        assert!(failed_retry.services().is_empty());
        failed_retry.stop().await;
        assert!(tokio::net::TcpListener::bind(("127.0.0.1", denied_port))
            .await
            .is_ok());
        echo_through(first_port).await;

        let second = bind("second", "second.example").await;
        let second_port = second.0.port;
        let (retry, issues) = start(tunnel, vec![second], None, Some(runtime.resources()))
            .await
            .unwrap();
        assert!(issues.is_empty());
        runtime.absorb(retry);
        echo_through(first_port).await;
        echo_through(second_port).await;
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            1,
            "retry should reuse the SSH session"
        );

        let original = runtime.ssh.current_handle().await.unwrap();
        original
            .disconnect(russh::Disconnect::ByApplication, "test reconnect", "")
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !original.is_closed() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let (recovered, _) = runtime.probes().next().unwrap().run().await.unwrap();
        assert!(matches!(recovered.state, ServiceState::Healthy));
        echo_through(first_port).await;
        echo_through(second_port).await;
        assert_eq!(accepts.load(Ordering::SeqCst), 2, "one new shared session");
        runtime.stop().await;
        assert!(crate::listener_diagnostics::bind_listener(
            format!("127.0.0.1:{first_port}").parse().unwrap()
        )
        .await
        .is_ok());
        assert!(crate::listener_diagnostics::bind_listener(
            format!("127.0.0.1:{second_port}").parse().unwrap()
        )
        .await
        .is_ok());
        server.abort();
    }

    fn service() -> ServiceConfig {
        ServiceConfig {
            id: String::from("mysql"),
            name: String::from("MySQL"),
            group: String::new(),
            domain: String::from("mysql.example.internal"),
            remark: String::new(),
            port: 3306,
            local_port: None,
            local_ip: String::from("127.77.0.10"),
            tunnel_id: String::from("default"),
            sort_order: 10,
            enabled: true,
        }
    }

    #[test]
    fn service_socket_addr_uses_configured_local_listener() {
        let mut config = service();
        let legacy = serde_json::to_value(&config).unwrap();
        assert!(legacy.get("localPort").is_none());
        config = serde_json::from_value(legacy).unwrap();
        assert_eq!(
            service_socket_addr(&config).unwrap().to_string(),
            "127.77.0.10:3306"
        );
        config.local_port = Some(13306);
        assert_eq!(
            service_socket_addr(&config).unwrap().to_string(),
            "127.77.0.10:13306"
        );
        let saved = serde_json::to_value(&config).unwrap();
        assert_eq!(saved["localPort"], 13306);
        config = serde_json::from_value(saved).unwrap();
        config.port = 5432;
        assert_eq!(config.listener_port(), 13306);
        config.local_port = None;
        assert_eq!(config.listener_port(), 5432);
    }

    #[test]
    fn windows_socket_permission_error_mentions_excluded_port_check() {
        let error = io::Error::from_raw_os_error(10013);

        let message = listener_bind_error(&service(), "127.77.0.10:3306", error).to_string();

        assert!(message.contains("MySQL"));
        assert!(message.contains("127.77.0.10:3306"));
        assert!(message.contains("os error 10013"));
        assert!(message.contains("netsh interface ipv4 show excludedportrange"));
    }

    #[test]
    fn shared_service_status_tracks_latest_forwarding_result() {
        let statuses = initial_service_statuses(&[service()]);

        {
            let guard = statuses
                .read()
                .expect("service status lock should be available");
            let status = guard.get("mysql").expect("service status should exist");
            assert!(matches!(status.state, ServiceState::Checking));
        }

        update_service_status(
            &statuses,
            "mysql",
            ServiceState::Error,
            String::from("Failed to open channel (AdministrativelyProhibited)"),
        );

        let guard = statuses
            .read()
            .expect("service status lock should be available");
        let status = guard.get("mysql").expect("service status should exist");
        assert!(matches!(status.state, ServiceState::Error));
        assert!(status.message.contains("AdministrativelyProhibited"));
    }

    #[test]
    fn updating_one_service_does_not_overwrite_another() {
        let mut redis = service();
        redis.id = String::from("redis");
        redis.name = String::from("Redis");
        redis.port = 6379;
        let statuses = initial_service_statuses(&[service(), redis]);

        update_service_status(
            &statuses,
            "mysql",
            ServiceState::Healthy,
            String::from("SSH forwarding is available"),
        );

        let guard = statuses
            .read()
            .expect("service status lock should be available");
        assert!(matches!(guard["mysql"].state, ServiceState::Healthy));
        assert!(matches!(guard["redis"].state, ServiceState::Checking));
    }

    #[tokio::test]
    async fn ssh_operation_timeout_returns_instead_of_hanging() {
        let result = with_ssh_timeout(
            "SSH forwarding preflight",
            Duration::from_millis(5),
            std::future::pending::<AppResult<()>>(),
        )
        .await;

        let error = result.expect_err("pending SSH operation should time out");
        assert!(error.to_string().contains("timed out after 5 ms"));
    }

    #[test]
    fn ssh_session_errors_trigger_reconnect() {
        assert!(should_reconnect_ssh_error(&russh::Error::SendError));
        assert!(should_reconnect_ssh_error(&russh::Error::Disconnect));
        assert!(should_reconnect_ssh_error(&russh::Error::KeepaliveTimeout));
    }

    #[test]
    fn channel_open_failures_do_not_trigger_reconnect() {
        let connect_failed =
            russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::ConnectFailed);
        let administratively_prohibited =
            russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::AdministrativelyProhibited);

        assert!(!should_reconnect_ssh_error(&connect_failed));
        assert!(!should_reconnect_ssh_error(&administratively_prohibited));
    }

    #[test]
    fn reconnect_delay_caps_at_thirty_seconds() {
        assert_eq!(reconnect_delay(1), Duration::from_secs(1));
        assert_eq!(reconnect_delay(2), Duration::from_secs(2));
        assert_eq!(reconnect_delay(10), Duration::from_secs(30));
    }
}
