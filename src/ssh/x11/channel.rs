//! 通过 libssh2 FFI 直接创建的交互 shell 通道。
//!
//! `ssh2::Channel` 不暴露底层 `LIBSSH2_CHANNEL*`，而 `x11-req` 只能在
//! 该通道上发送，因此启用 X11 转发时交互通道改用本模块实现；其余 ssh2
//! 的能力（SFTP、探测等）仍走原 crate。

use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::io::{self, Read, Write};

use libssh2_sys as raw;

extern "C" {
    fn libssh2_session_callback_set(
        session: *mut raw::LIBSSH2_SESSION,
        callback_type: c_int,
        callback: *mut c_void,
    ) -> *mut c_void;
    fn libssh2_channel_x11_req_ex(
        channel: *mut raw::LIBSSH2_CHANNEL,
        single_connection: c_int,
        auth_proto: *const c_char,
        auth_cookie: *const c_char,
        screen_number: c_int,
    ) -> c_int;
}

/// libssh2 的 X11 回调类型编号（libssh2.h: LIBSSH2_CALLBACK_X11）。
pub(crate) const LIBSSH2_CALLBACK_X11: c_int = 4;

pub(crate) fn set_x11_callback(
    session: *mut raw::LIBSSH2_SESSION,
    callback: *mut c_void,
) -> *mut c_void {
    unsafe { libssh2_session_callback_set(session, LIBSSH2_CALLBACK_X11, callback) }
}

/// 直接用 libssh2 打开的 shell 通道。
pub(crate) struct RawChannel {
    channel: *mut raw::LIBSSH2_CHANNEL,
    session: *mut raw::LIBSSH2_SESSION,
    pending_resize: Option<(u16, u16)>,
}

// SAFETY: 通道只在创建它的线程或随后的单一 SSH I/O 线程中使用；
// 不跨线程共享，也不允许同时访问。
unsafe impl Send for RawChannel {}

impl RawChannel {
    /// 打开 channel 并请求 PTY。
    ///
    /// 这些请求在 SSH 会话仍为阻塞模式时发送（`set_blocking(false)` 只在
    /// 之后的 I/O 线程里调用），因此失败不会以 EAGAIN 形式返回。
    pub(crate) fn open(
        session: *mut raw::LIBSSH2_SESSION,
        cols: u16,
        rows: u16,
    ) -> Result<Self, String> {
        if session.is_null() {
            return Err("SSH 会话指针无效".to_string());
        }
        let channel = unsafe {
            raw::libssh2_channel_open_ex(
                session,
                b"session".as_ptr() as *const c_char,
                7,
                raw::LIBSSH2_CHANNEL_WINDOW_DEFAULT,
                raw::LIBSSH2_CHANNEL_PACKET_DEFAULT,
                std::ptr::null(),
                0,
            )
        };
        if channel.is_null() {
            return Err(last_error(session, "打开 SSH channel 失败"));
        }
        let mut raw_channel = Self {
            channel,
            session,
            pending_resize: None,
        };
        let term = CString::new("xterm-256color").expect("静态终端类型不含 NUL");
        let rc = unsafe {
            raw::libssh2_channel_request_pty_ex(
                channel,
                term.as_ptr(),
                term.as_bytes().len() as c_uint,
                std::ptr::null(),
                0,
                c_int::from(cols),
                c_int::from(rows),
                0,
                0,
            )
        };
        if rc != 0 {
            return Err(raw_channel.take_error("PTY 请求失败"));
        }
        Ok(raw_channel)
    }

    /// 在 shell/exec 之前发送 X11 转发请求。
    pub(crate) fn request_x11(&mut self, prepared: &super::Prepared) -> Result<(), String> {
        let rc = unsafe {
            libssh2_channel_x11_req_ex(
                self.channel,
                0,
                prepared.proto.as_ptr(),
                prepared.cookie.as_ptr(),
                prepared.display.screen as c_int,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(self.take_error("x11-req 被拒绝"))
        }
    }

    pub(crate) fn shell(&mut self) -> Result<(), String> {
        self.startup(b"shell", None)
    }

    pub(crate) fn exec(&mut self, command: &str) -> Result<(), String> {
        let message = CString::new(command).map_err(|_| "远端命令含 NUL".to_string())?;
        self.startup(b"exec", Some(message.as_bytes()))
    }

    fn startup(&mut self, request: &[u8], message: Option<&[u8]>) -> Result<(), String> {
        let request = CString::new(request).expect("静态请求名不含 NUL");
        let (message_ptr, message_len) = match message {
            Some(message) => (message.as_ptr() as *const c_char, message.len() as c_uint),
            None => (std::ptr::null(), 0),
        };
        let rc = unsafe {
            raw::libssh2_channel_process_startup(
                self.channel,
                request.as_ptr(),
                request.as_bytes().len() as c_uint,
                message_ptr,
                message_len,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(self.take_error("启动远端 shell 失败"))
        }
    }

    pub(crate) fn request_pty_size(&mut self, cols: u16, rows: u16) -> Result<(), String> {
        match self.try_resize(cols, rows) {
            Ok(()) => {
                self.pending_resize = None;
                Ok(())
            }
            Err(error) if error == EAGAIN_MARKER => {
                // 非阻塞会话偶发 EAGAIN：记录尺寸，下一轮循环重试。
                self.pending_resize = Some((cols, rows));
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// 每轮 I/O 循环调用：重试尚未完成的窗口尺寸调整。
    pub(crate) fn poll(&mut self) {
        let Some((cols, rows)) = self.pending_resize else {
            return;
        };
        match self.try_resize(cols, rows) {
            Ok(()) => self.pending_resize = None,
            Err(error) if error == EAGAIN_MARKER => {}
            Err(error) => {
                log::warn!("SSH resize failed: {error}");
                self.pending_resize = None;
            }
        }
    }

    fn try_resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let rc = unsafe {
            raw::libssh2_channel_request_pty_size_ex(
                self.channel,
                c_int::from(cols),
                c_int::from(rows),
                0,
                0,
            )
        };
        if rc == 0 {
            Ok(())
        } else if is_eagain(self.session, rc) {
            Err(EAGAIN_MARKER.to_string())
        } else {
            Err(last_error(self.session, "调整远端终端尺寸失败"))
        }
    }

    /// 接管远端主动打开的 X11 通道。
    ///
    /// # Safety
    /// `channel` 必须由同一个 libssh2 会话创建，且只能交给一个所有者；
    /// 之后只在该 SSH I/O 线程中使用。
    pub(crate) unsafe fn from_foreign(
        channel: *mut raw::LIBSSH2_CHANNEL,
        session: *mut raw::LIBSSH2_SESSION,
    ) -> Self {
        Self {
            channel,
            session,
            pending_resize: None,
        }
    }

    pub(crate) fn send_eof(&self) {
        if self.channel.is_null() {
            return;
        }
        unsafe {
            let _ = raw::libssh2_channel_send_eof(self.channel);
        }
    }

    pub(crate) fn eof(&self) -> bool {
        !self.channel.is_null() && unsafe { raw::libssh2_channel_eof(self.channel) != 0 }
    }

    pub(crate) fn close(&mut self) {
        if self.channel.is_null() {
            return;
        }
        unsafe {
            let _ = raw::libssh2_channel_send_eof(self.channel);
            let _ = raw::libssh2_channel_close(self.channel);
        }
    }

    /// 尝试关闭并释放通道。
    ///
    /// 非阻塞会话下 `close/free` 可能返回 EAGAIN（需要把 CLOSE 包写出去），
    /// 此时保留指针并返回 `false`，由调用方在下一轮 I/O 循环重试；成功后
    /// 指针置空，`Drop` 不会重复释放。
    pub(crate) fn try_release(&mut self) -> bool {
        if self.channel.is_null() {
            return true;
        }
        unsafe {
            let close_rc = raw::libssh2_channel_close(self.channel);
            if close_rc == raw::LIBSSH2_ERROR_EAGAIN {
                return false;
            }
            let free_rc = raw::libssh2_channel_free(self.channel);
            if free_rc == raw::LIBSSH2_ERROR_EAGAIN {
                return false;
            }
            if free_rc != 0 {
                // libssh2 在非 EAGAIN 错误下仍会释放结构体，只记录一次异常。
                log::warn!("[X11] libssh2_channel_free 返回 {free_rc}");
            }
        }
        self.channel = std::ptr::null_mut();
        true
    }

    fn take_error(&self, prefix: &str) -> String {
        last_error(self.session, prefix)
    }
}

impl Drop for RawChannel {
    fn drop(&mut self) {
        // Drop 中不能等待 socket 可写；EAGAIN 时指针随连接关闭一并失效。
        let _ = self.try_release();
    }
}

/// EAGAIN 用一个只在本模块内部比较的标记表示，避免把 libssh2 错误码
/// 暴露到调用方。
const EAGAIN_MARKER: &str = "__libssh2_eagain__";

fn is_eagain(_session: *mut raw::LIBSSH2_SESSION, rc: c_int) -> bool {
    rc == raw::LIBSSH2_ERROR_EAGAIN
}

impl Read for RawChannel {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let rc = unsafe {
            raw::libssh2_channel_read_ex(
                self.channel,
                0,
                buffer.as_mut_ptr() as *mut c_char,
                buffer.len(),
            )
        };
        if rc >= 0 {
            return Ok(rc as usize);
        }
        if is_eagain(self.session, rc as c_int) {
            Err(io::Error::new(io::ErrorKind::WouldBlock, "libssh2 EAGAIN"))
        } else {
            Err(last_io_error(self.session))
        }
    }
}

impl Write for RawChannel {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let rc = unsafe {
            raw::libssh2_channel_write_ex(
                self.channel,
                0,
                buffer.as_ptr() as *const c_char,
                buffer.len(),
            )
        };
        if rc > 0 {
            return Ok(rc as usize);
        }
        if rc == 0 || is_eagain(self.session, rc as c_int) {
            // 写返回 0 在非阻塞模式下等价于暂无窗口，不能当作 WriteZero。
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "libssh2 EAGAIN"));
        }
        Err(last_io_error(self.session))
    }

    fn flush(&mut self) -> io::Result<()> {
        // libssh2 没有显式的输出缓冲刷新接口。
        Ok(())
    }
}

fn last_error(session: *mut raw::LIBSSH2_SESSION, prefix: &str) -> String {
    let mut message: *mut c_char = std::ptr::null_mut();
    let mut length: c_int = 0;
    let code = unsafe { raw::libssh2_session_last_error(session, &mut message, &mut length, 0) };
    let text = if message.is_null() || length <= 0 {
        String::new()
    } else {
        let bytes =
            unsafe { std::slice::from_raw_parts(message as *const u8, length.max(0) as usize) };
        String::from_utf8_lossy(bytes).into_owned()
    };
    format!("{prefix}：libssh2({code}) {text}")
}

fn last_io_error(session: *mut raw::LIBSSH2_SESSION) -> io::Error {
    if is_eagain(session, unsafe { raw::libssh2_session_last_errno(session) }) {
        return io::Error::new(io::ErrorKind::WouldBlock, "libssh2 EAGAIN");
    }
    io::Error::other(last_error(session, "SSH 通道 I/O 失败"))
}

/// 供回调在无法入队时直接释放远端打开的 X11 通道。
///
/// 只调用 `libssh2_channel_free`：libssh2 的 packet.c 明确允许回调释放
/// 通道，但从包处理上下文发送 EOF/CLOSE 并不安全。
pub(crate) unsafe fn free_foreign_channel(channel: *mut raw::LIBSSH2_CHANNEL) {
    if channel.is_null() {
        return;
    }
    let _ = raw::libssh2_channel_free(channel);
}
