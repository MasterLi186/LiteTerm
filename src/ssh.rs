use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::bash_integration::{
    build_bash_rc, is_safe_remote_bash_path, snapshot_sequence, widget_sequence, RemoteBashPaths,
    RemoteBashRuntime,
};
use crate::smart_completion::CompletionSessionKey;

mod output_reader;
mod shell_channel;
#[cfg(target_os = "linux")]
mod x11;

use output_reader::SshOutputReader;
use shell_channel::ShellChannel;

const SSH_IO_TIMEOUT: Duration = Duration::from_secs(10);
const SSH_IO_TIMEOUT_MS: u32 = 10_000;
const SSH_PENDING_WRITE_CAPACITY: usize = 32;
/// 非交互式连接（SFTP 工作线程、远端监控）使用的默认保活间隔。
pub(crate) const DEFAULT_KEEPALIVE_INTERVAL_SECS: u32 = 30;

trait SessionTimeoutControl {
    fn timeout_ms(&self) -> u32;
    fn set_timeout_ms(&self, timeout_ms: u32);
}

impl SessionTimeoutControl for ssh2::Session {
    fn timeout_ms(&self) -> u32 {
        self.timeout()
    }

    fn set_timeout_ms(&self, timeout_ms: u32) {
        self.set_timeout(timeout_ms);
    }
}

struct SessionTimeoutRestore<'session, Session: SessionTimeoutControl> {
    session: &'session Session,
    previous_timeout_ms: u32,
}

impl<Session: SessionTimeoutControl> Drop for SessionTimeoutRestore<'_, Session> {
    fn drop(&mut self) {
        self.session.set_timeout_ms(self.previous_timeout_ms);
    }
}

fn with_temporary_ssh_timeout<Session, Output>(
    session: &Session,
    timeout_ms: u32,
    operation: impl FnOnce() -> Output,
) -> Output
where
    Session: SessionTimeoutControl,
{
    let previous_timeout_ms = session.timeout_ms();
    session.set_timeout_ms(timeout_ms);
    let restore = SessionTimeoutRestore {
        session,
        previous_timeout_ms,
    };
    let output = operation();
    drop(restore);
    output
}

fn configure_tcp_timeouts(tcp: &TcpStream, timeout: Duration) -> Result<(), String> {
    tcp.set_read_timeout(Some(timeout))
        .map_err(|error| format!("设置 SSH TCP 读超时失败: {error}"))?;
    tcp.set_write_timeout(Some(timeout))
        .map_err(|error| format!("设置 SSH TCP 写超时失败: {error}"))
}

fn resolve_ssh_addresses(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|error| format!("DNS 解析失败: {error}"))?
        .collect::<Vec<_>>();
    if addresses.is_empty() {
        Err("DNS 解析没有返回可用地址".to_string())
    } else {
        Ok(addresses)
    }
}

fn connect_resolved<Connected>(
    addresses: &[SocketAddr],
    timeout: Duration,
    connector: impl FnMut(SocketAddr, Duration) -> std::io::Result<Connected>,
) -> Result<Connected, String> {
    connect_resolved_with_clock(addresses, timeout, Instant::now, connector)
}

fn connect_resolved_with_clock<Connected>(
    addresses: &[SocketAddr],
    timeout: Duration,
    mut now: impl FnMut() -> Instant,
    mut connector: impl FnMut(SocketAddr, Duration) -> std::io::Result<Connected>,
) -> Result<Connected, String> {
    let deadline = now()
        .checked_add(timeout)
        .ok_or_else(|| "SSH TCP 连接超时无效".to_string())?;
    let mut last_error = None;

    for (index, &address) in addresses.iter().enumerate() {
        let remaining = deadline.saturating_duration_since(now());
        if remaining.is_zero() {
            return Err("SSH TCP 连接超时".to_string());
        }
        let addresses_left = u32::try_from(addresses.len() - index)
            .map_err(|_| "SSH 地址数量超出支持范围".to_string())?;
        let attempt_timeout = remaining / addresses_left;
        if attempt_timeout.is_zero() {
            return Err("SSH TCP 连接超时".to_string());
        }
        match connector(address, attempt_timeout) {
            Ok(connected) => return Ok(connected),
            Err(error) => last_error = Some(error),
        }
    }

    match last_error {
        Some(error) => Err(format!("TCP 连接失败: {error}")),
        None => Err("没有可用的 SSH 地址".to_string()),
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ConnectionParams {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: String,
    pub key_path: String,
    pub password: String,
    /// 是否为该连接启用 SSH X11 转发。
    pub x11_forward: bool,
    /// 是否使用信任模式（等同 ssh -Y）；仅在 `x11_forward` 为真时生效。
    pub x11_trusted: bool,
}

impl std::fmt::Debug for ConnectionParams {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConnectionParams")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

impl From<&crate::sidebar::SshConnection> for ConnectionParams {
    fn from(conn: &crate::sidebar::SshConnection) -> Self {
        Self {
            host: conn.host.clone(),
            port: conn.port,
            user: conn.user.clone(),
            auth: conn.auth.clone(),
            key_path: conn.key_path.clone(),
            password: conn.password.clone(),
            x11_forward: conn.x11_forward,
            x11_trusted: conn.x11_forward && conn.x11_trusted,
        }
    }
}

trait ShellBootstrap {
    fn probe_login_shell(&mut self) -> Result<String, String>;
    fn deploy_bash_runtime(
        &mut self,
        session: &CompletionSessionKey,
        bash_path: &str,
    ) -> Result<RemoteBashRuntime, String>;
    fn open_integrated_bash(&mut self, runtime: &RemoteBashRuntime) -> Result<(), String>;
    fn cleanup_bash_runtime(&mut self, runtime: &RemoteBashRuntime);
    fn open_plain_shell(&mut self) -> Result<(), String>;
}

fn bootstrap_shell<B: ShellBootstrap>(
    bootstrap: &mut B,
    session: CompletionSessionKey,
) -> Result<Option<RemoteBashRuntime>, String> {
    let shell = match bootstrap.probe_login_shell() {
        Ok(shell) if is_safe_remote_bash_path(&shell) => shell,
        _ => {
            bootstrap.open_plain_shell()?;
            return Ok(None);
        }
    };

    let runtime = match bootstrap.deploy_bash_runtime(&session, &shell) {
        Ok(runtime) => runtime,
        Err(_) => {
            bootstrap.open_plain_shell()?;
            return Ok(None);
        }
    };

    if bootstrap.open_integrated_bash(&runtime).is_err() {
        bootstrap.cleanup_bash_runtime(&runtime);
        bootstrap.open_plain_shell()?;
        return Ok(None);
    }
    Ok(Some(runtime))
}

fn read_probe_shell(reader: &mut impl Read) -> Result<String, String> {
    let mut bytes = Vec::new();
    reader
        .take(4096)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取登录 shell 失败: {error}"))?;
    String::from_utf8(bytes).map_err(|_| "登录 shell 路径不是 UTF-8".to_string())
}

fn cleanup_targets(
    paths: &RemoteBashPaths,
    created_rc: bool,
    created_candidate: bool,
) -> Vec<&str> {
    let mut targets = Vec::with_capacity(2);
    if created_rc {
        targets.push(paths.rc.as_str());
    }
    if created_candidate {
        targets.push(paths.candidate.as_str());
    }
    targets
}

struct Ssh2Bootstrap<'session> {
    session: &'session ssh2::Session,
    cols: u16,
    rows: u16,
    channel: Option<ShellChannel>,
    #[cfg(target_os = "linux")]
    x11: Option<x11::Prepared>,
    #[cfg(target_os = "linux")]
    x11_forwarder: Option<x11::X11Forwarder>,
    #[cfg(target_os = "linux")]
    x11_error: Option<String>,
}

impl<'session> Ssh2Bootstrap<'session> {
    fn new(session: &'session ssh2::Session, cols: u16, rows: u16) -> Self {
        Self {
            session,
            cols,
            rows,
            channel: None,
            #[cfg(target_os = "linux")]
            x11: None,
            #[cfg(target_os = "linux")]
            x11_forwarder: None,
            #[cfg(target_os = "linux")]
            x11_error: None,
        }
    }

    #[cfg(target_os = "linux")]
    fn set_x11(&mut self, prepared: Option<x11::Prepared>) {
        self.x11 = prepared;
    }

    #[cfg(target_os = "linux")]
    fn take_x11_forwarder(&mut self) -> Option<x11::X11Forwarder> {
        self.x11_forwarder.take()
    }

    #[cfg(target_os = "linux")]
    fn take_x11_error(&mut self) -> Option<String> {
        self.x11_error.take()
    }

    fn open_pty_channel(&mut self) -> Result<ShellChannel, String> {
        #[cfg(target_os = "linux")]
        if let Some(prepared) = self.x11.take() {
            match self.open_raw_channel(&prepared) {
                Ok((channel, forwarder)) => {
                    self.x11_forwarder = forwarder;
                    return Ok(channel);
                }
                Err(error) => {
                    log::warn!("[X11] raw 通道不可用，回退普通 SSH 通道: {error}");
                    self.x11_error =
                        Some(x11_disabled_notice(&format!("raw 通道不可用（{error}）")));
                }
            }
        }
        let mut channel = self
            .session
            .channel_session()
            .map_err(|error| format!("打开 channel 失败: {error}"))?;
        channel
            .request_pty(
                "xterm-256color",
                None,
                Some((self.cols as u32, self.rows as u32, 0, 0)),
            )
            .map_err(|error| format!("PTY 请求失败: {error}"))?;
        Ok(ShellChannel::Ssh2(channel))
    }

    #[cfg(target_os = "linux")]
    fn open_raw_channel(
        &mut self,
        prepared: &x11::Prepared,
    ) -> Result<(ShellChannel, Option<x11::X11Forwarder>), String> {
        let session_ptr = session_raw_pointer(self.session);
        let mut channel = x11::RawChannel::open(session_ptr, self.cols, self.rows)?;
        let mut forwarder = x11::X11Forwarder::start(self.session, prepared.display.clone())?;
        match channel.request_x11(prepared) {
            Ok(()) => Ok((ShellChannel::Raw(channel), Some(forwarder))),
            Err(error) => {
                log::warn!("[X11] {error}；继续但不启用转发");
                forwarder.shutdown();
                self.x11_error = Some(x11_disabled_notice(&error));
                Ok((ShellChannel::Raw(channel), None))
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn x11_disabled_notice(detail: &str) -> String {
    format!("{}{detail}", crate::i18n::tr("X11 转发未启用："))
}

#[cfg(target_os = "linux")]
fn session_raw_pointer(session: &ssh2::Session) -> *mut libssh2_sys::LIBSSH2_SESSION {
    let mut guard = session.raw();
    (&mut *guard) as *mut libssh2_sys::LIBSSH2_SESSION
}

impl ShellBootstrap for Ssh2Bootstrap<'_> {
    fn probe_login_shell(&mut self) -> Result<String, String> {
        with_temporary_ssh_timeout(self.session, 3_000, || {
            let mut channel = self
                .session
                .channel_session()
                .map_err(|error| format!("打开 shell 探测 channel 失败: {error}"))?;
            let probe = channel
                .exec("printf '%s' \"$SHELL\"")
                .map_err(|error| format!("执行 shell 探测失败: {error}"))
                .and_then(|_| read_probe_shell(&mut channel));
            let _ = channel.close();
            let _ = channel.wait_close();
            probe
        })
    }

    fn deploy_bash_runtime(
        &mut self,
        session: &CompletionSessionKey,
        bash_path: &str,
    ) -> Result<RemoteBashRuntime, String> {
        let paths = RemoteBashPaths::new(session);
        let sftp = self
            .session
            .sftp()
            .map_err(|error| format!("打开 SFTP 失败: {error}"))?;
        let flags = ssh2::OpenFlags::WRITE | ssh2::OpenFlags::CREATE | ssh2::OpenFlags::EXCLUSIVE;
        let mut created_rc = false;
        let mut created_candidate = false;
        let result = (|| {
            let fill_sequence = widget_sequence(session);
            let snapshot_sequence = snapshot_sequence(session);
            let rc_contents = build_bash_rc(
                session,
                std::path::Path::new(&paths.candidate),
                &fill_sequence,
                &snapshot_sequence,
            );
            let mut rc_file = sftp
                .open_mode(&paths.rc, flags, 0o600, ssh2::OpenType::File)
                .map_err(|error| format!("创建远端 Bash RC 失败: {error}"))?;
            created_rc = true;
            rc_file
                .write_all(rc_contents.as_bytes())
                .map_err(|error| format!("写入远端 Bash RC 失败: {error}"))?;
            rc_file
                .fsync()
                .map_err(|error| format!("同步远端 Bash RC 失败: {error}"))?;
            rc_file
                .close()
                .map_err(|error| format!("关闭远端 Bash RC 失败: {error}"))?;

            let mut candidate_file = sftp
                .open_mode(&paths.candidate, flags, 0o600, ssh2::OpenType::File)
                .map_err(|error| format!("创建远端候选文件失败: {error}"))?;
            created_candidate = true;
            candidate_file
                .fsync()
                .map_err(|error| format!("同步远端候选文件失败: {error}"))?;
            candidate_file
                .close()
                .map_err(|error| format!("关闭远端候选文件失败: {error}"))?;

            Ok(RemoteBashRuntime {
                session: session.clone(),
                bash_path: bash_path.to_owned(),
                rc_path: paths.rc.clone(),
                candidate_path: paths.candidate.clone(),
                widget_sequence: fill_sequence,
                snapshot_sequence,
            })
        })();

        if result.is_err() {
            for path in cleanup_targets(&paths, created_rc, created_candidate) {
                let _ = sftp.unlink(std::path::Path::new(path));
            }
        }
        result
    }

    fn open_integrated_bash(&mut self, runtime: &RemoteBashRuntime) -> Result<(), String> {
        let mut channel = self.open_pty_channel()?;
        let paths = RemoteBashPaths {
            rc: runtime.rc_path.clone(),
            candidate: runtime.candidate_path.clone(),
        };
        channel.exec(&paths.launch_command(&runtime.bash_path))?;
        self.channel = Some(channel);
        Ok(())
    }

    fn cleanup_bash_runtime(&mut self, runtime: &RemoteBashRuntime) {
        if let Ok(sftp) = self.session.sftp() {
            let _ = sftp.unlink(std::path::Path::new(&runtime.rc_path));
            let _ = sftp.unlink(std::path::Path::new(&runtime.candidate_path));
        }
    }

    fn open_plain_shell(&mut self) -> Result<(), String> {
        let mut channel = self.open_pty_channel()?;
        channel.shell()?;
        self.channel = Some(channel);
        Ok(())
    }
}

pub(crate) fn connect_authenticated(
    params: &ConnectionParams,
    keepalive_interval_secs: u32,
) -> Result<ssh2::Session, String> {
    log::info!(
        "SSH connecting to {}:{} user={} auth={}",
        params.host,
        params.port,
        params.user,
        params.auth
    );
    let addresses = resolve_ssh_addresses(&params.host, params.port)?;
    let tcp = connect_resolved(&addresses, SSH_IO_TIMEOUT, |address, remaining| {
        TcpStream::connect_timeout(&address, remaining)
    })?;
    configure_tcp_timeouts(&tcp, SSH_IO_TIMEOUT)?;
    // 关闭 Nagle：交互 shell 与 X11 转发都是大量小的同步往返，Nagle 叠加
    // 延迟 ACK 会让每个往返多出约 40ms（系统 ssh 默认同样开启 TCP_NODELAY）。
    let _ = tcp.set_nodelay(true);

    log::info!("SSH TCP connected to {}:{}", params.host, params.port);
    let mut session = ssh2::Session::new().map_err(|e| format!("SSH session 创建失败: {e}"))?;
    session.set_tcp_stream(tcp);
    session.set_timeout(SSH_IO_TIMEOUT_MS);
    session
        .handshake()
        .map_err(|e| format!("SSH 握手失败: {e}"))?;
    log::info!("SSH handshake ok");

    let key_path = (!params.key_path.is_empty()).then_some(params.key_path.as_str());
    let password = (!params.password.is_empty()).then_some(params.password.as_str());
    let mut authenticated = false;

    if params.auth == "key" || params.auth == "keyring" || params.auth.is_empty() {
        if let Some(path) = key_path {
            let expanded = shellexpand::tilde(path);
            let expanded = std::path::Path::new(expanded.as_ref());
            if expanded.exists() {
                authenticated = session
                    .userauth_pubkey_file(&params.user, None, expanded, password)
                    .is_ok();
            }
        }
    }

    if !authenticated {
        authenticated = session.userauth_agent(&params.user).is_ok();
    }

    if !authenticated {
        for path in ["~/.ssh/id_rsa", "~/.ssh/id_ed25519", "~/.ssh/id_ecdsa"] {
            let expanded = shellexpand::tilde(path);
            let expanded = std::path::Path::new(expanded.as_ref());
            if expanded.exists()
                && session
                    .userauth_pubkey_file(&params.user, None, expanded, password)
                    .is_ok()
            {
                authenticated = true;
                break;
            }
        }
    }

    if !authenticated {
        if let Some(password) = password {
            authenticated = session.userauth_password(&params.user, password).is_ok();
        }
    }

    if !authenticated || !session.authenticated() {
        return Err(format!(
            "SSH 认证失败 (auth={}, user={})",
            params.auth, params.user
        ));
    }

    // libssh2 只是配置保活间隔，真正的保活包要在 I/O 循环里周期性调用
    // keepalive_send 才会发出去（见 connect 的 I/O 线程）。
    if keepalive_interval_secs > 0 {
        session.set_keepalive(true, keepalive_interval_secs);
        log::info!("SSH keepalive 已启用：每 {keepalive_interval_secs}s");
    }
    log::info!("SSH auth ok");
    Ok(session)
}

/// SSH connection that runs entirely on a single thread (ssh2::Session is !Send).
/// The reader stays on the SSH thread; writing is done via mpsc channel.
pub struct SshHandle {
    pub reader: Box<dyn Read + Send>,
    pub write_tx: crate::zmodem::runtime::TransportWriter,
    pub resize_tx: mpsc::SyncSender<(u16, u16)>,
    pub shutdown_tx: mpsc::Sender<()>,
    pub io_done_rx: mpsc::Receiver<()>,
    pub bash_runtime: Option<RemoteBashRuntime>,
    /// 请求了 X11 转发但未能启用时的用户可见原因（成功/未请求为 None）。
    pub x11_notice: Option<String>,
}

impl SshHandle {
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(());
    }

    #[cfg(test)]
    fn shutdown_and_wait(&self, timeout: Duration) -> Result<(), String> {
        let _ = self.shutdown_tx.send(());
        self.io_done_rx
            .recv_timeout(timeout)
            .map_err(|error| format!("等待 SSH I/O 线程退出失败: {error}"))
    }
}

fn shutdown_requested<T>(result: &Result<T, mpsc::TryRecvError>) -> bool {
    !matches!(result, Err(mpsc::TryRecvError::Empty))
}

struct PendingChannelWrite {
    bytes: Vec<u8>,
    offset: usize,
    protocol: Option<crate::zmodem::runtime::ProtocolWriteRequest>,
    terminal_reply: Option<crate::zmodem::runtime::TerminalReplyRequest>,
    normal_epoch: Option<u64>,
    started: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingWritePreparation {
    NoPending,
    Ready,
    DiscardExpired,
    CloseConnection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompletedWriteDisposition {
    Continue,
    CloseConnection,
}

impl PendingChannelWrite {
    fn from_transport(message: crate::zmodem::runtime::TransportWrite) -> Self {
        match message {
            crate::zmodem::runtime::TransportWrite::Normal { bytes, epoch } => Self {
                bytes,
                offset: 0,
                protocol: None,
                terminal_reply: None,
                normal_epoch: Some(epoch),
                started: true,
            },
            crate::zmodem::runtime::TransportWrite::Protocol(protocol) => Self {
                bytes: protocol.bytes().to_vec(),
                offset: 0,
                protocol: Some(protocol),
                terminal_reply: None,
                normal_epoch: None,
                started: false,
            },
            crate::zmodem::runtime::TransportWrite::TerminalReply(terminal_reply) => Self {
                bytes: terminal_reply.bytes().to_vec(),
                offset: 0,
                protocol: None,
                terminal_reply: Some(terminal_reply),
                normal_epoch: None,
                started: false,
            },
        }
    }

    fn begin_at(&mut self, now: Instant) -> bool {
        if self.started {
            return true;
        }
        self.started = self
            .protocol
            .as_ref()
            .is_some_and(|request| request.begin())
            || self
                .terminal_reply
                .as_ref()
                .is_some_and(|request| request.begin_at(now));
        self.started
    }

    fn may_continue_at(&self, now: Instant) -> bool {
        self.protocol
            .as_ref()
            .is_none_or(|request| request.may_continue())
            && self
                .terminal_reply
                .as_ref()
                .is_none_or(|request| request.may_continue_at(now))
    }

    fn mark_progress(&self) {
        if let Some(terminal_reply) = &self.terminal_reply {
            terminal_reply.mark_progress();
        }
    }

    fn requires_transport_shutdown_at(&self, now: Instant) -> bool {
        self.terminal_reply
            .as_ref()
            .is_some_and(|request| request.requires_transport_shutdown_at(now))
    }

    fn complete(self, result: std::io::Result<()>) {
        if let Some(protocol) = self.protocol {
            protocol.complete(result);
        } else if let Some(terminal_reply) = self.terminal_reply {
            terminal_reply.complete(result);
        }
    }

    fn is_normal(&self) -> bool {
        self.normal_epoch.is_some()
    }
}

fn prepare_front_write(
    writes: &mut VecDeque<PendingChannelWrite>,
    now: Instant,
) -> PendingWritePreparation {
    let Some(pending) = writes.front_mut() else {
        return PendingWritePreparation::NoPending;
    };
    if pending.begin_at(now) && pending.may_continue_at(now) {
        return PendingWritePreparation::Ready;
    }

    let expired = writes.pop_front().expect("queue front was checked");
    let hard_expired = expired.requires_transport_shutdown_at(now);
    expired.complete(Err(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        if hard_expired {
            "SSH 终端应答部分写入后超过硬截止时间，关闭连接以避免字节流损坏"
        } else {
            "协议写请求在 SSH 写入前已取消或超时"
        },
    )));
    if hard_expired {
        PendingWritePreparation::CloseConnection
    } else {
        PendingWritePreparation::DiscardExpired
    }
}

fn complete_front_write(
    writes: &mut VecDeque<PendingChannelWrite>,
    now: Instant,
) -> CompletedWriteDisposition {
    let completed = writes.pop_front().expect("queue front was completed");
    if completed.requires_transport_shutdown_at(now) {
        completed.complete(Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "SSH 终端应答完成时超过硬截止时间，关闭连接以避免字节流损坏",
        )));
        CompletedWriteDisposition::CloseConnection
    } else {
        completed.complete(Ok(()));
        CompletedWriteDisposition::Continue
    }
}

fn write_channel_once(
    writer: &mut impl Write,
    pending: &mut PendingChannelWrite,
) -> std::io::Result<bool> {
    if pending.offset < pending.bytes.len() {
        match writer.write(&pending.bytes[pending.offset..]) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "SSH channel write returned zero",
                ));
            }
            Ok(written) => {
                pending.mark_progress();
                pending.offset += written;
                if pending.offset < pending.bytes.len() {
                    return Ok(false);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    match writer.flush() {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(false),
        Err(error) => Err(error),
    }
}

/// Connect to an SSH server and return a handle for reading/writing.
/// Everything SSH happens on the calling thread.
/// Returns (reader_for_terminal, write_sender).
pub fn connect(
    params: &ConnectionParams,
    cols: u16,
    rows: u16,
    integration: Option<CompletionSessionKey>,
    keepalive_interval_secs: u32,
) -> Result<SshHandle, String> {
    let session = connect_authenticated(params, keepalive_interval_secs)?;

    // X11 转发只在 Linux 实现；准备失败（缺少 xauth、DISPLAY 不可用等）
    // 会记录日志并在连接成功后用一次性提示告知用户，连接继续以普通 shell 工作。
    #[allow(unused_mut)]
    let mut x11_notice: Option<String> = None;
    #[cfg(target_os = "linux")]
    let x11_prepared = if params.x11_forward {
        let trusted = params.x11_trusted;
        match x11::prepare(trusted) {
            Ok(prepared) => {
                log::info!(
                    "[X11] 已准备{}（DISPLAY={}）",
                    if trusted {
                        "信任模式转发"
                    } else {
                        "不可信转发"
                    },
                    prepared.display.raw
                );
                Some(prepared)
            }
            Err(error) => {
                log::warn!("[X11] 已跳过转发: {error}");
                x11_notice = Some(x11_disabled_notice(&error));
                None
            }
        }
    } else {
        None
    };

    #[cfg(target_os = "linux")]
    let mut x11_forwarder: Option<x11::X11Forwarder> = None;
    let (mut channel, bash_runtime) = {
        let mut bootstrap = Ssh2Bootstrap::new(&session, cols, rows);
        #[cfg(target_os = "linux")]
        bootstrap.set_x11(x11_prepared);
        let bash_runtime = match integration {
            Some(completion_session) => bootstrap_shell(&mut bootstrap, completion_session)?,
            None => {
                bootstrap.open_plain_shell()?;
                None
            }
        };
        let channel = bootstrap
            .channel
            .take()
            .ok_or_else(|| "SSH shell channel 未创建".to_string())?;
        #[cfg(target_os = "linux")]
        {
            x11_forwarder = bootstrap.take_x11_forwarder();
            if x11_notice.is_none() {
                x11_notice = bootstrap.take_x11_error();
            }
        }
        (channel, bash_runtime)
    };

    log::info!("SSH shell opened, {}x{}", cols, rows);

    // ssh2::Channel is !Send, so all I/O remains on one non-blocking worker.
    let protocol_active = std::sync::Arc::new(crate::zmodem::runtime::ProtocolGate::new());
    let (write_tx, write_rx) =
        crate::zmodem::runtime::transport_write_channel(std::sync::Arc::clone(&protocol_active));
    let (resize_tx, resize_rx) = mpsc::sync_channel::<(u16, u16)>(8);
    let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
    let (io_done_tx, io_done_rx) = mpsc::channel::<()>();

    let (output_tx, output_rx) = mpsc::sync_channel::<Vec<u8>>(16);

    // SSH I/O thread: reads channel → pipe, reads mpsc → channel
    std::thread::spawn(move || {
        session.set_blocking(false);
        #[cfg(target_os = "linux")]
        let mut x11_forwarder = x11_forwarder;
        // 首次保活在一个间隔之后发送；0 表示用户关闭了应用层保活。
        let mut next_keepalive = (keepalive_interval_secs > 0)
            .then(|| Instant::now() + Duration::from_secs(u64::from(keepalive_interval_secs)));
        let mut buf = [0u8; 4096];
        let mut output_pending: Option<Vec<u8>> = None;
        let mut writes = VecDeque::<PendingChannelWrite>::new();
        let mut failure: Option<String> = None;
        loop {
            let shutdown_request = shutdown_rx.try_recv();
            if shutdown_requested(&shutdown_request) {
                let _ = channel.close();
                break;
            }

            if let Some(bytes) = output_pending.take() {
                match output_tx.try_send(bytes) {
                    Ok(()) => {}
                    Err(mpsc::TrySendError::Full(bytes)) => output_pending = Some(bytes),
                    Err(mpsc::TrySendError::Disconnected(_)) => break,
                }
            }
            if output_pending.is_none() {
                match channel.read(&mut buf) {
                    Ok(0) => {
                        if channel.eof() {
                            log::info!("SSH channel EOF");
                            break;
                        }
                    }
                    Ok(n) => match output_tx.try_send(buf[..n].to_vec()) {
                        Ok(()) => {}
                        Err(mpsc::TrySendError::Full(bytes)) => output_pending = Some(bytes),
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                    },
                    Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(error) => {
                        failure = Some(format!("SSH channel read error: {error}"));
                        break;
                    }
                }
            }

            for _ in 0..4.min(SSH_PENDING_WRITE_CAPACITY.saturating_sub(writes.len())) {
                match write_rx.try_recv() {
                    Ok(message) => {
                        if matches!(
                            message,
                            crate::zmodem::runtime::TransportWrite::Normal { .. }
                        ) && protocol_active.is_active()
                        {
                            continue;
                        }
                        writes.push_back(PendingChannelWrite::from_transport(message));
                    }
                    Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
                }
            }

            if let Some(pending) = writes.front() {
                if pending.is_normal()
                    && (protocol_active.is_active()
                        || pending.normal_epoch != Some(protocol_active.epoch()))
                {
                    writes.pop_front();
                    continue;
                }
            }
            match prepare_front_write(&mut writes, Instant::now()) {
                PendingWritePreparation::NoPending | PendingWritePreparation::Ready => {}
                PendingWritePreparation::DiscardExpired => continue,
                PendingWritePreparation::CloseConnection => {
                    failure = Some("SSH 终端应答部分写入后超过硬截止时间，连接已关闭".into());
                    break;
                }
            }
            if let Some(pending) = writes.front_mut() {
                match write_channel_once(&mut channel, pending) {
                    Ok(true) => {
                        if complete_front_write(&mut writes, Instant::now())
                            == CompletedWriteDisposition::CloseConnection
                        {
                            failure = Some("SSH 终端应答完成时超过硬截止时间，连接已关闭".into());
                            break;
                        }
                    }
                    Ok(false) => {}
                    Err(error) => {
                        let failed = writes.pop_front().unwrap();
                        failed.complete(Err(std::io::Error::new(error.kind(), error.to_string())));
                        failure = Some(format!("SSH channel write error: {error}"));
                        break;
                    }
                }
            }

            if let Ok((new_cols, new_rows)) = resize_rx.try_recv() {
                if let Err(error) = channel.request_pty_size(new_cols as u32, new_rows as u32) {
                    log::warn!("SSH resize failed: {error}");
                }
            }

            // X11 通道与 shell 共用这一条非阻塞事件循环；pump 内部有
            // 每轮字节上限，不会饿死 shell 输入输出。
            #[cfg(target_os = "linux")]
            if let Some(forwarder) = x11_forwarder.as_mut() {
                forwarder.pump();
            }
            channel.poll();
            // 周期性发送 keepalive：VPN/NAT 的空闲超时（通常 5~10 分钟）会把
            // 长时间没有数据的 SSH 连接踢掉，保活包能持续刷新链路状态。
            if let Some(deadline) = next_keepalive {
                if Instant::now() >= deadline {
                    match session.keepalive_send() {
                        Ok(seconds) => {
                            // libssh2 返回距离下次应发送的秒数。
                            next_keepalive = Some(
                                Instant::now() + Duration::from_secs(u64::from(seconds.max(1))),
                            );
                        }
                        Err(error) => {
                            let io_error = std::io::Error::from(error);
                            if io_error.kind() == std::io::ErrorKind::WouldBlock {
                                // 非阻塞会话偶发 EAGAIN：稍后重试，不判定断线。
                                next_keepalive = Some(Instant::now() + Duration::from_secs(1));
                            } else {
                                failure = Some(format!("SSH keepalive 失败: {io_error}"));
                                break;
                            }
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let reason = failure.unwrap_or_else(|| "SSH I/O 已关闭".into());
        for pending in writes {
            pending.complete(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                reason.clone(),
            )));
        }
        while let Ok(message) = write_rx.try_recv() {
            let pending = PendingChannelWrite::from_transport(message);
            pending.complete(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                reason.clone(),
            )));
        }
        if reason != "SSH I/O 已关闭" {
            log::error!("{reason}");
        }
        // 先注销 X11 回调并关闭所有转发通道，再释放 shell 与会话。
        #[cfg(target_os = "linux")]
        if let Some(mut forwarder) = x11_forwarder.take() {
            forwarder.shutdown();
        }
        let _ = channel.close();
        drop(output_tx);
        drop(channel);
        drop(session);
        let _ = io_done_tx.send(());
    });

    Ok(SshHandle {
        reader: Box::new(SshOutputReader::new(output_rx)),
        write_tx,
        resize_tx,
        shutdown_tx,
        io_done_rx,
        bash_runtime,
        x11_notice,
    })
}

#[cfg(test)]
#[path = "ssh/tests.rs"]
mod tests;
