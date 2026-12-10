#!/usr/bin/env python3
"""LiteTerm 免云服务器公网 HTTPS 穿透一键启动器。

职责：
1. 仅在 127.0.0.1:<port> 启动公网安全模式的 serve.py（强制 Secure Cookie、CSP、Origin 校验）；
2. 联动拉起 cpolar（默认国内节点）或自定义穿透命令（如 SakuraFrp / OpenFrp / frpc）；
3. 自动抓取并打印公网 HTTPS 访问地址（有 qrencode 时附带终端二维码），退出时统一清理子进程。

用法示例：
    # 首次先设置强口令与可选 TOTP 2FA：
    python3 scripts/intranet-remote/serve.py --init-auth

    # 使用 cpolar 国内节点一键暴露公网 HTTPS：
    python3 scripts/intranet-remote/public_tunnel.py --provider cpolar --region cn_top

    # 使用 SakuraFrp / OpenFrp / 自定义穿透命令：
    python3 scripts/intranet-remote/public_tunnel.py --provider custom --cmd "frpc -c ~/frpc.toml"
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

import auth  # noqa: E402

CONFIG_DIR = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "guishell"
HTTPS_URL_RE = re.compile(r"https://[A-Za-z0-9._-]+\.[A-Za-z]{2,}(?::\d+)?(?:/[^\s\"'<>]*)?")


def wait_for_local_server(port: int, proc: subprocess.Popen[str], timeout: float = 10.0) -> bool:
    deadline = time.monotonic() + timeout
    url = f"http://127.0.0.1:{port}/auth-config"
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            return False
        try:
            with urllib.request.urlopen(url, timeout=1.0) as resp:
                if resp.status == 200:
                    return True
        except (OSError, urllib.error.URLError):
            time.sleep(0.2)
    return False


def poll_cpolar_https_url(api_url: str = "http://127.0.0.1:4040/api/tunnels") -> str | None:
    try:
        with urllib.request.urlopen(api_url, timeout=1.5) as resp:
            payload = json.loads(resp.read().decode("utf-8", errors="replace"))
    except (OSError, urllib.error.URLError, json.JSONDecodeError, UnicodeError):
        return None
    tunnels = payload.get("tunnels") if isinstance(payload, dict) else None
    if not isinstance(tunnels, list):
        return None
    fallback_http = None
    for tunnel in tunnels:
        if not isinstance(tunnel, dict):
            continue
        public_url = str(tunnel.get("public_url") or "")
        if public_url.startswith("https://"):
            return public_url
        if public_url.startswith("http://") and fallback_http is None:
            fallback_http = public_url
    return fallback_http


def print_cpolar_install_guide() -> None:
    print(
        "\n未检测到 cpolar 命令。请先完成以下 3 步安装与认证（免费版即可，国内直连无需云服务器）：\n"
        "  1. 访问 https://www.cpolar.com 注册账号并获取自己的 authtoken；\n"
        "  2. 在 Ubuntu 终端安装 cpolar：\n"
        "       curl -L https://www.cpolar.com/static/downloads/install-release-cpolar.sh | sudo bash\n"
        "  3. 绑定你的 authtoken（只需执行一次）：\n"
        "       cpolar authtoken <你的TOKEN>\n"
        "  完成后重新运行：\n"
        "       python3 scripts/intranet-remote/public_tunnel.py --provider cpolar\n",
        flush=True,
    )


def print_public_banner(url: str) -> None:
    print("\n" + "=" * 64, flush=True)
    print(f"PUBLIC_URL {url}", flush=True)
    print("手机 4G/5G 浏览器直接打开上方 HTTPS 网址即可登录（支持安装 PWA 全屏 App）", flush=True)
    qr = auth.render_ascii_qr(url)
    if qr:
        print(qr, flush=True)
    print("=" * 64 + "\n", flush=True)


def pipe_lines(stream, prefix: str, on_line=None) -> None:
    try:
        for line in iter(stream.readline, ""):
            text = line.rstrip("\r\n")
            if text:
                print(f"[{prefix}] {text}", flush=True)
                if on_line is not None:
                    on_line(text)
    finally:
        try:
            stream.close()
        except OSError:
            pass


def terminate_process(proc: subprocess.Popen[str] | None, name: str) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        proc.terminate()
        proc.wait(timeout=3.0)
    except subprocess.TimeoutExpired:
        try:
            proc.kill()
            proc.wait(timeout=2.0)
        except OSError:
            pass
    except OSError:
        pass
    print(f"已停止 {name}", flush=True)


def find_cpolar_binary() -> str | None:
    found = shutil.which("cpolar")
    if found:
        return found
    local_bin = Path.home() / ".local" / "bin" / "cpolar"
    if local_bin.is_file() and os.access(local_bin, os.X_OK):
        return str(local_bin)
    return None


def main() -> None:
    parser = argparse.ArgumentParser(description="LiteTerm 公网 HTTPS 内网穿透一键启动器")
    parser.add_argument("--provider", choices=["cpolar", "custom"], default="cpolar", help="穿透提供方（默认 cpolar）")
    parser.add_argument("--port", type=int, default=19528, help="本机 serve.py 监听端口（仅绑定 127.0.0.1）")
    parser.add_argument("--api-pid", type=int, default=None, help="默认连接的 LiteTerm PID")
    parser.add_argument("--api-port", type=int, default=None, help="默认连接的 LiteTerm API 端口")
    parser.add_argument("--region", default="cn_top", help="cpolar 节点区域（如 cn_top / cn / cn_vip）")
    parser.add_argument("--subdomain", default="", help="cpolar 固定二级子域名（付费套餐可选）")
    parser.add_argument("--cmd", default="", help="--provider custom 时的穿透命令，支持 {port} 占位符")
    parser.add_argument(
        "--allow-ephemeral",
        action="store_true",
        help="允许未运行 --init-auth 时使用临时随机口令启动公网穿透（仅建议临时测试）",
    )
    args = parser.parse_args()

    auth_file = CONFIG_DIR / auth.AUTH_FILE_NAME
    if not auth_file.is_file() and not args.allow_ephemeral:
        raise SystemExit(
            f"检测到尚未配置公网持久化登录凭证（{auth_file} 不存在）。\n"
            "为了公网安全，请先运行一次：\n"
            "    python3 scripts/intranet-remote/serve.py --init-auth\n"
            "设置至少 10 位强口令并推荐开启 6 位动态验证码（2FA）；\n"
            "若仅临时测试，可附加 --allow-ephemeral 参数跳过此检查。"
        )

    if args.provider == "cpolar":
        cpolar_bin = find_cpolar_binary()
        if not cpolar_bin:
            print_cpolar_install_guide()
            raise SystemExit(1)
        tunnel_cmd = [
            cpolar_bin,
            "http",
            f"-region={args.region}",
            "-inspect-addr=false",
            "-dashboard=off",
            "-processMode=single",
            "-log=stdout",
            "-log-level=INFO",
        ]
        if args.subdomain.strip():
            tunnel_cmd.append(f"-subdomain={args.subdomain.strip()}")
        tunnel_cmd.append(f"127.0.0.1:{args.port}")
    else:
        if not args.cmd.strip():
            raise SystemExit("--provider custom 需要通过 --cmd 提供穿透启动命令，例如 --cmd 'frpc -c ~/frpc.toml'")
        tunnel_cmd = shlex.split(args.cmd.replace("{port}", str(args.port)))

    serve_cmd = [
        sys.executable,
        "-B",
        "-u",
        str(ROOT / "serve.py"),
        "--public",
        "--host",
        "127.0.0.1",
        "--port",
        str(args.port),
    ]
    if args.api_pid is not None:
        serve_cmd.extend(["--api-pid", str(args.api_pid)])
    if args.api_port is not None:
        serve_cmd.extend(["--api-port", str(args.api_port)])

    serve_proc: subprocess.Popen[str] | None = None
    tunnel_proc: subprocess.Popen[str] | None = None
    stop_event = threading.Event()
    announced_url: list[str] = []

    def handle_signal(_signum, _frame) -> None:
        stop_event.set()

    signal.signal(signal.SIGINT, handle_signal)
    signal.signal(signal.SIGTERM, handle_signal)

    def inspect_tunnel_line(line: str) -> None:
        if announced_url:
            return
        if args.provider == "cpolar" and "Tunnel established at https://" not in line:
            return
        match = HTTPS_URL_RE.search(line)
        if match:
            url = match.group(0)
            announced_url.append(url)
            print_public_banner(url)

    try:
        print(f"正在启动公网安全模式 serve.py (127.0.0.1:{args.port})…", flush=True)
        serve_proc = subprocess.Popen(
            serve_cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            bufsize=1,
        )
        threading.Thread(
            target=pipe_lines,
            args=(serve_proc.stdout, "serve"),
            daemon=True,
        ).start()

        if not wait_for_local_server(args.port, serve_proc):
            raise SystemExit("serve.py 启动失败或未在 10 秒内就绪，请检查上方日志。")

        print(f"正在拉起内网穿透隧道: {' '.join(tunnel_cmd)}", flush=True)
        tunnel_proc = subprocess.Popen(
            tunnel_cmd,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            bufsize=1,
            preexec_fn=(lambda: os.nice(10)) if hasattr(os, "nice") else None,
        )
        threading.Thread(
            target=pipe_lines,
            args=(tunnel_proc.stdout, args.provider, inspect_tunnel_line),
            daemon=True,
        ).start()

        poll_deadline = time.monotonic() + 25.0
        while not stop_event.is_set():
            if serve_proc.poll() is not None:
                print(f"serve.py 已退出（exit={serve_proc.returncode}）", flush=True)
                break
            if tunnel_proc.poll() is not None:
                print(f"穿透进程已退出（exit={tunnel_proc.returncode}）", flush=True)
                break
            if args.provider == "cpolar" and not announced_url and time.monotonic() < poll_deadline:
                url = poll_cpolar_https_url()
                if url:
                    announced_url.append(url)
                    print_public_banner(url)
            stop_event.wait(0.8)
    finally:
        terminate_process(tunnel_proc, f"穿透进程 ({args.provider})")
        terminate_process(serve_proc, "serve.py")


if __name__ == "__main__":
    main()
