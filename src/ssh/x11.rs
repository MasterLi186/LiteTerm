//! SSH X11 转发（Linux）。
//!
//! 仅在连接属性里启用了 X11 转发时使用：通过 libssh2 直接发送 `x11-req`，
//! 并在现有 SSH I/O 线程（非阻塞事件循环）里多路复用远端打开的 X11 通道。
//! 任一步失败都只记录日志并跳过转发，不影响 shell 本身。

mod auth;
mod channel;
mod forward;

pub(crate) use auth::{prepare, Prepared};
pub(crate) use channel::RawChannel;
pub(crate) use forward::X11Forwarder;
