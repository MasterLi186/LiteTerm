//! LiteTerm 内置反向隧道客户端：主动连往 `liteterm-relay` 并保持免注册永久固定公网地址。

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    body::{to_bytes, Body},
    http::{HeaderMap, HeaderName, HeaderValue, Method, Request as HttpRequest},
    Router,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use futures_util::{SinkExt, StreamExt};
use liteterm_native_api::relay_protocol::{
    is_allowed_remote_path, normalize_relay_ws_url, RelayClientMsg, RelayServerMsg,
    MAX_TUNNEL_HTTP_BODY_BYTES,
};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMessage};
use tower::ServiceExt;

use super::{
    auth::DeviceIdentity,
    server::{open_tunneled_ws, RemoteAppState, HEADER_BASE_PATH, HEADER_CLIENT_IP, HEADER_HTTPS},
};

const RELAY_IDLE_TIMEOUT: Duration = Duration::from_secs(75);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayConnectionState {
    Disabled,
    Connecting,
    Connected { public_url: String },
    Error(String),
}

pub fn spawn_relay_client(
    relay_url: String,
    relay_token: String,
    identity: Arc<DeviceIdentity>,
    router: Router,
    state: RemoteAppState,
    status_slot: Arc<Mutex<RelayConnectionState>>,
    mut shutdown_rx: oneshot::Receiver<()>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let ws_url = match normalize_relay_ws_url(&relay_url) {
            Ok(url) => url,
            Err(error) => {
                set_relay_status(&status_slot, RelayConnectionState::Error(error));
                return;
            }
        };
        let token = (!relay_token.trim().is_empty()).then(|| relay_token.trim().to_string());
        let mut backoff = Duration::from_secs(1);

        loop {
            if shutdown_rx.try_recv().is_ok() {
                break;
            }
            set_relay_status(&status_slot, RelayConnectionState::Connecting);
            let outcome = run_single_connection(
                &ws_url,
                token.as_deref(),
                Arc::clone(&identity),
                router.clone(),
                state.clone(),
                Arc::clone(&status_slot),
                &mut shutdown_rx,
            )
            .await;

            match outcome {
                ConnectionOutcome::Shutdown => break,
                ConnectionOutcome::Rejected(reason) => {
                    set_relay_status(&status_slot, RelayConnectionState::Error(reason));
                    // 被服务端拒绝时放慢重试避免刷屏
                    backoff = Duration::from_secs(15);
                }
                ConnectionOutcome::Disconnected(reason) => {
                    set_relay_status(&status_slot, RelayConnectionState::Error(reason));
                }
                ConnectionOutcome::ConnectedThenLost(reason) => {
                    backoff = Duration::from_secs(1);
                    set_relay_status(&status_slot, RelayConnectionState::Error(reason));
                }
            }

            tokio::select! {
                _ = &mut shutdown_rx => break,
                _ = tokio::time::sleep(backoff) => {}
            }
            backoff = (backoff * 2).min(Duration::from_secs(15));
        }

        set_relay_status(&status_slot, RelayConnectionState::Disabled);
    })
}

enum ConnectionOutcome {
    Shutdown,
    Rejected(String),
    Disconnected(String),
    ConnectedThenLost(String),
}

fn set_relay_status(slot: &Arc<Mutex<RelayConnectionState>>, next: RelayConnectionState) {
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = next;
}

async fn run_single_connection(
    ws_url: &str,
    relay_token: Option<&str>,
    identity: Arc<DeviceIdentity>,
    router: Router,
    state: RemoteAppState,
    status_slot: Arc<Mutex<RelayConnectionState>>,
    shutdown_rx: &mut oneshot::Receiver<()>,
) -> ConnectionOutcome {
    let connect = tokio::select! {
        _ = &mut *shutdown_rx => return ConnectionOutcome::Shutdown,
        res = tokio::time::timeout(Duration::from_secs(12), connect_async(ws_url)) => res,
    };
    let (ws_stream, _) = match connect {
        Ok(Ok(pair)) => pair,
        Ok(Err(error)) => {
            return ConnectionOutcome::Disconnected(format!("连接中转服务器失败: {error}"))
        }
        Err(_) => return ConnectionOutcome::Disconnected("连接中转服务器超时".to_string()),
    };

    let (mut ws_tx, mut ws_rx) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::channel::<RelayClientMsg>(256);

    let send_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let Ok(text) = serde_json::to_string(&msg) else {
                continue;
            };
            if ws_tx.send(WsMessage::Text(text.into())).await.is_err() {
                break;
            }
        }
        let _ = ws_tx.send(WsMessage::Close(None)).await;
    });

    let mut registered = false;
    let mut ws_streams: HashMap<u64, mpsc::Sender<String>> = HashMap::new();

    let outcome = loop {
        let incoming = tokio::select! {
            _ = &mut *shutdown_rx => break ConnectionOutcome::Shutdown,
            res = tokio::time::timeout(RELAY_IDLE_TIMEOUT, ws_rx.next()) => {
                match res {
                    Ok(item) => item,
                    Err(_) => {
                        break if registered {
                            ConnectionOutcome::ConnectedThenLost("中转心跳超时，正在重连…".to_string())
                        } else {
                            ConnectionOutcome::Disconnected("等待中转握手响应超时".to_string())
                        };
                    }
                }
            }
        };
        let Some(frame) = incoming else {
            break if registered {
                ConnectionOutcome::ConnectedThenLost("中转连接已断开，正在重连…".to_string())
            } else {
                ConnectionOutcome::Disconnected("中转连接提前关闭".to_string())
            };
        };
        let text = match frame {
            Ok(WsMessage::Text(text)) => text.to_string(),
            Ok(WsMessage::Ping(_)) | Ok(WsMessage::Pong(_)) | Ok(WsMessage::Binary(_)) => continue,
            Ok(WsMessage::Close(_)) => {
                break if registered {
                    ConnectionOutcome::ConnectedThenLost("中转连接已关闭，正在重连…".to_string())
                } else {
                    ConnectionOutcome::Disconnected("中转连接被关闭".to_string())
                };
            }
            Ok(_) => continue,
            Err(error) => {
                break if registered {
                    ConnectionOutcome::ConnectedThenLost(format!("中转连接中断: {error}"))
                } else {
                    ConnectionOutcome::Disconnected(format!("中转读取异常: {error}"))
                };
            }
        };

        let Ok(msg) = serde_json::from_str::<RelayServerMsg>(&text) else {
            continue;
        };
        match msg {
            RelayServerMsg::Challenge { nonce } => {
                let signature_b64 = match identity.sign_challenge_b64(&nonce) {
                    Ok(sig) => sig,
                    Err(error) => break ConnectionOutcome::Disconnected(error),
                };
                let reply = RelayClientMsg::Register {
                    device_id: identity.device_id().to_string(),
                    public_key_b64: identity.public_key_b64(),
                    signature_b64,
                    relay_token: relay_token.map(ToOwned::to_owned),
                };
                if out_tx.send(reply).await.is_err() {
                    break ConnectionOutcome::Disconnected("发送注册请求失败".to_string());
                }
            }
            RelayServerMsg::Registered { public_url, .. } => {
                registered = true;
                set_relay_status(&status_slot, RelayConnectionState::Connected { public_url });
            }
            RelayServerMsg::Rejected { reason } => {
                break ConnectionOutcome::Rejected(format!("中转拒绝接入: {reason}"));
            }
            RelayServerMsg::Ping => {
                let _ = out_tx.send(RelayClientMsg::Pong).await;
            }
            RelayServerMsg::HttpRequest {
                req_id,
                method,
                path,
                query,
                headers,
                body_b64,
                client_ip,
                base_path,
                https,
            } => {
                let router_clone = router.clone();
                let out_clone = out_tx.clone();
                tokio::spawn(async move {
                    let response = execute_tunneled_http(
                        router_clone,
                        req_id,
                        method,
                        path,
                        query,
                        headers,
                        body_b64,
                        client_ip,
                        base_path,
                        https,
                    )
                    .await;
                    let _ = out_clone.send(response).await;
                });
            }
            RelayServerMsg::WsOpen {
                stream_id,
                path,
                query,
                headers,
                client_ip,
                base_path,
            } => {
                let mut hmap = build_header_map(&headers, &client_ip, &base_path, true);
                let _ = hmap.entry(HeaderName::from_static("x-liteterm-tunneled"));
                match open_tunneled_ws(state.clone(), &path, &query, &hmap).await {
                    Ok((in_tx, mut ws_out_rx)) => {
                        ws_streams.insert(stream_id, in_tx);
                        let _ = out_tx
                            .send(RelayClientMsg::WsOpened {
                                stream_id,
                                ok: true,
                                status: 101,
                                error: None,
                            })
                            .await;
                        let out_clone = out_tx.clone();
                        tokio::spawn(async move {
                            while let Some(data) = ws_out_rx.recv().await {
                                if out_clone
                                    .send(RelayClientMsg::WsText { stream_id, data })
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            let _ = out_clone
                                .send(RelayClientMsg::WsClose {
                                    stream_id,
                                    reason: "终端流已关闭".to_string(),
                                })
                                .await;
                        });
                    }
                    Err((status, error)) => {
                        let _ = out_tx
                            .send(RelayClientMsg::WsOpened {
                                stream_id,
                                ok: false,
                                status,
                                error: Some(error),
                            })
                            .await;
                    }
                }
            }
            RelayServerMsg::WsText { stream_id, data } => {
                if let Some(tx) = ws_streams.get(&stream_id) {
                    match tx.try_send(data) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Full(_)) => {
                            log::warn!("中转终端流 {stream_id} 输入缓冲区已满，丢弃一帧");
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => {
                            ws_streams.remove(&stream_id);
                        }
                    }
                }
            }
            RelayServerMsg::WsClose { stream_id, .. } => {
                ws_streams.remove(&stream_id);
            }
        }
    };

    ws_streams.clear();
    drop(out_tx);
    let _ = send_task.await;
    outcome
}

fn build_header_map(
    headers: &[(String, String)],
    client_ip: &str,
    base_path: &str,
    https: bool,
) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "connection" | "keep-alive" | "transfer-encoding" | "upgrade"
        ) || lower.starts_with("x-liteterm-")
        {
            continue;
        }
        if let (Ok(hname), Ok(hval)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            map.append(hname, hval);
        }
    }
    if let Ok(val) = HeaderValue::from_str(client_ip) {
        map.insert(HeaderName::from_static(HEADER_CLIENT_IP), val);
    }
    if let Ok(val) = HeaderValue::from_str(base_path) {
        map.insert(HeaderName::from_static(HEADER_BASE_PATH), val);
    }
    if https {
        map.insert(
            HeaderName::from_static(HEADER_HTTPS),
            HeaderValue::from_static("1"),
        );
    }
    map
}

#[allow(clippy::too_many_arguments)]
async fn execute_tunneled_http(
    router: Router,
    req_id: u64,
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body_b64: String,
    client_ip: String,
    base_path: String,
    https: bool,
) -> RelayClientMsg {
    if !is_allowed_remote_path(&path) {
        return RelayClientMsg::HttpResponse {
            req_id,
            status: 403,
            headers: vec![("content-type".into(), "application/json".into())],
            body_b64: BASE64.encode(br#"{"error":"forbidden","code":"forbidden"}"#),
        };
    }
    let parsed_method = Method::from_bytes(method.as_bytes()).unwrap_or(Method::GET);
    let uri = if query.is_empty() {
        path
    } else {
        format!("{path}?{query}")
    };
    let raw_body = BASE64.decode(body_b64.as_bytes()).unwrap_or_default();
    let mut builder = HttpRequest::builder().method(parsed_method).uri(&uri);
    let header_map = build_header_map(&headers, &client_ip, &base_path, https);
    if let Some(req_headers) = builder.headers_mut() {
        *req_headers = header_map;
    }
    let Ok(request) = builder.body(Body::from(raw_body)) else {
        return RelayClientMsg::HttpResponse {
            req_id,
            status: 400,
            headers: vec![],
            body_b64: String::new(),
        };
    };

    match router.oneshot(request).await {
        Ok(response) => {
            let status = response.status().as_u16();
            let resp_headers: Vec<(String, String)> = response
                .headers()
                .iter()
                .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
                .collect();
            let body_bytes = to_bytes(response.into_body(), MAX_TUNNEL_HTTP_BODY_BYTES)
                .await
                .unwrap_or_default();
            RelayClientMsg::HttpResponse {
                req_id,
                status,
                headers: resp_headers,
                body_b64: BASE64.encode(&body_bytes),
            }
        }
        Err(_) => RelayClientMsg::HttpResponse {
            req_id,
            status: 500,
            headers: vec![],
            body_b64: String::new(),
        },
    }
}
