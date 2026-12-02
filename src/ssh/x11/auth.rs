//! 本机 X 环境探测与 xauth cookie 获取。
//!
//! 与 OpenSSH 的行为对齐：
//! - 信任模式（ssh -Y）：用 `xauth list` 读取本机真实 cookie，直接用于转发；
//! - 不可信模式（ssh -X）：用 `xauth generate ... untrusted timeout` 生成
//!   SECURITY 不可信 cookie，`-f` 指向临时文件只用于读写该条目；
//!   `generate` 连接本机 X server 时仍按 `XAUTHORITY` 认证（与 OpenSSH 相同）。

use std::ffi::OsString;
use std::io::Read;
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const XAUTH_TIMEOUT: Duration = Duration::from_secs(5);
/// 不可信 cookie 的空闲有效期（秒）。与 OpenSSH 默认 ForwardX11Timeout 一致。
const UNTRUSTED_TIMEOUT_SECS: u32 = 1200;
const PROTOCOL: &str = "MIT-MAGIC-COOKIE-1";

/// 通过探测、可用于 x11-req 的转发参数。
pub(crate) struct Prepared {
    pub(crate) display: Display,
    pub(crate) proto: std::ffi::CString,
    pub(crate) cookie: std::ffi::CString,
}

#[derive(Clone, Debug)]
pub(crate) struct Display {
    /// 空字符串表示本机 Unix socket；其余为 TCP 主机名。
    pub(crate) host: String,
    pub(crate) number: u32,
    pub(crate) screen: u32,
    pub(crate) raw: String,
}

pub(crate) enum Endpoint {
    Unix(PathBuf),
    Tcp(String, u16),
}

impl Display {
    pub(crate) fn endpoint(&self) -> Endpoint {
        if self.host.is_empty() {
            Endpoint::Unix(PathBuf::from(format!("/tmp/.X11-unix/X{}", self.number)))
        } else {
            Endpoint::Tcp(self.host.clone(), 6000 + self.number as u16)
        }
    }
}

/// 探测本机 DISPLAY 并取得 cookie；失败时返回给用户可读的原因。
pub(crate) fn prepare(trusted: bool) -> Result<Prepared, String> {
    let raw = std::env::var("DISPLAY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "DISPLAY 未设置".to_string())?;
    let display = parse_display(&raw)?;
    probe(&display)?;
    let cookie = if trusted {
        trusted_cookie(&display)?
    } else {
        untrusted_cookie(&display)?
    };
    Ok(Prepared {
        display,
        proto: std::ffi::CString::new(PROTOCOL).map_err(|_| "X11 协议名无效".to_string())?,
        cookie: std::ffi::CString::new(cookie).map_err(|_| "X11 cookie 含非法字符".to_string())?,
    })
}

/// 解析 `:N`、`:N.S`、`unix:N`、`host:N.S` 等 DISPLAY 形式。
pub(crate) fn parse_display(raw: &str) -> Result<Display, String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('-') {
        return Err(format!("DISPLAY 无效：{raw:?}"));
    }
    if raw
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(format!("DISPLAY 含空白或控制字符：{raw:?}"));
    }
    let (host, rest) = raw
        .rsplit_once(':')
        .ok_or_else(|| format!("DISPLAY 缺少 ':'：{raw}"))?;
    let (number, screen) = match rest.split_once('.') {
        Some((number, screen)) => (number, screen),
        None => (rest, "0"),
    };
    let number: u32 = number
        .parse()
        .map_err(|_| format!("DISPLAY 的显示号无效：{raw}"))?;
    let screen: u32 = screen
        .parse()
        .map_err(|_| format!("DISPLAY 的屏幕号无效：{raw}"))?;
    // 与 Xlib 一致：`:N` / `unix:N` 走本机 Unix socket，其余主机走 TCP。
    let host = if host == "unix" {
        String::new()
    } else {
        host.to_string()
    };
    if !host.is_empty() && 6000 + number > u32::from(u16::MAX) {
        return Err(format!("DISPLAY 端口超出范围：{raw}"));
    }
    Ok(Display {
        host,
        number,
        screen,
        raw: raw.to_string(),
    })
}

fn probe(display: &Display) -> Result<(), String> {
    match display.endpoint() {
        Endpoint::Unix(path) => UnixStream::connect(&path)
            .map(|_| ())
            .map_err(|error| format!("无法连接 X server {}：{error}", path.display())),
        Endpoint::Tcp(host, port) => {
            let addresses = (host.as_str(), port)
                .to_socket_addrs()
                .map_err(|error| format!("X server 地址解析失败：{error}"))?;
            for address in addresses {
                if TcpStream::connect_timeout(&address, Duration::from_millis(600)).is_ok() {
                    return Ok(());
                }
            }
            Err(format!("无法连接 X server {host}:{port}"))
        }
    }
}

fn trusted_cookie(display: &Display) -> Result<String, String> {
    let output = run_xauth(&["list".into(), display.raw.clone().into()])?;
    if !output.status.success() {
        return Err(format!("xauth list 失败：{}", stderr_tail(&output.stderr)));
    }
    parse_cookie(&output.stdout)
        .ok_or_else(|| format!("xauth 未返回 {PROTOCOL} cookie（DISPLAY={}）", display.raw))
}

fn untrusted_cookie(display: &Display) -> Result<String, String> {
    let dir = tempfile::Builder::new()
        .prefix("liteterm-x11-")
        .tempdir()
        .map_err(|error| format!("创建 xauth 临时目录失败：{error}"))?;
    let file = dir.path().join("xauthfile");
    let generated = run_xauth(&[
        "-f".into(),
        file.clone().into_os_string(),
        "generate".into(),
        display.raw.clone().into(),
        PROTOCOL.into(),
        "untrusted".into(),
        "timeout".into(),
        UNTRUSTED_TIMEOUT_SECS.to_string().into(),
    ])?;
    if !generated.status.success() {
        return Err(format!(
            "xauth generate 失败（本机 X server 可能不支持 SECURITY 扩展，可尝试信任模式）：{}",
            stderr_tail(&generated.stderr)
        ));
    }
    let listed = run_xauth(&[
        "-f".into(),
        file.into_os_string(),
        "list".into(),
        display.raw.clone().into(),
    ])?;
    if !listed.status.success() {
        return Err(format!(
            "xauth 读取生成的 cookie 失败：{}",
            stderr_tail(&listed.stderr)
        ));
    }
    parse_cookie(&listed.stdout).ok_or_else(|| "xauth generate 未返回可用的 cookie".to_string())
}

/// 从 `xauth list` 输出中取第一个 `MIT-MAGIC-COOKIE-1` 的 32 位 hex。
///
/// 与 OpenSSH 一致：`xauth list` 只取首条匹配项；同一 display 存在多条
/// 记录时遵循授权文件顺序。
fn parse_cookie(stdout: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stdout);
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(_display), Some(protocol), Some(hex)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if protocol == PROTOCOL
            && hex.len() == 32
            && hex.chars().all(|character| character.is_ascii_hexdigit())
        {
            return Some(hex.to_ascii_lowercase());
        }
    }
    None
}

struct XauthOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// 运行 xauth 并施加超时：X server 无响应时不能让连接一直卡住。
fn run_xauth(args: &[OsString]) -> Result<XauthOutput, String> {
    let mut child = Command::new("xauth")
        .args(args.iter().map(OsString::as_os_str))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法启动 xauth：{error}"))?;
    wait_with_timeout(&mut child, XAUTH_TIMEOUT)?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_end(&mut stdout)
            .map_err(|error| format!("读取 xauth 输出失败：{error}"))?;
    }
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_end(&mut stderr)
            .map_err(|error| format!("读取 xauth 错误输出失败：{error}"))?;
    }
    let status = child
        .wait()
        .map_err(|error| format!("等待 xauth 退出失败：{error}"))?;
    Ok(XauthOutput {
        status,
        stdout,
        stderr,
    })
}

fn wait_with_timeout(child: &mut Child, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("xauth 执行超时".to_string());
            }
            Err(error) => return Err(format!("等待 xauth 失败：{error}")),
        }
    }
}

fn stderr_tail(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    if text.is_empty() {
        "无错误输出".to_string()
    } else {
        text.chars().take(200).collect()
    }
}
