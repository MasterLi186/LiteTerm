# LiteTerm 多租户公网中转服务端 (liteterm-relay) 部署手册

`liteterm-relay` 是面向 LiteTerm Native 的轻量级多租户公网中转服务：
- **零账号注册**：每台 LiteTerm 桌面端本地自动生成 Ed25519 密钥对，派生永久固定的 12 位设备 ID。
- **完全隔离**：每位用户拥有独立固定公网网址 `https://<你的域名>/d/<设备ID>/`，登录口令与 2FA 密钥只保存在用户本机，不上传中转服务器。
- **极简零依赖**：`musl` 全静态单二进制（约 4 MB），兼容 Ubuntu / Debian / CentOS 7+ / Rocky 等所有 Linux x86_64 发行版；Docker 模式基于 `FROM scratch`，**无需拉取任何外网基础镜像**，国内云服务器秒级启动。

---

## 30 秒傻瓜式一键部署（推荐）

把从 GitHub Releases 下载的 `LiteTerm-Relay_<版本>_linux_amd64.tar.gz` 上传到你的 Linux 云服务器后，只需执行：

```bash
tar -xzf LiteTerm-Relay_<版本>_linux_amd64.tar.gz
cd LiteTerm-Relay_<版本>_linux_amd64
sudo ./deploy.sh
```

脚本会自动检测服务器环境（优先推荐 Docker 极简容器，无 Docker 时自动切换宿主机 systemd 裸机安装），引导填写参数、启动服务、完成 `/healthz` 健康检查，并在 `/etc/liteterm-relay/` 下生成现成的 Nginx 与 Caddy 反代配置片段（不会修改你已有的网站配置）。

### 向导中需要填写哪些字段？

大部分字段都有默认值，**实际只需填 1 个域名，其余直接回车即可**：

| 字段 | 是否必填 | 默认值 | 说明与填写示例 |
|---|---|---|---|
| **部署方式** | 选填 | 自动探测（优先 Docker） | `1` = Docker 极简容器（约 4 MB，零外网拉镜）；`2` = 宿主机 systemd 裸机服务 |
| **公网域名或完整 URL** | 推荐填写 | 回车用本机 IP HTTP 测试 | 填写已解析到本服务器的域名，如 `relay.example.com`（自动补全 `https://`） |
| **监听网卡** | 选填 | `127.0.0.1` | 配合本机 Nginx/Caddy 反代保持 `127.0.0.1`；无反代直连填 `0.0.0.0` |
| **监听端口** | 选填 | `19530` | 一般保持默认 `19530` |
| **接入邀请码 (`--token`)** | 选填 | 留空（开放免注册） | 留空允许任意 LiteTerm 接入；输入 `gen` 自动生成 24 位随机邀请码仅供个人/团队使用 |
| **单设备限速 (KB/s)** | 选填 | `128` | 防止单台机器刷屏占满低配小水管，填 `0` 不限速 |

### 非交互全自动部署（单命令完成）

```bash
# 方式 A：Docker 极简容器（带自动生成邀请码）
sudo ./deploy.sh --mode docker --origin https://relay.example.com --token gen --yes

# 方式 B：宿主机裸机 systemd（免邀请码开放）
sudo ./deploy.sh --mode systemd --origin https://relay.example.com --yes
```

### 常用运维命令

```bash
sudo ./deploy.sh status      # 查看容器/服务状态与当前在线设备数
sudo ./deploy.sh logs        # 查看实时运行日志
sudo ./deploy.sh uninstall   # 一键停止并卸载（不改动宿主机 Nginx/Caddy 配置）
```

---

## 配置 HTTPS 反向代理（二选一）

手机浏览器公网访问建议始终走 HTTPS（`wss://`）。运行完 `sudo ./deploy.sh` 后，可按服务器现有环境二选一：

### 情况 1：服务器已有 Nginx（宿主机或 Docker Nginx 均可）
直接查看并复制自动生成的 `/etc/liteterm-relay/nginx-liteterm-relay.conf`（或本目录的 `nginx-relay.conf.example`）中的 3 个 `location`（`/relay/connect`、`/relay/healthz`、`/d/`），粘进你现有的 `listen 443 ssl` `server { ... }` 块中并重载 Nginx：
```bash
sudo nginx -t && sudo nginx -s reload
```
验证公网连通性：
```bash
curl -s https://relay.example.com/relay/healthz
# 预期返回：{"ok":true,"online_devices":0}
```

### 情况 2：干净的新服务器（使用 Caddy 自动申请 HTTPS 证书）
参考自动生成的 `/etc/liteterm-relay/Caddyfile.liteterm-relay`（或本目录的 `Caddyfile.example`）写入 `/etc/caddy/Caddyfile` 后执行：
```bash
sudo systemctl reload caddy
```

---

## 在 LiteTerm 桌面端接入

打开桌面版 LiteTerm → **设置 → 远程控制**：
1. **安全与认证**：设置并保存至少 10 位的「持久化强口令」（可选开启 TOTP 2FA）。
2. **远程 Web 控制台**：开启服务（绑定模式保持默认的「仅本机 127.0.0.1」即可，无需暴露局域网端口）。
3. **公网中转**：勾选「启用公网中转」，填入：
   - **中转服务器地址**：`https://relay.example.com`
   - **接入邀请码**：填写部署时设置的 `--token`（若部署时留空，这里也留空）
4. 点击 **「应用网络设置」**，待状态显示 **「已连接公网中转」** 后，在手机浏览器打开界面给出的固定网址 `https://relay.example.com/d/<你的设备ID>/` 即可随时操控。

---

## 手动部署参考（可选）

如果希望完全手动管理而不使用 `deploy.sh`，本目录也附带了原始模板：
- `liteterm-relay`：`musl` 全静态二进制（运行 `./liteterm-relay --help` 查看全部参数与环境变量 `LITETERM_RELAY_LISTEN` / `LITETERM_RELAY_ORIGIN` / `LITETERM_RELAY_TOKEN`）
- `Dockerfile`：极简 `FROM scratch` 镜像模板
- `liteterm-relay.service`：systemd 服务单元模板
- `nginx-relay.conf.example`：Nginx HTTPS + WebSocket 反代片段
- `Caddyfile.example`：Caddy 自动 HTTPS 配置模板
