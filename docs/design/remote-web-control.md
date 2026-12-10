# 移动端远程接入与 Web 遥控台 — 需求评估与设计方案

> 状态：调研与方案定型
> 日期：2026-12-07
> 适用范围：LiteTerm Native（`src/api` 扩展与外置/内嵌轻量化远程控制页面）

---

## 1. 背景与核心需求

### 1.1 使用场景

- 工作电脑为 **Ubuntu**，日常在 LiteTerm（`guishell`）中开启多个标签页与分屏：
  - **本地 Shell 标签页**：运行 `agy`、`claude`、`grok` 等交互式 CLI AI Agent；
  - **SSH 标签页**：连接至多台远端服务器，并在服务器端同样运行多个 AI Agent。
- 离开工位时，希望通过 **Android 手机** 随时接入上述正在运行的会话：
  - 查看当前 LiteTerm 实例中**每一个标签页与分屏**的实时内容；
  - 继续互动、批准权限或下发接下来的任务；
  - 回到工位时，桌面 LiteTerm 窗口与手机端操作保持实时一致、无缝接力。

### 1.2 硬性约束

1. **网络约束**：必须在**国内手机移动流量（4G/5G）不翻墙**的前提下稳定直连。
2. **会话对象**：直接对接 Ubuntu 本机正在运行的 LiteTerm 实例及其所有标签页（同时覆盖本地 Shell 与已建立的 SSH 会话），不强迫改变桌面端多标签使用习惯。
3. **架构约束**：严格遵守 [Native-only 开发约束](../NATIVE_ONLY.md)。桌面端继续保持纯 Rust + `winit` + `wgpu` + `egui` 原生实现，不引入桌面 WebView、React 或 Tauri 构建链；远程 Web 遥控页仅作为消费 HTTP/WebSocket API 的轻量客户端界面存在。

---

## 2. 本地代码底座盘点

### 2.1 可直接复用的现有能力

当前仓库已具备非常契合该需求的底层基础设施：

1. **统一的终端输出分流管线**
   - 在 `src/app/runtime.rs` 与 `src/terminal/read_loop.rs` 中，无论是本地 PTY 还是 SSH 通道，所有可见输出字节流都通过 `visible_output` 回调统一分流给 `OutputSink`、录屏和日志。
   - **关键收益**：手机只需接入 Ubuntu 上的 LiteTerm，即可一并接管本地会话与所有远端服务器 SSH 会话，无需在手机端重复配置服务器私钥、跳板机或内网路由。
2. **现成的内置 HTTP API（`axum` + `tokio`）**
   - 位于 `src/api.rs`、`src/api/server.rs`、`src/app/api_ops.rs`、`src/api/output.rs`（详见 [HTTP API v1](../api/http-api.md)）。
   - 已实现：列出标签与分屏（`GET /api/v1/tabs`）、创建本地/SSH 标签、聚焦、写入文本与控制字符（`POST /api/v1/tabs/:id/write`）、基于 1 MiB 环形缓冲的增量读取（`GET /api/v1/tabs/:id/read`）、关闭标签、常量时间 Bearer Token 鉴权以及主线程超时安全桥接（`Bridge`）。
3. **服务端完整的终端状态机**
   - 每个 Pane 均在 `src/terminal.rs` 与 `src/terminal/state_view.rs` 中维护着 `alacritty_terminal::Term` 实时字符网格（含颜色、属性、宽字符、10000 行历史、光标与 Alt-Screen 状态），为中途接入提供屏幕快照奠定了基础。

### 2.2 当前代码到远程交互的缺口

| 缺口 | 现状说明 | 需要补齐的能力 |
|---|---|---|
| **网络与鉴权** | `src/api/server.rs` 强校验仅绑定 `127.0.0.1`、明文 HTTP、Token 每次启动随机生成写入本机文件。 | 保持默认 loopback 安全；增加可选的远程访问配置、持久化可撤销强密钥/登录态、以及抗爆破限流。 |
| **实时推送** | 仅支持 HTTP 轮询（`GET /read`），延迟高且不适合交互操作。 | 在 `axum` 上新增双向 WebSocket 接口，推送实时终端输出与标签列表变更，接收按键/文本写入。 |
| **TUI 中途接入** | 仅保留 1 MiB 原始字节 Ring；`claude / agy / grok` 长期运行覆盖掉清屏与模式序列后，中途接入只靠回放原始流容易花屏。 | 新增屏幕快照接口，直接从 `alacritty_terminal::Term` 导出当前屏幕网格状态或重排后的可读文本，先同步快照再衔接实时流。 |
| **多端尺寸冲突** | PTY 尺寸绑定桌面窗口（通常 140~200 列），手机竖屏仅约 45~60 列。 | 服务端默认不强制因手机接入而 resize 桌面 PTY；移动端提供双视图适配，并按需提供显式“适配手机宽度”开关。 |

---

## 3. 技术路线对比与选型论据

针对“开发原生 Android App 还是套用现有方案”，系统评估了以下 4 条路线：

| 路线 | 实现方式 | 能否直接操作 LiteTerm 各标签 | 国内流量不翻墙体验 | 开发与维护成本 | 结论 |
|---|---|---|---|---|---|
| **方案 1：现有远程桌面**（向日葵 / ToDesk / RustDesk） | 直接控制 Ubuntu 图形桌面 | 能（看整个桌面） | 稳、零开发 | 极低 | **不推荐为主力**。6 寸小屏操控桌面窗口、点小标签、拉滚动条、弹软键盘输中文发 Prompt 体验极差，且受锁屏/亮屏限制、耗流量。仅适合偶尔应急。 |
| **方案 2：现有手机 SSH App + 全员 tmux**（Termius / JuiceSSH / Termux） | 所有本地与远端会话改为手动跑在 `tmux` 里，手机 SSH 后逐个 `tmux attach` | **不能**直接映射 LiteTerm 标签（尤其是 LiteTerm SSH 标签在本机无对应 tmux） | 配合国内中转较稳 | 低（偏运维配置） | **不推荐**。强行割裂并改变桌面工作流，无法复用 LiteTerm 的多标签与已连 SSH 会话。 |
| **方案 3：全自研原生 Android App**（Kotlin/Flutter，或强行将 Rust `winit/wgpu/egui` 移植到 Android） | 独立开发原生移动客户端，或硬编译现有桌面 UI 到 Android | 能 | 需配国内中转 | **高（2~4 周+持续双端发版）** | **前期不推荐**。两端同步迭代成本高；国内安卓杀后台极其严格，自建保活/推送投入大；现有桌面代码强耦合 `rfd`、`arboard`、`serialport`、`x11_ime_reattach` 等桌面生态，移植 `egui` 移动端 IME 与触摸体验极差。 |
| **方案 4：LiteTerm 内置移动端 Web 遥控台（PWA）+ 国内中转穿透** | 扩展 LiteTerm 现有 `axum` 服务（WebSocket + 屏幕快照 + 轻量静态单页），配合国内中转暴露 HTTPS/WSS；手机浏览器“添加到主屏幕”全屏使用，后期按需套极简 Android WebView 壳 | **完美支持**（本机与 SSH 标签/分屏全覆盖） | **极稳、低延迟、省流量** | **低~中（约 3~7 天出 MVP）** | **最终选型（性价比最高）**。兼得 90%+ 定制 App 体验与极低维护成本。 |

### 3.1 选定方案的核心架构优势（本地与手机完全同构）

```text
[Ubuntu 本机浏览器调试] ──► http://127.0.0.1:19526/remote ──┐
                                                             ├──► LiteTerm (Rust + axum) ──► 本地 PTY / 远端 SSH 标签页
[手机 4G/5G 不翻墙] ──(HTTPS/WSS, 443)──► 国内中转(frp+TLS) ─┘
```

1. **本地即可直接用浏览器操控 LiteTerm 标签页**：无需先搭 Android 编译环境、无需反复打包安装 APK、甚至无需先配中转，在 Ubuntu 本机浏览器（F12 切换手机视口）就能完整开发与验证所有交互。
2. **桌机与手机实时同屏接力**：两端共享同一个 PTY / SSH 通道，手机上给 Agent 发送指令后，桌面端实时可见最新输出，无缝接续。
3. **中转层无状态、零业务代码**：国内中转机仅做 TLS 终结与流量转发，LiteTerm 进程本身仍可只监听 `127.0.0.1`，不向局域网或公网裸露端口。
4. **天然全平台兼容且不污染原生架构**：同时支持 Android、iOS、iPad 及任意电脑浏览器；桌面端功能更新后手机刷新即生效，无需双端发版。前端使用轻量静态资源（如原生 JS + `xterm.js`），不引入重型前端工具链，不违背桌面 Native-only 原则。

---

## 4. 国内手机流量不翻墙网络方案评估

### 4.1 避坑说明

- **官方 Tailscale**：控制面与官方 DERP 中继节点均在海外。国内移动流量（运营商 CGNAT / 对称 NAT）在不翻墙情况下经常出现登录/握手超时、打洞失败退回海外 DERP 导致 300~800ms 高延迟甚至断流，**不适合作为国内不翻墙主力通道**（除非自建国内 DERP/Headscale）。
- **Cloudflare Tunnel**：国内三大运营商移动流量直连 CF 节点波动大、丢包率不稳定，不适合作为交互式终端长连接通道。

### 4.2 推荐中转方案

1. **首选：低配国内云服务器 + `frp` + Nginx/Caddy（HTTPS/WSS）**
   - **成本与性能**：终端文本流带宽极低（几 KB/s），最便宜的国内轻量云（几十元/年，或复用已有国内服务器）即可获得 20~50ms 低延迟直连。
   - **穿透能力**：Ubuntu 本机运行 `frpc` 主动发起出向长连接到国内服务器 `frps`，只要工作电脑能正常上网即可穿透公司/家庭 NAT 与入站防火墙。
   - **传输安全**：中转机通过 443 端口提供标准 HTTPS/WSS 加密，防止运营商链路窃听或中间人篡改。
2. **备选（不维护中转服务器时）**：
   - 开源国产组网工具 **EasyTier**（Rust 实现，支持国内中继与 Android 端）；
   - 或商业国内穿透服务（如花生壳、cpolar 等，开箱即用但可控性与隐私性弱于自建 `frp`）。

---

## 5. 核心难点与关键设计要点

### 5.1 桌面与手机屏幕列宽冲突

- **问题**：桌面端运行 `claude / agy / grok` 通常为 140~200 列；若手机一接入就强制 `resize` PTY 到 50 列，桌面 TUI 会瞬间错位挤坏。
- **方案**：
  - 默认**不抢占桌面 PTY 尺寸**；
  - 移动端提供**双视图一键切换**：
    1. **完整终端镜像视图**（基于 `xterm.js`）：保持电脑列宽，支持双指缩放、拖拽平移与横屏浏览，完整保留颜色、边框与复杂 TUI；
    2. **竖屏简洁阅读视图**：后端直接从 `alacritty_terminal::Term` 网格提取当前屏与近期滚动历史的可读纯文本，按手机屏幕宽度自动重排换行，方便竖屏单手阅读 Agent 回复与 diff 摘要；
  - 仅在用户显式点击“接管尺寸（适配手机宽度）”时，才允许向 PTY 发送移动端 `resize`。

### 5.2 TUI 中途接入与弱网断线重连

- **问题**：手机锁屏、切微信或进电梯时 WebSocket 必然断开；仅靠原始字节流重放容易在 TUI 下出现状态错位或花屏。
- **方案**：
  - 接入新标签页或断线重连成功时，前端先请求**屏幕快照接口**获取当前 `Term` 网格/初始化状态，再从对应游标无缝衔接 WebSocket 实时增量流；
  - 前端监听 `visibilitychange` / `online` / WebSocket `onclose`，回到前台自动静默重连并重新校准当前标签状态。

### 5.3 面向 AI Agent 的移动端输入交互

- **问题**：直接向终端逐字节输入在手机上极不友好（中文输入法组合态、语音转文字与终端流式按键冲突），且 Agent 高频需要审批和控制键。
- **方案**：
  - 页面底部提供**聊天式多行输入框**：原生兼容安卓中文输入法、粘贴与语音输入，编辑完成后点击发送自动写入终端并附带回车（可选仅写入不回车）；
  - 输入框上方常驻**高频快捷键栏**：`Esc`、`Tab`、`Shift+Tab`、`Ctrl+C`、`↑`、`↓`、`←`、`→`、`Enter`、以及可定制的 `y` / `n` 快捷确认键。

### 5.4 安全边界与鉴权加固

远程开放控制权等同于暴露本机 Shell 与全部已登录 SSH 会话，必须满足以下底线：

1. **默认关闭远程能力**：本地 HTTP API 仍仅监听 `127.0.0.1`，且远程 Web 遥控页/持久化密钥需用户在设置中显式开启。
2. **强制传输加密**：公网中转必须强制 HTTPS/WSS，禁止明文 HTTP 穿透公网。
3. **持久化可撤销凭证 + 防爆破**：
   - 不直接复用重启即变的本地临时 `native-api-token` 作为远程登录口令，而是提供独立生成的持久化高强度密钥（支持在桌面端一键重置/吊销，并可生成配对二维码）；
   - 登录校验通过后下发 `HttpOnly + Secure + SameSite=Strict` Session Cookie 或采用 Header 鉴权，**严禁将密钥长期拼在 URL Query 中**（防止泄露到反向代理日志与浏览器历史）；
   - 认证失败叠加速率限制与锁定策略。

### 5.5 会话生命周期与异步通知（可选扩展）

- **会话存活**：
  - LiteTerm 运行期间（含 Ubuntu 锁屏）会话均正常存活，但关闭桌面 LiteTerm 窗口会导致内部会话结束；远端服务器上的 Agent 建议运行在远端 `tmux` 中，防止网络闪断导致远端进程退出。
  - 若未来有“关闭桌面 GUI 但会话持续后台运行”的强需求，再演进为独立后台守护进程（`litetermd`）架构，初期不做过度设计。
- **任务完成/等待确认提醒**：
  - 为规避国内安卓手机严格杀后台导致的自建长连接推送不可靠问题，优先采用**复用现有通知通道**：当 LiteTerm 检测到某 Pane 输出静默 N 秒、收到终端 Bell / OSC 通知或匹配到交互确认提示时，触发外部 Webhook（钉钉 / 飞书 / 企业微信 / 微信推送等，走厂商系统级推送通道），通知中附带直达对应标签页的链接。

---

## 6. 分阶段落地规划

### 阶段一：本地与内网闭环（已完成）

- **后端（LiteTerm `src/api`）**：
  - 已实现 `GET /api/v1/tabs/:id/snapshot`（基于 `alacritty_terminal::Term` 导出真实 `cols × rows`、ANSI 颜色/样式与纯文本快照）；
  - 已实现 `GET /api/v1/tabs/:id/ws` 双向 WebSocket 实时流（快照首帧、跨包 UTF-8 缓冲、桌面 `resize` 实时同步、25s 心跳与弱网背压快照自愈）；
  - 已支持多实例端口顺延（`19526..=19535` + `LITETERM_API_PORT`）与 `~/.config/guishell/native-api-instances/<pid>.json` 独立发现文件。
- **代理与前端（`scripts/intranet-remote/`）**：
  - 口令鉴权 + HttpOnly/SameSite=Strict Cookie + 反代 IP 限流 + 多实例扫描与下拉切换 + 已保存 SSH 书签一键打开；
  - `xterm.js` 终端视图（真实列宽对齐、移动端四向丝滑触摸滚动与惯性、虚拟按键不收起软键盘、方向键长按连发 + `Home`/`End`）；
  - **底部聊天式 Prompt 输入框**（多行自动增高、兼容中文/语音输入、自动识别 `bracketed_paste` 发送与仅填入）；
  - **竖屏纯文本阅读模式**（自动换行、自由长按选词复制、一键复制全文、实时跟随）；
  - **PWA Manifest 与图标资源**（`/manifest.webmanifest`、`/icon-256.png`、`/icon-512.png`）。

### 阶段二：免云服务器公网 HTTPS 穿透与安全加固（已完成核心能力）

- **安全认证体系**（`scripts/intranet-remote/auth.py` + `serve.py`）：
  - 支持持久化强口令（`~/.config/guishell/remote-auth.json`，`0600` 权限，PBKDF2-HMAC-SHA256 加盐 20 万次哈希）与可选 **RFC 6238 TOTP 6 位动态验证码（2FA，带防重放）**；
  - 阶梯防爆破限流（单 IP 5 次锁 60 秒 / 10 次锁 15 分钟 + 全局熔断）、全站安全头（CSP / `X-Frame-Options: DENY` / `nosniff`）、WebSocket `Origin` 校验（防 CSWSH）；
  - 网页端新增 **2FA 动态验证码输入、口令明文显示切换、在线设备数、退出登录与一键踢出全部设备**。
- **公网穿透启动器**（`scripts/intranet-remote/public_tunnel.py`）：
  - 支持 `--provider cpolar`（默认国内节点 `cn_top`，仅在 `127.0.0.1` 启动 `serve.py --public` 并自动抓取打印公网 `https://` 网址与二维码）及 `--provider custom`（兼容 SakuraFrp / OpenFrp / `frpc`）；
  - **使用流程（无需申请云服务器）**：
    1. 初始化持久化强口令与 2FA：`python3 scripts/intranet-remote/serve.py --init-auth`
    2. 安装并绑定穿透客户端（如 `cpolar authtoken <TOKEN>`）
    3. 一键启动公网 HTTPS 隧道：`python3 scripts/intranet-remote/public_tunnel.py --provider cpolar`
    4. 手机 4G/5G Chrome 直接打开打印的 `https://...` 网址登录，并点击菜单「安装应用 / 添加到主屏幕」获得全屏独立 App 体验。

### 阶段三：面向 Agent 的深度体验增强（按需迭代）

- 接入**空闲/等待确认 Webhook 提醒**（钉钉/飞书/微信）；
- 远程配置固定持久化强口令（替代每次启动 `serve.py` 环境变量传入或随机生成）；
- 若实际使用中需要原生系统能力（拦截物理返回键、生物识别锁、自定义状态栏），再基于现有页面封装一层极简 **Kotlin WebView APK 壳**。


---

## 阶段三：Rust 原生内置远程模块 + 多租户自建公网中转 (`liteterm-relay`)

为让 `.deb` / Release 安装包用户完全脱离 Python 脚本与第三方穿透账号（如 cpolar 免费版的随机域名、限流与高 CPU 占用），已实现 Rust 原生内置架构与独立多租户中转服务：

### 1. 架构总览

```text
手机浏览器 (4G/5G，免翻墙、免装 App)
        │ HTTPS / WSS  https://relay.your-domain.com/d/<12位设备ID>/
        ▼
┌────────────────────────────────────────────────────────┐
│ 自建国内轻量云服务器 (2C2G 即可，单二进制 + Caddy TLS)     │
│  liteterm-relay (src/bin/liteterm_relay.rs)            │
│  - 仅做路径路由与流量限速，不存用户口令与会话 Cookie        │
│  - Ed25519 挑战-签名验权，杜绝设备 ID 抢占/伪造           │
│  - 严格 LiteTerm 路径白名单，防通用网站代理滥用            │
│  - 多用户完全隔离：各自独立 /d/<device_id>/ 与独立端口/会话 │
└───────────────────────────▲────────────────────────────┘
                            │ 单条出站 WSS 长连接 (多路复用 HTTP + 多路终端 WS)
┌───────────────────────────┴────────────────────────────┐
│ 用户本机 LiteTerm Native (单二进制，零 Python 依赖)       │
│  src/remote/                                           │
│  - assets.rs：编译期 include_bytes! 内嵌前端与图标资源     │
│  - auth.rs：Ed25519 设备身份 + PBKDF2-SHA256 + RFC6238  │
│             TOTP 2FA + 阶梯限流 + 独立 SessionStore     │
│  - server.rs：原生 Axum Web/WS 服务，直连 api::Bridge    │
│  - relay_client.rs：自动重连中转，内存 oneshot 执行请求   │
│  设置 → 远程控制（原生 egui 界面）：一键开关/配中转/管安全 │
└────────────────────────────────────────────────────────┘
```

### 2. 安全与多租户隔离设计

1. **免注册永久固定地址**：每个 LiteTerm 实例首次启动自动在 `~/.config/guishell/remote-device.key`（`0600`）生成 Ed25519 密钥对，派生固定 12 位十六进制设备 ID，对应永久公网入口 `https://<origin>/d/<device_id>/`。
2. **防冒名劫持**：设备连接 `/relay/connect` 时必须使用 Ed25519 私钥对服务端下发的随机 32 字节 Challenge 签名；中转验证 `SHA256(pubkey)[0..6] == device_id` 且签名通过后才允许注册。
3. **零口令上云 & 跨租户 Cookie 隔离**：强口令（PBKDF2-SHA256）和 2FA 密钥仅保存在用户本机 `~/.config/guishell/remote-auth.json`（`0600`），且登录 Cookie 严格限定 `Path=/d/<device_id>/`、`HttpOnly`、`SameSite=Strict`、`Secure`。不同用户之间的 Cookie 无法互通。
4. **防公网滥用（针对个人轻量云备案服务器）**：
   - 中转层强制校验 `is_allowed_remote_path()` 白名单，拒绝任何非 LiteTerm 远程协议路径（返回 `403`）；
   - 支持 `--rate-limit-kbps`（默认单设备 1024 KiB/s）、`--max-devices`（默认 256）、`--max-ws-per-device`（默认 8）、`--block-device` 黑名单及可选 `--token` 社区邀请码。

### 3. 云服务器部署指南（国内轻量云 + Caddy 自动 HTTPS）

#### 3.1 编译 / 打包服务端发布包

```bash
# 仅构建中转服务端发布包（生成 dist/installers/LiteTerm-Relay_<版本>_linux_<架构>.tar.gz）
./build.sh relay

# 默认无参数构建全部（桌面端 .deb + 公网中转服务端 .tar.gz）
./build.sh
```

> 每次打 `v*` 标签发版时，GitHub Releases 也会自动附带 `LiteTerm-Relay_<版本>_linux_amd64.tar.gz`（内含 `liteterm-relay` 二进制、`liteterm-relay.service`、`Caddyfile.example` 与部署说明 `README.md`）。

#### 3.2 启动参数说明

```bash
./liteterm-relay \
  --listen 127.0.0.1:19530 \
  --public-origin https://relay.your-domain.com \
  --max-devices 256 \
  --max-ws-per-device 8 \
  --rate-limit-kbps 1024
  # 可选：若仅限小圈子/团队使用，可增加 --token <自定义邀请码>
  # 留空则完全免注册开放给所有安装 .deb 包的用户
```

#### 3.3 systemd 守护进程示例 (`/etc/systemd/system/liteterm-relay.service`)

```ini
[Unit]
Description=LiteTerm Multi-Tenant Remote Relay
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=liteterm
ExecStart=/usr/local/bin/liteterm-relay \
  --listen 127.0.0.1:19530 \
  --public-origin https://relay.your-domain.com \
  --max-devices 256 \
  --rate-limit-kbps 1024
Restart=always
RestartSec=3
LimitNOFILE=65535

[Install]
WantedBy=multi-user.target
```

#### 3.4 Caddy 自动 HTTPS 反向代理 (`/etc/caddy/Caddyfile`)

```caddy
relay.your-domain.com {
    reverse_proxy 127.0.0.1:19530 {
        flush_interval -1
    }
}
```

#### 3.5 客户端使用（普通 `.deb` 用户零命令行操作）

1. 打开 LiteTerm → 右上角齿轮 **「设置」→「远程控制」**；
2. 在 **「安全与认证」** 设置 ≥10 位强口令，推荐同时点击 **「启用 2FA 动态口令」** 录入手机认证器并测试验证；
3. 在 **「网络与公网中转」** 开启 **「启用远程 Web 控制台」** 与 **「启用自建公网中转」**，填入 `https://relay.your-domain.com`（若服务端设置了 `--token` 则一并填写），点击右上角 **「保存设置」**；
4. 顶部卡片立即显示绿色 **「已连接公网中转」** 与永久固定公网地址 `https://relay.your-domain.com/d/<设备ID>/`，点击 **「复制」** 发送到手机浏览器即可收藏或添加到主屏幕（PWA）。
