//! LiteTerm 原生内置远程控制模块（零 Python，单二进制自包含）。

pub mod assets;
pub mod auth;
pub mod relay_client;
pub mod server;

use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    path::PathBuf,
    sync::{atomic::AtomicUsize, mpsc as std_mpsc, Arc, Mutex},
    thread::JoinHandle,
};

use liteterm_native_api as api;
use tokio::{net::TcpListener, sync::oneshot};
use winit::event_loop::EventLoopProxy;

use crate::{settings::RemoteSettings, UserEvent};

use self::{
    auth::{DeviceIdentity, RateLimiter, RemoteAuthManager, SessionStore, TotpSetupInfo},
    relay_client::{spawn_relay_client, RelayConnectionState},
    server::{build_remote_router, RemoteAppState},
};

const MAX_REMOTE_PORT_ATTEMPTS: u16 = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteStatusSnapshot {
    pub enabled: bool,
    pub running: bool,
    pub bound_port: Option<u16>,
    pub bind_lan: bool,
    pub local_urls: Vec<String>,
    pub device_id: String,
    pub device_slot: Option<usize>,
    pub relay_enabled: bool,
    pub relay_state: String,
    pub public_url: Option<String>,
    pub persistent_auth: bool,
    pub totp_enabled: bool,
    pub ephemeral_password: Option<String>,
    pub online_sessions: usize,
    pub last_error: Option<String>,
}

struct RunningRuntime {
    stop_tx: std_mpsc::Sender<()>,
    thread: JoinHandle<()>,
}

struct RuntimeSharedStatus {
    running: bool,
    bound_port: Option<u16>,
    bind_lan: bool,
    lan_ips: Vec<String>,
    last_error: Option<String>,
}

pub struct RemoteController {
    bridge: api::Bridge,
    outputs: api::OutputRegistry,
    auth: Arc<RemoteAuthManager>,
    rate_limiter: Arc<RateLimiter>,
    sessions: Arc<SessionStore>,
    identity: Option<Arc<DeviceIdentity>>,
    identity_error: Option<String>,
    runtime_status: Arc<Mutex<RuntimeSharedStatus>>,
    relay_status: Arc<Mutex<RelayConnectionState>>,
    applied: RemoteSettings,
    running: Option<RunningRuntime>,
}

impl RemoteController {
    pub fn new(proxy: EventLoopProxy<UserEvent>, outputs: api::OutputRegistry) -> Self {
        let config_dir = default_config_dir();
        let auth = Arc::new(RemoteAuthManager::new(&config_dir));
        let (identity, identity_error) = match DeviceIdentity::load_or_create(&config_dir) {
            Ok(id) => (Some(Arc::new(id)), None),
            Err(error) => (None, Some(error)),
        };
        let bridge = api::Bridge::with_default_timeout(move |call| {
            match proxy.send_event(UserEvent::Api(call)) {
                Ok(()) => Ok(()),
                Err(winit::event_loop::EventLoopClosed(UserEvent::Api(call))) => {
                    Err(Box::new(call))
                }
                Err(_) => unreachable!("Remote bridge only sends Api events"),
            }
        });
        Self {
            bridge,
            outputs,
            auth,
            rate_limiter: Arc::new(RateLimiter::new()),
            sessions: Arc::new(SessionStore::new()),
            identity,
            identity_error,
            runtime_status: Arc::new(Mutex::new(RuntimeSharedStatus {
                running: false,
                bound_port: None,
                bind_lan: false,
                lan_ips: Vec::new(),
                last_error: None,
            })),
            relay_status: Arc::new(Mutex::new(RelayConnectionState::Disabled)),
            applied: RemoteSettings::default(),
            running: None,
        }
    }

    pub fn apply_settings(&mut self, settings: &RemoteSettings) {
        if self.running.is_some() && &self.applied == settings {
            return;
        }
        self.stop();
        self.applied = settings.clone();
        self.auth.reload_from_disk();
        if !settings.enabled {
            return;
        }
        self.start(settings.clone());
    }

    pub fn restart(&mut self) {
        let current = self.applied.clone();
        self.stop();
        self.auth.reload_from_disk();
        if current.enabled {
            self.start(current);
        }
    }

    pub fn stop(&mut self) {
        if let Some(runtime) = self.running.take() {
            let _ = runtime.stop_tx.send(());
            let _ = std::thread::Builder::new()
                .name("remote-server-reaper".into())
                .spawn(move || {
                    let _ = runtime.thread.join();
                });
        }
        // 为下一次启动替换全新的状态槽，彻底杜绝退出中的旧后台线程覆写新实例状态。
        self.runtime_status = Arc::new(Mutex::new(RuntimeSharedStatus {
            running: false,
            bound_port: None,
            bind_lan: false,
            lan_ips: Vec::new(),
            last_error: None,
        }));
        self.relay_status = Arc::new(Mutex::new(RelayConnectionState::Disabled));
    }

    pub fn set_persistent_password(&self, password: &str) -> Result<(), String> {
        self.auth.set_persistent_password(password)
    }

    pub fn enable_totp(&self) -> Result<TotpSetupInfo, String> {
        self.auth.enable_totp()
    }

    pub fn disable_totp(&self) -> Result<(), String> {
        self.auth.disable_totp()
    }

    pub fn current_totp_setup(&self) -> Option<TotpSetupInfo> {
        self.auth.current_totp_setup()
    }

    pub fn verify_totp_probe(&self, code: &str) -> Result<(), String> {
        self.auth.verify_totp_probe(code)
    }

    pub fn revoke_all_sessions(&self) -> usize {
        self.sessions.revoke_all()
    }

    pub fn status_snapshot(&self) -> RemoteStatusSnapshot {
        let rt = self
            .runtime_status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let relay = self
            .relay_status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let local_urls = match rt.bound_port {
            Some(port) => {
                let mut urls = vec![format!("http://127.0.0.1:{port}/")];
                if rt.bind_lan {
                    for ip in &rt.lan_ips {
                        urls.push(format!("http://{ip}:{port}/"));
                    }
                }
                urls
            }
            None => Vec::new(),
        };

        let (relay_state, public_url) = match &*relay {
            RelayConnectionState::Disabled => ("未开启".to_string(), None),
            RelayConnectionState::Connecting => ("正在连接中转服务器…".to_string(), None),
            RelayConnectionState::Connected { public_url } => {
                ("已连接公网中转".to_string(), Some(public_url.clone()))
            }
            RelayConnectionState::Error(msg) => (msg.clone(), None),
        };

        RemoteStatusSnapshot {
            enabled: self.applied.enabled,
            running: rt.running,
            bound_port: rt.bound_port,
            bind_lan: rt.bind_lan,
            local_urls,
            device_id: self
                .identity
                .as_ref()
                .map(|id| id.device_id().to_string())
                .unwrap_or_default(),
            device_slot: self.identity.as_ref().and_then(|id| id.slot()),
            relay_enabled: self.applied.relay_enabled,
            relay_state,
            public_url,
            persistent_auth: self.auth.is_persistent(),
            totp_enabled: self.auth.totp_required(),
            ephemeral_password: self.auth.ephemeral_password(),
            online_sessions: self.sessions.count(),
            last_error: rt
                .last_error
                .clone()
                .or_else(|| self.identity_error.clone()),
        }
    }

    fn start(&mut self, settings: RemoteSettings) {
        let bind_lan = settings.bind_mode == "lan";
        let requested_port = settings.port.max(1024);
        let (stop_tx, stop_rx) = std_mpsc::channel();
        let bridge = self.bridge.clone();
        let outputs = self.outputs.clone();
        let auth = Arc::clone(&self.auth);
        let rate_limiter = Arc::clone(&self.rate_limiter);
        let sessions = Arc::clone(&self.sessions);
        let identity = self.identity.clone();
        let runtime_status = Arc::clone(&self.runtime_status);
        let relay_status = Arc::clone(&self.relay_status);

        let thread = match std::thread::Builder::new()
            .name("liteterm-remote-server".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(error) => {
                        set_runtime_error(&runtime_status, format!("创建运行时失败: {error}"));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let bind_ip = if bind_lan {
                        Ipv4Addr::UNSPECIFIED
                    } else {
                        Ipv4Addr::LOCALHOST
                    };
                    let listener = match bind_with_fallback(bind_ip, requested_port).await {
                        Ok(listener) => listener,
                        Err(error) => {
                            set_runtime_error(&runtime_status, error);
                            return;
                        }
                    };
                    let actual_port = listener
                        .local_addr()
                        .map(|a| a.port())
                        .unwrap_or(requested_port);
                    let app_state = RemoteAppState {
                        auth,
                        rate_limiter,
                        sessions,
                        bridge,
                        outputs,
                        public_mode: !bind_lan && settings.relay_enabled,
                        local_port: actual_port,
                        device_id: identity
                            .as_ref()
                            .map(|id| id.device_id().to_string())
                            .unwrap_or_default(),
                        device_slot: identity.as_ref().and_then(|id| id.slot()),
                        active_ws: Arc::new(AtomicUsize::new(0)),
                    };
                    let router = build_remote_router(app_state.clone());

                    let lan_ips = if bind_lan {
                        tokio::task::spawn_blocking(detect_lan_ipv4s)
                            .await
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    {
                        let mut status = runtime_status
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        status.running = true;
                        status.bound_port = Some(actual_port);
                        status.bind_lan = bind_lan;
                        status.lan_ips = lan_ips;
                        status.last_error = None;
                    }
                    log::info!("内置远程 Web 控制台已启动：{}:{}", bind_ip, actual_port);

                    let (relay_stop_tx, relay_stop_rx) = oneshot::channel();
                    let relay_handle =
                        if settings.relay_enabled && !settings.relay_url.trim().is_empty() {
                            match identity {
                                Some(id) => Some(spawn_relay_client(
                                    settings.relay_url.clone(),
                                    settings.relay_token.clone(),
                                    id,
                                    router.clone(),
                                    app_state.clone(),
                                    Arc::clone(&relay_status),
                                    relay_stop_rx,
                                )),
                                None => {
                                    *relay_status
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                        RelayConnectionState::Error(
                                            "设备 Ed25519 密钥初始化失败".into(),
                                        );
                                    None
                                }
                            }
                        } else {
                            *relay_status
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                RelayConnectionState::Disabled;
                            None
                        };

                    let (http_stop_tx, http_stop_rx) = oneshot::channel::<()>();
                    let serve_task = tokio::spawn(async move {
                        let service = router.into_make_service_with_connect_info::<SocketAddr>();
                        let _ = axum::serve(listener, service)
                            .with_graceful_shutdown(async move {
                                let _ = http_stop_rx.await;
                            })
                            .await;
                    });

                    let _ = tokio::task::spawn_blocking(move || stop_rx.recv()).await;
                    let _ = relay_stop_tx.send(());
                    let _ = http_stop_tx.send(());
                    if let Some(handle) = relay_handle {
                        let _ =
                            tokio::time::timeout(std::time::Duration::from_secs(3), handle).await;
                    }
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(3), serve_task).await;

                    if let Ok(mut status) = runtime_status.lock() {
                        status.running = false;
                        status.bound_port = None;
                    }
                });
            }) {
            Ok(thread) => thread,
            Err(error) => {
                set_runtime_error(&self.runtime_status, format!("启动后台线程失败: {error}"));
                return;
            }
        };

        self.running = Some(RunningRuntime { stop_tx, thread });
    }
}

impl Drop for RemoteController {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set_runtime_error(slot: &Arc<Mutex<RuntimeSharedStatus>>, message: String) {
    let mut status = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    status.running = false;
    status.bound_port = None;
    status.last_error = Some(message);
}

async fn bind_with_fallback(ip: Ipv4Addr, start_port: u16) -> Result<TcpListener, String> {
    let mut last_err = String::new();
    for offset in 0..MAX_REMOTE_PORT_ATTEMPTS {
        let Some(port) = start_port.checked_add(offset) else {
            break;
        };
        let addr = SocketAddrV4::new(ip, port);
        match TcpListener::bind(addr).await {
            Ok(listener) => return Ok(listener),
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                last_err = error.to_string();
                continue;
            }
            Err(error) => return Err(format!("监听 {addr} 失败: {error}")),
        }
    }
    Err(format!("端口 {start_port} 附近均已被占用: {last_err}"))
}

fn default_config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("guishell")
}

fn detect_lan_ipv4s() -> Vec<String> {
    let mut result = Vec::new();
    #[cfg(target_os = "linux")]
    {
        if let Ok(output) = std::process::Command::new("ip")
            .args(["-4", "-o", "addr", "show", "scope", "global"])
            .output()
        {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout);
                for line in text.lines() {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    if parts.len() < 4 {
                        continue;
                    }
                    let iface = parts[1];
                    if iface.starts_with("docker")
                        || iface.starts_with("br-")
                        || iface.starts_with("veth")
                        || iface.starts_with("virbr")
                        || iface.starts_with("vmnet")
                        || iface.starts_with("cni")
                        || iface.starts_with("flannel")
                    {
                        continue;
                    }
                    if let Some(ip) = parts[3].split('/').next() {
                        if !ip.starts_with("127.") && !result.iter().any(|item| item == ip) {
                            result.push(ip.to_string());
                        }
                    }
                }
            }
        }
    }
    if result.is_empty() {
        // 跨平台 UDP 探测默认出口局域网 IP（不发送任何实际网络包）。
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect("223.5.5.5:53").is_ok() {
                if let Ok(SocketAddr::V4(local)) = sock.local_addr() {
                    let ip = local.ip().to_string();
                    if !ip.starts_with("127.") {
                        result.push(ip);
                    }
                }
            }
        }
    }
    result
}
