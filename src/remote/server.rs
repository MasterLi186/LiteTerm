//! LiteTerm 原生内置远程 Web 控制台（axum HTTP + WebSocket 服务端，同时支持中转隧道内存直调）。

use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, Path as AxumPath, Query, Request, State,
    },
    http::{
        header::{
            CACHE_CONTROL, CONTENT_TYPE, COOKIE, HOST, ORIGIN, REFERRER_POLICY, SET_COOKIE,
            X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
        },
        HeaderMap, HeaderName, HeaderValue, StatusCode,
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use futures_util::{SinkExt, StreamExt};
use liteterm_native_api as api;
use serde::Deserialize;
use tokio::sync::{broadcast::error::RecvError, mpsc};

use crate::{
    connections::{AuthMethod, ConnectionStore},
    keyring::KeyringEntry,
};

use super::{
    assets,
    auth::{RateLimiter, RemoteAuthManager, SessionStore},
};

pub const HEADER_BASE_PATH: &str = "x-liteterm-base-path";
pub const HEADER_CLIENT_IP: &str = "x-liteterm-client-ip";
pub const HEADER_HTTPS: &str = "x-liteterm-https";

const MAX_REMOTE_BODY_BYTES: usize = 64 * 1024;
const MAX_ACTIVE_REMOTE_WS: usize = 16;
const WS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
const MAX_WS_UPLOAD_BYTES: usize = 20 * 1024 * 1024;
const MAX_WS_UPLOAD_CHUNKS: u32 = 1024;
const WS_UPLOAD_TIMEOUT: Duration = Duration::from_secs(45);
const WS_CONTROL_SEND_TIMEOUT: Duration = Duration::from_millis(500);
const CSP_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:; img-src 'self' data:; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

#[derive(Clone)]
pub struct RemoteAppState {
    pub auth: Arc<RemoteAuthManager>,
    pub rate_limiter: Arc<RateLimiter>,
    pub sessions: Arc<SessionStore>,
    pub bridge: api::Bridge,
    pub outputs: api::OutputRegistry,
    pub public_mode: bool,
    pub local_port: u16,
    pub device_id: String,
    pub device_slot: Option<usize>,
    pub active_ws: Arc<AtomicUsize>,
}

struct WsGuard {
    counter: Arc<AtomicUsize>,
}

impl WsGuard {
    fn try_acquire(counter: &Arc<AtomicUsize>) -> Option<Self> {
        loop {
            let current = counter.load(Ordering::Acquire);
            if current >= MAX_ACTIVE_REMOTE_WS {
                return None;
            }
            if counter
                .compare_exchange(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Some(Self {
                    counter: Arc::clone(counter),
                });
            }
        }
    }
}

impl Drop for WsGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

pub fn build_remote_router(state: RemoteAppState) -> Router {
    Router::new()
        .route("/", get(serve_index))
        .route("/app.js", get(serve_app_js))
        .route("/xterm.js", get(serve_xterm_js))
        .route("/xterm.css", get(serve_xterm_css))
        .route("/manifest.webmanifest", get(serve_manifest))
        .route("/icon-256.png", get(serve_icon_256))
        .route("/icon-512.png", get(serve_icon_512))
        .route("/auth-config", get(auth_config))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/logout-all", post(logout_all))
        .route("/meta", get(meta))
        .route("/api/v1/tabs", get(list_tabs))
        .route("/api/v1/tabs/local", post(open_local))
        .route("/api/v1/tabs/ssh", post(open_ssh))
        .route(
            "/api/v1/tabs/serial",
            get(list_serial_ports).post(open_serial),
        )
        .route("/api/v1/tabs/{id}", delete(close_tab))
        .route("/api/v1/tabs/{id}/read", get(read_tab))
        .route("/api/v1/tabs/{id}/write", post(write_tab))
        .route("/api/v1/tabs/{id}/snapshot", get(snapshot_tab))
        .route("/api/v1/tabs/{id}/agy/sessions", get(agy_sessions_tab))
        .route("/api/v1/tabs/{id}/agy/commands", get(agy_commands_tab))
        .route("/api/v1/tabs/{id}/agy/transcript", get(agy_transcript_tab))
        .route("/api/v1/tabs/{id}/agy/send", post(agy_send_tab))
        .route("/api/v1/tabs/{id}/agy/cancel", post(agy_cancel_tab))
        .route("/api/v1/tabs/{id}/ws", get(ws_tab))
        .route("/api/v1/saved-ssh", get(saved_ssh))
        .route("/api/v1/saved-ssh/open", post(open_saved_ssh))
        .fallback(remote_not_found)
        .with_state(state)
        .layer(middleware::from_fn(apply_security_headers))
}

async fn apply_security_headers(request: Request, next: Next) -> Response {
    let is_mutating = matches!(
        *request.method(),
        axum::http::Method::POST
            | axum::http::Method::PUT
            | axum::http::Method::DELETE
            | axum::http::Method::PATCH
    );
    if is_mutating {
        let peer_addr = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| *addr);
        if !origin_matches(request.headers(), peer_addr) {
            let mut rejected = json_error(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "拒绝跨站请求来源",
            );
            insert_security_headers(rejected.headers_mut());
            return rejected;
        }
    }
    let mut response = next.run(request).await;
    insert_security_headers(response.headers_mut());
    response
}

fn insert_security_headers(headers: &mut HeaderMap) {
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(CSP_POLICY),
    );
}

fn json_error(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    let body = serde_json::json!({
        "error": message.into(),
        "code": code,
    });
    (status, [(CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn json_ok(value: serde_json::Value) -> Response {
    (StatusCode::OK, [(CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn static_response(
    bytes: &'static [u8],
    content_type: &'static str,
    cache: &'static str,
) -> Response {
    (
        StatusCode::OK,
        [(CONTENT_TYPE, content_type), (CACHE_CONTROL, cache)],
        bytes,
    )
        .into_response()
}

async fn serve_index() -> Response {
    static_response(assets::INDEX_HTML, "text/html; charset=utf-8", "no-store")
}

async fn serve_app_js() -> Response {
    static_response(assets::APP_JS, "text/javascript; charset=utf-8", "no-store")
}

async fn serve_xterm_js() -> Response {
    static_response(
        assets::XTERM_JS,
        "text/javascript; charset=utf-8",
        "public, max-age=86400",
    )
}

async fn serve_xterm_css() -> Response {
    static_response(
        assets::XTERM_CSS,
        "text/css; charset=utf-8",
        "public, max-age=86400",
    )
}

async fn serve_manifest(extensions: axum::http::Extensions, headers: HeaderMap) -> Response {
    let peer_addr = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| *addr);
    let base_path = trusted_base_path(&headers, peer_addr);
    let payload = assets::render_manifest(base_path);
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, "application/manifest+json; charset=utf-8"),
            (CACHE_CONTROL, "no-store"),
        ],
        payload,
    )
        .into_response()
}

async fn serve_icon_256() -> Response {
    static_response(assets::ICON_256_PNG, "image/png", "public, max-age=86400")
}

async fn serve_icon_512() -> Response {
    static_response(assets::ICON_512_PNG, "image/png", "public, max-age=86400")
}

async fn remote_not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, "not_found", "not found")
}

// ---------------------------------------------------------------------------
// Cookie / IP / Origin 辅助函数
// ---------------------------------------------------------------------------

pub fn extract_cookie_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let Some((name, value)) = part.trim().split_once('=') else {
            continue;
        };
        if name.trim() == "liteterm_remote" && !value.trim().is_empty() {
            return Some(value.trim().to_string());
        }
    }
    None
}

fn is_authenticated(state: &RemoteAppState, headers: &HeaderMap) -> bool {
    let token = extract_cookie_token(headers);
    state.sessions.validate(token.as_deref())
}

fn trusted_base_path(headers: &HeaderMap, peer: Option<SocketAddr>) -> &str {
    // 仅内存隧道请求（无 TCP ConnectInfo）才可信携带 X-LiteTerm-Base-Path，防止局域网直连伪造。
    if peer.is_none() {
        if let Some(base) = headers
            .get(HEADER_BASE_PATH)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| value.starts_with('/'))
        {
            return base;
        }
    }
    "/"
}

fn extract_client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    if peer.is_none() {
        if let Some(tunnel_ip) = headers
            .get(HEADER_CLIENT_IP)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return tunnel_ip.to_string();
        }
    }
    let peer_is_loopback = peer.is_some_and(|addr| addr.ip().is_loopback());
    if peer_is_loopback {
        if let Some(forwarded) = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
        {
            if let Some(last) = forwarded
                .split(',')
                .map(str::trim)
                .rfind(|part| !part.is_empty())
            {
                return last.to_string();
            }
        }
        if let Some(real_ip) = headers
            .get("x-real-ip")
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return real_ip.to_string();
        }
    }
    peer.map(|addr| addr.ip().to_string())
        .unwrap_or_else(|| "127.0.0.1".to_string())
}

fn request_is_https(headers: &HeaderMap, peer: Option<SocketAddr>) -> bool {
    if peer.is_none() {
        return headers
            .get(HEADER_HTTPS)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    }
    if peer.is_some_and(|addr| addr.ip().is_loopback()) {
        return headers
            .get("x-forwarded-proto")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"));
    }
    false
}

fn build_session_cookie(
    value: &str,
    base_path: &str,
    secure: bool,
    max_age: Option<u64>,
) -> String {
    let cookie_path = if base_path.is_empty() || base_path == "/" {
        "/".to_string()
    } else {
        format!("{}/", base_path.trim_end_matches('/'))
    };
    let mut parts = vec![
        format!("liteterm_remote={value}"),
        "HttpOnly".to_string(),
        "SameSite=Strict".to_string(),
        format!("Path={cookie_path}"),
    ];
    if let Some(age) = max_age {
        parts.push(format!("Max-Age={age}"));
    }
    if secure {
        parts.push("Secure".to_string());
    }
    parts.join("; ")
}

fn normalize_host_port(host: &str, default_port: Option<&str>) -> String {
    let lower = host.trim().to_ascii_lowercase();
    if let Some(port) = default_port {
        if let Some(stripped) = lower.strip_suffix(&format!(":{port}")) {
            if !stripped.contains(':') || stripped.ends_with(']') {
                return stripped.to_string();
            }
        }
    }
    lower
}

fn origin_matches(headers: &HeaderMap, peer: Option<SocketAddr>) -> bool {
    let Some(origin) = headers
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return true;
    };
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        Some("443")
    } else if scheme.eq_ignore_ascii_case("http") {
        Some("80")
    } else {
        return false;
    };
    let raw_origin_host = rest.split('/').next().unwrap_or_default().trim();
    if raw_origin_host.is_empty() {
        return false;
    }
    let origin_norm = normalize_host_port(raw_origin_host, default_port);

    let mut allowed = Vec::new();
    if let Some(host) = headers.get(HOST).and_then(|v| v.to_str().ok()) {
        let host = host.trim();
        if !host.is_empty() {
            allowed.push(normalize_host_port(host, default_port));
        }
    }
    let trust_proxy = peer.is_none() || peer.is_some_and(|addr| addr.ip().is_loopback());
    if trust_proxy {
        if let Some(xfh) = headers
            .get("x-forwarded-host")
            .and_then(|v| v.to_str().ok())
        {
            for item in xfh.split(',') {
                let item = item.trim();
                if !item.is_empty() {
                    allowed.push(normalize_host_port(item, default_port));
                }
            }
        }
    }
    allowed.iter().any(|candidate| candidate == &origin_norm)
}

async fn read_json_body<T: serde::de::DeserializeOwned>(body: Body) -> Result<T, Response> {
    let bytes = to_bytes(body, MAX_REMOTE_BODY_BYTES).await.map_err(|_| {
        json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "body_too_large",
            "请求体超过 64KiB",
        )
    })?;
    if bytes.is_empty() {
        return serde_json::from_slice(b"{}")
            .map_err(|_| json_error(StatusCode::BAD_REQUEST, "bad_request", "无效 JSON 请求体"));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| json_error(StatusCode::BAD_REQUEST, "bad_request", "无效 JSON 请求体"))
}

// ---------------------------------------------------------------------------
// 认证与元信息接口
// ---------------------------------------------------------------------------

async fn auth_config(State(state): State<RemoteAppState>) -> Response {
    json_ok(serde_json::to_value(state.auth.public_config(state.public_mode)).unwrap_or_default())
}

#[derive(Deserialize, Default)]
struct LoginPayload {
    #[serde(default)]
    password: String,
    #[serde(default)]
    totp: String,
}

async fn login(
    State(state): State<RemoteAppState>,
    extensions: axum::http::Extensions,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let peer_addr = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| *addr);
    let ip = extract_client_ip(&headers, peer_addr);
    if let Err(retry_after) = state.rate_limiter.check(&ip) {
        return json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            format!("尝试过多，请 {retry_after} 秒后再试"),
        );
    }
    let payload: LoginPayload = match read_json_body(body).await {
        Ok(payload) => payload,
        Err(response) => return response,
    };
    let auth = Arc::clone(&state.auth);
    let verify_result =
        tokio::task::spawn_blocking(move || auth.verify_login(&payload.password, &payload.totp))
            .await
            .unwrap_or_else(|_| Err("内部认证任务异常".to_string()));
    if let Err(error) = verify_result {
        let lock_secs = state.rate_limiter.record_failure(&ip);
        let msg = if lock_secs > 0 {
            format!("{error}（已锁定 {lock_secs} 秒）")
        } else {
            error
        };
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", msg);
    }
    state.rate_limiter.clear(&ip);
    let token = match state.sessions.create() {
        Ok(token) => token,
        Err(error) => {
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "session_failed", error)
        }
    };
    let base_path = trusted_base_path(&headers, peer_addr);
    let secure = request_is_https(&headers, peer_addr);
    let cookie = build_session_cookie(&token, base_path, secure, None);

    let mut response = json_ok(serde_json::json!({ "ok": true }));
    if let Ok(header_val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, header_val);
    }
    response
}

async fn logout(
    State(state): State<RemoteAppState>,
    extensions: axum::http::Extensions,
    headers: HeaderMap,
) -> Response {
    let peer_addr = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| *addr);
    let Some(token) = extract_cookie_token(&headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    };
    if !state.sessions.validate(Some(&token)) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let revoked = usize::from(state.sessions.revoke(Some(&token)));
    let base_path = trusted_base_path(&headers, peer_addr);
    let secure = request_is_https(&headers, peer_addr);
    let cookie = build_session_cookie("", base_path, secure, Some(0));
    let mut response = json_ok(serde_json::json!({ "ok": true, "revoked": revoked }));
    if let Ok(header_val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, header_val);
    }
    response
}

async fn logout_all(
    State(state): State<RemoteAppState>,
    extensions: axum::http::Extensions,
    headers: HeaderMap,
) -> Response {
    let peer_addr = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| *addr);
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let revoked = state.sessions.revoke_all();
    let base_path = trusted_base_path(&headers, peer_addr);
    let secure = request_is_https(&headers, peer_addr);
    let cookie = build_session_cookie("", base_path, secure, Some(0));
    let mut response = json_ok(serde_json::json!({ "ok": true, "revoked": revoked }));
    if let Ok(header_val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, header_val);
    }
    response
}

async fn meta(State(state): State<RemoteAppState>, headers: HeaderMap) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let pid = std::process::id();
    let current = serde_json::json!({
        "pid": pid,
        "port": state.local_port,
        "device_id": state.device_id,
        "slot": state.device_slot,
        "instance": "builtin",
        "active": true,
    });
    json_ok(serde_json::json!({
        "api": current,
        "instances": [current],
        "others": [],
        "sessions": state.sessions.count(),
        "auth": state.auth.public_config(state.public_mode),
    }))
}

// ---------------------------------------------------------------------------
// 终端标签与已保存 SSH 书签接口
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
struct PaneQuery {
    pane_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ReadQuery {
    pane_id: Option<String>,
    cursor: Option<u64>,
    stream_id: Option<u64>,
    limit: Option<usize>,
    raw: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct SnapshotQuery {
    pane_id: Option<String>,
    history_lines: Option<usize>,
    #[serde(default)]
    compact: Option<String>,
}

fn clean_pane_id(pane_id: Option<String>) -> Option<String> {
    pane_id.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

async fn resolve_pane(
    state: &RemoteAppState,
    tab_id: &str,
    pane_id: Option<String>,
) -> Result<String, Response> {
    if let Some(pane_id) = clean_pane_id(pane_id) {
        return Ok(pane_id);
    }
    match state
        .bridge
        .call(api::ApiOperation::ResolvePane {
            tab_id: tab_id.to_owned(),
        })
        .await
    {
        Ok(api::ApiReply::PaneResolved { pane_id }) => Ok(pane_id),
        Ok(_) => Err(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "主线程返回了不匹配的响应",
        )),
        Err(error) => Err(error.into_response()),
    }
}

fn is_remote_terminal_tab(tab: &api::TabDto) -> bool {
    matches!(tab.kind.as_str(), "local" | "ssh" | "serial")
}

async fn list_tabs(State(state): State<RemoteAppState>, headers: HeaderMap) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    match state.bridge.call(api::ApiOperation::ListTabs).await {
        Ok(api::ApiReply::Tabs(tabs)) => {
            // 仅向远程 Web 控制台暴露可交互的终端标签，过滤桌面专属面板（设置、进程、网络、录屏回放）。
            let remote_tabs: Vec<api::TabDto> =
                tabs.into_iter().filter(is_remote_terminal_tab).collect();
            json_ok(serde_json::to_value(remote_tabs).unwrap_or_else(|_| serde_json::json!([])))
        }
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "主线程返回了不匹配的响应",
        ),
        Err(error) => error.into_response(),
    }
}

async fn open_local(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let request: api::OpenLocalRequest = match read_json_body(body).await {
        Ok(req) => req,
        Err(resp) => return resp,
    };
    match state
        .bridge
        .call(api::ApiOperation::OpenLocal(request))
        .await
    {
        Ok(api::ApiReply::Opened(tab)) => json_ok(serde_json::json!({
            "id": tab.id,
            "label": tab.label,
        })),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "主线程返回了不匹配的响应",
        ),
        Err(error) => error.into_response(),
    }
}

async fn open_ssh(State(state): State<RemoteAppState>, headers: HeaderMap, body: Body) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let request: api::OpenSshRequest = match read_json_body(body).await {
        Ok(req) => req,
        Err(resp) => return resp,
    };
    match state.bridge.call(api::ApiOperation::OpenSsh(request)).await {
        Ok(api::ApiReply::Opened(tab)) => json_ok(serde_json::json!({
            "id": tab.id,
            "label": tab.label,
        })),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "主线程返回了不匹配的响应",
        ),
        Err(error) => error.into_response(),
    }
}

async fn list_serial_ports(State(state): State<RemoteAppState>, headers: HeaderMap) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let scanned = tokio::task::spawn_blocking(crate::serial::list_ports).await;
    let ports = match scanned {
        Ok(Ok(ports)) => ports,
        Ok(Err(error)) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "serial_scan_failed",
                error,
            );
        }
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "serial_scan_failed",
                "扫描串口设备任务失败",
            );
        }
    };
    let items: Vec<serde_json::Value> = ports
        .into_iter()
        .map(|port| {
            let label = port.device_label();
            let model = port.display_model();
            let vid_pid = port.vid_pid();
            let usb_interface = port.interface_number().map(str::to_string);
            let adb_siblings: Vec<serde_json::Value> = port
                .adb_siblings
                .into_iter()
                .map(|sib| {
                    serde_json::json!({
                        "serial": sib.serial,
                        "product": sib.product,
                        "manufacturer": sib.manufacturer,
                        "port": sib.port,
                    })
                })
                .collect();
            serde_json::json!({
                "path": port.path,
                "label": label,
                "model": model,
                "port_type": port.port_type,
                "vid": port.vid,
                "pid": port.pid,
                "vid_pid": vid_pid,
                "serial_number": port.serial_number,
                "usb_path": port.usb_path,
                "usb_speed": port.usb_speed,
                "usb_interface": usb_interface,
                "adb_siblings": adb_siblings,
            })
        })
        .collect();
    json_ok(serde_json::json!({
        "ports": items,
        "baud_rates": crate::serial::BAUD_RATES,
        "default_baud_rate": crate::serial::DEFAULT_BAUD_RATE,
    }))
}

async fn open_serial(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let request: api::OpenSerialRequest = match read_json_body(body).await {
        Ok(req) => req,
        Err(resp) => return resp,
    };
    match state
        .bridge
        .call(api::ApiOperation::OpenSerial(request))
        .await
    {
        Ok(api::ApiReply::Opened(tab)) => json_ok(serde_json::json!({
            "id": tab.id,
            "label": tab.label,
        })),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "主线程返回了不匹配的响应",
        ),
        Err(error) => error.into_response(),
    }
}

async fn close_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    Query(query): Query<PaneQuery>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    match state
        .bridge
        .call(api::ApiOperation::Close {
            tab_id,
            pane_id: clean_pane_id(query.pane_id),
        })
        .await
    {
        Ok(api::ApiReply::Closed) => json_ok(serde_json::json!({ "ok": true })),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "主线程返回了不匹配的响应",
        ),
        Err(error) => error.into_response(),
    }
}

async fn write_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    Query(query): Query<PaneQuery>,
    body: Body,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let req: api::WriteRequest = match read_json_body(body).await {
        Ok(req) => req,
        Err(resp) => return resp,
    };
    match state
        .bridge
        .call(api::ApiOperation::Write {
            tab_id,
            pane_id: clean_pane_id(query.pane_id),
            data: req.data.into_bytes(),
        })
        .await
    {
        Ok(api::ApiReply::Written { .. }) => json_ok(serde_json::json!({ "ok": true })),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "主线程返回了不匹配的响应",
        ),
        Err(error) => error.into_response(),
    }
}

async fn read_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    Query(query): Query<ReadQuery>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let pane_id = match resolve_pane(&state, &tab_id, query.pane_id).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    match state.outputs.read_text(
        &tab_id,
        &pane_id,
        query.stream_id,
        query.cursor,
        query.limit.unwrap_or(api::MAX_READ_BYTES),
        !query.raw.unwrap_or(false),
    ) {
        Ok(read) => json_ok(serde_json::json!({
            "data": read.data,
            "cursor": read.cursor,
            "truncated": read.truncated,
            "stream_id": read.stream_id,
            "pane_id": pane_id,
        })),
        Err(error) => error.into_response(),
    }
}

/// 兼容公网中转 256 KB/s 固定 1 秒限速窗口：设备侧主动把中转 WebSocket 推送控制在安全预算内，
/// 爆发输出（如 agy /resume）超限时折叠过渡帧并在窗口刷新后自动补发紧凑最新快照，
/// 避免中转静默丢掉尾部最新内容与 TUI 输入框。
const TUNNELED_WS_WINDOW_BUDGET_BYTES: usize = 180 * 1024;
const TUNNELED_WS_SNAPSHOT_MAX_BYTES: usize = 160 * 1024;
const DIRECT_WS_SNAPSHOT_MAX_BYTES: usize = 2 * 1024 * 1024;
/// HTTP 按需拉取更早历史快照的安全上限（留足余量，兼容公网中转 2 MiB HTTP 响应上限）。
const HTTP_SNAPSHOT_MAX_BYTES: usize = 1_500_000;
const TUNNELED_WAKE_DELTA_MAX_BYTES: usize = 96 * 1024;
/// 必须严格小于 `api::MAX_READ_BYTES`（256 KiB），这样 `read(..., max_delta + 1)` 才能通过
/// `data.len() > max_delta` 准确判断增量是否超出单次追平阈值，避免静默截断丢尾部输出。
const DIRECT_WAKE_DELTA_MAX_BYTES: usize = 192 * 1024;
const _: () = assert!(DIRECT_WAKE_DELTA_MAX_BYTES < api::MAX_READ_BYTES);
const TUNNELED_RESYNC_QUIET_DELAY: Duration = Duration::from_millis(220);
const TUNNELED_WINDOW_RESET_MARGIN: Duration = Duration::from_millis(60);
const WS_OUTBOUND_CHANNEL_CAPACITY: usize = 32;
const WS_OUTPUT_COALESCE_MAX_BYTES: usize = 16 * 1024;
const WS_BACKPRESSURE_RESYNC_DELAY: Duration = Duration::from_millis(200);

struct PendingResync {
    lines: usize,
    deadline: tokio::time::Instant,
    hard_cap: tokio::time::Instant,
}

impl PendingResync {
    fn schedule(lines: usize, deadline: tokio::time::Instant) -> Self {
        Self {
            lines,
            deadline,
            hard_cap: deadline + Duration::from_millis(350),
        }
    }
}

struct TunnelSendBudget {
    enabled: bool,
    window_start: tokio::time::Instant,
    bytes_in_window: usize,
}

impl TunnelSendBudget {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            window_start: tokio::time::Instant::now(),
            bytes_in_window: 0,
        }
    }

    fn refresh(&mut self, now: tokio::time::Instant) {
        if now.saturating_duration_since(self.window_start) >= Duration::from_secs(1) {
            self.window_start = now;
            self.bytes_in_window = 0;
        }
    }

    fn can_consume(&mut self, bytes: usize) -> bool {
        if !self.enabled {
            return true;
        }
        let now = tokio::time::Instant::now();
        self.refresh(now);
        self.bytes_in_window.saturating_add(bytes) <= TUNNELED_WS_WINDOW_BUDGET_BYTES
    }

    fn can_consume_snapshot(&mut self, bytes: usize) -> bool {
        if !self.enabled {
            return true;
        }
        let now = tokio::time::Instant::now();
        self.refresh(now);
        self.bytes_in_window == 0
            || self.bytes_in_window.saturating_add(bytes) <= TUNNELED_WS_WINDOW_BUDGET_BYTES
    }

    fn consume(&mut self, bytes: usize) {
        if !self.enabled {
            return;
        }
        let now = tokio::time::Instant::now();
        self.refresh(now);
        self.bytes_in_window = self.bytes_in_window.saturating_add(bytes);
    }

    fn next_window_deadline(&mut self) -> tokio::time::Instant {
        let now = tokio::time::Instant::now();
        self.refresh(now);
        if self.bytes_in_window == 0 {
            now
        } else {
            self.window_start + Duration::from_secs(1) + TUNNELED_WINDOW_RESET_MARGIN
        }
    }
}

fn snapshot_to_json(tab_id: &str, pane_id: &str, snap: &api::PaneSnapshot) -> serde_json::Value {
    serde_json::json!({
        "type": "snapshot",
        "tab_id": tab_id,
        "pane_id": pane_id,
        "cols": snap.cols,
        "rows": snap.rows,
        "cursor_col": snap.cursor_col,
        "cursor_row": snap.cursor_row,
        "cursor_visible": snap.cursor_visible,
        "alt_screen": snap.alt_screen,
        "app_cursor": snap.app_cursor,
        "bracketed_paste": snap.bracketed_paste,
        "mouse_mode": snap.mouse_mode,
        "sgr_mouse": snap.sgr_mouse,
        "stream_id": snap.stream_id,
        "cursor": snap.cursor,
        "history_included": snap.history_included,
        "history_total": snap.history_total,
        "ansi": snap.ansi,
        "text": snap.text,
    })
}

/// WebSocket 推送的紧凑快照：前端 xterm.js 直接消费 `ansi` 并从缓冲区提取阅读文本，
/// 省略冗余的 `text` 副本，并按目标字节上限逐级收缩历史行数，优先确保当前屏（最新输出与输入框）必达。
fn ws_snapshot_to_json(tab_id: &str, pane_id: &str, snap: &api::PaneSnapshot) -> serde_json::Value {
    serde_json::json!({
        "type": "snapshot",
        "tab_id": tab_id,
        "pane_id": pane_id,
        "cols": snap.cols,
        "rows": snap.rows,
        "cursor_col": snap.cursor_col,
        "cursor_row": snap.cursor_row,
        "cursor_visible": snap.cursor_visible,
        "alt_screen": snap.alt_screen,
        "app_cursor": snap.app_cursor,
        "bracketed_paste": snap.bracketed_paste,
        "mouse_mode": snap.mouse_mode,
        "sgr_mouse": snap.sgr_mouse,
        "stream_id": snap.stream_id,
        "cursor": snap.cursor,
        "history_included": snap.history_included,
        "history_total": snap.history_total,
        "ansi": snap.ansi,
    })
}

fn build_snapshot_payload_with_limit(
    outputs: &api::OutputRegistry,
    tab_id: &str,
    pane_id: &str,
    requested_history: usize,
    max_bytes: usize,
    compact: bool,
) -> Result<(u64, u64, String), api::ApiError> {
    let mut candidates = Vec::with_capacity(12);
    candidates.push(requested_history);
    for fallback in [6000, 4000, 2500, 1500, 1000, 700, 500, 350, 200, 100, 40, 0] {
        if fallback < requested_history {
            candidates.push(fallback);
        }
    }
    let encode = |snap: &api::PaneSnapshot| {
        if compact {
            ws_snapshot_to_json(tab_id, pane_id, snap).to_string()
        } else {
            snapshot_to_json(tab_id, pane_id, snap).to_string()
        }
    };
    let mut last_payload = None;
    let mut last_included: Option<usize> = None;
    for lines in candidates {
        // 若上一轮已返回全部实际历史（例如实际仅 800 行），跳过所有 >= 800 的候选项避免重复锁表与序列化。
        if lines > 0 && last_included.is_some_and(|inc| lines >= inc) {
            continue;
        }
        let snap = outputs.snapshot(tab_id, pane_id, lines)?;
        last_included = Some(snap.history_included);
        let payload = encode(&snap);
        if payload.len() <= max_bytes || lines == 0 {
            return Ok((snap.stream_id, snap.cursor, payload));
        }
        last_payload = Some((snap.stream_id, snap.cursor, payload));
    }
    match last_payload {
        Some(item) => Ok(item),
        None => {
            let snap = outputs.snapshot(tab_id, pane_id, 0)?;
            let payload = encode(&snap);
            Ok((snap.stream_id, snap.cursor, payload))
        }
    }
}

fn build_ws_snapshot_payload(
    outputs: &api::OutputRegistry,
    tab_id: &str,
    pane_id: &str,
    requested_history: usize,
    max_bytes: usize,
) -> Result<(u64, u64, String), api::ApiError> {
    build_snapshot_payload_with_limit(outputs, tab_id, pane_id, requested_history, max_bytes, true)
}

async fn snapshot_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    Query(query): Query<SnapshotQuery>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let pane_id = match resolve_pane(&state, &tab_id, query.pane_id).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    let history = query
        .history_lines
        .unwrap_or(api::DEFAULT_SNAPSHOT_HISTORY_LINES)
        .min(api::MAX_SNAPSHOT_HISTORY_LINES);
    let compact = query.compact.as_deref().is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    });
    match build_snapshot_payload_with_limit(
        &state.outputs,
        &tab_id,
        &pane_id,
        history,
        HTTP_SNAPSHOT_MAX_BYTES,
        compact,
    ) {
        Ok((_, _, body)) => (
            StatusCode::OK,
            [(
                CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            )],
            body,
        )
            .into_response(),
        Err(error) => error.into_response(),
    }
}

#[derive(Deserialize)]
struct AgySessionsQuery {
    pane_id: Option<String>,
    provider: Option<String>,
}

async fn agy_sessions_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    Query(query): Query<AgySessionsQuery>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    match state
        .bridge
        .call(api::ApiOperation::AgySessions {
            tab_id,
            pane_id: query.pane_id,
            provider: query.provider,
        })
        .await
    {
        Ok(api::ApiReply::JsonPayload(payload)) => json_ok(payload),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "内部响应类型异常",
        ),
        Err(error) => error.into_response(),
    }
}

async fn agy_commands_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    Query(query): Query<AgySessionsQuery>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    match state
        .bridge
        .call(api::ApiOperation::AgyCommands {
            tab_id,
            pane_id: query.pane_id,
            provider: query.provider,
        })
        .await
    {
        Ok(api::ApiReply::JsonPayload(payload)) => json_ok(payload),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "内部响应类型异常",
        ),
        Err(error) => error.into_response(),
    }
}

#[derive(Deserialize)]
struct AgyTranscriptQuery {
    pane_id: Option<String>,
    provider: Option<String>,
    conversation_id: String,
    source_hint: Option<String>,
    since_offset: Option<u64>,
    before_offset: Option<u64>,
    max_bytes: Option<usize>,
}

async fn agy_transcript_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    Query(query): Query<AgyTranscriptQuery>,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    match state
        .bridge
        .call(api::ApiOperation::AgyTranscript {
            tab_id,
            pane_id: query.pane_id,
            provider: query.provider,
            conversation_id: query.conversation_id,
            source_hint: query.source_hint,
            since_offset: query.since_offset,
            before_offset: query.before_offset,
            max_bytes: query.max_bytes,
        })
        .await
    {
        Ok(api::ApiReply::JsonPayload(payload)) => json_ok(payload),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "内部响应类型异常",
        ),
        Err(error) => error.into_response(),
    }
}

#[derive(Deserialize)]
struct AgySendPayload {
    pane_id: Option<String>,
    provider: Option<String>,
    conversation_id: String,
    workspace: Option<String>,
    prompt: String,
}

async fn agy_send_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    body: axum::body::Body,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let payload: AgySendPayload = match read_json_body(body).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };
    match state
        .bridge
        .call(api::ApiOperation::AgySend {
            tab_id,
            pane_id: payload.pane_id,
            provider: payload.provider,
            conversation_id: payload.conversation_id,
            workspace: payload.workspace,
            prompt: payload.prompt,
        })
        .await
    {
        Ok(api::ApiReply::JsonPayload(value)) => json_ok(value),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "内部响应类型异常",
        ),
        Err(error) => error.into_response(),
    }
}

#[derive(Deserialize)]
struct AgyCancelPayload {
    provider: Option<String>,
    conversation_id: String,
}

async fn agy_cancel_tab(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    body: axum::body::Body,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let payload: AgyCancelPayload = match read_json_body(body).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };
    let parsed_provider =
        match crate::agent_transcript::AgentProvider::parse(payload.provider.as_deref()) {
            Ok(p) => p,
            Err(msg) => return json_error(StatusCode::BAD_REQUEST, "bad_request", msg),
        };
    let valid_id = match crate::agent_transcript::validate_conversation_id(&payload.conversation_id)
    {
        Ok(id) => id,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, "bad_request", msg),
    };
    let cancelled = crate::agent_transcript::runner().cancel(&tab_id, parsed_provider, valid_id);
    json_ok(serde_json::json!({
        "ok": true,
        "cancelled": cancelled,
    }))
}

async fn saved_ssh(State(state): State<RemoteAppState>, headers: HeaderMap) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let groups = tokio::task::spawn_blocking(|| {
        let store = ConnectionStore::load();
        store
            .groups
            .iter()
            .map(|(group_id, group)| {
                let hosts: Vec<serde_json::Value> = group
                    .hosts
                    .iter()
                    .map(|(host_id, host)| {
                        let has_password = KeyringEntry::new(&host.user, &host.host, host.port)
                            .retrieve_password()
                            .ok()
                            .flatten()
                            .is_some();
                        serde_json::json!({
                            "id": host_id,
                            "label": if host.label.is_empty() { &host.host } else { &host.label },
                            "host": host.host,
                            "port": host.port,
                            "user": host.user,
                            "auth": host.auth.to_string(),
                            "has_password": has_password,
                            "proxy_jump": !host.proxy_jump.trim().is_empty(),
                        })
                    })
                    .collect();
                serde_json::json!({
                    "id": group_id,
                    "label": if group.label.is_empty() { group_id } else { &group.label },
                    "hosts": hosts,
                })
            })
            .collect::<Vec<serde_json::Value>>()
    })
    .await
    .unwrap_or_default();
    json_ok(serde_json::json!({ "groups": groups }))
}

#[derive(Deserialize)]
struct OpenSavedSshPayload {
    group: String,
    host: String,
}

async fn open_saved_ssh(
    State(state): State<RemoteAppState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !is_authenticated(&state, &headers) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    let payload: OpenSavedSshPayload = match read_json_body(body).await {
        Ok(payload) => payload,
        Err(resp) => return resp,
    };
    let resolved = tokio::task::spawn_blocking(
        move || -> Result<api::OpenSshRequest, (StatusCode, &'static str, &'static str)> {
            let store = ConnectionStore::load();
            let Some(host) = store
                .groups
                .get(&payload.group)
                .and_then(|group| group.hosts.get(&payload.host))
            else {
                return Err((StatusCode::NOT_FOUND, "not_found", "找不到这本书签"));
            };
            if !host.proxy_jump.trim().is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "这本书签配置了跳板机，当前接口还不支持",
                ));
            }

            let mut password = None;
            let mut key_path = None;
            let auth_method = match host.auth {
                AuthMethod::Keyring | AuthMethod::Password => {
                    let stored = KeyringEntry::new(&host.user, &host.host, host.port)
                        .retrieve_password()
                        .ok()
                        .flatten();
                    let Some(secret) = stored else {
                        return Err((
                            StatusCode::BAD_REQUEST,
                            "bad_request",
                            "这本书签没有已保存的密码",
                        ));
                    };
                    password = Some(secret);
                    "password"
                }
                AuthMethod::Key => {
                    if !host.key_path.trim().is_empty() {
                        key_path = Some(host.key_path.clone());
                        "key"
                    } else {
                        "agent"
                    }
                }
                AuthMethod::Agent => "agent",
            };

            Ok(api::OpenSshRequest {
                host: host.host.clone(),
                port: host.port,
                user: host.user.clone(),
                password,
                auth_method: Some(auth_method.to_string()),
                key_path,
                proxy_jump: None,
            })
        },
    )
    .await;

    let req = match resolved {
        Ok(Ok(req)) => req,
        Ok(Err((status, code, msg))) => return json_error(status, code, msg),
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "读取 SSH 书签失败",
            )
        }
    };
    match state.bridge.call(api::ApiOperation::OpenSsh(req)).await {
        Ok(api::ApiReply::Opened(tab)) => json_ok(serde_json::json!({
            "id": tab.id,
            "label": tab.label,
        })),
        Ok(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unexpected_reply",
            "主线程返回了不匹配的响应",
        ),
        Err(error) => error.into_response(),
    }
}

// ---------------------------------------------------------------------------
// 终端 WebSocket（直连与中转隧道共用同一核心会话循环）
// ---------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WsClientMsg {
    Write {
        data: String,
    },
    Resync {
        #[serde(default)]
        history_lines: Option<usize>,
    },
    Visibility {
        visible: bool,
        #[serde(default)]
        resync: bool,
        #[serde(default)]
        history_lines: Option<usize>,
    },
    ImageBegin {
        upload_id: String,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        ext: String,
        #[serde(default)]
        filename: Option<String>,
        total_bytes: usize,
        total_chunks: u32,
    },
    ImageChunk {
        upload_id: String,
        index: u32,
        data_b64: String,
    },
    ImageCommit {
        upload_id: String,
        #[serde(default = "default_true")]
        paste_to_terminal: bool,
    },
    ImageCancel {
        upload_id: String,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    ReleaseResize,
    Ping,
}

static NEXT_WS_CLIENT_ID: AtomicU64 = AtomicU64::new(1);

/// 追踪当前 WebSocket 连接是否接管了远端 PTY 尺寸；无论连接正常结束还是被 abort，
/// 释放守卫时都会自动通知主线程恢复桌面端面板尺寸。
struct RemoteResizeGuard {
    bridge: api::Bridge,
    tab_id: String,
    pane_id: String,
    owner_id: u64,
    active: bool,
}

impl RemoteResizeGuard {
    fn new(bridge: api::Bridge, tab_id: String, pane_id: String, owner_id: u64) -> Self {
        Self {
            bridge,
            tab_id,
            pane_id,
            owner_id,
            active: false,
        }
    }

    fn set_active(&mut self, active: bool) {
        self.active = active;
    }
}

impl Drop for RemoteResizeGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let bridge = self.bridge.clone();
        let tab_id = self.tab_id.clone();
        let pane_id = self.pane_id.clone();
        let owner_id = self.owner_id;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = bridge
                    .call(api::ApiOperation::ReleaseResize {
                        tab_id,
                        pane_id: Some(pane_id),
                        owner_id,
                    })
                    .await;
            });
        }
    }
}

enum PendingWsUploadMode {
    Image { ext: &'static str },
    File { filename: String },
}

struct PendingWsImageUpload {
    upload_id: String,
    mode: PendingWsUploadMode,
    expected_bytes: usize,
    expected_chunks: u32,
    next_index: u32,
    bytes: Vec<u8>,
}

struct AtomicFlagResetGuard(Arc<AtomicBool>);

impl Drop for AtomicFlagResetGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

async fn send_ws_control_json(out_tx: &mpsc::Sender<String>, value: serde_json::Value) -> bool {
    let payload = value.to_string();
    match tokio::time::timeout(WS_CONTROL_SEND_TIMEOUT, out_tx.send(payload)).await {
        Ok(Ok(())) => true,
        Ok(Err(_)) => false,
        Err(_) => {
            // 下游短暂背压时尝试非阻塞兜底，仍满则继续保持会话存活。
            let _ = out_tx.try_send(value.to_string());
            true
        }
    }
}

fn is_valid_upload_id(upload_id: &str) -> bool {
    !upload_id.is_empty()
        && upload_id.len() <= 64
        && upload_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// 跨包多字节 UTF-8 拼接缓冲，保证发送给浏览器的每一段实时输出都是有效 UTF-8。
#[derive(Default)]
struct Utf8Chunker {
    pending: Vec<u8>,
}

impl Utf8Chunker {
    fn push(&mut self, bytes: &[u8]) -> String {
        if bytes.is_empty() && self.pending.is_empty() {
            return String::new();
        }
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.pending.clear();
                    break;
                }
                Err(error) => {
                    let valid_up_to = error.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(valid) = std::str::from_utf8(&self.pending[..valid_up_to]) {
                            out.push_str(valid);
                        }
                        self.pending.drain(..valid_up_to);
                    }
                    match error.error_len() {
                        Some(invalid_len) => {
                            let skip = invalid_len.min(self.pending.len()).max(1);
                            self.pending.drain(..skip);
                        }
                        None => break,
                    }
                }
            }
        }
        if self.pending.len() > 4 {
            let overflow = self.pending.len() - 3;
            self.pending.drain(..overflow);
        }
        out
    }

    fn clear(&mut self) {
        self.pending.clear();
    }
}

async fn ws_tab(
    State(state): State<RemoteAppState>,
    extensions: axum::http::Extensions,
    headers: HeaderMap,
    AxumPath(tab_id): AxumPath<String>,
    Query(query): Query<SnapshotQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let peer_addr = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| *addr);
    let Some(session_token) = extract_cookie_token(&headers) else {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    };
    if !state.sessions.validate(Some(&session_token)) {
        return json_error(StatusCode::UNAUTHORIZED, "unauthorized", "Unauthorized");
    }
    if !origin_matches(&headers, peer_addr) {
        return json_error(
            StatusCode::FORBIDDEN,
            "forbidden_origin",
            "拒绝跨站 WebSocket 来源",
        );
    }
    let pane_id = match resolve_pane(&state, &tab_id, query.pane_id).await {
        Ok(id) => id,
        Err(resp) => return resp,
    };
    let history_lines = query
        .history_lines
        .unwrap_or(api::DEFAULT_SNAPSHOT_HISTORY_LINES)
        .min(api::MAX_SNAPSHOT_HISTORY_LINES);
    let rx = match state.outputs.subscribe(&tab_id, &pane_id) {
        Ok((_, rx)) => rx,
        Err(error) => return error.into_response(),
    };
    let Some(guard) = WsGuard::try_acquire(&state.active_ws) else {
        return json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_ws_connections",
            "WebSocket 连接数已达上限",
        );
    };
    ws.max_message_size(MAX_REMOTE_BODY_BYTES)
        .on_upgrade(move |socket| {
            run_direct_ws(
                socket,
                state,
                session_token,
                tab_id,
                pane_id,
                history_lines,
                rx,
                guard,
            )
        })
}

#[allow(clippy::too_many_arguments)]
async fn run_direct_ws(
    socket: WebSocket,
    state: RemoteAppState,
    session_token: String,
    tab_id: String,
    pane_id: String,
    history_lines: usize,
    rx: tokio::sync::broadcast::Receiver<api::StreamEvent>,
    guard: WsGuard,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (out_tx, mut out_rx) = mpsc::channel::<String>(WS_OUTBOUND_CHANNEL_CAPACITY);
    let (in_tx, in_rx) = mpsc::channel::<String>(64);

    let core_task = tokio::spawn(run_terminal_ws_core(
        state,
        session_token,
        tab_id,
        pane_id,
        history_lines,
        false,
        rx,
        in_rx,
        out_tx,
        guard,
    ));

    let mut heartbeat = tokio::time::interval(WS_HEARTBEAT_INTERVAL);
    heartbeat.tick().await;

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if ws_tx.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
            maybe_out = out_rx.recv() => {
                let Some(text) = maybe_out else {
                    let _ = ws_tx.send(Message::Close(None)).await;
                    break;
                };
                if ws_tx.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            maybe_in = ws_rx.next() => {
                match maybe_in {
                    Some(Ok(Message::Text(text))) => {
                        if in_tx.send(text.to_string()).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if ws_tx.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) | Some(Ok(Message::Binary(_))) => {}
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                }
            }
        }
    }
    drop(in_tx);
    core_task.abort();
}

/// 供 `relay_client` 为中转过来的浏览器 WebSocket 打开虚拟终端流（复用完全相同的安全鉴权与实时推送逻辑）。
pub async fn open_tunneled_ws(
    state: RemoteAppState,
    path: &str,
    query: &str,
    headers: &HeaderMap,
) -> Result<(mpsc::Sender<String>, mpsc::Receiver<String>), (u16, String)> {
    let Some(session_token) = extract_cookie_token(headers) else {
        return Err((401, "Unauthorized".to_string()));
    };
    if !state.sessions.validate(Some(&session_token)) {
        return Err((401, "Unauthorized".to_string()));
    }
    if !origin_matches(headers, None) {
        return Err((403, "拒绝跨站 WebSocket 来源".to_string()));
    }
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() != 5 || parts[..3] != ["api", "v1", "tabs"] || parts[4] != "ws" {
        return Err((403, "不支持的 WebSocket 路径".to_string()));
    }
    let tab_id = parts[3].to_string();
    let mut pane_id_param: Option<String> = None;
    let mut history_lines = api::DEFAULT_SNAPSHOT_HISTORY_LINES;
    for pair in query.split('&').filter(|part| !part.is_empty()) {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "pane_id" && !v.is_empty() {
                pane_id_param = Some(v.to_string());
            } else if k == "history_lines" {
                if let Ok(parsed) = v.parse::<usize>() {
                    history_lines = parsed.min(api::MAX_SNAPSHOT_HISTORY_LINES);
                }
            }
        }
    }
    let pane_id = match resolve_pane(&state, &tab_id, pane_id_param).await {
        Ok(id) => id,
        Err(_) => return Err((404, "标签或面板不存在".to_string())),
    };
    let rx = match state.outputs.subscribe(&tab_id, &pane_id) {
        Ok((_, rx)) => rx,
        Err(error) => return Err((error.status().as_u16(), error.message().to_string())),
    };
    let Some(guard) = WsGuard::try_acquire(&state.active_ws) else {
        return Err((429, "WebSocket 连接数已达上限".to_string()));
    };

    let (out_tx, out_rx) = mpsc::channel::<String>(WS_OUTBOUND_CHANNEL_CAPACITY);
    let (in_tx, in_rx) = mpsc::channel::<String>(64);
    tokio::spawn(run_terminal_ws_core(
        state,
        session_token,
        tab_id,
        pane_id,
        history_lines,
        true,
        rx,
        in_rx,
        out_tx,
        guard,
    ));
    Ok((in_tx, out_rx))
}

enum SnapshotDelivery {
    Sent,
    Deferred,
    Closed,
    SnapshotError,
}

#[allow(clippy::too_many_arguments)]
fn try_deliver_ws_snapshot(
    outputs: &api::OutputRegistry,
    tab_id: &str,
    pane_id: &str,
    lines: usize,
    snapshot_max_bytes: usize,
    budget: &mut TunnelSendBudget,
    out_tx: &mpsc::Sender<String>,
    current_stream_id: &mut u64,
    last_sent_cursor: &mut u64,
    pending_resync: &mut Option<PendingResync>,
) -> SnapshotDelivery {
    let Ok((stream_id, cursor, payload)) =
        build_ws_snapshot_payload(outputs, tab_id, pane_id, lines, snapshot_max_bytes)
    else {
        return SnapshotDelivery::SnapshotError;
    };
    let payload_len = payload.len();
    if !budget.can_consume_snapshot(payload_len) {
        let deadline = budget.next_window_deadline();
        *pending_resync = Some(PendingResync::schedule(lines, deadline));
        return SnapshotDelivery::Deferred;
    }
    match out_tx.try_send(payload) {
        Ok(()) => {
            *current_stream_id = stream_id;
            *last_sent_cursor = cursor;
            budget.consume(payload_len);
            *pending_resync = None;
            SnapshotDelivery::Sent
        }
        Err(mpsc::error::TrySendError::Full(_)) => {
            let deadline = tokio::time::Instant::now() + WS_BACKPRESSURE_RESYNC_DELAY;
            *pending_resync = Some(PendingResync::schedule(lines, deadline));
            SnapshotDelivery::Deferred
        }
        Err(mpsc::error::TrySendError::Closed(_)) => SnapshotDelivery::Closed,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_terminal_ws_core(
    state: RemoteAppState,
    session_token: String,
    tab_id: String,
    pane_id: String,
    default_history_lines: usize,
    tunneled: bool,
    mut rx: tokio::sync::broadcast::Receiver<api::StreamEvent>,
    mut in_rx: mpsc::Receiver<String>,
    out_tx: mpsc::Sender<String>,
    _guard: WsGuard,
) {
    let mut revocation_rx = state.sessions.subscribe_revocations();
    let mut utf8 = Utf8Chunker::default();
    let snapshot_max_bytes = if tunneled {
        TUNNELED_WS_SNAPSHOT_MAX_BYTES
    } else {
        DIRECT_WS_SNAPSHOT_MAX_BYTES
    };
    let mut budget = TunnelSendBudget::new(tunneled);
    let mut pending_resync: Option<PendingResync> = None;
    let mut client_hidden = false;
    let mut dirty_while_hidden = false;
    let mut force_snapshot_on_wake = false;
    let mut pending_image: Option<PendingWsImageUpload> = None;
    let image_commit_in_flight = Arc::new(AtomicBool::new(false));
    let ws_owner_id = NEXT_WS_CLIENT_ID.fetch_add(1, Ordering::Relaxed);
    let mut resize_guard = RemoteResizeGuard::new(
        state.bridge.clone(),
        tab_id.clone(),
        pane_id.clone(),
        ws_owner_id,
    );

    let (mut current_stream_id, mut last_sent_cursor) = match build_ws_snapshot_payload(
        &state.outputs,
        &tab_id,
        &pane_id,
        default_history_lines,
        snapshot_max_bytes,
    ) {
        Ok((stream_id, cursor, text)) => {
            budget.consume(text.len());
            if out_tx.send(text).await.is_err() {
                return;
            }
            (stream_id, cursor)
        }
        Err(error) => {
            let _ = out_tx
                .send(
                    serde_json::json!({
                        "type": "error",
                        "code": error.code(),
                        "error": error.message(),
                    })
                    .to_string(),
                )
                .await;
            return;
        }
    };

    loop {
        tokio::select! {
            changed = revocation_rx.changed() => {
                if changed.is_err() || !state.sessions.is_active(&session_token) {
                    let _ = out_tx.try_send(
                        serde_json::json!({
                            "type": "closed",
                            "stream_id": current_stream_id,
                            "reason": "登录会话已下线，请重新登录",
                        })
                        .to_string(),
                    );
                    break;
                }
            }
            _ = async {
                match pending_resync.as_ref() {
                    Some(resync) if !client_hidden => tokio::time::sleep_until(resync.deadline).await,
                    _ => std::future::pending::<()>().await,
                }
            } => {
                if let Some(resync) = pending_resync.take() {
                    if client_hidden {
                        dirty_while_hidden = true;
                        continue;
                    }
                    utf8.clear();
                    match try_deliver_ws_snapshot(
                        &state.outputs,
                        &tab_id,
                        &pane_id,
                        resync.lines,
                        snapshot_max_bytes,
                        &mut budget,
                        &out_tx,
                        &mut current_stream_id,
                        &mut last_sent_cursor,
                        &mut pending_resync,
                    ) {
                        SnapshotDelivery::Sent | SnapshotDelivery::Deferred => {}
                        SnapshotDelivery::Closed | SnapshotDelivery::SnapshotError => break,
                    }
                }
            }
            event = rx.recv() => {
                match event {
                    Ok(api::StreamEvent::Output { stream_id, cursor, data }) => {
                        if stream_id != current_stream_id || cursor <= last_sent_cursor {
                            continue;
                        }
                        if client_hidden {
                            // 后台期间保留 last_sent_cursor 在最后一次真正送达客户端的位置，
                            // 切回前台时优先用增量追平，避免无谓触发 term.reset() 清空手机端已有回滚历史。
                            dirty_while_hidden = true;
                            continue;
                        }
                        if let Some(resync) = pending_resync.as_mut() {
                            last_sent_cursor = cursor;
                            // 爆发输出折叠期间跳过过渡帧，把静默补发延后但不超过固定硬上限，避免持续输出饿死快照。
                            let quiet = tokio::time::Instant::now() + TUNNELED_RESYNC_QUIET_DELAY;
                            resync.deadline = resync.deadline.max(quiet.min(resync.hard_cap));
                            continue;
                        }

                        // 将当前广播队列里已就绪的连续输出碎包合并为一帧，显著降低高刷屏时的 JSON 与前端渲染开销。
                        let mut coalesced = Vec::with_capacity(data.len().min(WS_OUTPUT_COALESCE_MAX_BYTES));
                        let append_slice = |buf: &mut Vec<u8>, last: &mut u64, ev_cursor: u64, ev_data: &[u8]| {
                            let start_cursor = ev_cursor.saturating_sub(ev_data.len() as u64);
                            let slice = if start_cursor < *last {
                                let skip = usize::try_from(*last - start_cursor)
                                    .unwrap_or(ev_data.len())
                                    .min(ev_data.len());
                                &ev_data[skip..]
                            } else {
                                ev_data
                            };
                            buf.extend_from_slice(slice);
                            *last = ev_cursor;
                        };
                        append_slice(&mut coalesced, &mut last_sent_cursor, cursor, &data);

                        let mut deferred_resize: Option<(u16, u16)> = None;
                        let mut deferred_closed = false;
                        let mut deferred_lagged = false;
                        while coalesced.len() < WS_OUTPUT_COALESCE_MAX_BYTES {
                            match rx.try_recv() {
                                Ok(api::StreamEvent::Output {
                                    stream_id: next_sid,
                                    cursor: next_cursor,
                                    data: next_data,
                                }) => {
                                    if next_sid == current_stream_id && next_cursor > last_sent_cursor {
                                        append_slice(&mut coalesced, &mut last_sent_cursor, next_cursor, &next_data);
                                    }
                                }
                                Ok(api::StreamEvent::Resize {
                                    stream_id: next_sid,
                                    cols,
                                    rows,
                                }) => {
                                    if next_sid == current_stream_id {
                                        deferred_resize = Some((cols, rows));
                                        break;
                                    }
                                }
                                Ok(api::StreamEvent::Closed { stream_id: next_sid }) => {
                                    if next_sid == current_stream_id {
                                        deferred_closed = true;
                                        break;
                                    }
                                }
                                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                                    deferred_lagged = true;
                                    break;
                                }
                                Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                                Err(tokio::sync::broadcast::error::TryRecvError::Closed) => {
                                    deferred_closed = true;
                                    break;
                                }
                            }
                        }

                        if deferred_lagged {
                            utf8.clear();
                            match try_deliver_ws_snapshot(
                                &state.outputs,
                                &tab_id,
                                &pane_id,
                                default_history_lines,
                                snapshot_max_bytes,
                                &mut budget,
                                &out_tx,
                                &mut current_stream_id,
                                &mut last_sent_cursor,
                                &mut pending_resync,
                            ) {
                                SnapshotDelivery::Sent | SnapshotDelivery::Deferred => continue,
                                SnapshotDelivery::Closed | SnapshotDelivery::SnapshotError => break,
                            }
                        }

                        let text = utf8.push(&coalesced);
                        if !text.is_empty() {
                            let payload = serde_json::json!({
                                "type": "output",
                                "stream_id": current_stream_id,
                                "cursor": last_sent_cursor,
                                "data": text,
                            })
                            .to_string();
                            let payload_len = payload.len();
                            if budget.can_consume(payload_len) {
                                match out_tx.try_send(payload) {
                                    Ok(()) => budget.consume(payload_len),
                                    Err(mpsc::error::TrySendError::Full(_)) => {
                                        // 下游发送通道已满（慢客户端或切后台尚未通知）：折叠为稍后补发快照，不阻塞事件循环。
                                        utf8.clear();
                                        let deadline = tokio::time::Instant::now()
                                            + WS_BACKPRESSURE_RESYNC_DELAY;
                                        pending_resync = Some(PendingResync::schedule(
                                            default_history_lines,
                                            deadline,
                                        ));
                                    }
                                    Err(mpsc::error::TrySendError::Closed(_)) => break,
                                }
                            } else {
                                // 超过中转单秒安全预算：停止发过渡帧，等新窗口到来后直接下发最新紧凑快照。
                                utf8.clear();
                                let quiet = tokio::time::Instant::now() + TUNNELED_RESYNC_QUIET_DELAY;
                                let deadline = budget.next_window_deadline().max(quiet);
                                pending_resync =
                                    Some(PendingResync::schedule(default_history_lines, deadline));
                            }
                        }

                        if let Some((cols, rows)) = deferred_resize {
                            if pending_resync.is_none() {
                                let payload = serde_json::json!({
                                    "type": "resize",
                                    "stream_id": current_stream_id,
                                    "cols": cols,
                                    "rows": rows,
                                })
                                .to_string();
                                let payload_len = payload.len();
                                if budget.can_consume(payload_len) {
                                    match out_tx.try_send(payload) {
                                        Ok(()) => budget.consume(payload_len),
                                        Err(mpsc::error::TrySendError::Full(_)) => {
                                            let deadline = tokio::time::Instant::now()
                                                + WS_BACKPRESSURE_RESYNC_DELAY;
                                            pending_resync = Some(PendingResync::schedule(
                                                default_history_lines,
                                                deadline,
                                            ));
                                        }
                                        Err(mpsc::error::TrySendError::Closed(_)) => break,
                                    }
                                } else {
                                    let deadline = budget.next_window_deadline();
                                    pending_resync = Some(PendingResync::schedule(
                                        default_history_lines,
                                        deadline,
                                    ));
                                }
                            }
                        }
                        if deferred_closed {
                            let _ = out_tx.try_send(
                                serde_json::json!({
                                    "type": "closed",
                                    "stream_id": current_stream_id,
                                    "reason": "终端会话已结束或重连",
                                })
                                .to_string(),
                            );
                            break;
                        }
                    }
                    Ok(api::StreamEvent::Resize { stream_id, cols, rows }) => {
                        if stream_id != current_stream_id {
                            continue;
                        }
                        if client_hidden {
                            dirty_while_hidden = true;
                            force_snapshot_on_wake = true;
                            continue;
                        }
                        let payload = serde_json::json!({
                            "type": "resize",
                            "stream_id": stream_id,
                            "cols": cols,
                            "rows": rows,
                        })
                        .to_string();
                        match out_tx.try_send(payload) {
                            Ok(()) => {}
                            Err(mpsc::error::TrySendError::Full(_)) => {
                                let deadline =
                                    tokio::time::Instant::now() + WS_BACKPRESSURE_RESYNC_DELAY;
                                pending_resync =
                                    Some(PendingResync::schedule(default_history_lines, deadline));
                            }
                            Err(mpsc::error::TrySendError::Closed(_)) => break,
                        }
                    }
                    Ok(api::StreamEvent::Closed { stream_id }) => {
                        if stream_id != current_stream_id {
                            continue;
                        }
                        let _ = out_tx.try_send(
                            serde_json::json!({
                                "type": "closed",
                                "stream_id": stream_id,
                                "reason": "终端会话已结束或重连",
                            })
                            .to_string(),
                        );
                        break;
                    }
                    Err(RecvError::Lagged(_)) => {
                        if client_hidden {
                            dirty_while_hidden = true;
                            force_snapshot_on_wake = true;
                            continue;
                        }
                        if pending_resync
                            .as_ref()
                            .is_some_and(|resync| tokio::time::Instant::now() < resync.deadline)
                        {
                            // 已有未到期的快照计划（受中转预算或背压节流），避免在高频 lag 期间反复构建并丢弃快照。
                            continue;
                        }
                        utf8.clear();
                        match try_deliver_ws_snapshot(
                            &state.outputs,
                            &tab_id,
                            &pane_id,
                            default_history_lines,
                            snapshot_max_bytes,
                            &mut budget,
                            &out_tx,
                            &mut current_stream_id,
                            &mut last_sent_cursor,
                            &mut pending_resync,
                        ) {
                            SnapshotDelivery::Sent | SnapshotDelivery::Deferred => {}
                            SnapshotDelivery::Closed | SnapshotDelivery::SnapshotError => break,
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            incoming = in_rx.recv() => {
                let Some(text) = incoming else {
                    break;
                };
                let Ok(msg) = serde_json::from_str::<WsClientMsg>(&text) else {
                    continue;
                };
                match msg {
                    WsClientMsg::Write { data } => {
                        if data.is_empty() {
                            continue;
                        }
                        if let Err(error) = state
                            .bridge
                            .call(api::ApiOperation::Write {
                                tab_id: tab_id.clone(),
                                pane_id: Some(pane_id.clone()),
                                data: data.into_bytes(),
                            })
                            .await
                        {
                            let _ = out_tx.try_send(
                                serde_json::json!({
                                    "type": "error",
                                    "code": error.code(),
                                    "error": error.message(),
                                })
                                .to_string(),
                            );
                        }
                    }
                    WsClientMsg::Resync { history_lines } => {
                        if client_hidden {
                            dirty_while_hidden = true;
                            force_snapshot_on_wake = true;
                            continue;
                        }
                        utf8.clear();
                        let lines = history_lines
                            .unwrap_or(default_history_lines)
                            .min(api::MAX_SNAPSHOT_HISTORY_LINES);
                        if matches!(
                            try_deliver_ws_snapshot(
                                &state.outputs,
                                &tab_id,
                                &pane_id,
                                lines,
                                snapshot_max_bytes,
                                &mut budget,
                                &out_tx,
                                &mut current_stream_id,
                                &mut last_sent_cursor,
                                &mut pending_resync,
                            ),
                            SnapshotDelivery::Closed
                        ) {
                            break;
                        }
                    }
                    WsClientMsg::Visibility {
                        visible,
                        resync,
                        history_lines,
                    } => {
                        if !visible {
                            client_hidden = true;
                            if pending_resync.take().is_some() {
                                dirty_while_hidden = true;
                                force_snapshot_on_wake = true;
                            }
                            // 手机锁屏或切到后台时自动释放远端尺寸接管，让 PC 桌面立即恢复满屏宽度；
                            // 手机切回前台时会按需重新发起同步。
                            if resize_guard.active {
                                resize_guard.set_active(false);
                                let _ = state
                                    .bridge
                                    .call(api::ApiOperation::ReleaseResize {
                                        tab_id: tab_id.clone(),
                                        pane_id: Some(pane_id.clone()),
                                        owner_id: ws_owner_id,
                                    })
                                    .await;
                                dirty_while_hidden = true;
                                force_snapshot_on_wake = true;
                            }
                            continue;
                        }
                        let had_dirty = dirty_while_hidden;
                        let must_snapshot =
                            force_snapshot_on_wake || resync || pending_resync.is_some();
                        client_hidden = false;
                        dirty_while_hidden = false;
                        force_snapshot_on_wake = false;

                        if !must_snapshot && had_dirty {
                            let max_delta = if tunneled {
                                TUNNELED_WAKE_DELTA_MAX_BYTES
                            } else {
                                DIRECT_WAKE_DELTA_MAX_BYTES
                            };
                            if let Ok(read) = state.outputs.read(
                                &tab_id,
                                &pane_id,
                                Some(current_stream_id),
                                Some(last_sent_cursor),
                                max_delta + 1,
                            ) {
                                if !read.truncated
                                    && read.stream_id == current_stream_id
                                    && read.data.len() <= max_delta
                                {
                                    let text = utf8.push(&read.data);
                                    if text.is_empty() {
                                        last_sent_cursor = read.cursor;
                                        if matches!(
                                            out_tx.try_send(
                                                serde_json::json!({ "type": "pong" }).to_string(),
                                            ),
                                            Err(mpsc::error::TrySendError::Closed(_))
                                        ) {
                                            break;
                                        }
                                        continue;
                                    }
                                    let payload = serde_json::json!({
                                        "type": "output",
                                        "stream_id": current_stream_id,
                                        "cursor": read.cursor,
                                        "data": text,
                                    })
                                    .to_string();
                                    let payload_len = payload.len();
                                    if budget.can_consume(payload_len) {
                                        match out_tx.try_send(payload) {
                                            Ok(()) => {
                                                budget.consume(payload_len);
                                                last_sent_cursor = read.cursor;
                                                continue;
                                            }
                                            Err(mpsc::error::TrySendError::Closed(_)) => break,
                                            Err(mpsc::error::TrySendError::Full(_)) => {}
                                        }
                                    }
                                }
                            }
                        }

                        let needs_snapshot = must_snapshot || had_dirty;
                        if needs_snapshot {
                            utf8.clear();
                            let lines = history_lines
                                .unwrap_or(default_history_lines)
                                .min(api::MAX_SNAPSHOT_HISTORY_LINES);
                            match try_deliver_ws_snapshot(
                                &state.outputs,
                                &tab_id,
                                &pane_id,
                                lines,
                                snapshot_max_bytes,
                                &mut budget,
                                &out_tx,
                                &mut current_stream_id,
                                &mut last_sent_cursor,
                                &mut pending_resync,
                            ) {
                                SnapshotDelivery::Sent | SnapshotDelivery::SnapshotError => {}
                                SnapshotDelivery::Deferred => {
                                    // 快照受预算/背压延迟发送时先回一帧 pong，确认链路存活。
                                    let _ = out_tx
                                        .try_send(serde_json::json!({ "type": "pong" }).to_string());
                                }
                                SnapshotDelivery::Closed => break,
                            }
                        } else if matches!(
                            out_tx.try_send(serde_json::json!({ "type": "pong" }).to_string()),
                            Err(mpsc::error::TrySendError::Closed(_))
                        ) {
                            break;
                        }
                    }
                    WsClientMsg::ImageBegin {
                        upload_id,
                        kind,
                        ext,
                        filename,
                        total_bytes,
                        total_chunks,
                    } => {
                        if !is_valid_upload_id(&upload_id) {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": "无效的上传任务标识",
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        if image_commit_in_flight.load(Ordering::Acquire) {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": "上一个文件仍在上传处理中，请稍候",
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        let mode = match kind.as_deref() {
                            Some("file") => {
                                let raw_name = filename.unwrap_or_default();
                                if raw_name.len() > 256 {
                                    if !send_ws_control_json(
                                        &out_tx,
                                        serde_json::json!({
                                            "type": "image_error",
                                            "upload_id": upload_id,
                                            "error": "文件名过长",
                                        }),
                                    )
                                    .await
                                    {
                                        break;
                                    }
                                    continue;
                                }
                                PendingWsUploadMode::File { filename: raw_name }
                            }
                            None | Some("image") => {
                                let Some(normalized_ext) =
                                    crate::clipboard_image::normalize_image_extension(&ext)
                                else {
                                    if !send_ws_control_json(
                                        &out_tx,
                                        serde_json::json!({
                                            "type": "image_error",
                                            "upload_id": upload_id,
                                            "error": "不支持的图片格式（支持 PNG / JPG / WebP / GIF / BMP）",
                                        }),
                                    )
                                    .await
                                    {
                                        break;
                                    }
                                    continue;
                                };
                                PendingWsUploadMode::Image {
                                    ext: normalized_ext,
                                }
                            }
                            Some(_) => {
                                if !send_ws_control_json(
                                    &out_tx,
                                    serde_json::json!({
                                        "type": "image_error",
                                        "upload_id": upload_id,
                                        "error": "不支持的上传类型",
                                    }),
                                )
                                .await
                                {
                                    break;
                                }
                                continue;
                            }
                        };
                        if total_bytes == 0 || total_bytes > MAX_WS_UPLOAD_BYTES {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": format!(
                                        "文件大小超出限制（最大 {} MB）",
                                        MAX_WS_UPLOAD_BYTES / (1024 * 1024)
                                    ),
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        if total_chunks == 0 || total_chunks > MAX_WS_UPLOAD_CHUNKS {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": "文件分片数量超出限制",
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        pending_image = Some(PendingWsImageUpload {
                            upload_id: upload_id.clone(),
                            mode,
                            expected_bytes: total_bytes,
                            expected_chunks: total_chunks,
                            next_index: 0,
                            bytes: Vec::with_capacity(total_bytes.min(256 * 1024)),
                        });
                        if !send_ws_control_json(
                            &out_tx,
                            serde_json::json!({
                                "type": "image_ack",
                                "upload_id": upload_id,
                                "next_index": 0,
                            }),
                        )
                        .await
                        {
                            break;
                        }
                    }
                    WsClientMsg::ImageChunk {
                        upload_id,
                        index,
                        data_b64,
                    } => {
                        let chunk_err = match pending_image.as_mut() {
                            None => Some("未找到进行中的图片上传任务".to_string()),
                            Some(pending) if pending.upload_id != upload_id => {
                                Some("图片上传任务标识不匹配".to_string())
                            }
                            Some(pending) if index != pending.next_index => Some(format!(
                                "图片分片序号不连续（期望 {}，收到 {}）",
                                pending.next_index, index
                            )),
                            Some(_) if data_b64.len() > MAX_REMOTE_BODY_BYTES => {
                                Some("单个图片分片过大".to_string())
                            }
                            Some(pending) => match BASE64.decode(data_b64.as_bytes()) {
                                Err(_) => Some("图片分片 Base64 解码失败".to_string()),
                                Ok(decoded) if decoded.is_empty() => {
                                    Some("收到空的图片分片".to_string())
                                }
                                Ok(decoded) => {
                                    let new_len = pending.bytes.len().saturating_add(decoded.len());
                                    if new_len > pending.expected_bytes {
                                        Some("图片分片累计字节数超出声明大小".to_string())
                                    } else {
                                        pending.bytes.extend_from_slice(&decoded);
                                        pending.next_index += 1;
                                        None
                                    }
                                }
                            },
                        };
                        if let Some(error) = chunk_err {
                            if pending_image
                                .as_ref()
                                .is_some_and(|pending| pending.upload_id == upload_id)
                            {
                                pending_image = None;
                            }
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": error,
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        if let Some(pending) = pending_image.as_ref() {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_ack",
                                    "upload_id": upload_id,
                                    "next_index": pending.next_index,
                                }),
                            )
                            .await
                            {
                                break;
                            }
                        }
                    }
                    WsClientMsg::ImageCommit {
                        upload_id,
                        paste_to_terminal,
                    } => {
                        let Some(pending) = pending_image.take() else {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": "未找到待提交的图片上传任务",
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        };
                        if pending.upload_id != upload_id {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": "图片上传任务标识不匹配",
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        if pending.next_index != pending.expected_chunks
                            || pending.bytes.len() != pending.expected_bytes
                        {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": "图片数据不完整，上传已取消",
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        let (extension, filename) = match pending.mode {
                            PendingWsUploadMode::Image { ext } => {
                                if !crate::clipboard_image::has_valid_image_magic(&pending.bytes) {
                                    if !send_ws_control_json(
                                        &out_tx,
                                        serde_json::json!({
                                            "type": "image_error",
                                            "upload_id": upload_id,
                                            "error": "文件内容不是有效的图片格式",
                                        }),
                                    )
                                    .await
                                    {
                                        break;
                                    }
                                    continue;
                                }
                                (ext.to_string(), None)
                            }
                            PendingWsUploadMode::File { filename } => (String::new(), Some(filename)),
                        };
                        if image_commit_in_flight
                            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                            .is_err()
                        {
                            if !send_ws_control_json(
                                &out_tx,
                                serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": "上一个文件仍在上传处理中，请稍候",
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        }
                        let bridge = state.bridge.clone();
                        let out_tx_clone = out_tx.clone();
                        let tab_id_clone = tab_id.clone();
                        let pane_id_clone = pane_id.clone();
                        let in_flight_guard =
                            AtomicFlagResetGuard(Arc::clone(&image_commit_in_flight));
                        tokio::spawn(async move {
                            let _guard = in_flight_guard;
                            let deadline = Instant::now() + WS_UPLOAD_TIMEOUT;
                            let reply = bridge
                                .call_with_deadline(
                                    api::ApiOperation::UploadImage {
                                        tab_id: tab_id_clone,
                                        pane_id: Some(pane_id_clone),
                                        extension,
                                        filename,
                                        bytes: pending.bytes,
                                        paste_to_terminal,
                                    },
                                    deadline,
                                )
                                .await;
                            let payload = match reply {
                                Ok(api::ApiReply::ImageUploaded { path }) => serde_json::json!({
                                    "type": "image_uploaded",
                                    "upload_id": upload_id,
                                    "path": path,
                                }),
                                Ok(_) => serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": "主线程返回了不匹配的上传响应",
                                }),
                                Err(error) => serde_json::json!({
                                    "type": "image_error",
                                    "upload_id": upload_id,
                                    "error": error.message(),
                                }),
                            };
                            let _ = send_ws_control_json(&out_tx_clone, payload).await;
                        });
                    }
                    WsClientMsg::ImageCancel { upload_id } => {
                        if pending_image
                            .as_ref()
                            .is_some_and(|pending| pending.upload_id == upload_id)
                        {
                            pending_image = None;
                        }
                    }
                    WsClientMsg::Resize { cols, rows } => {
                        // 在 await 之前先激活守卫：若主线程已写入覆写表而此时 WS 被 abort，
                        // Drop 仍会发送幂等的 ReleaseResize，避免桌面端永久卡在远端窄尺寸。
                        let was_active = resize_guard.active;
                        resize_guard.set_active(true);
                        match state
                            .bridge
                            .call(api::ApiOperation::Resize {
                                tab_id: tab_id.clone(),
                                pane_id: Some(pane_id.clone()),
                                owner_id: ws_owner_id,
                                cols,
                                rows,
                            })
                            .await
                        {
                            Ok(api::ApiReply::Resized { cols, rows }) => {
                                let _ = out_tx.try_send(
                                    serde_json::json!({
                                        "type": "resize_ack",
                                        "synced": true,
                                        "cols": cols,
                                        "rows": rows,
                                    })
                                    .to_string(),
                                );
                            }
                            Ok(_) => {}
                            Err(error) => {
                                if !was_active {
                                    resize_guard.set_active(false);
                                }
                                let _ = out_tx.try_send(
                                    serde_json::json!({
                                        "type": "error",
                                        "code": error.code(),
                                        "error": error.message(),
                                    })
                                    .to_string(),
                                );
                            }
                        }
                    }
                    WsClientMsg::ReleaseResize => {
                        resize_guard.set_active(false);
                        let _ = state
                            .bridge
                            .call(api::ApiOperation::ReleaseResize {
                                tab_id: tab_id.clone(),
                                pane_id: Some(pane_id.clone()),
                                owner_id: ws_owner_id,
                            })
                            .await;
                        let _ = out_tx.try_send(
                            serde_json::json!({
                                "type": "resize_ack",
                                "synced": false,
                            })
                            .to_string(),
                        );
                    }
                    WsClientMsg::Ping => {
                        if matches!(
                            out_tx.try_send(serde_json::json!({ "type": "pong" }).to_string()),
                            Err(mpsc::error::TrySendError::Closed(_))
                        ) {
                            break;
                        }
                    }
                }
            }
        }
    }
}
