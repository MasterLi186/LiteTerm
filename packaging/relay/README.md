# LiteTerm 多租户公网中转服务端 (liteterm-relay)

`liteterm-relay` 是面向 LiteTerm Native 的轻量级多租户公网中转服务：
- 零账号注册：每台客户端本地自动生成 Ed25519 密钥对，派生永久固定的 12 位设备 ID；
- 独立隔离：每位用户拥有独立固定访问入口 `https://<你的域名>/d/<设备ID>/`，登录口令与 2FA 密钥仅保存在用户本机，不上传中转服务器；
- 防滥用：内置 LiteTerm 路径白名单、Ed25519 挑战签名校验、单设备限速与并发限制。

## 快速部署（方式 A：极简 Docker 容器，推荐）

`liteterm-relay` 为 `musl` 全静态二进制，零动态库依赖，可直接构建约 4 MB 的 `scratch` 镜像：

```bash
docker build -t liteterm-relay:latest .
docker run -d \
  --name liteterm-relay \
  --restart unless-stopped \
  --network host \
  liteterm-relay:latest \
  --listen 127.0.0.1:19530 \
  --public-origin https://relay.your-domain.com \
  --max-devices 200 \
  --max-ws-per-device 6 \
  --rate-limit-kbps 128
```

若已有 Nginx，在对应 `server`（HTTPS 443）块中添加 `/relay/connect`、`/relay/healthz` 与 `/d/` 三个 `location` 反代至 `http://127.0.0.1:19530`（开启 `proxy_http_version 1.1`、`Upgrade`/`Connection "upgrade"` 与 `proxy_buffering off`）。

## 快速部署（方式 B：宿主机 systemd + Caddy 自动 HTTPS）

1. 解压并安装二进制：
   ```bash
   sudo install -m 0755 liteterm-relay /usr/local/bin/liteterm-relay
   ```

2. 创建专用系统用户并配置 systemd 服务：
   ```bash
   sudo useradd --system --no-create-home --shell /usr/sbin/nologin liteterm || true
   sudo cp liteterm-relay.service /etc/systemd/system/liteterm-relay.service
   # 修改其中的 --public-origin 为你的真实域名（可选加 --token）
   sudo nano /etc/systemd/system/liteterm-relay.service
   sudo systemctl daemon-reload
   sudo systemctl enable --now liteterm-relay
   ```

3. 使用 Caddy 反代并提供自动 HTTPS：
   参考 `Caddyfile.example` 写入 `/etc/caddy/Caddyfile` 后重载：
   ```bash
   sudo systemctl reload caddy
   ```

4. 验证健康检查：
   ```bash
   curl -s http://127.0.0.1:19530/healthz
   # 预期返回：{"ok":true,"online_devices":0}
   ```

## 常用启动参数

- `--listen <ADDR>`：监听地址（默认 `0.0.0.0:19530`，配合本机 Caddy 建议 `127.0.0.1:19530`）
- `--public-origin <URL>`：对外公网 HTTPS 根地址（如 `https://relay.your-domain.com`）
- `--token <SECRET>`：可选接入邀请码（留空则免注册向所有 LiteTerm 客户端开放）
- `--max-devices <N>`：最大同时在线电脑数（默认 `200`）
- `--max-ws-per-device <N>`：每台电脑最大并发浏览器 WS 数（默认 `6`）
- `--rate-limit-kbps <KB/S>`：每台电脑输出限速 KB/s（默认 `256`，`0` 为不限速）
- `--blocklist <ID1,ID2>`：封禁的设备 ID 列表（逗号分隔）

也支持通过环境变量配置：`LITETERM_RELAY_LISTEN`、`LITETERM_RELAY_ORIGIN`、`LITETERM_RELAY_TOKEN`。
