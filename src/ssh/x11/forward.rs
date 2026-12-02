//! X11 通道回调与多路复用泵。
//!
//! 所有 libssh2 调用都在现有 SSH I/O 线程上完成：回调只负责把远端打开的
//! 通道入队，真正的读取/写入与关闭由 `pump()` 在同一线程执行。

use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::time::Duration;

use libssh2_sys as raw;

use super::auth::{Display, Endpoint};
use super::channel::{free_foreign_channel, set_x11_callback, RawChannel};

/// 同时最多转发的 X11 通道数。
const MAX_CHANNELS: usize = 8;
/// 单通道单方向缓冲上限；8 个通道合计最多 2 MiB。
const MAX_BUFFER: usize = 128 * 1024;
const READ_CHUNK: usize = 32 * 1024;
/// 每轮 I/O 循环最多搬运的字节数，保证 shell 输入输出不会被 X11 饿死。
const MAX_PUMP_BYTES: usize = 256 * 1024;
/// 回调队列的防御性上限；超出后直接拒绝该通道。
const MAX_QUEUED: usize = 256;

struct Incoming {
    channel: *mut raw::LIBSSH2_CHANNEL,
    host: String,
    port: u16,
}

pub(crate) struct X11State {
    incoming: Mutex<VecDeque<Incoming>>,
    /// 队列溢出只记录一次，避免回调内刷日志。
    overflow_logged: std::sync::atomic::AtomicBool,
}

struct ChannelState {
    remote: RawChannel,
    peer: Peer,
    host: String,
    port: u16,
    to_local: Vec<u8>,
    to_remote: Vec<u8>,
    remote_eof: bool,
    local_eof: bool,
    eof_sent: bool,
}

impl ChannelState {
    fn new(incoming: Incoming, peer: Peer, session: *mut raw::LIBSSH2_SESSION) -> Self {
        // SAFETY: 通道由同一会话的回调交出，所有权已转移给本线程。
        let remote = unsafe { RawChannel::from_foreign(incoming.channel, session) };
        Self {
            remote,
            peer,
            host: incoming.host,
            port: incoming.port,
            to_local: Vec::new(),
            to_remote: Vec::new(),
            remote_eof: false,
            local_eof: false,
            eof_sent: false,
        }
    }
}

enum Peer {
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl Peer {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Unix(stream) => stream.read(buffer),
            Self::Tcp(stream) => stream.read(buffer),
        }
    }

    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            Self::Unix(stream) => stream.write(buffer),
            Self::Tcp(stream) => stream.write(buffer),
        }
    }

    fn shutdown_write(&mut self) {
        let _ = match self {
            Self::Unix(stream) => stream.shutdown(Shutdown::Write),
            Self::Tcp(stream) => stream.shutdown(Shutdown::Write),
        };
    }
}

/// 持有回调状态与所有转发通道；随 SSH I/O 线程存活。
pub(crate) struct X11Forwarder {
    state: Box<X11State>,
    session: *mut raw::LIBSSH2_SESSION,
    display: Display,
    channels: Vec<ChannelState>,
    /// 等待 close/free 完成的通道：非阻塞会话下可能返回 EAGAIN，
    /// 每轮 pump 重试，避免泄漏通道或漏发 CLOSE。
    pending_free: Vec<RawChannel>,
    registered: bool,
}

// SAFETY: 创建于连接线程，随后随作用域移动进唯一的 SSH I/O 线程；
// 回调、pump 与 shutdown 都只在该线程执行，会话与通道指针不跨线程共享。
unsafe impl Send for X11Forwarder {}

impl X11Forwarder {
    pub(crate) fn start(session: &ssh2::Session, display: Display) -> Result<Self, String> {
        let session_ptr = {
            let mut guard = session.raw();
            (&mut *guard) as *mut raw::LIBSSH2_SESSION
        };
        if session_ptr.is_null() {
            return Err("SSH 会话指针无效".to_string());
        }
        let mut state = Box::new(X11State {
            incoming: Mutex::new(VecDeque::new()),
            overflow_logged: std::sync::atomic::AtomicBool::new(false),
        });
        let state_ptr = (&mut *state) as *mut X11State as *mut c_void;
        unsafe {
            let slot = raw::libssh2_session_abstract(session_ptr);
            if slot.is_null() {
                return Err("无法注册 X11 回调".to_string());
            }
            if !(*slot).is_null() {
                return Err("SSH 会话用户数据已被占用".to_string());
            }
            *slot = state_ptr;
            let previous = set_x11_callback(session_ptr, x11_callback as *const () as *mut c_void);
            if !previous.is_null() {
                log::warn!("[X11] 会话已有 X11 回调，已覆盖");
            }
        }
        Ok(Self {
            state,
            session: session_ptr,
            display,
            channels: Vec::new(),
            pending_free: Vec::new(),
            registered: true,
        })
    }

    /// 每轮 SSH I/O 循环调用；绝不阻塞。
    pub(crate) fn pump(&mut self) {
        let incoming: Vec<Incoming> = {
            let Ok(mut queue) = self.state.incoming.lock() else {
                return;
            };
            queue.drain(..).collect()
        };
        for item in incoming {
            if self.channels.len() >= MAX_CHANNELS {
                log::warn!(
                    "[X11] 转发通道数超过上限（{MAX_CHANNELS}），拒绝 {}:{}",
                    item.host,
                    item.port
                );
                // SAFETY: 通道所有权已转移给本线程。
                self.pending_free
                    .push(unsafe { RawChannel::from_foreign(item.channel, self.session) });
                continue;
            }
            match connect_peer(&self.display) {
                Ok(peer) => self
                    .channels
                    .push(ChannelState::new(item, peer, self.session)),
                Err(error) => {
                    log::warn!("[X11] 无法连接本机 X server：{error}");
                    // SAFETY: 通道所有权已转移给本线程。
                    self.pending_free
                        .push(unsafe { RawChannel::from_foreign(item.channel, self.session) });
                }
            }
        }

        let mut budget = MAX_PUMP_BYTES;
        let mut index = 0;
        while index < self.channels.len() {
            if self.pump_channel(index, &mut budget) {
                index += 1;
            } else {
                let ChannelState {
                    remote, host, port, ..
                } = self.channels.swap_remove(index);
                log::debug!("[X11] 关闭转发通道 {host}:{port}");
                self.pending_free.push(remote);
            }
        }
        self.retry_pending_frees();
    }

    /// 非阻塞会话的 close/free 可能返回 EAGAIN，逐轮重试。
    fn retry_pending_frees(&mut self) {
        self.pending_free
            .retain_mut(|channel| !channel.try_release());
    }

    fn pump_channel(&mut self, index: usize, budget: &mut usize) -> bool {
        let channel = &mut self.channels[index];

        // 远端 → 本地
        if !channel.to_local.is_empty() {
            match channel.peer.write(&channel.to_local) {
                Ok(0) => return false,
                Ok(written) => {
                    channel.to_local.drain(..written);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => {
                    log::warn!("[X11] 写入本机 X server 失败：{error}");
                    return false;
                }
            }
        }

        // 本地 → 远端
        if !channel.to_remote.is_empty() {
            match channel.remote.write(&channel.to_remote) {
                Ok(0) => {}
                Ok(written) => {
                    channel.to_remote.drain(..written);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => {
                    log::warn!("[X11] 写入 SSH 通道失败：{error}");
                    return false;
                }
            }
        }

        // 从远端读取
        let mut scratch = [0u8; READ_CHUNK];
        while *budget > 0 && channel.to_local.len() < MAX_BUFFER {
            let want = READ_CHUNK
                .min(*budget)
                .min(MAX_BUFFER - channel.to_local.len());
            match channel.remote.read(&mut scratch[..want]) {
                Ok(0) => {
                    if channel.remote.eof() {
                        channel.remote_eof = true;
                    }
                    break;
                }
                Ok(read) => {
                    channel.to_local.extend_from_slice(&scratch[..read]);
                    *budget -= read;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    log::warn!("[X11] 读取 SSH 通道失败：{error}");
                    return false;
                }
            }
        }

        // 从本地 X server 读取
        while *budget > 0 && channel.to_remote.len() < MAX_BUFFER {
            let want = READ_CHUNK
                .min(*budget)
                .min(MAX_BUFFER - channel.to_remote.len());
            match channel.peer.read(&mut scratch[..want]) {
                Ok(0) => {
                    channel.local_eof = true;
                    break;
                }
                Ok(read) => {
                    channel.to_remote.extend_from_slice(&scratch[..read]);
                    *budget -= read;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    log::warn!("[X11] 读取本机 X server 失败：{error}");
                    return false;
                }
            }
        }

        if channel.remote_eof && channel.to_local.is_empty() {
            channel.peer.shutdown_write();
        }
        if channel.local_eof && channel.to_remote.is_empty() && !channel.eof_sent {
            channel.remote.send_eof();
            channel.eof_sent = true;
        }

        let done = channel.remote_eof
            && channel.to_local.is_empty()
            && channel.local_eof
            && channel.to_remote.is_empty();
        !done
    }

    /// 注销回调并关闭所有已接受/已排队的 X11 通道。
    pub(crate) fn shutdown(&mut self) {
        if self.registered {
            unsafe {
                set_x11_callback(self.session, std::ptr::null_mut());
                let slot = raw::libssh2_session_abstract(self.session);
                if !slot.is_null() {
                    *slot = std::ptr::null_mut();
                }
            }
            self.registered = false;
        }
        for state in self.channels.drain(..) {
            let ChannelState { remote, .. } = state;
            self.pending_free.push(remote);
        }
        let queued: Vec<Incoming> = {
            let Ok(mut queue) = self.state.incoming.lock() else {
                return;
            };
            queue.drain(..).collect()
        };
        for item in queued {
            // SAFETY: 队列中的通道所有权归本状态所有。
            self.pending_free
                .push(unsafe { RawChannel::from_foreign(item.channel, self.session) });
        }
        // 让仍在与 socket 背压的 CLOSE 包有机会发出去；上限 200ms，
        // 之后会话销毁会让剩余通道一并终止。
        let deadline = std::time::Instant::now() + Duration::from_millis(200);
        loop {
            self.retry_pending_frees();
            if self.pending_free.is_empty() || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if !self.pending_free.is_empty() {
            log::warn!(
                "[X11] 仍有 {} 个通道未完成释放，交由会话销毁处理",
                self.pending_free.len()
            );
        }
    }
}

impl Drop for X11Forwarder {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn connect_peer(display: &Display) -> io::Result<Peer> {
    match display.endpoint() {
        Endpoint::Unix(path) => {
            let stream = UnixStream::connect(&path)?;
            stream.set_nonblocking(true)?;
            Ok(Peer::Unix(stream))
        }
        Endpoint::Tcp(host, port) => {
            let address = (host.as_str(), port)
                .to_socket_addrs()?
                .next()
                .ok_or_else(|| io::Error::other("X server 地址无法解析"))?;
            let stream = TcpStream::connect_timeout(&address, Duration::from_millis(600))?;
            stream.set_nonblocking(true)?;
            Ok(Peer::Tcp(stream))
        }
    }
}

/// libssh2 在包处理过程中调用本回调。
///
/// 回调内只做有界复制与入队：不调用（除队列溢出外的）任何 libssh2 API，
/// 也不接触可能 panic 的路径。
unsafe extern "C" fn x11_callback(
    _session: *mut raw::LIBSSH2_SESSION,
    channel: *mut raw::LIBSSH2_CHANNEL,
    shost: *const c_char,
    sport: c_int,
    abstract_ptr: *mut *mut c_void,
) {
    if channel.is_null() {
        return;
    }
    if abstract_ptr.is_null() || (*abstract_ptr).is_null() {
        // 会话正在拆除或未注册状态：通道所有权仍在本回调，直接释放。
        free_foreign_channel(channel);
        return;
    }
    let state = &*((*abstract_ptr) as *const X11State);
    let host = if shost.is_null() {
        String::new()
    } else {
        CStr::from_ptr(shost)
            .to_string_lossy()
            .chars()
            .take(256)
            .collect()
    };
    let Ok(mut queue) = state.incoming.lock() else {
        return;
    };
    if queue.len() >= MAX_QUEUED {
        drop(queue);
        if !state
            .overflow_logged
            .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            log::warn!("[X11] 回调队列溢出，开始拒绝新的 X11 通道");
        }
        // libssh2 明确允许回调直接释放通道；这是队列溢出时的最后拒绝手段。
        free_foreign_channel(channel);
        return;
    }
    queue.push_back(Incoming {
        channel,
        host,
        port: sport.clamp(0, i32::from(u16::MAX)) as u16,
    });
}
