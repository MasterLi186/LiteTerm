# LiteTerm

轻量级跨平台 SSH / 串口终端客户端，使用 Rust + winit + wgpu + egui 原生实现，无 WebView。

LiteTerm 是本仓库唯一的活跃实现。历史上的 React/Tauri/GTK 版本已移除，仅保留在 `legacy-tauri` 分支和旧 tag 中。

## 功能

- **终端**：本地 Shell、SSH、串口；分屏、搜索、主题、字体与字号设置
- **SSH**：密码 / 密钥登录，连接书签与分组，自动重连
- **SFTP**：本地 + 远程双栏文件管理，上传、下载、拖拽
- **串口**：USB VID/PID、厂商、硬件 SN、USB 路径与速率展示，ADB 设备关联，按硬件身份重连
- **系统监控**：本地 / 远程 CPU、内存、交换、进程、网络、磁盘
- **进程与网络**：进程列表与详情、终止进程、端口与网络详情
- **效率**：命令补全、历史、收藏、快捷命令、批量命令、本地端口转发
- **传输**：ZMODEM 上传 / 下载（本地与直连 SSH）
- **远程 Web 控制与公网中转**：内置免装 App 的手机/浏览器远程控制台（WebSocket 实时推送、自适应内容高度、虚拟控制键与常用符号快捷栏、竖屏阅读模式、PWA、PBKDF2 强口令 + 可选 TOTP 2FA），支持局域网直连或配合自建 `liteterm-relay` 多租户中转实现公网固定地址接入
- **其他**：终端录屏与回放、191 套配色主题、中英文界面、HTTP API

## 下载

从 [GitHub Releases](https://github.com/MasterLi186/LiteTerm/releases/latest) 下载最新版本：

| 平台 / 组件 | 安装包 |
|---|---|
| Linux x86_64（桌面客户端） | `.deb` |
| Windows x86_64（桌面客户端） | NSIS `.exe` |
| macOS Intel（桌面客户端） | `.dmg` |
| macOS Apple Silicon（桌面客户端） | `.dmg` |
| Linux x86_64（自建公网中转服务端） | `LiteTerm-Relay_*_linux_amd64.tar.gz`（musl 全静态二进制 + 一键部署脚本） |

### 自建公网中转快速部署（可选）

如果希望用手机流量在公网随时访问桌面 LiteTerm，可在任意 Linux 云服务器下载 Release 中的 `LiteTerm-Relay_<版本>_linux_amd64.tar.gz`，解压后运行内置向导即可（支持 4 MB 极简 Docker 容器与宿主机 systemd 裸机两种模式，零外网基础镜像拉取）：

```bash
tar -xzf LiteTerm-Relay_<版本>_linux_amd64.tar.gz
cd LiteTerm-Relay_<版本>_linux_amd64
sudo ./deploy.sh
```

完整字段说明、Nginx/Caddy HTTPS 反代示例与桌面端接入步骤见 [Relay 部署手册](packaging/relay/README.md)。

## 构建

要求 Rust stable。Linux 还需要系统依赖：

```bash
sudo apt install pkg-config libudev-dev libssl-dev
```

```bash
git clone https://github.com/MasterLi186/LiteTerm.git
cd LiteTerm

# debug 构建
cargo build --locked --bin liteterm-native

# 启动（二进制缺失或过期时自动构建）
./run-native.sh
```

### Release 打包

```bash
./build.sh          # 默认构建全部：桌面端 .deb + 公网中转服务端 .tar.gz
./build.sh desktop  # 仅构建桌面端 Debian 安装包
./build.sh relay    # 仅构建公网中转服务端（musl 全静态二进制 + 一键部署包）
./build.sh ci       # 执行等价 GitHub Actions CI 的本地全链路校验与打包
```

产物位于 `dist/installers/`：
- `LiteTerm_<版本>_<架构>.deb`
- `LiteTerm-Relay_<版本>_linux_<架构>.tar.gz`

## 配置

配置目录：`~/.config/guishell/`

| 文件 | 内容 |
|---|---|
| `native-settings.toml` | 字体、主题、侧边栏、传输、SSH keepalive、ZMODEM、远程控制、快捷键 |
| `connections.toml` | SSH 连接书签与分组 |
| `credentials.enc` | AES-256-GCM 加密密码文件 |
| `native-session.toml` | 标签页会话（本地 / SSH / 串口） |
| `native-api-token` / `native-api-port` | HTTP API 发现文件 |
| `remote-auth.json` | 远程 Web 控制台 PBKDF2 口令哈希与可选 TOTP 2FA 配置 |
| `remote-device.key` | 远程公网中转 Ed25519 设备身份私钥（派生固定 12 位设备 ID） |

## 架构

- 主线程独占 winit 事件循环和全部 UI 状态；后台线程通过 `EventLoopProxy<UserEvent>` 回传事件，并使用 generation / session 标识丢弃陈旧事件。
- 终端基于 `alacritty_terminal` + `vte`，由自研 wgpu 渲染器绘制：`cosmic-text` 做字形布局，字形图集 + instanced quad 渲染终端单元。
- egui 负责标签栏、侧边栏、对话框、文件管理器和设置界面。
- SSH 每个子系统使用独立连接线程（`ssh2::Session` 非 `Send`）；远程监控按 `user@host:port` 共享连接。
- HTTP API 通过 axum 仅监听 IPv4 loopback，请求转发到主线程执行。
- 远程 Web 控制台（`src/remote/`）内置在桌面端中，内嵌移动端适配前端并通过 WebSocket/HTTP 代理本机终端；公网场景下通过独立无状态中转服务（`crates/liteterm-relay/`）以 Ed25519 挑战签名建立反向出站隧道，认证与会话完全留在用户本机。

## 文档

- [远程 Web 控制与自建公网中转设计](docs/design/remote-web-control.md)
- [公网中转服务端部署手册](packaging/relay/README.md)
- [HTTP API v1](docs/api/http-api.md)
- [开发约束](docs/NATIVE_ONLY.md)
- [开发策略](AGENTS.md)
- [待办与技术债](TODO.md)

## 发布

推送 `v*` tag 会触发 GitHub Actions 在 Linux、Windows、macOS Intel 和 macOS Apple Silicon 上构建桌面安装包以及 Linux `LiteTerm-Relay` 静态中转包并生成 Release。版本号由发布流程同步到 `Cargo.toml` 与 `Cargo.lock`。旧的 `native-v*` 标签仅作为历史版本保留。
