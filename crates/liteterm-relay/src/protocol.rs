//! `liteterm-native` 与 `liteterm-relay` 共用的反向加密隧道协议与身份校验原语（纯 Rust，无 C 依赖）。

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const DEVICE_ID_LEN: usize = 12;
pub const MAX_TUNNEL_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TUNNEL_WS_FRAME_BYTES: usize = 512 * 1024;
pub const RELAY_CHALLENGE_PREFIX: &[u8] = b"liteterm-relay-v1:";

/// 根据 32 字节 Ed25519 公钥派生 12 位小写十六进制固定设备 ID。
pub fn derive_device_id(public_key_raw: &[u8]) -> String {
    let digest = Sha256::digest(public_key_raw);
    hex::encode(&digest[..DEVICE_ID_LEN / 2])
}

/// 由 32 字节 Ed25519 私钥种子派生对应 32 字节公钥。
pub fn derive_ed25519_public_key(private_key_raw: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(private_key_raw)
        .verifying_key()
        .to_bytes()
}

/// 校验设备 ID 格式是否为 12 位小写十六进制字符串。
pub fn is_valid_device_id(device_id: &str) -> bool {
    device_id.len() == DEVICE_ID_LEN
        && device_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 校验中转代理的相对路径是否落在 LiteTerm 远程控制台白名单内，防止被滥用穿透任意第三方站点。
pub fn is_allowed_remote_path(path: &str) -> bool {
    if matches!(
        path,
        "/" | "/app.js"
            | "/xterm.js"
            | "/xterm.css"
            | "/manifest.webmanifest"
            | "/icon-256.png"
            | "/icon-512.png"
            | "/auth-config"
            | "/login"
            | "/logout"
            | "/logout-all"
            | "/meta"
            | "/select-instance"
            | "/api/v1/tabs"
            | "/api/v1/tabs/local"
            | "/api/v1/tabs/ssh"
            | "/api/v1/tabs/serial"
            | "/api/v1/saved-ssh"
            | "/api/v1/saved-ssh/open"
    ) {
        return true;
    }
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() == 4 && parts[..3] == ["api", "v1", "tabs"] {
        return is_safe_segment(parts[3]);
    }
    if parts.len() == 5 && parts[..3] == ["api", "v1", "tabs"] && is_safe_segment(parts[3]) {
        return matches!(parts[4], "read" | "write" | "snapshot" | "ws" | "focus");
    }
    false
}

fn is_safe_segment(segment: &str) -> bool {
    (1..=80).contains(&segment.len())
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// 使用 32 字节 Ed25519 私钥种子对中转挑战值签名。
pub fn sign_relay_challenge(private_key_raw: &[u8; 32], nonce: &str) -> Result<Vec<u8>, String> {
    let mut payload = Vec::with_capacity(RELAY_CHALLENGE_PREFIX.len() + nonce.len());
    payload.extend_from_slice(RELAY_CHALLENGE_PREFIX);
    payload.extend_from_slice(nonce.as_bytes());
    let signing_key = SigningKey::from_bytes(private_key_raw);
    let sig: Signature = signing_key.sign(&payload);
    Ok(sig.to_bytes().to_vec())
}

/// 校验客户端 Ed25519 公钥、设备 ID 与挑战签名。
pub fn verify_relay_challenge(
    device_id: &str,
    public_key_raw: &[u8],
    nonce: &str,
    signature: &[u8],
) -> Result<(), String> {
    let pk_bytes: [u8; 32] = public_key_raw
        .try_into()
        .map_err(|_| "Ed25519 公钥长度无效".to_string())?;
    let sig_bytes: [u8; 64] = signature
        .try_into()
        .map_err(|_| "Ed25519 签名长度无效".to_string())?;
    if !is_valid_device_id(device_id) {
        return Err("设备 ID 格式无效".to_string());
    }
    let expected_id = derive_device_id(&pk_bytes);
    if expected_id != device_id {
        return Err("设备 ID 与公钥不匹配".to_string());
    }
    let verifying_key = VerifyingKey::from_bytes(&pk_bytes)
        .map_err(|error| format!("解析 Ed25519 公钥失败: {error}"))?;
    let sig = Signature::from_bytes(&sig_bytes);
    let mut payload = Vec::with_capacity(RELAY_CHALLENGE_PREFIX.len() + nonce.len());
    payload.extend_from_slice(RELAY_CHALLENGE_PREFIX);
    payload.extend_from_slice(nonce.as_bytes());
    verifying_key
        .verify_strict(&payload, &sig)
        .map_err(|_| "设备身份签名校验失败".to_string())
}

/// 将用户填写的中转地址（如 `https://remote.example.com` 或 `wss://...`）标准化为 WebSocket 注册地址。
pub fn normalize_relay_ws_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("中转服务器地址不能为空".to_string());
    }
    let converted = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if trimmed.starts_with("wss://") || trimmed.starts_with("ws://") {
        trimmed.to_string()
    } else {
        format!("wss://{trimmed}")
    };
    if converted.ends_with("/relay/connect") {
        Ok(converted)
    } else {
        Ok(format!("{converted}/relay/connect"))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayServerMsg {
    Challenge {
        nonce: String,
    },
    Registered {
        device_id: String,
        public_url: String,
    },
    Rejected {
        reason: String,
    },
    HttpRequest {
        req_id: u64,
        method: String,
        path: String,
        query: String,
        headers: Vec<(String, String)>,
        body_b64: String,
        client_ip: String,
        base_path: String,
        https: bool,
    },
    WsOpen {
        stream_id: u64,
        path: String,
        query: String,
        headers: Vec<(String, String)>,
        client_ip: String,
        base_path: String,
    },
    WsText {
        stream_id: u64,
        data: String,
    },
    WsClose {
        stream_id: u64,
        reason: String,
    },
    Ping,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayClientMsg {
    Register {
        device_id: String,
        public_key_b64: String,
        signature_b64: String,
        #[serde(default)]
        relay_token: Option<String>,
    },
    HttpResponse {
        req_id: u64,
        status: u16,
        headers: Vec<(String, String)>,
        body_b64: String,
    },
    WsOpened {
        stream_id: u64,
        ok: bool,
        status: u16,
        error: Option<String>,
    },
    WsText {
        stream_id: u64,
        data: String,
    },
    WsClose {
        stream_id: u64,
        reason: String,
    },
    Pong,
}
