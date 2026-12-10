#!/usr/bin/env bash
set -euo pipefail

# LiteTerm 多租户公网中转服务端（liteterm-relay）傻瓜式一键部署工具
# 支持：
#   1. 极简 Docker 容器部署（FROM scratch，约 4 MB，无需拉取外网基础镜像）
#   2. 宿主机裸机 systemd 服务部署（musl 全静态二进制，零动态库依赖）

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
BINARY_SRC="$SCRIPT_DIR/liteterm-relay"
DOCKERFILE_SRC="$SCRIPT_DIR/Dockerfile"

SERVICE_NAME="liteterm-relay"
CONTAINER_NAME="liteterm-relay"
IMAGE_NAME="liteterm-relay:latest"
INSTALL_BIN="/usr/local/bin/liteterm-relay"
SYSTEMD_UNIT="/etc/systemd/system/${SERVICE_NAME}.service"
ENV_FILE="/etc/liteterm-relay.env"
SNIPPET_DIR="/etc/liteterm-relay"

MODE=""
ORIGIN=""
LISTEN_HOST=""
PORT="19530"
TOKEN=""
MAX_DEVICES="200"
MAX_WS="6"
RATE_LIMIT_KBPS="128"
BLOCKLIST=""
NON_INTERACTIVE=0
ACTION="install"

c_green() { printf '\033[32m%s\033[0m' "$*"; }
c_yellow() { printf '\033[33m%s\033[0m' "$*"; }
c_red() { printf '\033[31m%s\033[0m' "$*"; }
c_bold() { printf '\033[1m%s\033[0m' "$*"; }

info() { printf '%s %s\n' "$(c_green '[INFO]')" "$*"; }
warn() { printf '%s %s\n' "$(c_yellow '[WARN]')" "$*" >&2; }
die()  { printf '%s %s\n' "$(c_red '[ERROR]')" "$*" >&2; exit 1; }

usage() {
    cat <<'EOF'
LiteTerm 公网中转服务端一键部署工具 (liteterm-relay)

用法：
  sudo ./deploy.sh                     交互式一键安装 / 升级（推荐，按提示回车即可）
  sudo ./deploy.sh status              查看运行状态、健康检查与在线设备数
  sudo ./deploy.sh logs                查看实时运行日志
  sudo ./deploy.sh uninstall           一键卸载（停止并清理容器或 systemd 服务）

非交互参数（适合自动化部署）：
  --mode docker|systemd                指定部署方式（默认优先 Docker，其次 systemd）
  --origin <URL>                       公网访问根地址（如 https://relay.example.com）
  --port <PORT>                        监听端口（默认 19530）
  --listen-host <IP>                   监听网卡（默认 127.0.0.1；无反代直连可填 0.0.0.0）
  --token <SECRET|gen>                 可选接入邀请码（留空开放免注册；填 gen 自动随机生成）
  --max-devices <N>                    最大同时在线电脑数（默认 200）
  --max-ws <N>                         单台电脑最大并发浏览器 WS 数（默认 6）
  --rate-limit <KB/S>                  单台电脑限速 KB/s（默认 128，0 不限速）
  --blocklist <ID1,ID2>                封禁设备 ID 列表（逗号分隔，可选）
  -y, --yes                            非交互模式，未传项全部使用默认值
  -h, --help                           显示此帮助信息

示例：
  sudo ./deploy.sh
  sudo ./deploy.sh --mode docker --origin https://relay.example.com --token gen --yes
  sudo ./deploy.sh --mode systemd --origin https://relay.example.com --yes
EOF
}

while (( $# > 0 )); do
    case "$1" in
        install|status|logs|uninstall)
            ACTION="$1"
            shift
            ;;
        --mode)
            [[ $# -ge 2 ]] || die "--mode 缺少参数"
            MODE="$2"
            shift 2
            ;;
        --origin)
            [[ $# -ge 2 ]] || die "--origin 缺少参数"
            ORIGIN="$2"
            shift 2
            ;;
        --port)
            [[ $# -ge 2 ]] || die "--port 缺少参数"
            PORT="$2"
            shift 2
            ;;
        --listen-host)
            [[ $# -ge 2 ]] || die "--listen-host 缺少参数"
            LISTEN_HOST="$2"
            shift 2
            ;;
        --token)
            [[ $# -ge 2 ]] || die "--token 缺少参数"
            TOKEN="$2"
            shift 2
            ;;
        --max-devices)
            [[ $# -ge 2 ]] || die "--max-devices 缺少参数"
            MAX_DEVICES="$2"
            shift 2
            ;;
        --max-ws)
            [[ $# -ge 2 ]] || die "--max-ws 缺少参数"
            MAX_WS="$2"
            shift 2
            ;;
        --rate-limit)
            [[ $# -ge 2 ]] || die "--rate-limit 缺少参数"
            RATE_LIMIT_KBPS="$2"
            shift 2
            ;;
        --blocklist)
            [[ $# -ge 2 ]] || die "--blocklist 缺少参数"
            BLOCKLIST="$2"
            shift 2
            ;;
        -y|--yes)
            NON_INTERACTIVE=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            usage >&2
            die "未知参数：$1"
            ;;
    esac
done

require_root() {
    if [[ "$(id -u)" -ne 0 ]]; then
        die "请使用 root 权限运行：sudo $0"
    fi
}

has_docker() {
    command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1
}

has_systemd() {
    command -v systemctl >/dev/null 2>&1 && [[ -d /run/systemd/system ]]
}

generate_token() {
    if command -v openssl >/dev/null 2>&1; then
        openssl rand -hex 12
    else
        head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n'
    fi
}

detect_public_ip() {
    local ip=""
    if command -v curl >/dev/null 2>&1; then
        ip="$(curl -fsS --max-time 3 https://api.ipify.org 2>/dev/null || true)"
    fi
    if [[ ! "$ip" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        ip="$(hostname -I 2>/dev/null | awk '{print $1}' || true)"
    fi
    echo "${ip:-127.0.0.1}"
}

validate_uint() {
    local name="$1" value="$2"
    [[ "$value" =~ ^[0-9]+$ ]] || die "$name 必须是非负整数，收到：$value"
}

validate_port() {
    local value="$1"
    [[ "$value" =~ ^[0-9]+$ ]] && (( value >= 1 && value <= 65535 )) || die "端口必须在 1-65535 之间，收到：$value"
}

normalize_origin() {
    local raw="$1"
    raw="${raw#"${raw%%[![:space:]]*}"}"
    raw="${raw%"${raw##*[![:space:]]}"}"
    raw="${raw%/}"
    if [[ -z "$raw" ]]; then
        echo ""
        return
    fi
    if [[ "$raw" != http://* && "$raw" != https://* ]]; then
        raw="https://${raw}"
    fi
    echo "$raw"
}

detect_deployed_mode() {
    if has_docker && docker ps -a --format '{{.Names}}' 2>/dev/null | grep -Fxq "$CONTAINER_NAME"; then
        echo "docker"
        return 0
    fi
    if [[ -f "$SYSTEMD_UNIT" ]]; then
        echo "systemd"
        return 0
    fi
    echo ""
}

read_configured_port() {
    if [[ -f "$ENV_FILE" ]]; then
        local listen_val
        listen_val="$(awk -F= '/^LITETERM_RELAY_LISTEN=/{print $2}' "$ENV_FILE" | tail -n 1 | tr -d '"'\'' ')"
        if [[ "$listen_val" == *:* ]]; then
            echo "${listen_val##*:}"
            return 0
        fi
    fi
    echo "$PORT"
}

do_status() {
    local deployed
    deployed="$(detect_deployed_mode)"
    local check_port
    check_port="$(read_configured_port)"
    printf '%s\n' "$(c_bold '=== LiteTerm Relay 运行状态 ===')"
    if [[ "$deployed" == "docker" ]]; then
        info "部署模式：Docker 容器 ($CONTAINER_NAME)"
        docker ps -a --filter "name=^/${CONTAINER_NAME}$" --format 'table {{.Names}}\t{{.Status}}\t{{.Image}}'
    elif [[ "$deployed" == "systemd" ]]; then
        info "部署模式：宿主机 systemd 服务 ($SERVICE_NAME)"
        systemctl --no-pager status "$SERVICE_NAME" || true
    else
        warn "未检测到已安装的 LiteTerm Relay（Docker 容器或 systemd 服务均不存在）"
    fi
    echo
    info "本机健康检查 (http://127.0.0.1:${check_port}/healthz)："
    if command -v curl >/dev/null 2>&1; then
        if ! curl -fsS --max-time 3 "http://127.0.0.1:${check_port}/healthz"; then
            warn "健康检查无响应，请使用 sudo ./deploy.sh logs 排查"
        else
            echo
        fi
    else
        warn "系统未安装 curl，请自行访问 http://127.0.0.1:${check_port}/healthz"
    fi
}

do_logs() {
    local deployed
    deployed="$(detect_deployed_mode)"
    if [[ "$deployed" == "docker" ]]; then
        exec docker logs -f --tail 100 "$CONTAINER_NAME"
    elif [[ "$deployed" == "systemd" ]]; then
        exec journalctl -u "$SERVICE_NAME" -f -n 100
    else
        die "未检测到已安装的 LiteTerm Relay"
    fi
}

do_uninstall() {
    require_root
    local removed=0
    if has_docker && docker ps -a --format '{{.Names}}' 2>/dev/null | grep -Fxq "$CONTAINER_NAME"; then
        info "停止并删除 Docker 容器：$CONTAINER_NAME"
        docker rm -f "$CONTAINER_NAME" >/dev/null
        docker rmi "$IMAGE_NAME" >/dev/null 2>&1 || true
        removed=1
    fi
    if [[ -f "$SYSTEMD_UNIT" ]]; then
        info "停止并删除 systemd 服务：$SERVICE_NAME"
        systemctl disable --now "$SERVICE_NAME" >/dev/null 2>&1 || true
        rm -f "$SYSTEMD_UNIT"
        systemctl daemon-reload || true
        removed=1
    fi
    if [[ -f "$INSTALL_BIN" ]]; then
        rm -f "$INSTALL_BIN"
        removed=1
    fi
    rm -f "$ENV_FILE"
    rm -rf "$SNIPPET_DIR"
    if (( removed == 1 )); then
        info "已卸载 LiteTerm Relay（宿主机已有的 Nginx/Caddy 配置未做改动）。"
    else
        warn "未检测到已安装的 LiteTerm Relay。"
    fi
}

write_proxy_snippets() {
    local port="$1" origin="$2"
    local domain="${origin#https://}"
    domain="${domain#http://}"
    domain="${domain%%/*}"

    mkdir -p "$SNIPPET_DIR"
    cat > "$SNIPPET_DIR/nginx-liteterm-relay.conf" <<EOF
# 将以下 3 个 location 放入你现有 HTTPS (443) Nginx server { ... } 块内，然后执行 nginx -t && nginx -s reload
location = /relay/connect {
    proxy_pass http://127.0.0.1:${port}/relay/connect;
    proxy_http_version 1.1;
    proxy_set_header Upgrade \$http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header Host \$host;
    proxy_set_header X-Real-IP \$remote_addr;
    proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto \$scheme;
    proxy_read_timeout 3600s;
    proxy_send_timeout 3600s;
    proxy_buffering off;
}

location = /relay/healthz {
    proxy_pass http://127.0.0.1:${port}/healthz;
    proxy_http_version 1.1;
    proxy_set_header Host \$host;
}

location /d/ {
    proxy_pass http://127.0.0.1:${port}/d/;
    proxy_http_version 1.1;
    proxy_set_header Upgrade \$http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header Host \$host;
    proxy_set_header X-Real-IP \$remote_addr;
    proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto \$scheme;
    proxy_read_timeout 3600s;
    proxy_send_timeout 3600s;
    proxy_buffering off;
}
EOF

    cat > "$SNIPPET_DIR/Caddyfile.liteterm-relay" <<EOF
# 若使用 Caddy 自动申请 HTTPS 证书，将以下配置加入 /etc/caddy/Caddyfile 后执行 systemctl reload caddy
${domain} {
    reverse_proxy 127.0.0.1:${port} {
        flush_interval -1
    }
}
EOF
}

install_docker() {
    has_docker || die "未检测到可用 Docker 守护进程，请改用 --mode systemd 或先启动 docker"
    [[ -f "$DOCKERFILE_SRC" ]] || die "缺少 Dockerfile：$DOCKERFILE_SRC"

    # 若之前装过 systemd 版，先停掉防止端口冲突
    if [[ -f "$SYSTEMD_UNIT" ]]; then
        warn "检测到旧的 systemd 服务，先停止以释放端口…"
        systemctl disable --now "$SERVICE_NAME" >/dev/null 2>&1 || true
    fi

    info "构建极简 scratch 镜像 ($IMAGE_NAME，约 4 MB，无需拉取外网基础镜像)…"
    docker build -t "$IMAGE_NAME" "$SCRIPT_DIR"

    if docker ps -a --format '{{.Names}}' | grep -Fxq "$CONTAINER_NAME"; then
        info "替换已有容器：$CONTAINER_NAME"
        docker rm -f "$CONTAINER_NAME" >/dev/null
    fi

    local -a args=(
        --max-devices "$MAX_DEVICES"
        --max-ws-per-device "$MAX_WS"
        --rate-limit-kbps "$RATE_LIMIT_KBPS"
    )
    if [[ -n "$BLOCKLIST" ]]; then
        args+=(--blocklist "$BLOCKLIST")
    fi

    info "启动 Docker 容器：$CONTAINER_NAME（内存上限 128 MB，自动重启）"
    docker run -d \
        --name "$CONTAINER_NAME" \
        --restart unless-stopped \
        --network host \
        --memory 128m \
        --pids-limit 128 \
        --read-only \
        --cap-drop ALL \
        --env-file "$ENV_FILE" \
        "$IMAGE_NAME" \
        "${args[@]}" >/dev/null
}

install_systemd() {
    has_systemd || die "当前系统未运行 systemd，请改用 --mode docker"

    # 若之前跑着 Docker 版，先停掉防止端口冲突
    if has_docker && docker ps -a --format '{{.Names}}' 2>/dev/null | grep -Fxq "$CONTAINER_NAME"; then
        warn "检测到旧的 Docker 容器，先停止以释放端口…"
        docker rm -f "$CONTAINER_NAME" >/dev/null
    fi

    info "安装二进制到 $INSTALL_BIN"
    install -m 0755 "$BINARY_SRC" "$INSTALL_BIN"

    if ! id -u liteterm >/dev/null 2>&1; then
        useradd --system --no-create-home --shell /usr/sbin/nologin liteterm 2>/dev/null \
            || useradd -r -M -s /sbin/nologin liteterm 2>/dev/null \
            || true
    fi
    if id -u liteterm >/dev/null 2>&1; then
        chown root:liteterm "$ENV_FILE" 2>/dev/null || true
        chmod 0640 "$ENV_FILE" 2>/dev/null || true
    fi

    local exec_line="$INSTALL_BIN --max-devices ${MAX_DEVICES} --max-ws-per-device ${MAX_WS} --rate-limit-kbps ${RATE_LIMIT_KBPS}"
    if [[ -n "$BLOCKLIST" ]]; then
        exec_line="${exec_line} --blocklist ${BLOCKLIST}"
    fi

    cat > "$SYSTEMD_UNIT" <<EOF
[Unit]
Description=LiteTerm Multi-Tenant Remote Relay
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=liteterm
Group=liteterm
EnvironmentFile=$ENV_FILE
ExecStart=$exec_line
Restart=always
RestartSec=3
LimitNOFILE=65535
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true

[Install]
WantedBy=multi-user.target
EOF

    info "启动并设置开机自启：$SERVICE_NAME"
    systemctl daemon-reload
    systemctl enable --now "$SERVICE_NAME"
    systemctl restart "$SERVICE_NAME"
}

write_env_record() {
    umask 077
    cat > "$ENV_FILE" <<EOF
LITETERM_RELAY_LISTEN=${LISTEN_HOST}:${PORT}
LITETERM_RELAY_ORIGIN=${ORIGIN}
LITETERM_RELAY_TOKEN=${TOKEN}
EOF
    chmod 0600 "$ENV_FILE"
    if id -u liteterm >/dev/null 2>&1; then
        chown root:liteterm "$ENV_FILE" 2>/dev/null || true
        chmod 0640 "$ENV_FILE" 2>/dev/null || true
    fi
}

wait_healthy() {
    local url="http://127.0.0.1:${PORT}/healthz"
    if ! command -v curl >/dev/null 2>&1; then
        sleep 1
        return 0
    fi
    local _attempt resp=""
    for _attempt in 1 2 3 4 5 6 7 8 9 10; do
        if resp="$(curl -fsS --max-time 2 "$url" 2>/dev/null)"; then
            info "健康检查通过：$resp"
            return 0
        fi
        sleep 0.5
    done
    die "服务启动后健康检查未通过（$url），请执行 sudo ./deploy.sh logs 查看日志"
}

do_install() {
    require_root
    [[ -x "$BINARY_SRC" ]] || die "未找到可执行文件：$BINARY_SRC（请先解压完整的 LiteTerm-Relay 压缩包并在解压目录内运行）"

    local docker_ok=0 systemd_ok=0
    has_docker && docker_ok=1
    has_systemd && systemd_ok=1
    if (( docker_ok == 0 && systemd_ok == 0 )); then
        die "本机既未检测到运行中的 Docker，也未检测到 systemd；你可以直接手动运行 ./liteterm-relay --help"
    fi

    local default_mode="systemd"
    if (( docker_ok == 1 )); then
        default_mode="docker"
    fi

    if (( NON_INTERACTIVE == 0 )); then
        printf '\n%s\n' "$(c_bold '==================================================')"
        printf '%s\n' "$(c_bold '  LiteTerm 多租户公网中转服务端 · 一键部署向导')"
        printf '%s\n\n' "$(c_bold '==================================================')"
        echo "说明：中转服务本身不保存你的登录口令与 2FA 密钥，只负责转发加密隧道。"
        echo "大多数选项都有默认值，直接按回车即可完成部署。"
        echo

        if [[ -z "$MODE" ]]; then
            echo "请选择部署方式："
            if (( docker_ok == 1 )); then
                echo "  1) Docker 极简容器（约 4 MB，零外网镜像拉取，资源隔离）[默认]"
            else
                echo "  1) Docker 极简容器（当前未检测到运行中的 Docker）"
            fi
            if (( systemd_ok == 1 )); then
                local tag=""
                (( docker_ok == 0 )) && tag=" [默认]"
                echo "  2) 宿主机裸机安装（systemd 服务，零依赖单二进制）${tag}"
            fi
            local choice=""
            read -r -p "输入选项 [1/2，默认 $([[ "$default_mode" == "docker" ]] && echo 1 || echo 2)]：" choice
            case "$choice" in
                "") MODE="$default_mode" ;;
                1|docker) MODE="docker" ;;
                2|systemd) MODE="systemd" ;;
                *) die "无效选项：$choice" ;;
            esac
        fi

        if [[ -z "$ORIGIN" ]]; then
            echo
            echo "请输入你的公网 HTTPS 域名（已解析到本服务器，例如 relay.example.com）："
            echo "（如果暂时没有域名、仅用服务器公网 IP 测试 HTTP，可直接按回车）"
            local input_origin=""
            read -r -p "公网域名或完整 URL [回车使用本机 IP HTTP 测试]：" input_origin
            if [[ -n "$input_origin" ]]; then
                ORIGIN="$(normalize_origin "$input_origin")"
            else
                local pub_ip
                pub_ip="$(detect_public_ip)"
                ORIGIN="http://${pub_ip}:${PORT}"
                warn "未填写 HTTPS 域名，将使用测试地址：$ORIGIN（正式公网使用强烈建议配域名 + HTTPS 反代）"
            fi
        fi

        if [[ -z "$LISTEN_HOST" ]]; then
            local default_host="127.0.0.1"
            if [[ "$ORIGIN" == http://*:* ]]; then
                default_host="0.0.0.0"
            fi
            echo
            echo "监听方式：配合本机 Nginx/Caddy HTTPS 反代填 127.0.0.1；无反代直接暴露端口填 0.0.0.0。"
            local input_host=""
            read -r -p "监听网卡 [默认 ${default_host}]：" input_host
            LISTEN_HOST="${input_host:-$default_host}"
        fi

        local input_port=""
        read -r -p "监听端口 [默认 ${PORT}]：" input_port
        PORT="${input_port:-$PORT}"

        if [[ -z "$TOKEN" ]]; then
            echo
            echo "接入邀请码 (--token)："
            echo "  - 直接回车：免注册开放（任何 LiteTerm 用户填你的地址即可接入）"
            echo "  - 输入 gen：自动生成 24 位随机邀请码（仅自己或团队私有使用）"
            echo "  - 输入自定义字符串：使用你指定的邀请码"
            local input_token=""
            read -r -p "接入邀请码 [默认留空]：" input_token
            if [[ "$input_token" == "gen" ]]; then
                TOKEN="$(generate_token)"
            else
                TOKEN="$input_token"
            fi
        fi

        echo
        local input_rate=""
        read -r -p "单台电脑输出限速 KB/s（0 不限速，推荐 128~256）[默认 ${RATE_LIMIT_KBPS}]：" input_rate
        RATE_LIMIT_KBPS="${input_rate:-$RATE_LIMIT_KBPS}"
    else
        [[ -n "$MODE" ]] || MODE="$default_mode"
        if [[ -z "$ORIGIN" ]]; then
            local pub_ip
            pub_ip="$(detect_public_ip)"
            ORIGIN="http://${pub_ip}:${PORT}"
        else
            ORIGIN="$(normalize_origin "$ORIGIN")"
        fi
        if [[ -z "$LISTEN_HOST" ]]; then
            if [[ "$ORIGIN" == http://*:* ]]; then
                LISTEN_HOST="0.0.0.0"
            else
                LISTEN_HOST="127.0.0.1"
            fi
        fi
        if [[ "$TOKEN" == "gen" ]]; then
            TOKEN="$(generate_token)"
        fi
    fi

    [[ "$MODE" == "docker" || "$MODE" == "systemd" ]] || die "--mode 仅支持 docker 或 systemd"
    validate_port "$PORT"
    validate_uint "max-devices" "$MAX_DEVICES"
    validate_uint "max-ws" "$MAX_WS"
    validate_uint "rate-limit" "$RATE_LIMIT_KBPS"

    echo
    info "部署配置确认："
    echo "  部署方式：${MODE}"
    echo "  监听地址：${LISTEN_HOST}:${PORT}"
    echo "  公网根地址：${ORIGIN}"
    echo "  接入邀请码：$([[ -n "$TOKEN" ]] && echo "$TOKEN" || echo '（未设置，免注册开放）')"
    echo "  限额参数：max-devices=${MAX_DEVICES}, max-ws=${MAX_WS}, rate-limit=${RATE_LIMIT_KBPS} KB/s"
    echo

    write_env_record
    write_proxy_snippets "$PORT" "$ORIGIN"

    if [[ "$MODE" == "docker" ]]; then
        install_docker
    else
        install_systemd
    fi

    wait_healthy

    printf '\n%s\n' "$(c_bold '==================================================')"
    printf '%s\n' "$(c_green '  部署成功！请按以下两步完成接入：')"
    printf '%s\n\n' "$(c_bold '==================================================')"

    if [[ "$ORIGIN" == https://* ]]; then
        printf '%s\n' "$(c_bold '【步骤 1】配置 HTTPS 反向代理（Nginx 或 Caddy 二选一）')"
        echo "  - 已为你生成 Nginx 反代片段：$SNIPPET_DIR/nginx-liteterm-relay.conf"
        echo "    （将其中的 3 个 location 粘进你现有的 443 server 块并 reload Nginx 即可，不会影响现有网站）"
        echo "  - 已为你生成 Caddy 自动 HTTPS 片段：$SNIPPET_DIR/Caddyfile.liteterm-relay"
        echo "    （适合干净服务器：装好 Caddy 后加入 /etc/caddy/Caddyfile 自动签发 Let's Encrypt 证书）"
        echo "  - 完成后验证公网健康检查：curl -s ${ORIGIN}/relay/healthz"
        echo
    else
        printf '%s\n' "$(c_bold '【步骤 1】防火墙放行端口')"
        echo "  - 请在云服务器安全组 / 防火墙放行 TCP ${PORT} 端口。"
        echo "  - 生产环境建议绑定域名并使用 Nginx/Caddy 开启 HTTPS（443 端口）。"
        echo
    fi

    printf '%s\n' "$(c_bold '【步骤 2】在 LiteTerm 桌面端填写配置（设置 → 远程控制）')"
    echo "  1. 先设置并保存「持久化强口令」（至少 10 位）"
    echo "  2. 开启「启用远程 Web 控制台」（保持 仅本机 127.0.0.1 即可）"
    echo "  3. 勾选「启用公网中转」，填入："
    echo "       中转服务器地址：${ORIGIN}"
    echo "       接入邀请码：$([[ -n "$TOKEN" ]] && echo "$TOKEN" || echo '（留空）')"
    echo "  4. 点击「应用网络设置」，待状态变为「已连接公网中转」后，用手机打开生成的固定网址即可！"
    echo
    echo "常用运维命令："
    echo "  查看状态：sudo $0 status"
    echo "  查看日志：sudo $0 logs"
    echo "  一键卸载：sudo $0 uninstall"
}

case "$ACTION" in
    install)   do_install ;;
    status)    do_status ;;
    logs)      do_logs ;;
    uninstall) do_uninstall ;;
esac
