//! 交互 shell 通道：普通连接沿用 ssh2，启用 X11 转发时使用 raw libssh2。

use std::io::{Read, Write};

/// 交互 shell 通道。
pub(super) enum ShellChannel {
    Ssh2(ssh2::Channel),
    #[cfg(target_os = "linux")]
    Raw(super::x11::RawChannel),
}

impl ShellChannel {
    pub(super) fn exec(&mut self, command: &str) -> Result<(), String> {
        match self {
            Self::Ssh2(channel) => channel
                .exec(command)
                .map_err(|error| format!("启动远端 Bash 集成失败: {error}")),
            #[cfg(target_os = "linux")]
            Self::Raw(channel) => channel.exec(command),
        }
    }

    pub(super) fn shell(&mut self) -> Result<(), String> {
        match self {
            Self::Ssh2(channel) => channel
                .shell()
                .map_err(|error| format!("Shell 请求失败: {error}")),
            #[cfg(target_os = "linux")]
            Self::Raw(channel) => channel.shell(),
        }
    }

    pub(super) fn request_pty_size(&mut self, cols: u32, rows: u32) -> std::io::Result<()> {
        match self {
            Self::Ssh2(channel) => channel
                .request_pty_size(cols, rows, None, None)
                .map_err(std::io::Error::from),
            #[cfg(target_os = "linux")]
            Self::Raw(channel) => channel
                .request_pty_size(
                    u16::try_from(cols).unwrap_or(u16::MAX),
                    u16::try_from(rows).unwrap_or(u16::MAX),
                )
                .map_err(std::io::Error::other),
        }
    }

    pub(super) fn eof(&self) -> bool {
        match self {
            Self::Ssh2(channel) => channel.eof(),
            #[cfg(target_os = "linux")]
            Self::Raw(channel) => channel.eof(),
        }
    }

    pub(super) fn close(&mut self) {
        match self {
            Self::Ssh2(channel) => {
                let _ = channel.close();
            }
            #[cfg(target_os = "linux")]
            Self::Raw(channel) => channel.close(),
        }
    }

    pub(super) fn poll(&mut self) {
        #[cfg(target_os = "linux")]
        if let Self::Raw(channel) = self {
            channel.poll();
        }
    }
}

impl Read for ShellChannel {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Ssh2(channel) => channel.read(buffer),
            #[cfg(target_os = "linux")]
            Self::Raw(channel) => channel.read(buffer),
        }
    }
}

impl Write for ShellChannel {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Ssh2(channel) => channel.write(buffer),
            #[cfg(target_os = "linux")]
            Self::Raw(channel) => channel.write(buffer),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Ssh2(channel) => channel.flush(),
            #[cfg(target_os = "linux")]
            Self::Raw(channel) => channel.flush(),
        }
    }
}
