#!/usr/bin/env python3
"""内网最小遥控台。

不修改、不重启正在运行的 LiteTerm。读取本机 discovery 文件，把已有的
127.0.0.1 HTTP API 转到内网，并提供一个可看、可输入的页面。

用法：
    python3 scripts/intranet-remote/serve.py
    python3 scripts/intranet-remote/serve.py --port 19528
"""

from __future__ import annotations

import argparse
import getpass
import hashlib
import json
import os
import pwd
import re
import select
import socket
import sys
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

import auth  # noqa: E402

STATIC = ROOT / "static"
ICONS = ROOT.parent.parent / "assets" / "icons"
CONFIG_DIR = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "guishell"
MAX_BODY = 64 * 1024
UPSTREAM_TIMEOUT = 8

# xterm 对历史输出里的查询会生成这些应答。它们不是用户按键。
_TERMINAL_REPLY = re.compile(
    "|".join(
        [
            r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)",
            r"\x1bP.*?\x1b\\",
            r"\x1b\[[0-9;?>]*[Rnc]",
            r"\x1b\[\?[0-9;]+\$?y",
            r"\x1b\[[0-9;]+t",
            r"\x1b\[(?:I|O)",
        ]
    )
)
AUTH_MANAGER: auth.AuthManager | None = None
RATE_LIMITER = auth.RateLimiter()
SESSION_STORE = auth.SessionStore()
FORCE_SECURE_COOKIE = False
PUBLIC_MODE = False
DEFAULT_API_PID: int | None = None
DEFAULT_API_PORT: int | None = None

CSP_POLICY = (
    "default-src 'self'; "
    "script-src 'self'; "
    "style-src 'self' 'unsafe-inline'; "
    "connect-src 'self' ws: wss:; "
    "img-src 'self' data:; "
    "frame-ancestors 'none'; "
    "base-uri 'self'; "
    "form-action 'self'"
)


def auth_manager() -> auth.AuthManager:
    global AUTH_MANAGER
    if AUTH_MANAGER is None:
        AUTH_MANAGER = auth.AuthManager(CONFIG_DIR, env_password=os.environ.get("LITETERM_REMOTE_GATE"))
    return AUTH_MANAGER


def process_start_ticks(pid: int) -> int:
    try:
        stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return 0
    end = stat.rfind(")")
    if end < 0:
        return 0
    fields = stat[end + 2 :].split()
    # /proc/<pid>/stat 中 comm 之后第 20 个字段（索引 19）是 starttime。
    if len(fields) > 19 and fields[19].isdigit():
        return int(fields[19])
    return 0


def discover_all() -> list[tuple[dict, str]]:
    found: dict[int, tuple[dict, str]] = {}

    instances_dir = CONFIG_DIR / "native-api-instances"
    if instances_dir.is_dir():
        for entry in sorted(instances_dir.glob("*.json")):
            try:
                info = json.loads(entry.read_text(encoding="utf-8"))
                port = int(info["port"])
                pid = int(info["pid"])
                token = str(info["token"]).strip()
            except (OSError, ValueError, KeyError, TypeError):
                continue
            if not (1 <= port <= 65535) or len(token) != 64:
                continue
            if process_state(pid) in {None, "Z"}:
                continue
            found[pid] = (
                {
                    "port": port,
                    "pid": pid,
                    "instance": str(info.get("instance", "")),
                    "started": process_start_ticks(pid),
                },
                token,
            )

    port_path = CONFIG_DIR / "native-api-port"
    token_path = CONFIG_DIR / "native-api-token"
    try:
        info = json.loads(port_path.read_text(encoding="utf-8"))
        token = token_path.read_text(encoding="utf-8").strip()
        port = int(info["port"])
        pid = int(info["pid"])
        if 1 <= port <= 65535 and len(token) == 64 and process_state(pid) not in {None, "Z"}:
            found.setdefault(
                pid,
                (
                    {
                        "port": port,
                        "pid": pid,
                        "instance": str(info.get("instance", "")),
                        "started": process_start_ticks(pid),
                    },
                    token,
                ),
            )
    except (OSError, ValueError, KeyError, TypeError):
        pass

    # 最新启动的实例排在最前，同 tick 下按端口降序，便于优先接入新启动的实例。
    ordered = sorted(
        found.values(),
        key=lambda item: (int(item[0].get("started", 0)), int(item[0]["port"]), int(item[0]["pid"])),
        reverse=True,
    )
    return ordered


def discover(preferred_pid: int | None = None) -> tuple[dict, str]:
    instances = discover_all()
    if not instances:
        raise RuntimeError("未发现正在运行的 Native API 实例")
    if preferred_pid is not None:
        for info, token in instances:
            if info["pid"] == preferred_pid:
                return info, token
    if DEFAULT_API_PID is not None:
        for info, token in instances:
            if info["pid"] == DEFAULT_API_PID:
                return info, token
    if DEFAULT_API_PORT is not None:
        for info, token in instances:
            if info["port"] == DEFAULT_API_PORT:
                return info, token
    return instances[0]


def process_state(pid: int) -> str | None:
    try:
        stat = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None
    end = stat.rfind(")")
    if end < 0 or end + 2 >= len(stat):
        return None
    return stat[end + 2]


def liteterm_pids() -> list[int]:
    found: list[int] = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        pid = int(entry.name)
        try:
            raw = (entry / "cmdline").read_bytes()
        except OSError:
            continue
        command = raw.split(b"\0", 1)[0]
        if command.endswith(b"liteterm-native") and process_state(pid) not in {None, "Z"}:
            found.append(pid)
    return sorted(found)


def lan_ips() -> list[str]:
    import socket

    addresses: list[str] = []
    try:
        for info in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
            ip = info[4][0]
            if not ip.startswith("127.") and ip not in addresses:
                addresses.append(ip)
    except OSError:
        pass
    # hostname 解析经常只有 127.0.0.1。再从系统地址里取全局 IPv4。
    try:
        import subprocess

        output = subprocess.check_output(["ip", "-4", "-o", "addr", "show", "scope", "global"], text=True)
    except (OSError, subprocess.CalledProcessError):
        return addresses
    for line in output.splitlines():
        parts = line.split()
        if len(parts) < 4:
            continue
        iface, cidr = parts[1], parts[3]
        if iface.startswith(("docker", "br-", "vmnet", "veth", "cni", "flannel", "virbr")):
            continue
        ip = cidr.split("/", 1)[0]
        if ip not in addresses:
            addresses.append(ip)
    return addresses


def public_instance(info: dict, active_pid: int) -> dict:
    return {
        "port": info["port"],
        "pid": info["pid"],
        "instance": info.get("instance", ""),
        "active": info["pid"] == active_pid,
    }


def meta(preferred_pid: int | None = None) -> dict:
    instances = discover_all()
    if not instances:
        raise RuntimeError("未发现正在运行的 Native API 实例")
    active_info, _token = discover(preferred_pid)
    active_pid = int(active_info["pid"])
    api_pids = {int(info["pid"]) for info, _ in instances}
    others = []
    for pid in liteterm_pids():
        if pid in api_pids:
            continue
        others.append({"pid": pid, "api": False})
    return {
        "api": public_instance(active_info, active_pid),
        "instances": [public_instance(info, active_pid) for info, _ in instances],
        "others": others,
        "sessions": SESSION_STORE.count(),
        "auth": auth_manager().public_config(PUBLIC_MODE),
    }


def is_loopback_peer(ip: str) -> bool:
    return ip in {"127.0.0.1", "::1"} or ip.startswith("127.")


def client_ip(handler: BaseHTTPRequestHandler) -> str:
    peer = handler.client_address[0]
    if is_loopback_peer(peer):
        forwarded = handler.headers.get("X-Forwarded-For", "").strip()
        if forwarded:
            # 反代通常在右侧追加真实上游，单层反代下取最右非空项可防止客户端伪造头部。
            parts = [part.strip() for part in forwarded.split(",") if part.strip()]
            if parts:
                return parts[-1]
        real_ip = handler.headers.get("X-Real-IP", "").strip()
        if real_ip:
            return real_ip
    return peer


def request_is_https(handler: BaseHTTPRequestHandler) -> bool:
    if FORCE_SECURE_COOKIE:
        return True
    peer = handler.client_address[0]
    if is_loopback_peer(peer):
        proto = handler.headers.get("X-Forwarded-Proto", "").strip().lower()
        return proto == "https"
    return False


def origin_matches_request(handler: BaseHTTPRequestHandler) -> bool:
    origin = handler.headers.get("Origin", "").strip()
    if not origin:
        return True
    parsed = urllib.parse.urlsplit(origin)
    origin_host = (parsed.netloc or "").strip().lower()
    if not origin_host:
        return False
    allowed_hosts: set[str] = set()
    host = handler.headers.get("Host", "").strip().lower()
    if host:
        allowed_hosts.add(host)
    if is_loopback_peer(handler.client_address[0]):
        fwd_host = handler.headers.get("X-Forwarded-Host", "").strip().lower()
        if fwd_host:
            for item in fwd_host.split(","):
                cleaned = item.strip()
                if cleaned:
                    allowed_hosts.add(cleaned)
    if origin_host in allowed_hosts:
        return True
    # 兼容 HTTPS 省略 :443 或 HTTP 省略 :80 的情形
    origin_bare = origin_host.rsplit(":", 1)[0] if ":" in origin_host else origin_host
    return any(
        (candidate.rsplit(":", 1)[0] if ":" in candidate else candidate) == origin_bare
        for candidate in allowed_hosts
    )


def session_token_from_handler(handler: BaseHTTPRequestHandler) -> str | None:
    raw = handler.headers.get("Cookie", "")
    for part in raw.split(";"):
        name, separator, value = part.strip().partition("=")
        if not (separator and name == "liteterm_remote" and value):
            continue
        if SESSION_STORE.validate(value):
            return value
    return None


def authenticated(handler: BaseHTTPRequestHandler) -> bool:
    return session_token_from_handler(handler) is not None


def selected_api_pid(handler: BaseHTTPRequestHandler) -> int | None:
    return SESSION_STORE.get_api_pid(session_token_from_handler(handler))


def set_selected_api_pid(handler: BaseHTTPRequestHandler, pid: int) -> bool:
    return SESSION_STORE.set_api_pid(session_token_from_handler(handler), pid)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt: str, *args) -> None:
        path = urllib.parse.urlsplit(self.path).path
        print(f"{self.address_string()} {self.command} {path}", flush=True)

    def do_GET(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        if parsed.path.startswith("/api/v1/") and self._is_websocket_upgrade():
            self._proxy_ws()
            return
        if parsed.path == "/":
            self._file("index.html", "text/html; charset=utf-8")
            return
        if parsed.path == "/app.js":
            self._file("app.js", "text/javascript; charset=utf-8")
            return
        if parsed.path == "/xterm.js":
            self._file("xterm.min.js", "text/javascript; charset=utf-8")
            return
        if parsed.path == "/xterm.css":
            self._file("xterm.css", "text/css; charset=utf-8")
            return
        if parsed.path == "/manifest.webmanifest":
            self._file("manifest.webmanifest", "application/manifest+json; charset=utf-8")
            return
        if parsed.path == "/icon-256.png":
            self._asset_file(ICONS / "256x256.png", "image/png")
            return
        if parsed.path == "/icon-512.png":
            self._asset_file(ICONS / "512x512.png", "image/png")
            return
        if parsed.path == "/auth-config":
            self._json(200, auth_manager().public_config(PUBLIC_MODE))
            return
        if parsed.path == "/meta":
            self._meta()
            return
        if parsed.path == "/api/v1/saved-ssh":
            self._saved_ssh()
            return
        if parsed.path.startswith("/api/v1/"):
            self._proxy("GET")
            return
        self._json(404, {"error": "not found", "code": "not_found"})

    def do_POST(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        if parsed.path == "/login":
            self._login()
            return
        if parsed.path == "/logout":
            self._logout(revoke_all=False)
            return
        if parsed.path == "/logout-all":
            self._logout(revoke_all=True)
            return
        if parsed.path == "/select-instance":
            self._select_instance()
            return
        if parsed.path == "/api/v1/saved-ssh/open":
            self._open_saved_ssh()
            return
        if parsed.path.startswith("/api/v1/"):
            self._proxy("POST")
            return
        self._json(404, {"error": "not found", "code": "not_found"})

    def do_DELETE(self) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        if parsed.path.startswith("/api/v1/"):
            self._proxy("DELETE")
            return
        self._json(404, {"error": "not found", "code": "not_found"})

    def _read_body(self, max_bytes: int) -> bytes | None:
        raw_length = self.headers.get("Content-Length")
        if raw_length is None or raw_length.strip() == "":
            return b""
        try:
            length = int(raw_length.strip())
        except ValueError:
            self._json(400, {"error": "无效 Content-Length", "code": "bad_request"})
            return None
        if length < 0:
            self._json(400, {"error": "无效 Content-Length", "code": "bad_request"})
            return None
        if length > max_bytes:
            self._json(413, {"error": f"请求体超过 {max_bytes} 字节", "code": "body_too_large"})
            return None
        return self.rfile.read(length) if length else b""

    def _send_security_headers(self) -> None:
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Content-Security-Policy", CSP_POLICY)

    def _build_cookie(self, value: str, max_age: int | None = None) -> str:
        parts = [f"liteterm_remote={value}", "HttpOnly", "SameSite=Strict", "Path=/"]
        if max_age is not None:
            parts.append(f"Max-Age={max_age}")
        if request_is_https(self):
            parts.append("Secure")
        return "; ".join(parts)

    def _login(self) -> None:
        ip = client_ip(self)
        allowed, retry_after = RATE_LIMITER.check(ip)
        if not allowed:
            self._json(
                429,
                {
                    "error": f"尝试过多，请 {retry_after} 秒后再试",
                    "code": "rate_limited",
                    "retry_after": retry_after,
                },
            )
            return
        raw_body = self._read_body(1024)
        if raw_body is None:
            return
        try:
            payload = json.loads(raw_body or b"{}")
            password = str(payload.get("password", ""))
            totp = str(payload.get("totp", ""))
        except (json.JSONDecodeError, UnicodeError, ValueError):
            self._json(400, {"error": "无效 JSON", "code": "bad_request"})
            return
        ok, error_message = auth_manager().verify(password, totp)
        if not ok:
            lock_secs = RATE_LIMITER.record_failure(ip)
            detail = f"{error_message}（已锁定 {lock_secs} 秒）" if lock_secs else error_message
            self._json(401, {"error": detail, "code": "unauthorized"})
            return
        RATE_LIMITER.clear(ip)
        session = SESSION_STORE.create(ip, self.headers.get("User-Agent", ""))
        body = json.dumps({"ok": True}).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self._send_security_headers()
        self.send_header("Set-Cookie", self._build_cookie(session))
        self.end_headers()
        self.wfile.write(body)

    def _logout(self, revoke_all: bool) -> None:
        token = session_token_from_handler(self)
        if token is None:
            self._json(401, {"error": "Unauthorized", "code": "unauthorized"})
            return
        if revoke_all:
            revoked = SESSION_STORE.revoke_all()
        else:
            revoked = 1 if SESSION_STORE.revoke(token) else 0
        body = json.dumps({"ok": True, "revoked": revoked}).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self._send_security_headers()
        self.send_header("Set-Cookie", self._build_cookie("", max_age=0))
        self.end_headers()
        self.wfile.write(body)

    def _saved_ssh(self) -> None:
        if not authenticated(self):
            self._json(401, {"error": "Unauthorized", "code": "unauthorized"})
            return
        try:
            self._json(200, {"groups": public_saved_ssh()})
        except (OSError, ValueError) as error:
            self._json(503, {"error": f"读取已保存的 SSH 失败: {error}", "code": "saved_ssh_unavailable"})

    def _open_saved_ssh(self) -> None:
        if not authenticated(self):
            self._json(401, {"error": "Unauthorized", "code": "unauthorized"})
            return
        raw_body = self._read_body(8192)
        if raw_body is None:
            return
        try:
            payload = json.loads(raw_body or b"{}")
            group = str(payload.get("group", ""))
            host_id = str(payload.get("host", ""))
            body = open_saved_request(group, host_id)
        except (json.JSONDecodeError, UnicodeError, TypeError, ValueError) as error:
            message = str(error) or "无效的已保存连接"
            status = 404 if message == "找不到这本书签" else 400
            self._json(status, {"error": message, "code": "bad_request" if status == 400 else "not_found"})
            return
        try:
            status, upstream_body, content_type = upstream_json(
                "POST",
                "/api/v1/tabs/ssh",
                body,
                preferred_pid=selected_api_pid(self),
            )
        except (OSError, urllib.error.URLError, TimeoutError, RuntimeError):
            self._json(502, {"error": "连不上本机 LiteTerm API", "code": "upstream_unavailable"})
            return
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(upstream_body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(upstream_body)

    def _select_instance(self) -> None:
        if not authenticated(self):
            self._json(401, {"error": "Unauthorized", "code": "unauthorized"})
            return
        raw_body = self._read_body(1024)
        if raw_body is None:
            return
        try:
            payload = json.loads(raw_body or b"{}")
            pid = int(payload.get("pid", 0))
        except (json.JSONDecodeError, UnicodeError, TypeError, ValueError):
            self._json(400, {"error": "无效 pid", "code": "bad_request"})
            return
        instances = discover_all()
        if not any(int(info["pid"]) == pid for info, _ in instances):
            self._json(404, {"error": "目标 LiteTerm 实例不存在或未开启 HTTP API", "code": "not_found"})
            return
        set_selected_api_pid(self, pid)
        try:
            self._json(200, meta(pid))
        except (OSError, ValueError, KeyError, RuntimeError) as error:
            self._json(503, {"error": f"切换实例失败: {error}", "code": "api_unavailable"})

    def _meta(self) -> None:
        if not authenticated(self):
            self._json(401, {"error": "Unauthorized", "code": "unauthorized"})
            return
        try:
            payload = meta(selected_api_pid(self))
        except (OSError, ValueError, KeyError, RuntimeError) as error:
            self._json(503, {"error": f"找不到正在运行的 Native API: {error}", "code": "api_unavailable"})
            return
        self._json(200, payload)

    def _is_websocket_upgrade(self) -> bool:
        return self.headers.get("Upgrade", "").strip().lower() == "websocket"

    def _proxy_ws(self) -> None:
        if not authenticated(self):
            print(f"{self.address_string()} WS {self.path} -> 401 unauthorized", flush=True)
            self._json(401, {"error": "Unauthorized", "code": "unauthorized"})
            return
        if not origin_matches_request(self):
            print(
                f"{self.address_string()} WS {self.path} -> 403 forbidden_origin "
                f"(origin={self.headers.get('Origin', '')} host={self.headers.get('Host', '')} "
                f"xfh={self.headers.get('X-Forwarded-Host', '')})",
                flush=True,
            )
            self._json(403, {"error": "拒绝跨站 WebSocket 来源", "code": "forbidden_origin"})
            return
        parsed = urllib.parse.urlsplit(self.path)
        if not allowed_api("WS", parsed.path, parsed.query):
            print(f"{self.address_string()} WS {parsed.path} -> 403 forbidden", flush=True)
            self._json(403, {"error": "这个最小页面不允许该操作", "code": "forbidden"})
            return
        ws_key = self.headers.get("Sec-WebSocket-Key", "").strip()
        if not ws_key:
            self._json(400, {"error": "缺少 Sec-WebSocket-Key", "code": "bad_request"})
            return
        try:
            info, token = discover(selected_api_pid(self))
        except (OSError, ValueError, KeyError, RuntimeError) as error:
            self._json(503, {"error": f"找不到正在运行的 Native API: {error}", "code": "api_unavailable"})
            return

        target = parsed.path
        if parsed.query:
            target = f"{target}?{parsed.query}"
        headers = [
            f"GET {target} HTTP/1.1",
            f"Host: 127.0.0.1:{info['port']}",
            "Upgrade: websocket",
            "Connection: Upgrade",
            f"Sec-WebSocket-Key: {ws_key}",
            f"Sec-WebSocket-Version: {self.headers.get('Sec-WebSocket-Version', '13').strip() or '13'}",
            f"Authorization: Bearer {token}",
        ]
        protocol = self.headers.get("Sec-WebSocket-Protocol", "").strip()
        if protocol:
            headers.append(f"Sec-WebSocket-Protocol: {protocol}")
        handshake = ("\r\n".join(headers) + "\r\n\r\n").encode("latin-1")

        upstream: socket.socket | None = None
        try:
            upstream = socket.create_connection(("127.0.0.1", info["port"]), timeout=UPSTREAM_TIMEOUT)
            upstream.sendall(handshake)
            head = bytearray()
            while b"\r\n\r\n" not in head:
                chunk = upstream.recv(4096)
                if not chunk:
                    raise OSError("上游 WebSocket 握手提前关闭")
                head.extend(chunk)
                if len(head) > 16384:
                    raise OSError("上游 WebSocket 握手响应头过大")
            sep = head.index(b"\r\n\r\n") + 4
            response_head = bytes(head[:sep])
            extra = bytes(head[sep:])
            status_line = response_head.split(b"\r\n", 1)[0]
            self.connection.sendall(response_head)
            if extra:
                self.connection.sendall(extra)
            if b" 101 " not in status_line:
                print(
                    f"{self.address_string()} WS {parsed.path} -> upstream "
                    f"{status_line.decode('latin-1', errors='replace')}",
                    flush=True,
                )
                upstream.settimeout(2.0)
                try:
                    while True:
                        chunk = upstream.recv(4096)
                        if not chunk:
                            break
                        self.connection.sendall(chunk)
                except OSError:
                    pass
                self.close_connection = True
                return

            self.close_connection = True
            upstream.settimeout(None)
            self.connection.settimeout(None)
            sockets = [self.connection, upstream]
            while True:
                readable, _, exceptional = select.select(sockets, [], sockets, 60.0)
                if exceptional:
                    break
                if not readable:
                    continue
                for sock in readable:
                    data = sock.recv(16384)
                    if not data:
                        return
                    peer = upstream if sock is self.connection else self.connection
                    peer.sendall(data)
        except OSError:
            self.close_connection = True
        finally:
            if upstream is not None:
                try:
                    upstream.close()
                except OSError:
                    pass

    def _proxy(self, method: str) -> None:
        if not authenticated(self):
            self._json(401, {"error": "Unauthorized", "code": "unauthorized"})
            return
        parsed = urllib.parse.urlsplit(self.path)
        if not allowed_api(method, parsed.path, parsed.query):
            self._json(403, {"error": "这个最小页面不允许该操作", "code": "forbidden"})
            return
        raw_body = self._read_body(MAX_BODY)
        if raw_body is None:
            return
        body = raw_body if raw_body else None
        if method == "POST" and parsed.path in {"/api/v1/tabs/local", "/api/v1/tabs/ssh"}:
            try:
                body = sanitize_open_body(parsed.path, body)
            except ValueError as error:
                self._json(400, {"error": str(error), "code": "bad_request"})
                return
        if method == "POST" and parsed.path.endswith("/write"):
            body = sanitize_write_body(body)
            if body is None:
                self._json(200, {"ok": True})
                return
        try:
            info, token = discover(selected_api_pid(self))
        except (OSError, ValueError, KeyError, RuntimeError) as error:
            self._json(503, {"error": f"找不到正在运行的 Native API: {error}", "code": "api_unavailable"})
            return
        upstream = f"http://127.0.0.1:{info['port']}{parsed.path}"
        if parsed.query:
            upstream = f"{upstream}?{parsed.query}"
        request = urllib.request.Request(upstream, data=body, method=method)
        request.add_header("Authorization", f"Bearer {token}")
        if body is not None:
            request.add_header("Content-Type", self.headers.get("Content-Type", "application/json"))
        try:
            with urllib.request.urlopen(request, timeout=UPSTREAM_TIMEOUT) as response:
                payload = response.read()
                status = response.status
                content_type = response.headers.get("Content-Type", "application/json")
        except urllib.error.HTTPError as error:
            payload = error.read()
            status = error.code
            content_type = error.headers.get("Content-Type", "application/json")
        except (urllib.error.URLError, TimeoutError, OSError):
            self._json(502, {"error": "连不上本机 LiteTerm API", "code": "upstream_unavailable"})
            return
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Cache-Control", "no-store")
        self._send_security_headers()
        self.end_headers()
        self.wfile.write(payload)

    def _asset_file(self, path: Path, content_type: str) -> None:
        if not path.is_file():
            self._json(404, {"error": "not found", "code": "not_found"})
            return
        payload = path.read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Cache-Control", "public, max-age=86400")
        self._send_security_headers()
        self.end_headers()
        self.wfile.write(payload)

    def _file(self, name: str, content_type: str) -> None:
        path = STATIC / name
        if not path.is_file():
            self._json(404, {"error": "not found", "code": "not_found"})
            return
        payload = path.read_bytes()
        if name == "xterm.min.js":
            payload = payload.replace(b"\n//# sourceMappingURL=xterm.js.map\n", b"\n")
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Cache-Control", "no-store")
        self._send_security_headers()
        self.end_headers()
        self.wfile.write(payload)

    def _json(self, status: int, payload: dict) -> None:
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self._send_security_headers()
        self.end_headers()
        self.wfile.write(body)


def allowed_api(method: str, path: str, query: str) -> bool:
    parts = [part for part in path.split("/") if part]
    # ["api", "v1", "tabs"]、["api", "v1", "tabs", "local"|"ssh"]
    # 或 ["api", "v1", "tabs", id] / ["api", "v1", "tabs", id, "read"|"write"]
    if parts[:3] != ["api", "v1", "tabs"]:
        return False
    if len(parts) == 3:
        return method == "GET" and query == ""
    if len(parts) == 4 and parts[3] in {"local", "ssh"}:
        return method == "POST" and query == ""
    if len(parts) == 4 and safe_id(parts[3]):
        return method == "DELETE" and safe_query(query, {"pane_id"})
    if len(parts) != 5 or not safe_id(parts[3]):
        return False
    action = parts[4]
    if method == "GET" and action == "read":
        return safe_query(query, {"pane_id", "cursor", "stream_id", "limit", "raw"})
    if method == "GET" and action == "snapshot":
        return safe_query(query, {"pane_id", "history_lines"})
    if method == "WS" and action == "ws":
        return safe_query(query, {"pane_id", "history_lines"})
    if method == "POST" and action == "write":
        return safe_query(query, {"pane_id"})
    return False


def upstream_json(
    method: str,
    path: str,
    body: bytes | None,
    preferred_pid: int | None = None,
) -> tuple[int, bytes, str]:
    info, token = discover(preferred_pid)
    request = urllib.request.Request(
        f"http://127.0.0.1:{info['port']}{path}",
        data=body,
        method=method,
    )
    request.add_header("Authorization", f"Bearer {token}")
    if body is not None:
        request.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(request, timeout=UPSTREAM_TIMEOUT) as response:
            payload = response.read()
            content_type = response.headers.get("Content-Type", "application/json")
            return response.status, payload, content_type
    except urllib.error.HTTPError as error:
        payload = error.read()
        content_type = error.headers.get("Content-Type", "application/json")
        return error.code, payload, content_type


def _toml_string(value: str) -> str:
    if len(value) >= 2 and value[0] == value[-1] == "'":
        return value[1:-1]
    if not (len(value) >= 2 and value[0] == value[-1] == '"'):
        return value
    body = value[1:-1]
    output: list[str] = []
    index = 0
    while index < len(body):
        if body[index] == "\\" and index + 1 < len(body):
            escaped = body[index + 1]
            output.append({"n": "\n", "t": "\t", "r": "\r", "\\": "\\", '"': '"'}.get(escaped, escaped))
            index += 2
            continue
        output.append(body[index])
        index += 1
    return "".join(output)


def load_saved_hosts() -> list[dict]:
    text = (CONFIG_DIR / "connections.toml").read_text(encoding="utf-8")
    groups: dict[str, dict] = {}
    current_group: str | None = None
    current_host: dict | None = None
    group_header = re.compile(r"\[groups\.([A-Za-z0-9_-]+)\]")
    host_header = re.compile(r'\[groups\.([A-Za-z0-9_-]+)\.hosts\."((?:\\.|[^"\\])*)"\]')
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        host_match = host_header.fullmatch(line)
        if host_match:
            group_id = host_match.group(1)
            host_id = _toml_string(f'"{host_match.group(2)}"')
            current_group = group_id
            current_host = {"id": host_id, "group": group_id}
            groups.setdefault(group_id, {"id": group_id, "label": group_id, "hosts": {}})
            groups[group_id]["hosts"][host_id] = current_host
            continue
        group_match = group_header.fullmatch(line)
        if group_match:
            current_group = group_match.group(1)
            current_host = None
            groups.setdefault(current_group, {"id": current_group, "label": current_group, "hosts": {}})
            continue
        if current_group is None or "=" not in line:
            continue
        key, value = (part.strip() for part in line.split("=", 1))
        if value in {"true", "false"}:
            parsed: object = value == "true"
        elif re.fullmatch(r"-?\d+", value):
            parsed = int(value)
        else:
            parsed = _toml_string(value)
        target = current_host if current_host is not None else groups[current_group]
        target[key] = parsed
    ordered = []
    for group in groups.values():
        hosts = list(group["hosts"].values())
        group = {**group, "hosts": hosts}
        ordered.append(group)
    return ordered


def credential_index() -> set[str]:
    path = CONFIG_DIR / "credentials.enc"
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError, UnicodeError):
        return set()
    if not isinstance(payload, dict):
        return set()
    return {str(key) for key in payload}


def credential_key(user: str, host: str, port: int) -> str:
    return f"{user}_{host}_{port}"


def derive_credential_key() -> bytes:
    hostname = os.uname().nodename or socket.gethostname()
    username = pwd.getpwuid(os.getuid()).pw_name or getpass.getuser()
    salt = f"liteterm-v1-{hostname}-{username}".encode()
    return hashlib.pbkdf2_hmac(
        "sha256",
        b"liteterm-credential-store",
        salt,
        100_000,
        dklen=32,
    )


def retrieve_saved_password(user: str, host: str, port: int) -> str | None:
    path = CONFIG_DIR / "credentials.enc"
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError, UnicodeError):
        return None
    encoded = payload.get(credential_key(user, host, port)) if isinstance(payload, dict) else None
    if not isinstance(encoded, str) or not encoded:
        return None
    raw = bytes.fromhex(encoded)
    if len(raw) < 28:
        return None
    from cryptography.hazmat.primitives.ciphers.aead import AESGCM

    try:
        plain = AESGCM(derive_credential_key()).decrypt(raw[:12], raw[28:] + raw[12:28], b"")
    except Exception:
        return None
    return plain.decode("utf-8")


def public_saved_ssh() -> list[dict]:
    stored = credential_index()
    groups = []
    for group in load_saved_hosts():
        hosts = []
        for host in group["hosts"]:
            port = int(host.get("port") or 22)
            user = str(host.get("user", ""))
            address = str(host.get("host", ""))
            hosts.append(
                {
                    "id": host["id"],
                    "label": str(host.get("label") or address),
                    "host": address,
                    "port": port,
                    "user": user,
                    "auth": str(host.get("auth") or "agent"),
                    "has_password": credential_key(user, address, port) in stored,
                    "proxy_jump": bool(str(host.get("proxy_jump") or "").strip()),
                }
            )
        groups.append({"id": group["id"], "label": str(group.get("label") or group["id"]), "hosts": hosts})
    return groups


def find_saved_host(group_id: str, host_id: str) -> dict:
    for group in load_saved_hosts():
        if group["id"] != group_id:
            continue
        for host in group["hosts"]:
            if host["id"] == host_id:
                return host
    raise ValueError("找不到这本书签")


def open_saved_request(group_id: str, host_id: str) -> bytes:
    host = find_saved_host(group_id, host_id)
    if str(host.get("proxy_jump") or "").strip():
        raise ValueError("这本书签配置了跳板机，当前接口还不支持")
    address = str(host.get("host", "")).strip()
    user = str(host.get("user", "")).strip()
    port = int(host.get("port") or 22)
    if not address or not user:
        raise ValueError("书签缺少 host 或 user")
    auth = str(host.get("auth") or "agent")
    request: dict[str, object] = {"host": address, "user": user, "port": port}
    if auth in {"keyring", "password"}:
        password = retrieve_saved_password(user, address, port)
        if not password:
            raise ValueError("这本书签没有已保存的密码")
        request["password"] = password
        request["auth_method"] = "password"
    elif auth == "key":
        key_path = str(host.get("key_path") or "").strip()
        if key_path:
            request["key_path"] = key_path
        request["auth_method"] = "key" if key_path else "agent"
    else:
        request["auth_method"] = "agent"
    return json.dumps(request, ensure_ascii=False).encode("utf-8")


def sanitize_open_body(path: str, body: bytes | None) -> bytes:
    try:
        payload = json.loads(body or b"{}")
    except (json.JSONDecodeError, UnicodeError):
        raise ValueError("无效 JSON 请求体") from None
    if not isinstance(payload, dict):
        raise ValueError("请求体必须是 JSON 对象")
    if path.endswith("/local"):
        shell_path = payload.get("shell_path")
        if shell_path is None:
            return b"{}"
        if not isinstance(shell_path, str) or not shell_path.startswith("/") or "\x00" in shell_path:
            raise ValueError("shell_path 必须是绝对路径")
        return json.dumps({"shell_path": shell_path}, ensure_ascii=False).encode("utf-8")

    host = str(payload.get("host", "")).strip()
    user = str(payload.get("user", "")).strip()
    if not host or not user or "\x00" in host or "\x00" in user:
        raise ValueError("host 和 user 不能为空")
    try:
        port = int(payload.get("port") or 22)
    except (TypeError, ValueError):
        raise ValueError("端口无效") from None
    if not 1 <= port <= 65535:
        raise ValueError("端口无效")
    opened: dict[str, object] = {"host": host, "user": user, "port": port}
    password = payload.get("password")
    key_path = payload.get("key_path")
    if isinstance(password, str) and password:
        opened["password"] = password
        opened["auth_method"] = "password"
    elif isinstance(key_path, str) and key_path.startswith("/"):
        opened["key_path"] = key_path
        opened["auth_method"] = "key"
    else:
        opened["auth_method"] = "agent"
    return json.dumps(opened, ensure_ascii=False).encode("utf-8")


def sanitize_write_body(body: bytes | None) -> bytes | None:
    if not body:
        return body
    try:
        payload = json.loads(body)
        data = payload.get("data")
    except (json.JSONDecodeError, UnicodeError, AttributeError):
        return body
    if not isinstance(data, str):
        return body
    cleaned = _TERMINAL_REPLY.sub("", data)
    dangling = re.search(r"\x1b(?:\][^\x07\x1b]*|P.*|\[[0-9;?>]*)$", cleaned)
    if dangling:
        cleaned = cleaned[: dangling.start()]
    if cleaned == "":
        return None
    if cleaned == data:
        return body
    payload["data"] = cleaned
    return json.dumps(payload, ensure_ascii=False).encode("utf-8")


def safe_id(value: str) -> bool:
    return 1 <= len(value) <= 80 and all(char.isalnum() or char in "-_" for char in value)


def safe_query(query: str, allowed: set[str]) -> bool:
    if not query:
        return True
    for key, value in urllib.parse.parse_qsl(query, keep_blank_values=True):
        if key not in allowed:
            return False
        if key == "pane_id" and not safe_id(value):
            return False
        if key in {"cursor", "stream_id", "limit", "history_lines"} and not value.isdigit():
            return False
        if key == "raw" and value not in {"true", "false"}:
            return False
        if key == "limit" and int(value) > 262144:
            return False
        if key == "history_lines" and int(value) > 2000:
            return False
    return True


def main() -> None:
    global FORCE_SECURE_COOKIE, PUBLIC_MODE, DEFAULT_API_PID, DEFAULT_API_PORT
    parser = argparse.ArgumentParser(description="LiteTerm 远程控制台（支持内网直连与公网穿透安全登录）")
    parser.add_argument("--host", default=None, help="监听地址（默认内网 0.0.0.0；--public 模式下默认 127.0.0.1）")
    parser.add_argument("--port", type=int, default=19528)
    parser.add_argument("--api-pid", type=int, default=None, help="默认连接的 LiteTerm 进程 PID")
    parser.add_argument("--api-port", type=int, default=None, help="默认连接的 LiteTerm API 端口")
    parser.add_argument("--public", action="store_true", help="公网穿透模式：默认仅绑定 127.0.0.1 并强制 Secure Cookie")
    parser.add_argument("--secure-cookie", action="store_true", help="强制给登录 Cookie 附带 Secure 属性")
    parser.add_argument("--init-auth", action="store_true", help="交互式初始化持久化强口令与可选 TOTP 2FA")
    parser.add_argument("--enable-totp", action="store_true", help="开启或重置 TOTP 6 位动态验证码")
    parser.add_argument("--disable-totp", action="store_true", help="关闭 TOTP 6 位动态验证码")
    parser.add_argument("--auth-status", action="store_true", help="查看当前持久化认证与 2FA 状态")
    args = parser.parse_args()

    if args.init_auth:
        auth.interactive_init_auth(CONFIG_DIR)
        return
    if args.enable_totp:
        auth.toggle_totp(CONFIG_DIR, True)
        return
    if args.disable_totp:
        auth.toggle_totp(CONFIG_DIR, False)
        return
    if args.auth_status:
        auth.print_auth_status(CONFIG_DIR)
        return

    PUBLIC_MODE = bool(args.public)
    FORCE_SECURE_COOKIE = bool(args.secure_cookie or PUBLIC_MODE)
    bind_host = args.host if args.host is not None else ("127.0.0.1" if PUBLIC_MODE else "0.0.0.0")
    DEFAULT_API_PID = args.api_pid
    DEFAULT_API_PORT = args.api_port

    manager = auth_manager()
    instances = discover_all()
    if not instances:
        raise SystemExit("未发现正在运行的 LiteTerm HTTP API 实例")
    active_info, _token = discover()
    api_pids = {int(item[0]["pid"]) for item in instances}
    others = [pid for pid in liteterm_pids() if pid not in api_pids]
    server = ThreadingHTTPServer((bind_host, args.port), Handler)
    for item_info, _ in instances:
        mark = "*" if item_info["pid"] == active_info["pid"] else " "
        print(f"API[{mark}] pid {item_info['pid']} port {item_info['port']}", flush=True)
    if others:
        print(
            "OTHER " + ", ".join(str(pid) for pid in others) + " 没有 HTTP API，本页控制不了它",
            flush=True,
        )
    print(f"LISTEN http://127.0.0.1:{args.port}/", flush=True)
    if bind_host != "127.0.0.1":
        for ip in lan_ips():
            print(f"LISTEN http://{ip}:{args.port}/", flush=True)
    if manager.is_persistent:
        mode = "持久化口令 + TOTP 2FA" if manager.totp_required else "持久化口令（未开 2FA）"
        print(f"AUTH {mode} ({manager.auth_path})", flush=True)
    else:
        if PUBLIC_MODE:
            print("WARN 公网模式建议先运行 --init-auth 设置持久化强口令与 2FA", flush=True)
        print(f"GATE {manager.ephemeral_password}", flush=True)
    if PUBLIC_MODE:
        print("MODE public (127.0.0.1 + Secure Cookie + CSP + Origin校验)", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("停止远程控制台", flush=True)
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
