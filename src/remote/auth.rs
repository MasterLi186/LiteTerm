//! 原生 Rust 远程控制认证、Ed25519 设备身份、RFC 6238 TOTP 2FA 与防爆破会话管理。

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use fs2::FileExt;
use liteterm_native_api::relay_protocol::{
    derive_device_id, derive_ed25519_public_key, sign_relay_challenge,
};
use openssl::{
    hash::MessageDigest, pkcs5::pbkdf2_hmac, pkey::PKey, rand::rand_bytes, sign::Signer,
};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

pub const REMOTE_AUTH_FILE_NAME: &str = "remote-auth.json";
pub const DEVICE_KEY_FILE_NAME: &str = "remote-device.key";
pub const MAX_DEVICE_SLOTS: usize = 16;
pub const PBKDF2_ITERATIONS: usize = 200_000;
pub const MIN_PASSWORD_LEN: usize = 10;
const TOTP_PERIOD: u64 = 30;
const TOTP_DIGITS: u32 = 6;
const TOTP_WINDOW: i64 = 1;
const SESSION_IDLE_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
const SESSION_MAX_TTL: Duration = Duration::from_secs(30 * 24 * 3600);
const MAX_SESSIONS: usize = 64;

fn lock_mutex<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn ensure_private_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("配置目录不是普通目录: {}", path.display()),
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(path)?;
            }
            #[cfg(not(unix))]
            fs::create_dir_all(path)?;
        }
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn atomic_write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "缺少父目录"))?;
    ensure_private_dir(parent)?;
    let mut nonce = [0_u8; 8];
    let _ = rand_bytes(&mut nonce);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "无效文件名"))?;
    let tmp_path = path.with_file_name(format!(".{file_name}.{}.tmp", hex::encode(nonce)));

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp_path)?;
    let result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        drop(file);
        fs::rename(&tmp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

fn random_bytes_vec(len: usize) -> Result<Vec<u8>, String> {
    let mut buf = vec![0_u8; len];
    rand_bytes(&mut buf).map_err(|error| format!("生成随机数失败: {error}"))?;
    Ok(buf)
}

fn random_urlsafe(byte_len: usize) -> Result<String, String> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    Ok(URL_SAFE_NO_PAD.encode(random_bytes_vec(byte_len)?))
}

// ---------------------------------------------------------------------------
// Ed25519 设备身份（多实例跨进程文件锁槽位，每窗口拥有独立永久固定公网地址）
// ---------------------------------------------------------------------------

fn device_slot_paths(config_dir: &Path, slot: usize) -> (PathBuf, PathBuf) {
    if slot <= 1 {
        (
            config_dir.join("remote-device.lock"),
            config_dir.join(DEVICE_KEY_FILE_NAME),
        )
    } else {
        (
            config_dir.join(format!("remote-device-{slot}.lock")),
            config_dir.join(format!("remote-device-{slot}.key")),
        )
    }
}

fn is_lock_contended(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
        || error.raw_os_error() == fs2::lock_contended_error().raw_os_error()
}

fn try_acquire_slot_lock(lock_path: &Path) -> io::Result<Option<File>> {
    if let Ok(meta) = fs::symlink_metadata(lock_path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("设备槽位锁文件不是普通文件: {}", lock_path.display()),
            ));
        }
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(lock_path)?;
    match file.try_lock_exclusive() {
        Ok(()) => Ok(Some(file)),
        Err(error) if is_lock_contended(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn generate_ephemeral_keypair() -> Result<([u8; 32], [u8; 32], String), String> {
    let mut private_key_raw = [0_u8; 32];
    rand_bytes(&mut private_key_raw)
        .map_err(|error| format!("生成 Ed25519 设备密钥失败: {error}"))?;
    let public_key_raw = derive_ed25519_public_key(&private_key_raw);
    let device_id = derive_device_id(&public_key_raw);
    Ok((private_key_raw, public_key_raw, device_id))
}

fn load_or_create_key_at(path: &Path) -> Result<([u8; 32], [u8; 32], String), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!("设备密钥路径不是普通文件: {}", path.display()));
        }
        let text =
            fs::read_to_string(path).map_err(|error| format!("读取设备密钥失败: {error}"))?;
        if let Ok(raw) = hex::decode(text.trim()) {
            if let Ok(private_key_raw) = <[u8; 32]>::try_from(raw.as_slice()) {
                let public_key_raw = derive_ed25519_public_key(&private_key_raw);
                let device_id = derive_device_id(&public_key_raw);
                return Ok((private_key_raw, public_key_raw, device_id));
            }
        }
    }

    let (private_key_raw, public_key_raw, device_id) = generate_ephemeral_keypair()?;
    let hex_priv = hex::encode(private_key_raw);
    atomic_write_private(path, hex_priv.as_bytes())
        .map_err(|error| format!("保存设备密钥失败: {error}"))?;
    Ok((private_key_raw, public_key_raw, device_id))
}

pub struct DeviceIdentity {
    slot: Option<usize>,
    device_id: String,
    public_key_raw: [u8; 32],
    private_key_raw: [u8; 32],
    _lock_file: Option<File>,
}

impl DeviceIdentity {
    pub fn load_or_create(config_dir: &Path) -> Result<Self, String> {
        ensure_private_dir(config_dir).map_err(|error| format!("创建远程配置目录失败: {error}"))?;

        for slot in 1..=MAX_DEVICE_SLOTS {
            let (lock_path, key_path) = device_slot_paths(config_dir, slot);
            match try_acquire_slot_lock(&lock_path) {
                Ok(Some(lock_file)) => {
                    let (private_key_raw, public_key_raw, device_id) =
                        load_or_create_key_at(&key_path)?;
                    return Ok(Self {
                        slot: Some(slot),
                        device_id,
                        public_key_raw,
                        private_key_raw,
                        _lock_file: Some(lock_file),
                    });
                }
                Ok(None) => continue,
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    return Err(error.to_string());
                }
                Err(_) if slot == 1 => {
                    // 某些不支持文件锁的特殊文件系统回退到单槽位无锁加载，避免阻塞启动。
                    let (private_key_raw, public_key_raw, device_id) =
                        load_or_create_key_at(&key_path)?;
                    return Ok(Self {
                        slot: Some(1),
                        device_id,
                        public_key_raw,
                        private_key_raw,
                        _lock_file: None,
                    });
                }
                Err(error) => {
                    return Err(format!("获取设备槽位 #{slot} 文件锁失败: {error}"));
                }
            }
        }

        // 同时运行超过 MAX_DEVICE_SLOTS 个实例时，退化为纯内存临时身份，避免与已有实例冲突。
        let (private_key_raw, public_key_raw, device_id) = generate_ephemeral_keypair()?;
        Ok(Self {
            slot: None,
            device_id,
            public_key_raw,
            private_key_raw,
            _lock_file: None,
        })
    }

    pub fn slot(&self) -> Option<usize> {
        self.slot
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn public_key_b64(&self) -> String {
        BASE64.encode(self.public_key_raw)
    }

    pub fn sign_challenge_b64(&self, nonce: &str) -> Result<String, String> {
        let sig = sign_relay_challenge(&self.private_key_raw, nonce)?;
        Ok(BASE64.encode(sig))
    }
}

// ---------------------------------------------------------------------------
// Base32 + RFC 6238 TOTP
// ---------------------------------------------------------------------------

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32_encode(data: &[u8]) -> String {
    let mut output = String::with_capacity((data.len() * 8).div_ceil(5));
    let mut buffer: u32 = 0;
    let mut bits: u8 = 0;
    for &byte in data {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((buffer >> bits) & 0x1f) as usize;
            output.push(BASE32_ALPHABET[idx] as char);
        }
    }
    if bits > 0 {
        let idx = ((buffer << (5 - bits)) & 0x1f) as usize;
        output.push(BASE32_ALPHABET[idx] as char);
    }
    output
}

fn base32_decode(input: &str) -> Result<Vec<u8>, String> {
    let mut output = Vec::with_capacity(input.len() * 5 / 8);
    let mut buffer: u32 = 0;
    let mut bits: u8 = 0;
    for ch in input.chars() {
        if ch == '=' || ch.is_whitespace() {
            continue;
        }
        let upper = ch.to_ascii_uppercase();
        let val = match upper {
            'A'..='Z' => (upper as u8) - b'A',
            '2'..='7' => (upper as u8) - b'2' + 26,
            _ => return Err("无效 Base32 字符".to_string()),
        };
        buffer = (buffer << 5) | u32::from(val);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            output.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Ok(output)
}

fn totp_code_for_step(secret: &str, step: u64) -> Result<String, String> {
    let key_bytes = base32_decode(secret)?;
    let pkey = PKey::hmac(&key_bytes).map_err(|error| format!("初始化 TOTP HMAC 失败: {error}"))?;
    let mut signer = Signer::new(MessageDigest::sha1(), &pkey)
        .map_err(|error| format!("初始化 TOTP 签名器失败: {error}"))?;
    let msg = step.to_be_bytes();
    let digest = signer
        .sign_oneshot_to_vec(&msg)
        .map_err(|error| format!("计算 TOTP 失败: {error}"))?;
    if digest.len() < 20 {
        return Err("TOTP 摘要长度无效".to_string());
    }
    let offset = (digest[19] & 0x0f) as usize;
    let binary = ((u32::from(digest[offset]) & 0x7f) << 24)
        | (u32::from(digest[offset + 1]) << 16)
        | (u32::from(digest[offset + 2]) << 8)
        | u32::from(digest[offset + 3]);
    let modulo = 10_u32.pow(TOTP_DIGITS);
    Ok(format!("{:06}", binary % modulo))
}

fn percent_encode_uri(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn build_totp_uri(secret: &str, account: &str, issuer: &str) -> String {
    let label = percent_encode_uri(&format!("{issuer}:{account}"));
    let issuer_enc = percent_encode_uri(issuer);
    format!(
        "otpauth://totp/{label}?secret={secret}&issuer={issuer_enc}&algorithm=SHA1&digits={TOTP_DIGITS}&period={TOTP_PERIOD}"
    )
}

// ---------------------------------------------------------------------------
// 持久化口令与 2FA 管理器
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Deserialize, Serialize)]
struct PersistentAuthRecord {
    #[serde(default = "default_auth_version")]
    version: u32,
    password_salt: String,
    password_hash: String,
    #[serde(default = "default_iterations")]
    iterations: usize,
    #[serde(default)]
    totp_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    totp_secret: Option<String>,
    #[serde(default = "default_issuer")]
    totp_issuer: String,
    #[serde(default)]
    totp_account: String,
    #[serde(default)]
    updated_at: String,
}

fn default_auth_version() -> u32 {
    1
}

fn default_iterations() -> usize {
    PBKDF2_ITERATIONS
}

fn default_issuer() -> String {
    "LiteTerm".to_string()
}

#[derive(Clone, Debug, Serialize)]
pub struct AuthPublicConfig {
    pub persistent: bool,
    pub totp_required: bool,
    pub public_mode: bool,
}

#[derive(Clone, Debug)]
pub struct TotpSetupInfo {
    pub secret: String,
    pub uri: String,
}

struct AuthInner {
    record: Option<PersistentAuthRecord>,
    ephemeral_password: String,
    used_totp: HashMap<(u64, String), Instant>,
}

pub struct RemoteAuthManager {
    auth_path: PathBuf,
    inner: Mutex<AuthInner>,
}

impl RemoteAuthManager {
    pub fn new(config_dir: &Path) -> Self {
        let auth_path = config_dir.join(REMOTE_AUTH_FILE_NAME);
        let record = load_auth_record(&auth_path);
        let ephemeral_password = random_urlsafe(9).unwrap_or_else(|_| "liteterm-remote".into());
        Self {
            auth_path,
            inner: Mutex::new(AuthInner {
                record,
                ephemeral_password,
                used_totp: HashMap::new(),
            }),
        }
    }

    pub fn reload_from_disk(&self) {
        let loaded = load_auth_record(&self.auth_path);
        let mut inner = lock_mutex(&self.inner);
        inner.record = loaded;
    }

    pub fn is_persistent(&self) -> bool {
        lock_mutex(&self.inner).record.is_some()
    }

    pub fn totp_required(&self) -> bool {
        lock_mutex(&self.inner)
            .record
            .as_ref()
            .is_some_and(|record| record.totp_enabled)
    }

    pub fn ephemeral_password(&self) -> Option<String> {
        let inner = lock_mutex(&self.inner);
        inner
            .record
            .is_none()
            .then(|| inner.ephemeral_password.clone())
    }

    pub fn current_totp_setup(&self) -> Option<TotpSetupInfo> {
        let inner = lock_mutex(&self.inner);
        let record = inner.record.as_ref()?;
        if !record.totp_enabled {
            return None;
        }
        let secret = record.totp_secret.as_ref()?.clone();
        let account = if record.totp_account.is_empty() {
            default_account_label()
        } else {
            record.totp_account.clone()
        };
        let issuer = if record.totp_issuer.is_empty() {
            default_issuer()
        } else {
            record.totp_issuer.clone()
        };
        let uri = build_totp_uri(&secret, &account, &issuer);
        Some(TotpSetupInfo { secret, uri })
    }

    pub fn public_config(&self, public_mode: bool) -> AuthPublicConfig {
        let inner = lock_mutex(&self.inner);
        AuthPublicConfig {
            persistent: inner.record.is_some(),
            totp_required: inner
                .record
                .as_ref()
                .is_some_and(|record| record.totp_enabled),
            public_mode,
        }
    }

    pub fn set_persistent_password(&self, password: &str) -> Result<(), String> {
        if password.chars().count() < MIN_PASSWORD_LEN {
            return Err(format!("口令长度至少需要 {MIN_PASSWORD_LEN} 位"));
        }
        let salt = random_bytes_vec(16)?;
        let hash = pbkdf2_sha256(password, &salt, PBKDF2_ITERATIONS)?;
        let mut inner = lock_mutex(&self.inner);
        let existing_totp_enabled = inner
            .record
            .as_ref()
            .is_some_and(|record| record.totp_enabled);
        let existing_totp_secret = inner
            .record
            .as_ref()
            .and_then(|record| record.totp_secret.clone());
        let record = PersistentAuthRecord {
            version: 1,
            password_salt: hex::encode(salt),
            password_hash: hex::encode(hash),
            iterations: PBKDF2_ITERATIONS,
            totp_enabled: existing_totp_enabled,
            totp_secret: existing_totp_secret,
            totp_issuer: default_issuer(),
            totp_account: default_account_label(),
            updated_at: chrono::Utc::now().to_rfc3339(),
        };
        let bytes = serde_json::to_vec_pretty(&record)
            .map_err(|error| format!("编码认证配置失败: {error}"))?;
        atomic_write_private(&self.auth_path, &bytes)
            .map_err(|error| format!("保存认证配置失败: {error}"))?;
        inner.record = Some(record);
        Ok(())
    }

    pub fn enable_totp(&self) -> Result<TotpSetupInfo, String> {
        let mut inner = lock_mutex(&self.inner);
        let Some(mut record) = inner.record.clone() else {
            return Err("请先设置持久化强口令，再开启 2FA 动态验证码".to_string());
        };
        let secret = base32_encode(&random_bytes_vec(20)?);
        let account = if record.totp_account.is_empty() {
            default_account_label()
        } else {
            record.totp_account.clone()
        };
        let issuer = if record.totp_issuer.is_empty() {
            default_issuer()
        } else {
            record.totp_issuer.clone()
        };
        record.totp_enabled = true;
        record.totp_secret = Some(secret.clone());
        record.totp_account = account.clone();
        record.totp_issuer = issuer.clone();
        record.updated_at = chrono::Utc::now().to_rfc3339();
        let bytes = serde_json::to_vec_pretty(&record)
            .map_err(|error| format!("编码 2FA 配置失败: {error}"))?;
        atomic_write_private(&self.auth_path, &bytes)
            .map_err(|error| format!("保存 2FA 配置失败: {error}"))?;
        inner.record = Some(record);
        inner.used_totp.clear();
        let uri = build_totp_uri(&secret, &account, &issuer);
        Ok(TotpSetupInfo { secret, uri })
    }

    pub fn disable_totp(&self) -> Result<(), String> {
        let mut inner = lock_mutex(&self.inner);
        let Some(mut record) = inner.record.clone() else {
            return Ok(());
        };
        record.totp_enabled = false;
        record.totp_secret = None;
        record.updated_at = chrono::Utc::now().to_rfc3339();
        let bytes = serde_json::to_vec_pretty(&record)
            .map_err(|error| format!("编码认证配置失败: {error}"))?;
        atomic_write_private(&self.auth_path, &bytes)
            .map_err(|error| format!("保存认证配置失败: {error}"))?;
        inner.record = Some(record);
        inner.used_totp.clear();
        Ok(())
    }

    pub fn verify_totp_probe(&self, code: &str) -> Result<(), String> {
        let inner = lock_mutex(&self.inner);
        let secret = inner
            .record
            .as_ref()
            .filter(|record| record.totp_enabled)
            .and_then(|record| record.totp_secret.as_deref())
            .ok_or_else(|| "尚未开启 TOTP 2FA".to_string())?;
        let cleaned: String = code.chars().filter(|ch| !ch.is_whitespace()).collect();
        if cleaned.len() != TOTP_DIGITS as usize || !cleaned.chars().all(|ch| ch.is_ascii_digit()) {
            return Err("请输入 6 位数字验证码".to_string());
        }
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let current_step = (now_secs / TOTP_PERIOD) as i64;
        for offset in -TOTP_WINDOW..=TOTP_WINDOW {
            let step = current_step + offset;
            if step < 0 {
                continue;
            }
            let expected = totp_code_for_step(secret, step as u64)?;
            if expected.as_bytes().ct_eq(cleaned.as_bytes()).unwrap_u8() == 1 {
                return Ok(());
            }
        }
        Err("动态验证码不匹配，请确认手机时间与密钥是否正确".to_string())
    }

    pub fn verify_login(&self, password: &str, totp: &str) -> Result<(), String> {
        if password.is_empty() {
            return Err("请输入口令".to_string());
        }
        // 在锁内仅做轻量快照，耗时 PBKDF2 计算移出互斥锁，避免阻塞并发状态读取。
        let (record_opt, ephemeral) = {
            let inner = lock_mutex(&self.inner);
            (inner.record.clone(), inner.ephemeral_password.clone())
        };
        if let Some(record) = record_opt {
            let salt =
                hex::decode(&record.password_salt).map_err(|_| "服务端认证配置损坏".to_string())?;
            let expected =
                hex::decode(&record.password_hash).map_err(|_| "服务端认证配置损坏".to_string())?;
            let iterations = record.iterations.max(10_000);
            let candidate = pbkdf2_sha256(password, &salt, iterations)?;
            if candidate.len() != expected.len()
                || candidate.as_slice().ct_eq(expected.as_slice()).unwrap_u8() != 1
            {
                return Err("口令错误".to_string());
            }
            if record.totp_enabled {
                let secret = record
                    .totp_secret
                    .as_deref()
                    .ok_or_else(|| "服务端 2FA 密钥缺失".to_string())?;
                let mut inner = lock_mutex(&self.inner);
                verify_totp_with_replay(&mut inner.used_totp, secret, totp)?;
            }
            return Ok(());
        }

        let expected = ephemeral.as_bytes();
        let provided = password.as_bytes();
        if expected.len() != provided.len() || expected.ct_eq(provided).unwrap_u8() != 1 {
            return Err("口令错误".to_string());
        }
        Ok(())
    }
}

fn verify_totp_with_replay(
    used: &mut HashMap<(u64, String), Instant>,
    secret: &str,
    code: &str,
) -> Result<(), String> {
    let cleaned: String = code.chars().filter(|ch| !ch.is_whitespace()).collect();
    if cleaned.len() != TOTP_DIGITS as usize || !cleaned.chars().all(|ch| ch.is_ascii_digit()) {
        return Err("请输入 6 位动态验证码".to_string());
    }
    let now = Instant::now();
    used.retain(|_, stamp| now.saturating_duration_since(*stamp) < Duration::from_secs(120));

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let current_step = (now_secs / TOTP_PERIOD) as i64;
    for offset in -TOTP_WINDOW..=TOTP_WINDOW {
        let step = current_step + offset;
        if step < 0 {
            continue;
        }
        let expected = totp_code_for_step(secret, step as u64)?;
        if expected.as_bytes().ct_eq(cleaned.as_bytes()).unwrap_u8() == 1 {
            let key = (step as u64, cleaned);
            if used.contains_key(&key) {
                return Err("该动态验证码已使用，请等待下一次刷新".to_string());
            }
            used.insert(key, now);
            return Ok(());
        }
    }
    Err("动态验证码错误或已过期".to_string())
}

fn pbkdf2_sha256(password: &str, salt: &[u8], iterations: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0_u8; 32];
    pbkdf2_hmac(
        password.as_bytes(),
        salt,
        iterations,
        MessageDigest::sha256(),
        &mut out,
    )
    .map_err(|error| format!("计算口令哈希失败: {error}"))?;
    Ok(out)
}

fn load_auth_record(path: &Path) -> Option<PersistentAuthRecord> {
    let text = fs::read_to_string(path).ok()?;
    let record = serde_json::from_str::<PersistentAuthRecord>(&text).ok()?;
    if record.password_salt.is_empty() || record.password_hash.is_empty() {
        return None;
    }
    Some(record)
}

fn default_account_label() -> String {
    let user = whoami::username();
    let host = hostname::get()
        .ok()
        .and_then(|name| name.into_string().ok())
        .unwrap_or_else(|| "liteterm".to_string());
    format!("{user}@{host}")
}

// ---------------------------------------------------------------------------
// 阶梯防爆破限流器与多设备会话表
// ---------------------------------------------------------------------------

struct RateLimiterInner {
    ip_failures: HashMap<String, Vec<Instant>>,
    ip_locks: HashMap<String, Instant>,
    global_failures: Vec<Instant>,
    global_lock: Option<Instant>,
}

pub struct RateLimiter {
    inner: Mutex<RateLimiterInner>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(RateLimiterInner {
                ip_failures: HashMap::new(),
                ip_locks: HashMap::new(),
                global_failures: Vec::new(),
                global_lock: None,
            }),
        }
    }

    pub fn check(&self, ip: &str) -> Result<(), u64> {
        let now = Instant::now();
        let inner = lock_mutex(&self.inner);
        if let Some(until) = inner.global_lock {
            if now < until {
                return Err(until.saturating_duration_since(now).as_secs().max(1));
            }
        }
        if let Some(until) = inner.ip_locks.get(ip) {
            if now < *until {
                return Err(until.saturating_duration_since(now).as_secs().max(1));
            }
        }
        Ok(())
    }

    pub fn record_failure(&self, ip: &str) -> u64 {
        let now = Instant::now();
        let mut inner = lock_mutex(&self.inner);
        if inner.ip_failures.len() >= 256 {
            inner.ip_failures.retain(|_, list| {
                list.retain(|stamp| {
                    now.saturating_duration_since(*stamp) < Duration::from_secs(300)
                });
                !list.is_empty()
            });
            if inner.ip_failures.len() >= 1024 && !inner.ip_failures.contains_key(ip) {
                inner.ip_failures.clear();
            }
        }
        if inner.ip_locks.len() >= 256 {
            inner.ip_locks.retain(|_, until| now < *until);
            if inner.ip_locks.len() >= 1024 && !inner.ip_locks.contains_key(ip) {
                inner.ip_locks.clear();
            }
        }
        let entry = inner.ip_failures.entry(ip.to_string()).or_default();
        entry.retain(|stamp| now.saturating_duration_since(*stamp) < Duration::from_secs(300));
        entry.push(now);
        let mut lock_secs = if entry.len() >= 10 {
            900
        } else if entry.len() >= 5 {
            60
        } else {
            0
        };
        if lock_secs > 0 {
            let target = now + Duration::from_secs(lock_secs);
            inner
                .ip_locks
                .entry(ip.to_string())
                .and_modify(|current| {
                    if *current < target {
                        *current = target;
                    }
                })
                .or_insert(target);
        }

        inner
            .global_failures
            .retain(|stamp| now.saturating_duration_since(*stamp) < Duration::from_secs(60));
        inner.global_failures.push(now);
        if inner.global_failures.len() >= 30 {
            let target = now + Duration::from_secs(60);
            inner.global_lock = Some(inner.global_lock.map_or(target, |cur| cur.max(target)));
            lock_secs = lock_secs.max(60);
        }
        lock_secs
    }

    pub fn clear(&self, ip: &str) {
        let mut inner = lock_mutex(&self.inner);
        inner.ip_failures.remove(ip);
        inner.ip_locks.remove(ip);
    }
}

struct SessionEntry {
    created_at: Instant,
    last_seen: Instant,
}

pub struct SessionStore {
    sessions: Mutex<HashMap<String, SessionEntry>>,
    revocation_tx: tokio::sync::watch::Sender<u64>,
}

impl Default for SessionStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionStore {
    pub fn new() -> Self {
        let (revocation_tx, _) = tokio::sync::watch::channel(0_u64);
        Self {
            sessions: Mutex::new(HashMap::new()),
            revocation_tx,
        }
    }

    pub fn subscribe_revocations(&self) -> tokio::sync::watch::Receiver<u64> {
        self.revocation_tx.subscribe()
    }

    fn notify_revocation(&self) {
        let next = self.revocation_tx.borrow().wrapping_add(1);
        let _ = self.revocation_tx.send(next);
    }

    fn prune_locked(map: &mut HashMap<String, SessionEntry>, now: Instant) {
        map.retain(|_, entry| {
            now.saturating_duration_since(entry.last_seen) <= SESSION_IDLE_TTL
                && now.saturating_duration_since(entry.created_at) <= SESSION_MAX_TTL
        });
    }

    pub fn create(&self) -> Result<String, String> {
        let now = Instant::now();
        let token = random_urlsafe(32)?;
        let mut map = lock_mutex(&self.sessions);
        Self::prune_locked(&mut map, now);
        while map.len() >= MAX_SESSIONS {
            if let Some(oldest) = map
                .iter()
                .min_by_key(|(_, entry)| entry.last_seen)
                .map(|(key, _)| key.clone())
            {
                map.remove(&oldest);
            } else {
                break;
            }
        }
        map.insert(
            token.clone(),
            SessionEntry {
                created_at: now,
                last_seen: now,
            },
        );
        Ok(token)
    }

    pub fn validate(&self, token: Option<&str>) -> bool {
        let Some(token) = token else {
            return false;
        };
        let now = Instant::now();
        let mut map = lock_mutex(&self.sessions);
        Self::prune_locked(&mut map, now);
        let Some(entry) = map.get_mut(token) else {
            return false;
        };
        entry.last_seen = now;
        true
    }

    pub fn is_active(&self, token: &str) -> bool {
        let now = Instant::now();
        let mut map = lock_mutex(&self.sessions);
        Self::prune_locked(&mut map, now);
        map.contains_key(token)
    }

    pub fn revoke(&self, token: Option<&str>) -> bool {
        let Some(token) = token else {
            return false;
        };
        let removed = lock_mutex(&self.sessions).remove(token).is_some();
        if removed {
            self.notify_revocation();
        }
        removed
    }

    pub fn revoke_all(&self) -> usize {
        let mut map = lock_mutex(&self.sessions);
        let count = map.len();
        map.clear();
        drop(map);
        self.notify_revocation();
        count
    }

    pub fn count(&self) -> usize {
        let now = Instant::now();
        let mut map = lock_mutex(&self.sessions);
        Self::prune_locked(&mut map, now);
        map.len()
    }
}
