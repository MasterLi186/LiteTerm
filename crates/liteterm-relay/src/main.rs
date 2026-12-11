//! LiteTerm 专用多租户轻量公网中转服务端 (`liteterm-relay`)。
//!
//! 可部署于单台低配国内轻量云服务器（配合 Caddy/Nginx 自动 HTTPS），为多个 LiteTerm
//! 用户提供免注册、基于 Ed25519 设备身份签名绑定、完全隔离、永久固定地址的公网入口：
//!
//!   `https://<your-domain>/d/<12-hex-device-id>/`
//!
//! 安全防滥用特性：
//! - 设备必须使用 Ed25519 私钥签署挑战值，杜绝抢占/劫持他人设备地址；
//! - 严格路径白名单：仅转发 LiteTerm 远程控制台与 `/api/v1/*` 终端接口，拒绝通用网站代理；
//! - 支持最大在线设备数、单设备最大并发 WS 数、单设备限速与设备 ID 黑名单；
//! - 可选 `--token` 社区邀请码，留空则完全免注册开放。

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::{Duration, Instant},
};

use axum::{
    body::{to_bytes, Body},
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, FromRequestParts, Path as AxumPath, Request, State,
    },
    http::{
        header::{LOCATION, UPGRADE},
        HeaderMap, HeaderName, HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
    routing::{any, get},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use futures_util::{SinkExt, StreamExt};
use liteterm_relay::protocol::{
    is_allowed_remote_path, is_valid_device_id, verify_relay_challenge, RelayClientMsg,
    RelayServerMsg, MAX_TUNNEL_HTTP_BODY_BYTES,
};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, oneshot};

const HTTP_TUNNEL_TIMEOUT: Duration = Duration::from_secs(20);
const WS_OPEN_TIMEOUT: Duration = Duration::from_secs(12);
const RELAY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
const RELAY_IDLE_TIMEOUT: Duration = Duration::from_secs(75);

struct RelayConfig {
    listen: String,
    public_origin: String,
    access_token: Option<String>,
    max_devices: usize,
    max_ws_per_device: usize,
    rate_limit_kbps: usize,
    blocklist: HashSet<String>,
}

struct DeviceBandwidthBucket {
    window_start: Instant,
    bytes_in_window: usize,
}

type PendingWsOpenTx = oneshot::Sender<(bool, u16, Option<String>)>;

struct DeviceTunnel {
    conn_id: u64,
    outbound: mpsc::Sender<RelayServerMsg>,
    pending_http: Mutex<HashMap<u64, oneshot::Sender<RelayClientMsg>>>,
    pending_ws: Mutex<HashMap<u64, PendingWsOpenTx>>,
    active_ws: Mutex<HashMap<u64, mpsc::Sender<String>>>,
    bandwidth: Mutex<DeviceBandwidthBucket>,
}

impl DeviceTunnel {
    /// 温和限速：返回发送该帧前需要等待的时长；单帧超出每秒窗口时允许在空窗立即放行，
    /// 绝不静默丢弃终端快照或尾帧（避免 TUI 恢复历史时丢失底部输入框）。
    fn throttle_delay(&self, bytes: usize, limit_kbps: usize) -> Duration {
        if limit_kbps == 0 {
            return Duration::ZERO;
        }
        let max_per_sec = limit_kbps.saturating_mul(1024);
        let now = Instant::now();
        let mut bucket = self
            .bandwidth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(early) = bucket.window_start.checked_duration_since(now) {
            if bucket.bytes_in_window.saturating_add(bytes) <= max_per_sec {
                bucket.bytes_in_window = bucket.bytes_in_window.saturating_add(bytes);
                return early;
            }
            let wait = early + Duration::from_secs(1);
            bucket.window_start = now + wait;
            bucket.bytes_in_window = bytes;
            return wait;
        }
        if now.saturating_duration_since(bucket.window_start) >= Duration::from_secs(1) {
            bucket.window_start = now;
            bucket.bytes_in_window = 0;
        }
        if bucket.bytes_in_window == 0
            || bucket.bytes_in_window.saturating_add(bytes) <= max_per_sec
        {
            bucket.bytes_in_window = bucket.bytes_in_window.saturating_add(bytes);
            return Duration::ZERO;
        }
        let elapsed = now.saturating_duration_since(bucket.window_start);
        let wait = Duration::from_secs(1).saturating_sub(elapsed);
        bucket.window_start = now + wait;
        bucket.bytes_in_window = bytes;
        wait
    }
}

#[derive(Clone)]
struct RelayState {
    config: Arc<RelayConfig>,
    devices: Arc<RwLock<HashMap<String, Arc<DeviceTunnel>>>>,
    next_id: Arc<AtomicU64>,
}

fn parse_args() -> RelayConfig {
    let mut listen =
        std::env::var("LITETERM_RELAY_LISTEN").unwrap_or_else(|_| "0.0.0.0:19530".to_string());
    let mut public_origin = std::env::var("LITETERM_RELAY_ORIGIN").unwrap_or_default();
    let mut access_token = std::env::var("LITETERM_RELAY_TOKEN")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let mut max_devices: usize = 200;
    let mut max_ws_per_device: usize = 6;
    let mut rate_limit_kbps: usize = 1024;
    let mut blocklist = HashSet::new();

    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--listen" if i + 1 < args.len() => {
                listen = args[i + 1].clone();
                i += 2;
            }
            "--public-origin" if i + 1 < args.len() => {
                public_origin = args[i + 1].trim_end_matches('/').to_string();
                i += 2;
            }
            "--token" if i + 1 < args.len() => {
                let val = args[i + 1].trim().to_string();
                access_token = (!val.is_empty()).then_some(val);
                i += 2;
            }
            "--max-devices" if i + 1 < args.len() => {
                if let Ok(v) = args[i + 1].parse() {
                    max_devices = v;
                }
                i += 2;
            }
            "--max-ws-per-device" if i + 1 < args.len() => {
                if let Ok(v) = args[i + 1].parse() {
                    max_ws_per_device = v;
                }
                i += 2;
            }
            "--rate-limit-kbps" if i + 1 < args.len() => {
                if let Ok(v) = args[i + 1].parse() {
                    rate_limit_kbps = v;
                }
                i += 2;
            }
            "--blocklist" if i + 1 < args.len() => {
                for item in args[i + 1].split(',') {
                    let item = item.trim().to_ascii_lowercase();
                    if !item.is_empty() {
                        blocklist.insert(item);
                    }
                }
                i += 2;
            }
            "-h" | "--help" => {
                println!(
                    "LiteTerm 专用多租户公网中转服务端 (liteterm-relay)\n\
                     用法:\n\
                       liteterm-relay --listen 0.0.0.0:19530 --public-origin https://remote.example.com\n\n\
                     选项:\n\
                       --listen <ADDR>            监听地址（默认 0.0.0.0:19530）\n\
                       --public-origin <URL>      公网 HTTPS 根地址（如 https://remote.example.com）\n\
                       --token <SECRET>           可选接入邀请码（留空则允许所有 LiteTerm 免注册接入）\n\
                       --max-devices <N>          最大同时在线电脑数（默认 200）\n\
                       --max-ws-per-device <N>    每台电脑最大并发浏览器 WS 数（默认 6）\n\
                       --rate-limit-kbps <KB/S>   每台电脑限速 KB/s（默认 1024，0 不限速）\n\
                       --blocklist <ID1,ID2>      封禁的设备 ID 列表"
                );
                std::process::exit(0);
            }
            _ => {
                i += 1;
            }
        }
    }

    if public_origin.is_empty() {
        public_origin = format!("http://{listen}");
    }
    RelayConfig {
        listen,
        public_origin,
        access_token,
        max_devices,
        max_ws_per_device,
        rate_limit_kbps,
        blocklist,
    }
}

#[tokio::main]
async fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let config = Arc::new(parse_args());
    let listen = config.listen.clone();
    let public_origin = config.public_origin.clone();

    let state = RelayState {
        config,
        devices: Arc::new(RwLock::new(HashMap::new())),
        next_id: Arc::new(AtomicU64::new(1)),
    };

    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/relay/connect", get(relay_connect))
        .route("/d/{device_id}", get(redirect_device_root))
        .route("/d/{device_id}/", any(proxy_device_root))
        .route("/d/{device_id}/{*rest}", any(proxy_device_path))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .expect("liteterm-relay 绑定端口失败");
    println!("liteterm-relay 已启动: listen={listen} public_origin={public_origin}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .expect("liteterm-relay 服务异常退出");
}

async fn healthz(State(state): State<RelayState>) -> Json<serde_json::Value> {
    let online_devices = state
        .devices
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .len();
    Json(serde_json::json!({
        "ok": true,
        "online_devices": online_devices,
    }))
}

async fn redirect_device_root(AxumPath(device_id): AxumPath<String>) -> Response {
    if !is_valid_device_id(&device_id) {
        return (StatusCode::NOT_FOUND, "无效设备地址").into_response();
    }
    let location = format!("/d/{device_id}/");
    (
        StatusCode::FOUND,
        [(
            LOCATION,
            HeaderValue::from_str(&location).unwrap_or_else(|_| HeaderValue::from_static("/")),
        )],
    )
        .into_response()
}

async fn relay_connect(State(state): State<RelayState>, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(MAX_TUNNEL_HTTP_BODY_BYTES * 2)
        .on_upgrade(move |socket| handle_device_tunnel(socket, state))
}

async fn handle_device_tunnel(socket: WebSocket, state: RelayState) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let mut nonce_bytes = [0_u8; 24];
    if getrandom::fill(&mut nonce_bytes).is_err() {
        return;
    }
    let nonce = hex::encode(nonce_bytes);
    let Ok(challenge_text) = serde_json::to_string(&RelayServerMsg::Challenge {
        nonce: nonce.clone(),
    }) else {
        return;
    };
    if ws_tx
        .send(Message::Text(challenge_text.into()))
        .await
        .is_err()
    {
        return;
    }

    let first_msg = tokio::time::timeout(Duration::from_secs(10), ws_rx.next()).await;
    let register_text = match first_msg {
        Ok(Some(Ok(Message::Text(text)))) => text.to_string(),
        _ => return,
    };
    let Ok(RelayClientMsg::Register {
        device_id,
        public_key_b64,
        signature_b64,
        relay_token,
    }) = serde_json::from_str::<RelayClientMsg>(&register_text)
    else {
        let _ = send_reject(&mut ws_tx, "无效注册消息").await;
        return;
    };

    if let Some(expected_token) = state.config.access_token.as_deref() {
        let provided = relay_token.as_deref().unwrap_or("");
        let matches = provided.len() == expected_token.len()
            && provided
                .as_bytes()
                .ct_eq(expected_token.as_bytes())
                .unwrap_u8()
                == 1;
        if !matches {
            let _ = send_reject(&mut ws_tx, "中转接入码错误").await;
            return;
        }
    }

    if state.config.blocklist.contains(&device_id) {
        let _ = send_reject(&mut ws_tx, "该设备已被封禁").await;
        return;
    }

    let Ok(pub_raw) = BASE64.decode(public_key_b64.as_bytes()) else {
        let _ = send_reject(&mut ws_tx, "公钥编码无效").await;
        return;
    };
    let Ok(sig_raw) = BASE64.decode(signature_b64.as_bytes()) else {
        let _ = send_reject(&mut ws_tx, "签名编码无效").await;
        return;
    };
    if let Err(reason) = verify_relay_challenge(&device_id, &pub_raw, &nonce, &sig_raw) {
        let _ = send_reject(&mut ws_tx, &reason).await;
        return;
    }

    let conn_id = state.next_id.fetch_add(1, Ordering::Relaxed);
    let (outbound_tx, mut outbound_rx) = mpsc::channel::<RelayServerMsg>(256);
    let tunnel = Arc::new(DeviceTunnel {
        conn_id,
        outbound: outbound_tx.clone(),
        pending_http: Mutex::new(HashMap::new()),
        pending_ws: Mutex::new(HashMap::new()),
        active_ws: Mutex::new(HashMap::new()),
        bandwidth: Mutex::new(DeviceBandwidthBucket {
            window_start: Instant::now(),
            bytes_in_window: 0,
        }),
    });

    let at_capacity = {
        let mut map = state
            .devices
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !map.contains_key(&device_id) && map.len() >= state.config.max_devices {
            true
        } else {
            map.insert(device_id.clone(), Arc::clone(&tunnel));
            false
        }
    };
    if at_capacity {
        let _ = send_reject(&mut ws_tx, "中转服务器已达最大在线设备上限").await;
        return;
    }

    let public_url = format!("{}/d/{}/", state.config.public_origin, device_id);
    if outbound_tx
        .send(RelayServerMsg::Registered {
            device_id: device_id.clone(),
            public_url: public_url.clone(),
        })
        .await
        .is_err()
    {
        let mut map = state
            .devices
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if map
            .get(&device_id)
            .is_some_and(|cur| cur.conn_id == conn_id)
        {
            map.remove(&device_id);
        }
        return;
    }
    log::info!("设备上线: device_id={device_id} url={public_url}");

    let send_task = tokio::spawn(async move {
        let mut heartbeat = tokio::time::interval(RELAY_HEARTBEAT_INTERVAL);
        heartbeat.tick().await;
        loop {
            tokio::select! {
                _ = heartbeat.tick() => {
                    if let Ok(ping) = serde_json::to_string(&RelayServerMsg::Ping) {
                        if ws_tx.send(Message::Text(ping.into())).await.is_err() {
                            break;
                        }
                    }
                }
                maybe_msg = outbound_rx.recv() => {
                    let Some(msg) = maybe_msg else {
                        break;
                    };
                    let Ok(text) = serde_json::to_string(&msg) else {
                        continue;
                    };
                    if ws_tx.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = ws_tx.send(Message::Close(None)).await;
    });

    while let Ok(Some(frame)) = tokio::time::timeout(RELAY_IDLE_TIMEOUT, ws_rx.next()).await {
        let text = match frame {
            Ok(Message::Text(text)) => text.to_string(),
            Ok(Message::Ping(_)) | Ok(Message::Pong(_)) | Ok(Message::Binary(_)) => continue,
            Ok(Message::Close(_)) | Err(_) => break,
        };
        let Ok(msg) = serde_json::from_str::<RelayClientMsg>(&text) else {
            continue;
        };
        match msg {
            RelayClientMsg::HttpResponse { req_id, .. } => {
                if let Some(tx) = tunnel
                    .pending_http
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&req_id)
                {
                    let _ = tx.send(msg);
                }
            }
            RelayClientMsg::WsOpened {
                stream_id,
                ok,
                status,
                error,
            } => {
                if let Some(tx) = tunnel
                    .pending_ws
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&stream_id)
                {
                    let _ = tx.send((ok, status, error));
                }
            }
            RelayClientMsg::WsText { stream_id, data } => {
                let wait = tunnel.throttle_delay(data.len(), state.config.rate_limit_kbps);
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                let sender = tunnel
                    .active_ws
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&stream_id)
                    .cloned();
                if let Some(tx) = sender {
                    let _ = tokio::time::timeout(Duration::from_millis(150), tx.send(data)).await;
                }
            }
            RelayClientMsg::WsClose { stream_id, .. } => {
                tunnel
                    .active_ws
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&stream_id);
            }
            RelayClientMsg::Pong | RelayClientMsg::Register { .. } => {}
        }
    }

    {
        let mut map = state
            .devices
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if map
            .get(&device_id)
            .is_some_and(|cur| cur.conn_id == conn_id)
        {
            map.remove(&device_id);
        }
    }
    tunnel
        .active_ws
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    drop(outbound_tx);
    send_task.abort();
    log::info!("设备离线: device_id={device_id}");
}

async fn send_reject(
    ws_tx: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    reason: &str,
) -> Result<(), axum::Error> {
    if let Ok(text) = serde_json::to_string(&RelayServerMsg::Rejected {
        reason: reason.to_string(),
    }) {
        ws_tx.send(Message::Text(text.into())).await?;
    }
    let _ = ws_tx.send(Message::Close(None)).await;
    Ok(())
}

async fn proxy_device_root(
    State(state): State<RelayState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    AxumPath(device_id): AxumPath<String>,
    request: Request,
) -> Response {
    proxy_device_inner(state, peer, device_id, "/".to_string(), request).await
}

async fn proxy_device_path(
    State(state): State<RelayState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    AxumPath((device_id, rest)): AxumPath<(String, String)>,
    request: Request,
) -> Response {
    let sub_path = format!("/{}", rest.trim_start_matches('/'));
    proxy_device_inner(state, peer, device_id, sub_path, request).await
}

fn client_ip_from_headers(headers: &HeaderMap, peer: SocketAddr) -> String {
    if peer.ip().is_loopback() {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(last) = xff.split(',').map(str::trim).rfind(|s| !s.is_empty()) {
                return last.to_string();
            }
        }
        if let Some(real) = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return real.to_string();
        }
    }
    peer.ip().to_string()
}

fn collect_headers(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .collect()
}

async fn proxy_device_inner(
    state: RelayState,
    peer: SocketAddr,
    device_id: String,
    sub_path: String,
    request: Request,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let is_ws_upgrade = parts
        .headers
        .get(UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let ws = if is_ws_upgrade {
        WebSocketUpgrade::from_request_parts(&mut parts, &state)
            .await
            .ok()
    } else {
        None
    };
    let request = Request::from_parts(parts, body);
    if !is_valid_device_id(&device_id) {
        return (StatusCode::NOT_FOUND, "无效设备地址").into_response();
    }
    if !is_allowed_remote_path(&sub_path) {
        return (
            StatusCode::FORBIDDEN,
            "中转服务器仅允许 LiteTerm 远程协议路径",
        )
            .into_response();
    }
    let tunnel = state
        .devices
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&device_id)
        .cloned();
    let Some(tunnel) = tunnel else {
        return (
            StatusCode::BAD_GATEWAY,
            "目标 LiteTerm 设备当前离线，请确认电脑端已开启远程控制与公网中转",
        )
            .into_response();
    };

    let base_path = format!("/d/{device_id}/");
    let query = request.uri().query().unwrap_or("").to_string();
    let client_ip = client_ip_from_headers(request.headers(), peer);
    let headers_vec = collect_headers(request.headers());
    let https = state.config.public_origin.starts_with("https://")
        || request
            .headers()
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.eq_ignore_ascii_case("https"));

    let is_ws = request
        .headers()
        .get(UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));

    if is_ws {
        let Some(ws) = ws else {
            return (StatusCode::BAD_REQUEST, "无效 WebSocket 升级请求").into_response();
        };
        let stream_id = state.next_id.fetch_add(1, Ordering::Relaxed);
        let (browser_tx, browser_rx) = mpsc::channel::<String>(128);
        // 原子校验并发上限并预先注册 active_ws 槽位：
        // 防止设备端在 WsOpened 后紧接着发出首帧 snapshot 时因竞态被丢弃。
        {
            let mut active = tunnel
                .active_ws
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if active.len() >= state.config.max_ws_per_device {
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    "该设备 WebSocket 连接数已达上限",
                )
                    .into_response();
            }
            active.insert(stream_id, browser_tx);
        }
        let mut active_guard = ActiveWsGuard::new(Arc::clone(&tunnel), stream_id);

        let (open_tx, open_rx) = oneshot::channel();
        tunnel
            .pending_ws
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(stream_id, open_tx);
        let _pending_ws_guard = PendingWsGuard::new(Arc::clone(&tunnel), stream_id);

        if tunnel
            .outbound
            .send(RelayServerMsg::WsOpen {
                stream_id,
                path: sub_path,
                query,
                headers: headers_vec,
                client_ip,
                base_path,
            })
            .await
            .is_err()
        {
            return (StatusCode::BAD_GATEWAY, "设备隧道已断开").into_response();
        }

        let open_result = tokio::time::timeout(WS_OPEN_TIMEOUT, open_rx).await;
        match open_result {
            Ok(Ok((true, _, _))) => {
                active_guard.disarm();
                ws.on_upgrade(move |socket| {
                    bridge_browser_ws(socket, tunnel, stream_id, browser_rx)
                })
            }
            Ok(Ok((false, status, error))) => {
                let code = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
                (code, error.unwrap_or_else(|| "无法打开终端流".to_string())).into_response()
            }
            _ => (StatusCode::GATEWAY_TIMEOUT, "等待设备终端响应超时").into_response(),
        }
    } else {
        let method = request.method().as_str().to_string();
        let Ok(body_bytes) = to_bytes(request.into_body(), 128 * 1024).await else {
            return (StatusCode::PAYLOAD_TOO_LARGE, "请求体过大").into_response();
        };
        let req_id = state.next_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        tunnel
            .pending_http
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(req_id, resp_tx);
        let _pending_http_guard = PendingHttpGuard::new(Arc::clone(&tunnel), req_id);

        if tunnel
            .outbound
            .send(RelayServerMsg::HttpRequest {
                req_id,
                method,
                path: sub_path,
                query,
                headers: headers_vec,
                body_b64: BASE64.encode(&body_bytes),
                client_ip,
                base_path,
                https,
            })
            .await
            .is_err()
        {
            return (StatusCode::BAD_GATEWAY, "设备隧道已断开").into_response();
        }

        match tokio::time::timeout(HTTP_TUNNEL_TIMEOUT, resp_rx).await {
            Ok(Ok(RelayClientMsg::HttpResponse {
                status,
                headers,
                body_b64,
                ..
            })) => {
                let raw = BASE64.decode(body_b64.as_bytes()).unwrap_or_default();
                let code = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
                let mut builder = axum::http::Response::builder().status(code);
                if let Some(resp_headers) = builder.headers_mut() {
                    for (name, value) in headers {
                        let lower = name.to_ascii_lowercase();
                        if matches!(lower.as_str(), "content-length" | "transfer-encoding") {
                            continue;
                        }
                        if let (Ok(hname), Ok(hval)) = (
                            HeaderName::from_bytes(lower.as_bytes()),
                            HeaderValue::from_str(&value),
                        ) {
                            resp_headers.append(hname, hval);
                        }
                    }
                }
                builder
                    .body(Body::from(raw))
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
            }
            _ => (StatusCode::GATEWAY_TIMEOUT, "等待设备响应超时").into_response(),
        }
    }
}

struct PendingHttpGuard {
    tunnel: Arc<DeviceTunnel>,
    req_id: u64,
}

impl PendingHttpGuard {
    fn new(tunnel: Arc<DeviceTunnel>, req_id: u64) -> Self {
        Self { tunnel, req_id }
    }
}

impl Drop for PendingHttpGuard {
    fn drop(&mut self) {
        self.tunnel
            .pending_http
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.req_id);
    }
}

struct PendingWsGuard {
    tunnel: Arc<DeviceTunnel>,
    stream_id: u64,
}

impl PendingWsGuard {
    fn new(tunnel: Arc<DeviceTunnel>, stream_id: u64) -> Self {
        Self { tunnel, stream_id }
    }
}

impl Drop for PendingWsGuard {
    fn drop(&mut self) {
        self.tunnel
            .pending_ws
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.stream_id);
    }
}

struct ActiveWsGuard {
    tunnel: Arc<DeviceTunnel>,
    stream_id: u64,
    armed: bool,
}

impl ActiveWsGuard {
    fn new(tunnel: Arc<DeviceTunnel>, stream_id: u64) -> Self {
        Self {
            tunnel,
            stream_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ActiveWsGuard {
    fn drop(&mut self) {
        if self.armed {
            self.tunnel
                .active_ws
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&self.stream_id);
        }
    }
}

async fn bridge_browser_ws(
    socket: WebSocket,
    tunnel: Arc<DeviceTunnel>,
    stream_id: u64,
    mut from_device_rx: mpsc::Receiver<String>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let mut heartbeat = tokio::time::interval(RELAY_HEARTBEAT_INTERVAL);
    heartbeat.tick().await;

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if ws_tx.send(Message::Ping(axum::body::Bytes::new())).await.is_err() {
                    break;
                }
            }
            maybe_out = from_device_rx.recv() => {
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
                        if tunnel
                            .outbound
                            .send(RelayServerMsg::WsText {
                                stream_id,
                                data: text.to_string(),
                            })
                            .await
                            .is_err()
                        {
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

    tunnel
        .active_ws
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&stream_id);
    let _ = tunnel
        .outbound
        .send(RelayServerMsg::WsClose {
            stream_id,
            reason: "浏览器连接已关闭".to_string(),
        })
        .await;
}
