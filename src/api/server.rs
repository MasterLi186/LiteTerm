use super::*;
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::header::UPGRADE,
};
use std::sync::atomic::AtomicUsize;
use tokio::sync::broadcast::error::RecvError;

const MAX_ACTIVE_WS_CONNECTIONS: usize = 16;
const WS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);

#[derive(Clone)]
pub(super) struct ApiToken([u8; 32]);

impl ApiToken {
    fn generate() -> Result<Self, ApiError> {
        let mut bytes = [0_u8; 32];
        rand_bytes(&mut bytes).map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "random_failed",
                "无法生成 API token",
            )
        })?;
        Ok(Self(bytes))
    }

    #[cfg(test)]
    pub(super) fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    fn encoded(&self) -> String {
        hex::encode(self.0)
    }

    fn authorize(&self, headers: &HeaderMap) -> bool {
        let Some(value) = headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
        else {
            return false;
        };

        let mut candidate = [0_u8; 32];
        let decoded =
            (value.len() == 64 && hex::decode_to_slice(value, &mut candidate).is_ok()) as u8;
        (candidate.ct_eq(&self.0).unwrap_u8() & decoded) == 1
    }
}

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiToken([REDACTED])")
    }
}

#[derive(Clone)]
struct ApiState {
    token: ApiToken,
    bridge: Bridge,
    outputs: OutputRegistry,
    active_ws: Arc<AtomicUsize>,
}

struct WsConnectionGuard {
    counter: Arc<AtomicUsize>,
}

impl WsConnectionGuard {
    fn try_acquire(counter: &Arc<AtomicUsize>) -> Option<Self> {
        loop {
            let current = counter.load(Ordering::Acquire);
            if current >= MAX_ACTIVE_WS_CONNECTIONS {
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

impl Drop for WsConnectionGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

pub fn build_router(token_bytes: [u8; 32], bridge: Bridge, outputs: OutputRegistry) -> Router {
    build_router_with_token(ApiToken(token_bytes), bridge, outputs)
}

fn build_router_with_token(token: ApiToken, bridge: Bridge, outputs: OutputRegistry) -> Router {
    let state = ApiState {
        token,
        bridge,
        outputs,
        active_ws: Arc::new(AtomicUsize::new(0)),
    };
    Router::new()
        .route("/api/v1/tabs", get(list_tabs))
        .route("/api/v1/tabs/local", post(open_local))
        .route("/api/v1/tabs/ssh", post(open_ssh))
        .route("/api/v1/tabs/{id}/focus", put(focus_tab))
        .route("/api/v1/tabs/{id}/write", post(write_tab))
        .route("/api/v1/tabs/{id}/read", get(read_tab))
        .route("/api/v1/tabs/{id}/snapshot", get(snapshot_tab))
        .route("/api/v1/tabs/{id}/ws", get(ws_tab))
        .route("/api/v1/tabs/{id}", delete(close_tab))
        .fallback(api_not_found)
        .method_not_allowed_fallback(api_method_not_allowed)
        .with_state(state.clone())
        .layer(middleware::from_fn(enforce_body_limit))
        .layer(middleware::from_fn_with_state(state, require_auth))
        // Last added is outermost, including unauthenticated connections.
        .layer(ConcurrencyLimitLayer::new(MAX_CONCURRENT_REQUESTS))
}

async fn require_auth(
    State(state): State<ApiState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if !state.token.authorize(request.headers()) {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Unauthorized",
        ));
    }
    Ok(next.run(request).await)
}

async fn enforce_body_limit(request: Request, next: Next) -> Result<Response, ApiError> {
    if request
        .headers()
        .get(UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
    {
        return Ok(next.run(request).await);
    }
    let (parts, body) = request.into_parts();
    let body = timeout(BODY_READ_TIMEOUT, to_bytes(body, MAX_BODY_BYTES))
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::REQUEST_TIMEOUT,
                "body_timeout",
                "读取请求体超时",
            )
        })?
        .map_err(|_| {
            ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "body_too_large",
                "请求体超过 64KiB",
            )
        })?;
    let request = Request::from_parts(parts, Body::from(body));
    Ok(next.run(request).await)
}

struct ApiBody(Bytes);

impl<S> FromRequest<S> for ApiBody
where
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        Bytes::from_request(request, state)
            .await
            .map(Self)
            .map_err(|rejection| {
                let status = rejection.status();
                if status == StatusCode::PAYLOAD_TOO_LARGE {
                    ApiError::new(status, "body_too_large", "请求体超过 64KiB")
                } else {
                    ApiError::new(status, "body_read_failed", "无法读取请求体")
                }
            })
    }
}

struct ApiQuery<T>(T);

impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(query)| Self(query))
            .map_err(|_| ApiError::bad_request("无效查询参数"))
    }
}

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
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WsClientMessage {
    Write {
        data: String,
    },
    Resync {
        #[serde(default)]
        history_lines: Option<usize>,
    },
    Ping,
}

async fn list_tabs(State(state): State<ApiState>) -> Result<Json<serde_json::Value>, ApiError> {
    match state.bridge.call(ApiOperation::ListTabs).await? {
        ApiReply::Tabs(tabs) => Ok(Json(serde_json::to_value(tabs).map_err(json_error)?)),
        _ => Err(unexpected_reply()),
    }
}

async fn open_local(
    State(state): State<ApiState>,
    ApiBody(body): ApiBody,
) -> Result<Json<serde_json::Value>, ApiError> {
    let request = if body.is_empty() {
        OpenLocalRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("无效 JSON 请求体"))?
    };
    match state.bridge.call(ApiOperation::OpenLocal(request)).await? {
        ApiReply::Opened(tab) => Ok(Json(serde_json::json!({
            "id": tab.id,
            "label": tab.label,
        }))),
        _ => Err(unexpected_reply()),
    }
}

async fn open_ssh(
    State(state): State<ApiState>,
    ApiBody(body): ApiBody,
) -> Result<Json<serde_json::Value>, ApiError> {
    let request: OpenSshRequest =
        serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("无效 JSON 请求体"))?;
    if request.host.trim().is_empty() || request.user.trim().is_empty() {
        return Err(ApiError::bad_request("host 和 user 不能为空"));
    }
    match state.bridge.call(ApiOperation::OpenSsh(request)).await? {
        ApiReply::Opened(tab) => Ok(Json(serde_json::json!({
            "id": tab.id,
            "label": tab.label,
        }))),
        _ => Err(unexpected_reply()),
    }
}

async fn focus_tab(
    State(state): State<ApiState>,
    AxumPath(tab_id): AxumPath<String>,
    ApiQuery(query): ApiQuery<PaneQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match state
        .bridge
        .call(ApiOperation::Focus {
            tab_id,
            pane_id: clean_pane_id(query.pane_id)?,
        })
        .await?
    {
        ApiReply::Focused { .. } => Ok(Json(serde_json::json!({"ok": true}))),
        _ => Err(unexpected_reply()),
    }
}

async fn write_tab(
    State(state): State<ApiState>,
    AxumPath(tab_id): AxumPath<String>,
    ApiQuery(query): ApiQuery<PaneQuery>,
    ApiBody(body): ApiBody,
) -> Result<Json<serde_json::Value>, ApiError> {
    let request: WriteRequest =
        serde_json::from_slice(&body).map_err(|_| ApiError::bad_request("无效 JSON 请求体"))?;
    match state
        .bridge
        .call(ApiOperation::Write {
            tab_id,
            pane_id: clean_pane_id(query.pane_id)?,
            data: request.data.into_bytes(),
        })
        .await?
    {
        ApiReply::Written { .. } => Ok(Json(serde_json::json!({"ok": true}))),
        _ => Err(unexpected_reply()),
    }
}

async fn read_tab(
    State(state): State<ApiState>,
    AxumPath(tab_id): AxumPath<String>,
    ApiQuery(query): ApiQuery<ReadQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let pane_id = match clean_pane_id(query.pane_id)? {
        Some(pane_id) => pane_id,
        None => match state
            .bridge
            .call(ApiOperation::ResolvePane {
                tab_id: tab_id.clone(),
            })
            .await?
        {
            ApiReply::PaneResolved { pane_id } => pane_id,
            _ => return Err(unexpected_reply()),
        },
    };
    let read = state.outputs.read_text(
        &tab_id,
        &pane_id,
        query.stream_id,
        query.cursor,
        query.limit.unwrap_or(MAX_READ_BYTES),
        !query.raw.unwrap_or(false),
    )?;
    Ok(Json(serde_json::json!({
        "data": read.data,
        "cursor": read.cursor,
        "truncated": read.truncated,
        "stream_id": read.stream_id,
        "pane_id": pane_id,
    })))
}

async fn resolve_pane_or_default(
    state: &ApiState,
    tab_id: &str,
    pane_id: Option<String>,
) -> Result<String, ApiError> {
    match clean_pane_id(pane_id)? {
        Some(pane_id) => Ok(pane_id),
        None => match state
            .bridge
            .call(ApiOperation::ResolvePane {
                tab_id: tab_id.to_owned(),
            })
            .await?
        {
            ApiReply::PaneResolved { pane_id } => Ok(pane_id),
            _ => Err(unexpected_reply()),
        },
    }
}

fn snapshot_json(tab_id: &str, pane_id: &str, snapshot: &PaneSnapshot) -> serde_json::Value {
    serde_json::json!({
        "type": "snapshot",
        "tab_id": tab_id,
        "pane_id": pane_id,
        "cols": snapshot.cols,
        "rows": snapshot.rows,
        "cursor_col": snapshot.cursor_col,
        "cursor_row": snapshot.cursor_row,
        "cursor_visible": snapshot.cursor_visible,
        "alt_screen": snapshot.alt_screen,
        "app_cursor": snapshot.app_cursor,
        "bracketed_paste": snapshot.bracketed_paste,
        "stream_id": snapshot.stream_id,
        "cursor": snapshot.cursor,
        "ansi": snapshot.ansi,
        "text": snapshot.text,
    })
}

async fn snapshot_tab(
    State(state): State<ApiState>,
    AxumPath(tab_id): AxumPath<String>,
    ApiQuery(query): ApiQuery<SnapshotQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let pane_id = resolve_pane_or_default(&state, &tab_id, query.pane_id).await?;
    let history_lines = query
        .history_lines
        .unwrap_or(DEFAULT_SNAPSHOT_HISTORY_LINES)
        .min(MAX_SNAPSHOT_HISTORY_LINES);
    let snapshot = state.outputs.snapshot(&tab_id, &pane_id, history_lines)?;
    Ok(Json(snapshot_json(&tab_id, &pane_id, &snapshot)))
}

async fn ws_tab(
    State(state): State<ApiState>,
    AxumPath(tab_id): AxumPath<String>,
    ApiQuery(query): ApiQuery<SnapshotQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let pane_id = resolve_pane_or_default(&state, &tab_id, query.pane_id).await?;
    let history_lines = query
        .history_lines
        .unwrap_or(DEFAULT_SNAPSHOT_HISTORY_LINES)
        .min(MAX_SNAPSHOT_HISTORY_LINES);
    // 提前校验面板流是否存在，避免升级后立即断开。
    let (_initial_stream_id, rx) = state.outputs.subscribe(&tab_id, &pane_id)?;
    let Some(guard) = WsConnectionGuard::try_acquire(&state.active_ws) else {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_ws_connections",
            "WebSocket 连接数已达上限",
        ));
    };
    Ok(ws
        .max_message_size(MAX_BODY_BYTES)
        .on_upgrade(move |socket| {
            handle_ws_session(socket, state, tab_id, pane_id, history_lines, rx, guard)
        }))
}

async fn send_ws_json(socket: &mut WebSocket, value: serde_json::Value) -> bool {
    let Ok(text) = serde_json::to_string(&value) else {
        return false;
    };
    socket.send(Message::Text(text.into())).await.is_ok()
}

async fn handle_ws_session(
    mut socket: WebSocket,
    state: ApiState,
    tab_id: String,
    pane_id: String,
    default_history_lines: usize,
    mut rx: tokio::sync::broadcast::Receiver<StreamEvent>,
    _guard: WsConnectionGuard,
) {
    let mut utf8 = Utf8StreamBuffer::default();
    let (mut current_stream_id, mut last_sent_cursor) =
        match state
            .outputs
            .snapshot(&tab_id, &pane_id, default_history_lines)
        {
            Ok(snapshot) => {
                if !send_ws_json(&mut socket, snapshot_json(&tab_id, &pane_id, &snapshot)).await {
                    return;
                }
                (snapshot.stream_id, snapshot.cursor)
            }
            Err(error) => {
                let _ = send_ws_json(
                    &mut socket,
                    serde_json::json!({
                        "type": "error",
                        "code": error.code(),
                        "error": error.message(),
                    }),
                )
                .await;
                let _ = socket.send(Message::Close(None)).await;
                return;
            }
        };

    let mut heartbeat = tokio::time::interval(WS_HEARTBEAT_INTERVAL);
    heartbeat.tick().await;

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
            event = rx.recv() => {
                match event {
                    Ok(StreamEvent::Output { stream_id, cursor, data }) => {
                        if stream_id != current_stream_id || cursor <= last_sent_cursor {
                            continue;
                        }
                        let start_cursor = cursor.saturating_sub(data.len() as u64);
                        let slice = if start_cursor < last_sent_cursor {
                            let skip = usize::try_from(last_sent_cursor - start_cursor)
                                .unwrap_or(data.len())
                                .min(data.len());
                            &data[skip..]
                        } else {
                            &data[..]
                        };
                        last_sent_cursor = cursor;
                        let text = utf8.push(slice);
                        if !text.is_empty()
                            && !send_ws_json(
                                &mut socket,
                                serde_json::json!({
                                    "type": "output",
                                    "stream_id": stream_id,
                                    "cursor": cursor,
                                    "data": text,
                                }),
                            )
                            .await
                        {
                            break;
                        }
                    }
                    Ok(StreamEvent::Resize { stream_id, cols, rows }) => {
                        if stream_id != current_stream_id {
                            continue;
                        }
                        if !send_ws_json(
                            &mut socket,
                            serde_json::json!({
                                "type": "resize",
                                "stream_id": stream_id,
                                "cols": cols,
                                "rows": rows,
                            }),
                        )
                        .await
                        {
                            break;
                        }
                    }
                    Ok(StreamEvent::Closed { stream_id }) => {
                        if stream_id != current_stream_id {
                            continue;
                        }
                        let _ = send_ws_json(
                            &mut socket,
                            serde_json::json!({
                                "type": "closed",
                                "stream_id": stream_id,
                                "reason": "终端会话已结束或重连",
                            }),
                        )
                        .await;
                        let _ = socket.send(Message::Close(None)).await;
                        break;
                    }
                    Err(RecvError::Lagged(_)) => {
                        // 弱网消费落后时自动抓取最新完整快照对齐，避免花屏或丢状态。
                        utf8.clear();
                        match state.outputs.snapshot(&tab_id, &pane_id, default_history_lines) {
                            Ok(snapshot) => {
                                current_stream_id = snapshot.stream_id;
                                last_sent_cursor = snapshot.cursor;
                                if !send_ws_json(
                                    &mut socket,
                                    snapshot_json(&tab_id, &pane_id, &snapshot),
                                )
                                .await
                                {
                                    break;
                                }
                            }
                            Err(_) => {
                                let _ = send_ws_json(
                                    &mut socket,
                                    serde_json::json!({
                                        "type": "closed",
                                        "stream_id": current_stream_id,
                                        "reason": "终端流不可用",
                                    }),
                                )
                                .await;
                                break;
                            }
                        }
                    }
                    Err(RecvError::Closed) => {
                        let _ = send_ws_json(
                            &mut socket,
                            serde_json::json!({
                                "type": "closed",
                                "stream_id": current_stream_id,
                                "reason": "终端会话已结束",
                            }),
                        )
                        .await;
                        let _ = socket.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(message) = serde_json::from_str::<WsClientMessage>(&text) else {
                            if !send_ws_json(
                                &mut socket,
                                serde_json::json!({
                                    "type": "error",
                                    "code": "bad_request",
                                    "error": "无效 WebSocket JSON 消息",
                                }),
                            )
                            .await
                            {
                                break;
                            }
                            continue;
                        };
                        match message {
                            WsClientMessage::Write { data } => {
                                if data.is_empty() {
                                    continue;
                                }
                                if let Err(error) = state
                                    .bridge
                                    .call(ApiOperation::Write {
                                        tab_id: tab_id.clone(),
                                        pane_id: Some(pane_id.clone()),
                                        data: data.into_bytes(),
                                    })
                                    .await
                                {
                                    if !send_ws_json(
                                        &mut socket,
                                        serde_json::json!({
                                            "type": "error",
                                            "code": error.code(),
                                            "error": error.message(),
                                        }),
                                    )
                                    .await
                                    {
                                        break;
                                    }
                                }
                            }
                            WsClientMessage::Resync { history_lines } => {
                                utf8.clear();
                                let lines = history_lines
                                    .unwrap_or(default_history_lines)
                                    .min(MAX_SNAPSHOT_HISTORY_LINES);
                                match state.outputs.snapshot(&tab_id, &pane_id, lines) {
                                    Ok(snapshot) => {
                                        current_stream_id = snapshot.stream_id;
                                        last_sent_cursor = snapshot.cursor;
                                        if !send_ws_json(
                                            &mut socket,
                                            snapshot_json(&tab_id, &pane_id, &snapshot),
                                        )
                                        .await
                                        {
                                            break;
                                        }
                                    }
                                    Err(error) => {
                                        if !send_ws_json(
                                            &mut socket,
                                            serde_json::json!({
                                                "type": "error",
                                                "code": error.code(),
                                                "error": error.message(),
                                            }),
                                        )
                                        .await
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                            WsClientMessage::Ping => {
                                if !send_ws_json(
                                    &mut socket,
                                    serde_json::json!({ "type": "pong" }),
                                )
                                .await
                                {
                                    break;
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Binary(_))) => {}
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                }
            }
        }
    }
}

async fn close_tab(
    State(state): State<ApiState>,
    AxumPath(tab_id): AxumPath<String>,
    ApiQuery(query): ApiQuery<PaneQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    match state
        .bridge
        .call(ApiOperation::Close {
            tab_id,
            pane_id: clean_pane_id(query.pane_id)?,
        })
        .await?
    {
        ApiReply::Closed => Ok(Json(serde_json::json!({"ok": true}))),
        _ => Err(unexpected_reply()),
    }
}

fn clean_pane_id(pane_id: Option<String>) -> Result<Option<String>, ApiError> {
    pane_id
        .map(|pane_id| {
            let pane_id = pane_id.trim();
            if pane_id.is_empty() {
                Err(ApiError::bad_request("pane_id 不能为空"))
            } else {
                Ok(pane_id.to_owned())
            }
        })
        .transpose()
}

fn unexpected_reply() -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "unexpected_main_thread_reply",
        "主线程返回了不匹配的响应",
    )
}

fn json_error(_: serde_json::Error) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "json_encode_failed",
        "无法编码 JSON 响应",
    )
}

async fn api_not_found() -> ApiError {
    ApiError::not_found("API endpoint not found")
}

async fn api_method_not_allowed() -> ApiError {
    ApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "Method not allowed",
    )
}

// ---------------------------------------------------------------------------
// Loopback server and Native-specific discovery
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ApiServerConfig {
    /// Exact directory containing Native discovery files.
    pub config_dir: PathBuf,
    /// `0` requests an ephemeral port and is intended for isolated tests.
    pub port: u16,
}

impl ApiServerConfig {
    pub fn new(config_dir: PathBuf, port: u16) -> Self {
        Self { config_dir, port }
    }
}

impl Default for ApiServerConfig {
    fn default() -> Self {
        let config_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("guishell");
        let port = std::env::var("LITETERM_API_PORT")
            .ok()
            .and_then(|value| value.trim().parse::<u16>().ok())
            .filter(|&port| port > 0)
            .unwrap_or(DEFAULT_API_PORT);
        Self { config_dir, port }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DiscoveryPort {
    pub port: u16,
    pub pid: u32,
    pub instance: String,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
struct InstanceDiscovery {
    port: u16,
    pid: u32,
    instance: String,
    token: String,
}

struct DiscoveryGuard {
    primary: Option<(PathBuf, Vec<u8>, PathBuf, Vec<u8>)>,
    instance_path: PathBuf,
    instance_contents: Vec<u8>,
}

impl DiscoveryGuard {
    fn cleanup(&self) {
        if let Some((token_path, token_contents, port_path, port_contents)) = &self.primary {
            remove_if_owned(port_path, port_contents);
            remove_if_owned(token_path, token_contents);
        }
        remove_if_owned(&self.instance_path, &self.instance_contents);
    }
}

impl Drop for DiscoveryGuard {
    fn drop(&mut self) {
        self.cleanup();
    }
}

impl fmt::Debug for DiscoveryGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveryGuard")
            .field("has_primary", &self.primary.is_some())
            .field("instance_path", &self.instance_path)
            .field("instance_contents", &"[REDACTED]")
            .finish()
    }
}

pub struct ApiServerHandle {
    address: SocketAddrV4,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<Result<(), io::Error>>>,
}

impl ApiServerHandle {
    pub fn address(&self) -> SocketAddrV4 {
        self.address
    }

    pub async fn shutdown(mut self) -> Result<(), ApiError> {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        let Some(mut task) = self.task.take() else {
            return Ok(());
        };
        let joined = match timeout(SHUTDOWN_TIMEOUT, &mut task).await {
            Ok(joined) => joined,
            Err(_) => {
                task.abort();
                let _ = task.await;
                return Err(ApiError::new(
                    StatusCode::GATEWAY_TIMEOUT,
                    "shutdown_timeout",
                    "HTTP API 服务关闭超时，任务已终止",
                ));
            }
        };
        match joined {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_failed",
                format!("HTTP API 服务异常退出: {error}"),
            )),
            Err(error) => Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_task_failed",
                format!("HTTP API 服务任务异常退出: {error}"),
            )),
        }
    }
}

impl Drop for ApiServerHandle {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

impl fmt::Debug for ApiServerHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiServerHandle")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

async fn bind_loopback_listener(requested_port: u16) -> Result<TcpListener, ApiError> {
    let explicit_env_port = std::env::var("LITETERM_API_PORT")
        .ok()
        .is_some_and(|value| !value.trim().is_empty());
    let allow_fallback = requested_port == DEFAULT_API_PORT && !explicit_env_port;
    let attempts = if allow_fallback {
        MAX_API_PORT_ATTEMPTS
    } else {
        1
    };

    let mut last_error: Option<io::Error> = None;
    for offset in 0..attempts {
        let Some(port) = requested_port.checked_add(offset) else {
            break;
        };
        let bind_address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
        match TcpListener::bind(bind_address).await {
            Ok(listener) => return Ok(listener),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse && offset + 1 < attempts => {
                last_error = Some(error);
                continue;
            }
            Err(error) => {
                return Err(ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "bind_failed",
                    format!("无法绑定 Native HTTP API: {error}"),
                ));
            }
        }
    }

    let detail = last_error
        .map(|error| error.to_string())
        .unwrap_or_else(|| "端口范围内均已被占用".to_string());
    Err(ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "bind_failed",
        format!("无法绑定 Native HTTP API: {detail}"),
    ))
}

pub async fn start_server(
    config: ApiServerConfig,
    bridge: Bridge,
    outputs: OutputRegistry,
) -> Result<ApiServerHandle, ApiError> {
    let listener = bind_loopback_listener(config.port).await?;
    let address = match listener.local_addr().map_err(io_api_error)? {
        SocketAddr::V4(address) if *address.ip() == Ipv4Addr::LOCALHOST => address,
        _ => {
            return Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "non_loopback_listener",
                "Native HTTP API 必须绑定 IPv4 loopback",
            ));
        }
    };

    let token = ApiToken::generate()?;
    let guard = publish_discovery(&config.config_dir, address.port(), config.port, &token)?;
    let app = build_router_with_token(token, bridge, outputs);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let _guard = guard;
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await
    });

    Ok(ApiServerHandle {
        address,
        shutdown: Some(shutdown_tx),
        task: Some(task),
    })
}

fn pid_is_live(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            return false;
        };
        let Some(end) = stat.rfind(')') else {
            return false;
        };
        let state = stat.as_bytes().get(end + 2).copied();
        state.is_some_and(|ch| ch != b'Z')
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        // SAFETY: signal 0 仅用于检测进程是否存在，不会实际发送信号。
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn should_claim_primary_discovery(config_dir: &Path, requested_port: u16) -> bool {
    if requested_port == 0 {
        return true;
    }
    let port_path = config_dir.join(PORT_FILE_NAME);
    let Ok(raw) = fs::read(&port_path) else {
        return true;
    };
    let Ok(existing) = serde_json::from_slice::<DiscoveryPort>(&raw) else {
        return true;
    };
    existing.pid == std::process::id() || !pid_is_live(existing.pid)
}

fn publish_discovery(
    config_dir: &Path,
    port: u16,
    requested_port: u16,
    token: &ApiToken,
) -> Result<DiscoveryGuard, ApiError> {
    create_private_dir(config_dir).map_err(io_api_error)?;

    let pid = std::process::id();
    let instance = random_hex(16)?;
    let encoded_token = token.encoded();

    let instances_dir = config_dir.join(INSTANCES_DIR_NAME);
    create_private_dir(&instances_dir).map_err(io_api_error)?;
    let instance_path = instances_dir.join(format!("{pid}.json"));
    let instance_contents = serde_json::to_vec(&InstanceDiscovery {
        port,
        pid,
        instance: instance.clone(),
        token: encoded_token.clone(),
    })
    .map_err(json_error)?;
    atomic_publish(&instance_path, &instance_contents, &instance).map_err(io_api_error)?;

    let primary = if should_claim_primary_discovery(config_dir, requested_port) {
        let token_contents = encoded_token.into_bytes();
        let port_contents = serde_json::to_vec(&DiscoveryPort {
            port,
            pid,
            instance: instance.clone(),
        })
        .map_err(json_error)?;
        let token_path = config_dir.join(TOKEN_FILE_NAME);
        let port_path = config_dir.join(PORT_FILE_NAME);

        if let Err(error) = atomic_publish(&token_path, &token_contents, &instance) {
            remove_if_owned(&instance_path, &instance_contents);
            return Err(io_api_error(error));
        }
        if let Err(error) = atomic_publish(&port_path, &port_contents, &instance) {
            remove_if_owned(&token_path, &token_contents);
            remove_if_owned(&instance_path, &instance_contents);
            return Err(io_api_error(error));
        }
        Some((token_path, token_contents, port_path, port_contents))
    } else {
        None
    };

    Ok(DiscoveryGuard {
        primary,
        instance_path,
        instance_contents,
    })
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => validate_private_dir_metadata(path, &metadata)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = fs::DirBuilder::new();
                builder.recursive(true).mode(0o700).create(path)?;
            }
            #[cfg(not(unix))]
            fs::create_dir_all(path)?;
        }
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(path)?;
    validate_private_dir_metadata(path, &metadata)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn validate_private_dir_metadata(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    if metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "discovery directory must not be a symbolic link: {}",
                path.display()
            ),
        ));
    }
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("discovery path is not a directory: {}", path.display()),
        ));
    }
    Ok(())
}

fn atomic_publish(path: &Path, contents: &[u8], instance: &str) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing discovery parent"))?;
    let metadata = fs::symlink_metadata(parent)?;
    validate_private_dir_metadata(parent, &metadata)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid discovery path"))?;
    let temp_path = path.with_file_name(format!(".{file_name}.{instance}.tmp"));

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp_path)?;
    let publish_result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        drop(file);
        fs::rename(&temp_path, path)
    })();
    if publish_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    publish_result
}

fn remove_if_owned(path: &Path, expected: &[u8]) {
    if fs::read(path).ok().as_deref() == Some(expected) {
        let _ = fs::remove_file(path);
    }
}

fn random_hex(bytes: usize) -> Result<String, ApiError> {
    let mut value = vec![0_u8; bytes];
    rand_bytes(&mut value).map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "random_failed",
            "无法生成 API instance nonce",
        )
    })?;
    Ok(hex::encode(value))
}

fn io_api_error(error: io::Error) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "discovery_io_failed",
        format!("Native API discovery I/O 失败: {error}"),
    )
}
