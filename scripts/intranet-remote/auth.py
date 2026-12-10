"""LiteTerm 远程控制台公网安全认证模块（纯 Python 标准库）。

提供：
1. 持久化加盐 PBKDF2-HMAC-SHA256 口令哈希存储（~/.config/guishell/remote-auth.json，0600 权限）；
2. RFC 6238 TOTP 6 位动态二步验证（带 ±30s 容差与防重放）；
3. 阶梯退避防爆破限流器（单 IP + 全局熔断）；
4. 线程安全的多设备会话管理（单设备登出 / 一键踢出全部设备）。
"""

from __future__ import annotations

import base64
import datetime
import getpass
import hashlib
import hmac
import json
import os
import secrets
import shutil
import socket
import struct
import subprocess
import threading
import time
import urllib.parse
from pathlib import Path

AUTH_FILE_NAME = "remote-auth.json"
PBKDF2_ITERATIONS = 200_000
MIN_PASSWORD_LENGTH = 10
TOTP_PERIOD = 30
TOTP_DIGITS = 6
TOTP_WINDOW = 1

SESSION_IDLE_TTL = 7 * 24 * 3600
SESSION_MAX_TTL = 30 * 24 * 3600
MAX_SESSIONS = 64


def _ensure_private_dir(path: Path) -> None:
    if path.exists():
        if path.is_symlink() or not path.is_dir():
            raise OSError(f"配置目录不是普通目录: {path}")
    else:
        path.mkdir(parents=True, mode=0o700, exist_ok=True)
    os.chmod(path, 0o700)


def _atomic_write_private(path: Path, data: bytes) -> None:
    _ensure_private_dir(path.parent)
    tmp_path = path.with_name(f".{path.name}.{secrets.token_hex(8)}.tmp")
    fd = os.open(tmp_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.chmod(tmp_path, 0o600)
        os.replace(tmp_path, path)
    except Exception:
        try:
            tmp_path.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def hash_password(password: str, salt: bytes | None = None, iterations: int = PBKDF2_ITERATIONS) -> tuple[str, str]:
    raw_salt = salt if salt is not None else secrets.token_bytes(16)
    digest = hashlib.pbkdf2_hmac("sha256", password.encode("utf-8"), raw_salt, iterations, dklen=32)
    return raw_salt.hex(), digest.hex()


def verify_password_hash(password: str, salt_hex: str, hash_hex: str, iterations: int) -> bool:
    try:
        raw_salt = bytes.fromhex(salt_hex)
        expected = bytes.fromhex(hash_hex)
    except ValueError:
        return False
    candidate = hashlib.pbkdf2_hmac("sha256", password.encode("utf-8"), raw_salt, iterations, dklen=len(expected))
    return hmac.compare_digest(candidate, expected)


def generate_totp_secret() -> str:
    # 160 bit 随机密钥，标准无填充 Base32，兼容全部主流验证器。
    return base64.b32encode(secrets.token_bytes(20)).decode("ascii").rstrip("=")


def totp_code_for_step(secret: str, step: int, digits: int = TOTP_DIGITS) -> str:
    padded = secret.strip().upper().replace(" ", "")
    rem = len(padded) % 8
    if rem:
        padded += "=" * (8 - rem)
    key = base64.b32decode(padded, casefold=True)
    msg = struct.pack(">Q", step)
    digest = hmac.new(key, msg, hashlib.sha1).digest()
    offset = digest[-1] & 0x0F
    code_int = struct.unpack(">I", digest[offset : offset + 4])[0] & 0x7FFFFFFF
    return str(code_int % (10**digits)).zfill(digits)


def build_totp_uri(secret: str, account: str, issuer: str = "LiteTerm") -> str:
    label = urllib.parse.quote(f"{issuer}:{account}")
    params = urllib.parse.urlencode(
        {
            "secret": secret,
            "issuer": issuer,
            "algorithm": "SHA1",
            "digits": str(TOTP_DIGITS),
            "period": str(TOTP_PERIOD),
        }
    )
    return f"otpauth://totp/{label}?{params}"


def render_ascii_qr(text: str) -> str | None:
    if not shutil.which("qrencode"):
        return None
    try:
        return subprocess.check_output(["qrencode", "-t", "ANSIUTF8", text], text=True)
    except (OSError, subprocess.CalledProcessError):
        return None


class AuthManager:
    """管理持久化口令/临时口令 + TOTP 2FA 验证。"""

    def __init__(self, config_dir: Path, env_password: str | None = None) -> None:
        self.config_dir = config_dir
        self.auth_path = config_dir / AUTH_FILE_NAME
        self._lock = threading.Lock()
        self._used_totp: dict[tuple[int, str], float] = {}

        self._persistent_record: dict | None = self._load_persistent()
        self._ephemeral_password: str | None = None
        if self._persistent_record is None:
            self._ephemeral_password = env_password or secrets.token_urlsafe(12)

    def _load_persistent(self) -> dict | None:
        if not self.auth_path.is_file():
            return None
        try:
            payload = json.loads(self.auth_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError, UnicodeError) as error:
            raise RuntimeError(f"无法读取认证配置 {self.auth_path}: {error}") from None
        if not isinstance(payload, dict):
            raise RuntimeError(f"认证配置格式无效: {self.auth_path}")
        if not payload.get("password_salt") or not payload.get("password_hash"):
            raise RuntimeError(f"认证配置缺少口令哈希: {self.auth_path}")
        return payload

    @property
    def is_persistent(self) -> bool:
        return self._persistent_record is not None

    @property
    def totp_required(self) -> bool:
        return bool(self._persistent_record and self._persistent_record.get("totp_enabled"))

    @property
    def ephemeral_password(self) -> str | None:
        return self._ephemeral_password

    def public_config(self, public_mode: bool) -> dict:
        return {
            "persistent": self.is_persistent,
            "totp_required": self.totp_required,
            "public_mode": public_mode,
        }

    def verify(self, password: str, totp_code: str = "") -> tuple[bool, str]:
        if not isinstance(password, str) or not password:
            return False, "请输入口令"
        if self._persistent_record is not None:
            salt = str(self._persistent_record.get("password_salt", ""))
            expected_hash = str(self._persistent_record.get("password_hash", ""))
            iterations = int(self._persistent_record.get("iterations") or PBKDF2_ITERATIONS)
            if not verify_password_hash(password, salt, expected_hash, iterations):
                return False, "口令错误"
            if self.totp_required:
                return self._verify_totp(totp_code)
            return True, ""

        if self._ephemeral_password is None:
            return False, "服务端未初始化登录口令"
        if not hmac.compare_digest(password, self._ephemeral_password):
            return False, "口令错误"
        return True, ""

    def _verify_totp(self, code: str) -> tuple[bool, str]:
        cleaned = (code or "").strip().replace(" ", "")
        if len(cleaned) != TOTP_DIGITS or not cleaned.isdigit():
            return False, "请输入 6 位动态验证码"
        secret = str((self._persistent_record or {}).get("totp_secret") or "")
        if not secret:
            return False, "服务端 2FA 配置缺失"

        now = time.time()
        current_step = int(now // TOTP_PERIOD)
        with self._lock:
            # 清理超过 3 个周期的已用记录。
            cutoff = now - TOTP_PERIOD * 4
            expired = [key for key, stamp in self._used_totp.items() if stamp < cutoff]
            for key in expired:
                self._used_totp.pop(key, None)

            for offset in range(-TOTP_WINDOW, TOTP_WINDOW + 1):
                step = current_step + offset
                if step < 0:
                    continue
                try:
                    expected = totp_code_for_step(secret, step)
                except ValueError:
                    return False, "服务端 2FA 密钥无效"
                if hmac.compare_digest(cleaned, expected):
                    replay_key = (step, cleaned)
                    if replay_key in self._used_totp:
                        return False, "该动态验证码已使用，请等待下一次刷新"
                    self._used_totp[replay_key] = now
                    return True, ""
        return False, "动态验证码错误或已过期"


class RateLimiter:
    """线程安全的阶梯封禁防爆破限流器（单 IP + 全局熔断）。"""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._ip_failures: dict[str, list[float]] = {}
        self._ip_lock_until: dict[str, float] = {}
        self._global_failures: list[float] = []
        self._global_lock_until: float = 0.0

    def check(self, ip: str) -> tuple[bool, int]:
        now = time.monotonic()
        with self._lock:
            if now < self._global_lock_until:
                return False, max(1, int(self._global_lock_until - now))
            lock_until = self._ip_lock_until.get(ip, 0.0)
            if now < lock_until:
                return False, max(1, int(lock_until - now))
            return True, 0

    def record_failure(self, ip: str) -> int:
        now = time.monotonic()
        with self._lock:
            recent_ip = [stamp for stamp in self._ip_failures.get(ip, []) if now - stamp < 300]
            recent_ip.append(now)
            self._ip_failures[ip] = recent_ip

            lock_seconds = 0
            if len(recent_ip) >= 10:
                lock_seconds = 900
            elif len(recent_ip) >= 5:
                lock_seconds = 60
            if lock_seconds:
                self._ip_lock_until[ip] = max(self._ip_lock_until.get(ip, 0.0), now + lock_seconds)

            self._global_failures = [stamp for stamp in self._global_failures if now - stamp < 60]
            self._global_failures.append(now)
            if len(self._global_failures) >= 30:
                self._global_lock_until = max(self._global_lock_until, now + 60)
                lock_seconds = max(lock_seconds, 60)
            return lock_seconds

    def clear(self, ip: str) -> None:
        with self._lock:
            self._ip_failures.pop(ip, None)
            self._ip_lock_until.pop(ip, None)


class SessionStore:
    """线程安全的 Cookie 会话表，支持单设备登出与一键踢出全部设备。"""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._sessions: dict[str, dict[str, object]] = {}

    def _prune_locked(self, now: float) -> None:
        expired = [
            token
            for token, state in self._sessions.items()
            if now - float(state.get("last_seen", 0.0)) > SESSION_IDLE_TTL
            or now - float(state.get("created_at", 0.0)) > SESSION_MAX_TTL
        ]
        for token in expired:
            self._sessions.pop(token, None)

    def create(self, ip: str, user_agent: str) -> str:
        now = time.monotonic()
        token = secrets.token_urlsafe(32)
        with self._lock:
            self._prune_locked(now)
            while len(self._sessions) >= MAX_SESSIONS:
                oldest = min(self._sessions, key=lambda key: float(self._sessions[key].get("last_seen", 0.0)))
                self._sessions.pop(oldest, None)
            self._sessions[token] = {
                "created_at": now,
                "last_seen": now,
                "ip": ip,
                "ua": user_agent[:120],
                "api_pid": None,
            }
        return token

    def validate(self, token: str | None) -> bool:
        if not token:
            return False
        now = time.monotonic()
        with self._lock:
            self._prune_locked(now)
            state = self._sessions.get(token)
            if state is None:
                return False
            state["last_seen"] = now
            return True

    def get_api_pid(self, token: str | None) -> int | None:
        if not token:
            return None
        with self._lock:
            state = self._sessions.get(token)
            if not state:
                return None
            pid = state.get("api_pid")
            return int(pid) if isinstance(pid, int) else None

    def set_api_pid(self, token: str | None, pid: int) -> bool:
        if not token:
            return False
        with self._lock:
            state = self._sessions.get(token)
            if not state:
                return False
            state["api_pid"] = pid
            return True

    def revoke(self, token: str | None) -> bool:
        if not token:
            return False
        with self._lock:
            return self._sessions.pop(token, None) is not None

    def revoke_all(self) -> int:
        with self._lock:
            count = len(self._sessions)
            self._sessions.clear()
            return count

    def count(self) -> int:
        now = time.monotonic()
        with self._lock:
            self._prune_locked(now)
            return len(self._sessions)


def interactive_init_auth(config_dir: Path) -> None:
    auth_path = config_dir / AUTH_FILE_NAME
    print("=== 初始化 LiteTerm 公网远程登录凭证 ===")
    print(f"配置文件：{auth_path}（仅本用户 0600 可读写，口令经加盐 PBKDF2 哈希保存）")
    while True:
        first = getpass.getpass(f"请设置强口令（至少 {MIN_PASSWORD_LENGTH} 位）：")
        if len(first) < MIN_PASSWORD_LENGTH:
            print(f"口令长度不足 {MIN_PASSWORD_LENGTH} 位，请重新输入。")
            continue
        second = getpass.getpass("请再次输入确认口令：")
        if first != second:
            print("两次输入的口令不一致，请重新输入。")
            continue
        break

    answer = input("是否开启 6 位动态二步验证 TOTP 2FA（推荐公网开启）？[Y/n] ").strip().lower()
    enable_totp = answer in {"", "y", "yes"}

    salt_hex, hash_hex = hash_password(first)
    account = f"{getpass.getuser()}@{socket.gethostname()}"
    record: dict[str, object] = {
        "version": 1,
        "password_salt": salt_hex,
        "password_hash": hash_hex,
        "iterations": PBKDF2_ITERATIONS,
        "totp_enabled": enable_totp,
        "totp_issuer": "LiteTerm",
        "totp_account": account,
        "updated_at": datetime.datetime.now(datetime.timezone.utc).isoformat(),
    }

    totp_secret = ""
    if enable_totp:
        totp_secret = generate_totp_secret()
        record["totp_secret"] = totp_secret

    _atomic_write_private(auth_path, json.dumps(record, ensure_ascii=False, indent=2).encode("utf-8"))
    print(f"\n已保存持久化认证配置：{auth_path}")

    if enable_totp:
        uri = build_totp_uri(totp_secret, account)
        print("\n--- 请在手机身份验证器（Google / Microsoft Authenticator / 腾讯身份验证器）中添加 ---")
        qr = render_ascii_qr(uri)
        if qr:
            print(qr)
        print(f"手动录入密钥（Base32）：{totp_secret}")
        print(f"otpauth URI：{uri}")
        print("（添加完成后，可立即输入验证器当前 6 位码做一次自检，直接回车跳过）")
        probe = input("测试 6 位动态码：").strip()
        if probe:
            manager = AuthManager(config_dir)
            ok, message = manager.verify(first, probe)
            print("验证成功！" if ok else f"验证未通过：{message}")


def toggle_totp(config_dir: Path, enable: bool) -> None:
    auth_path = config_dir / AUTH_FILE_NAME
    if not auth_path.is_file():
        raise SystemExit(f"尚未初始化持久化认证配置，请先运行 --init-auth（未找到 {auth_path}）")
    record = json.loads(auth_path.read_text(encoding="utf-8"))
    record["totp_enabled"] = enable
    record["updated_at"] = datetime.datetime.now(datetime.timezone.utc).isoformat()
    if enable:
        secret = generate_totp_secret()
        record["totp_secret"] = secret
        account = str(record.get("totp_account") or f"{getpass.getuser()}@{socket.gethostname()}")
        _atomic_write_private(auth_path, json.dumps(record, ensure_ascii=False, indent=2).encode("utf-8"))
        uri = build_totp_uri(secret, account)
        print("已开启并生成新的 TOTP 2FA 密钥：")
        qr = render_ascii_qr(uri)
        if qr:
            print(qr)
        print(f"手动录入密钥（Base32）：{secret}")
        print(f"otpauth URI：{uri}")
    else:
        record.pop("totp_secret", None)
        _atomic_write_private(auth_path, json.dumps(record, ensure_ascii=False, indent=2).encode("utf-8"))
        print("已关闭 TOTP 2FA（仅保留持久化强口令）。")


def print_auth_status(config_dir: Path) -> None:
    auth_path = config_dir / AUTH_FILE_NAME
    if not auth_path.is_file():
        print(f"持久化认证：未配置（{auth_path} 不存在，当前会使用临时随机口令或 LITETERM_REMOTE_GATE）")
        return
    record = json.loads(auth_path.read_text(encoding="utf-8"))
    print(f"持久化认证：已启用（{auth_path}）")
    print(f"TOTP 2FA：{'已开启' if record.get('totp_enabled') else '未开启'}")
    print(f"更新时间：{record.get('updated_at', '未知')}")
