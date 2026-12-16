use super::*;

pub(crate) fn api_tab_kind(tab_type: &TabType) -> &'static str {
    match tab_type {
        TabType::Local { .. } => "local",
        TabType::Ssh { .. } => "ssh",
        TabType::Serial { .. } => "serial",
        TabType::Process { .. } => "process",
        TabType::Network { .. } => "network",
        TabType::Recording { .. } => "recording",
        TabType::Settings => "settings",
    }
}

pub(crate) fn api_tab_dto(tab: &Tab) -> api::TabDto {
    let active_pane_id = tab.active_pane_id().to_string();
    api::TabDto {
        id: tab.id.clone(),
        label: tab.label.clone(),
        kind: api_tab_kind(&tab.tab_type).into(),
        panes: tab
            .panes()
            .map(|pane| api::PaneDto {
                id: pane.id().to_string(),
                active: pane.id() == active_pane_id,
            })
            .collect(),
        active_pane_id: Some(active_pane_id),
    }
}

pub(crate) fn validate_api_text(
    value: &str,
    field: &'static str,
    max_bytes: usize,
) -> Result<(), api::ApiError> {
    if value.trim().is_empty() {
        return Err(api::ApiError::bad_request(format!("{field} 不能为空")));
    }
    if value.len() > max_bytes || value.chars().any(char::is_control) {
        return Err(api::ApiError::bad_request(format!("{field} 无效")));
    }
    Ok(())
}

pub(crate) fn validate_api_shell_path(shell: &str) -> Result<(), api::ApiError> {
    validate_api_text(shell, "shell_path", 4095)?;
    let path = std::path::Path::new(shell);
    if !path.is_absolute() {
        return Err(api::ApiError::bad_request("shell_path 必须是绝对路径"));
    }
    let metadata = std::fs::metadata(path)
        .map_err(|_| api::ApiError::bad_request("shell_path 不存在或不可访问"))?;
    if !metadata.is_file() {
        return Err(api::ApiError::bad_request("shell_path 不是文件"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(api::ApiError::bad_request("shell_path 不可执行"));
        }
    }
    Ok(())
}

pub(crate) fn validate_api_serial_device(device: &str) -> Result<String, api::ApiError> {
    validate_api_text(device, "device", 255)?;
    let trimmed = device.trim();
    if trimmed.contains("..") {
        return Err(api::ApiError::bad_request("串口设备路径包含非法片段"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        if !trimmed.starts_with("/dev/") || trimmed.len() <= "/dev/".len() {
            return Err(api::ApiError::bad_request(
                "串口设备路径必须位于 /dev/ 下（如 /dev/ttyUSB0）",
            ));
        }
        let canonical = std::fs::canonicalize(trimmed).map_err(|_| {
            api::ApiError::bad_request(format!("串口设备不存在或不可访问：{trimmed}"))
        })?;
        let canonical_str = canonical
            .to_str()
            .ok_or_else(|| api::ApiError::bad_request("串口设备路径包含无效字符"))?;
        let allowed_prefix = canonical_str.starts_with("/dev/tty")
            || canonical_str.starts_with("/dev/cu.")
            || canonical_str.starts_with("/dev/rfcomm")
            || canonical_str.starts_with("/dev/pts/");
        if !allowed_prefix {
            return Err(api::ApiError::bad_request(format!(
                "目标路径不是受支持的串口设备：{trimmed}"
            )));
        }
        let metadata = std::fs::metadata(&canonical).map_err(|_| {
            api::ApiError::bad_request(format!("串口设备不存在或不可访问：{trimmed}"))
        })?;
        if !metadata.file_type().is_char_device() {
            return Err(api::ApiError::bad_request(format!(
                "目标路径不是字符串口设备：{trimmed}"
            )));
        }
    }
    #[cfg(windows)]
    {
        let upper = trimmed.to_ascii_uppercase();
        let com = upper.strip_prefix(r"\\.\").unwrap_or(&upper);
        let digits = com.strip_prefix("COM").unwrap_or("");
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(api::ApiError::bad_request(
                "Windows 串口设备名称必须为 COM 端口（如 COM3）",
            ));
        }
    }
    Ok(trimmed.to_string())
}

pub(crate) fn api_internal(message: &'static str) -> api::ApiError {
    api::ApiError::new(
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        message,
    )
}

pub(crate) fn api_conflict(code: &'static str, message: &'static str) -> api::ApiError {
    api::ApiError::new(axum::http::StatusCode::CONFLICT, code, message)
}

pub(crate) fn api_too_many(message: &'static str) -> api::ApiError {
    api::ApiError::new(
        axum::http::StatusCode::TOO_MANY_REQUESTS,
        "write_queue_full",
        message,
    )
}

pub(crate) fn current_api_parts(
    call: api::MainThreadCall,
) -> Option<(api::ApiOperation, api::ApiResponseSender)> {
    if call.is_expired() {
        let _ = call.respond(Err(api::ApiError::timeout()));
        return None;
    }
    call.into_current_parts().ok()
}

pub(crate) fn dispatch_current_api_user_event(
    call: api::MainThreadCall,
    handle: impl FnOnce(api::MainThreadCall) -> bool,
) -> bool {
    if call.is_expired() {
        let _ = call.respond(Err(api::ApiError::timeout()));
        return false;
    }
    handle(call)
}

pub(crate) fn resolve_api_pane_in(
    tab_manager: &TabManager,
    tab_id: &str,
    pane_id: Option<&str>,
) -> Result<String, api::ApiError> {
    let index = tab_manager
        .find_by_id(tab_id)
        .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
    let tab = &tab_manager.tabs[index];
    match pane_id {
        Some(pane_id) if tab.pane(pane_id).is_some() => Ok(pane_id.to_string()),
        Some(_) => Err(api::ApiError::not_found("终端面板不存在")),
        None => Ok(tab.active_pane_id().to_string()),
    }
}

pub(crate) fn map_api_write_error(error: &str) -> api::ApiError {
    if error.contains("队列已满") {
        api_too_many("终端写入队列已满")
    } else if error.contains("ZMODEM") {
        api_conflict("zmodem_active", "ZMODEM 传输期间不能写入终端")
    } else {
        api::ApiError::not_found("终端写入通道不可用")
    }
}

pub(crate) fn api_tab_allows_keyring(ephemeral_tabs: &HashSet<String>, tab_id: &str) -> bool {
    !ephemeral_tabs.contains(tab_id)
}

pub(crate) fn propagate_api_tab_credential_scope(
    ephemeral_tabs: &mut HashSet<String>,
    source_tab_id: &str,
    new_tab_id: &str,
) {
    if ephemeral_tabs.contains(source_tab_id) {
        ephemeral_tabs.insert(new_tab_id.to_string());
    }
}

pub(crate) fn clear_api_tab_credential_scope(ephemeral_tabs: &mut HashSet<String>, tab_id: &str) {
    ephemeral_tabs.remove(tab_id);
}

impl App {
    /// 桌面端主动释放指定面板的远程 Web 尺寸接管并立即还原桌面网格宽度。
    pub(super) fn release_remote_resize_for_pane(&mut self, pane_id: &str) -> bool {
        if self.remote_resize_overrides.remove(pane_id).is_none() {
            return false;
        }
        let (restore_cols, restore_rows) = self
            .last_desktop_pane_sizes
            .get(pane_id)
            .copied()
            .unwrap_or_else(|| self.grid_size());
        if let Some(terminal) = self.terminal_for_pane(pane_id) {
            terminal
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .resize(restore_cols.max(1), restore_rows.max(1));
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        true
    }

    /// 桌面端调整窗口尺寸时清空所有远程尺寸接管，交由随后的 sync_terminal_size 统一重算。
    pub(super) fn release_all_remote_resizes(&mut self) {
        self.remote_resize_overrides.clear();
    }

    pub(super) fn end_api_pane_stream(&mut self, pane_id: &str) {
        self.remote_resize_overrides.remove(pane_id);
        self.last_desktop_pane_sizes.remove(pane_id);
        if let Some((tab_id, stream_id)) = self.api_streams.remove(pane_id) {
            let _ = self.api_outputs.end_stream(&tab_id, pane_id, stream_id);
        }
    }

    pub(super) fn end_api_tab_streams(&mut self, tab_id: &str) {
        let pane_ids = self
            .api_streams
            .iter()
            .filter(|(_, (owner, _))| owner == tab_id)
            .map(|(pane_id, _)| pane_id.clone())
            .collect::<Vec<_>>();
        for pane_id in pane_ids {
            self.end_api_pane_stream(&pane_id);
        }
        clear_api_tab_credential_scope(&mut self.api_ephemeral_tabs, tab_id);
    }

    pub(super) fn resolve_api_pane(
        &self,
        tab_id: &str,
        pane_id: Option<&str>,
    ) -> Result<String, api::ApiError> {
        resolve_api_pane_in(&self.tab_manager, tab_id, pane_id)
    }

    pub(super) fn handle_api_call(&mut self, call: api::MainThreadCall) -> bool {
        // This must remain the first operation: current_api_parts drops an
        // expired operation before any lookup or mutation can occur.
        let Some((operation, response)) = current_api_parts(call) else {
            return false;
        };
        let reply = match operation {
            api::ApiOperation::ListTabs => Ok(api::ApiReply::Tabs(
                self.tab_manager.tabs.iter().map(api_tab_dto).collect(),
            )),
            api::ApiOperation::OpenLocal(request) => {
                let shell = request
                    .shell_path
                    .unwrap_or_else(crate::terminal::default_shell_path);
                validate_api_shell_path(&shell).and_then(|()| {
                    if response.is_expired() {
                        return Err(api::ApiError::timeout());
                    }
                    self.prepare_for_active_tab_change();
                    let (cols, rows) = self.grid_size();
                    let (tab_id, terminal) = self
                        .tab_manager
                        .try_new_local(&shell, cols, rows)
                        .map_err(|_| api_internal("无法启动本地终端"))?;
                    let (session, history_path) = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .and_then(|index| self.tab_manager.tabs.get(index))
                        .map(|tab| {
                            (
                                tab.completion.session().clone(),
                                tab.completion.history_path().map(std::path::PathBuf::from),
                            )
                        })
                        .ok_or_else(|| api_internal("本地终端初始化失败"))?;
                    self.start_read_loop(tab_id.clone(), tab_id.clone(), session.clone(), terminal);
                    if let Some(path) = history_path {
                        self.request_local_history(tab_id.clone(), tab_id.clone(), session, path);
                    }
                    let dto = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .map(|index| api_tab_dto(&self.tab_manager.tabs[index]))
                        .ok_or_else(|| api_internal("本地终端初始化失败"))?;
                    Ok(api::ApiReply::Opened(dto))
                })
            }
            api::ApiOperation::OpenSsh(request) => {
                let auth = request.auth_method.as_deref().unwrap_or_else(|| {
                    if request.password.is_some() {
                        "password"
                    } else if request.key_path.is_some() {
                        "key"
                    } else {
                        "agent"
                    }
                });
                let validation = (|| {
                    validate_api_text(&request.host, "host", 255)?;
                    validate_api_text(&request.user, "user", 255)?;
                    if request.port == 0 {
                        return Err(api::ApiError::bad_request("port 无效"));
                    }
                    if !matches!(auth, "password" | "key" | "agent") {
                        return Err(api::ApiError::bad_request("auth_method 不受支持"));
                    }
                    if request
                        .proxy_jump
                        .as_deref()
                        .is_some_and(|value| !value.trim().is_empty())
                    {
                        return Err(api::ApiError::bad_request("proxy_jump 暂不受支持"));
                    }
                    if let Some(password) = request.password.as_deref() {
                        if password.len() > 4096 || password.chars().any(char::is_control) {
                            return Err(api::ApiError::bad_request("password 无效"));
                        }
                    }
                    if let Some(key_path) = request.key_path.as_deref() {
                        validate_api_text(key_path, "key_path", 4095)?;
                    }
                    if auth == "password"
                        && request.password.as_deref().unwrap_or_default().is_empty()
                    {
                        return Err(api::ApiError::bad_request("password 不能为空"));
                    }
                    Ok(())
                })();
                validation.and_then(|()| {
                    if response.is_expired() {
                        return Err(api::ApiError::timeout());
                    }
                    let label = format!("{}@{}", request.user, request.host);
                    let conn = sidebar::SshConnection {
                        label,
                        host: request.host,
                        port: request.port,
                        user: request.user,
                        auth: auth.to_string(),
                        key_path: request.key_path.unwrap_or_default(),
                        password: request.password.unwrap_or_default(),
                        group: String::new(),
                        group_color: [0, 0, 0],
                        // HTTP API 暂不暴露 X11 转发，默认关闭。
                        x11_forward: false,
                        x11_trusted: false,
                    };
                    self.prepare_for_active_tab_change();
                    let tab_id = self.tab_manager.new_ssh_placeholder(&conn);
                    let params = ssh::ConnectionParams::from(&conn);
                    let session = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .map(|index| self.tab_manager.tabs[index].completion.session().clone())
                        .ok_or_else(|| api_internal("SSH 标签初始化失败"))?;
                    self.api_ephemeral_tabs.insert(tab_id.clone());
                    self.spawn_ssh_connect(tab_id.clone(), tab_id.clone(), params, session);
                    let dto = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .map(|index| api_tab_dto(&self.tab_manager.tabs[index]))
                        .ok_or_else(|| api_internal("SSH 标签初始化失败"))?;
                    Ok(api::ApiReply::Opened(dto))
                })
            }
            api::ApiOperation::OpenSerial(request) => {
                let validation = (|| {
                    let device = validate_api_serial_device(&request.device)?;
                    let clean_opt = |opt: Option<String>,
                                     field: &'static str,
                                     max_bytes: usize|
                     -> Result<Option<String>, api::ApiError> {
                        match opt {
                            Some(value) if !value.trim().is_empty() => {
                                validate_api_text(&value, field, max_bytes)?;
                                Ok(Some(value.trim().to_string()))
                            }
                            _ => Ok(None),
                        }
                    };
                    let display_name = clean_opt(request.display_name, "display_name", 128)?
                        .unwrap_or_else(|| device.clone());
                    let serial_number = clean_opt(request.serial_number, "serial_number", 128)?;
                    let usb_interface = clean_opt(request.usb_interface, "usb_interface", 64)?;
                    let spec = serial::SerialSpec {
                        device,
                        display_name,
                        vid: request.vid,
                        pid: request.pid,
                        serial_number,
                        usb_interface,
                        baud_rate: request.baud_rate,
                    };
                    spec.validate().map_err(api::ApiError::bad_request)?;
                    Ok(spec)
                })();
                validation.and_then(|spec| {
                    if response.is_expired() {
                        return Err(api::ApiError::timeout());
                    }
                    self.prepare_for_active_tab_change();
                    let plan = self.tab_manager.new_serial_placeholder(spec);
                    let tab_id = plan.tab_id.clone();
                    self.spawn_serial_open(plan);
                    let dto = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .map(|index| api_tab_dto(&self.tab_manager.tabs[index]))
                        .ok_or_else(|| api_internal("串口标签初始化失败"))?;
                    Ok(api::ApiReply::Opened(dto))
                })
            }
            api::ApiOperation::Focus { tab_id, pane_id } => self
                .resolve_api_pane(&tab_id, pane_id.as_deref())
                .and_then(|pane_id| {
                    if response.is_expired() {
                        return Err(api::ApiError::timeout());
                    }
                    let index = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                    self.switch_to_tab(index);
                    if !self.focus_pane(&pane_id) {
                        return Err(api::ApiError::not_found("终端面板不存在"));
                    }
                    self.refresh_pane_layout();
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                    Ok(api::ApiReply::Focused { tab_id, pane_id })
                }),
            api::ApiOperation::Write {
                tab_id,
                pane_id,
                data,
            } => self
                .resolve_api_pane(&tab_id, pane_id.as_deref())
                .and_then(|pane_id| {
                    if response.is_expired() {
                        return Err(api::ApiError::timeout());
                    }
                    let index = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                    if !self.tab_manager.tabs[index].tab_type.is_terminal() {
                        return Err(api::ApiError::not_found("标签没有终端面板"));
                    }
                    let pane = self.tab_manager.tabs[index]
                        .pane(&pane_id)
                        .ok_or_else(|| api::ApiError::not_found("终端面板不存在"))?;
                    match &pane.status {
                        tab_manager::PaneStatus::Connecting
                        | tab_manager::PaneStatus::Idle
                        | tab_manager::PaneStatus::Failed(_)
                        | tab_manager::PaneStatus::Exited(_) => {
                            return Err(api::ApiError::not_found("终端写入通道尚未就绪"));
                        }
                        tab_manager::PaneStatus::Connected => {}
                    }
                    let text = std::str::from_utf8(&data)
                        .map_err(|_| api::ApiError::bad_request("data 必须是 UTF-8 文本"))?;
                    let mut terminal = pane
                        .terminal
                        .lock()
                        .map_err(|_| api_internal("终端状态不可用"))?;
                    if terminal.zmodem_active() {
                        return Err(api_conflict("zmodem_active", "ZMODEM 传输期间不能写入终端"));
                    }
                    terminal
                        .try_write_input(text)
                        .map_err(|error| map_api_write_error(&error))?;
                    Ok(api::ApiReply::Written { bytes: data.len() })
                }),
            api::ApiOperation::UploadImage {
                tab_id,
                pane_id,
                extension,
                filename,
                bytes,
                paste_to_terminal,
            } => {
                let prepared =
                    self.resolve_api_pane(&tab_id, pane_id.as_deref())
                        .and_then(|pane_id| {
                            if response.is_expired() {
                                return Err(api::ApiError::timeout());
                            }
                            let index = self
                                .tab_manager
                                .find_by_id(&tab_id)
                                .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                            let tab = &self.tab_manager.tabs[index];
                            if !tab.tab_type.is_terminal()
                                || matches!(tab.tab_type, TabType::Recording { .. })
                            {
                                return Err(api::ApiError::not_found("标签没有终端面板"));
                            }
                            let pane = tab
                                .pane(&pane_id)
                                .ok_or_else(|| api::ApiError::not_found("终端面板不存在"))?;
                            if !matches!(pane.status, tab_manager::PaneStatus::Connected) {
                                return Err(api::ApiError::not_found("终端写入通道尚未就绪"));
                            }
                            {
                                let terminal = pane
                                    .terminal
                                    .lock()
                                    .map_err(|_| api_internal("终端状态不可用"))?;
                                if terminal.zmodem_active() {
                                    return Err(api_conflict(
                                        "zmodem_active",
                                        "ZMODEM 传输期间不能上传图片",
                                    ));
                                }
                            }
                            let session = pane.completion.session().clone();
                            match &tab.tab_type {
                                TabType::Local { .. } => Ok((pane_id, session, None)),
                                TabType::Ssh { params, .. } => {
                                    Ok((pane_id, session, Some(params.user.clone())))
                                }
                                _ => Err(api::ApiError::bad_request(
                                    "当前会话类型不支持图片上传（仅本地与 SSH 终端支持）",
                                )),
                            }
                        });
                match prepared {
                    Err(error) => Err(error),
                    Ok((pane_id, session, ssh_user)) => {
                        self.pending_remote_image_uploads
                            .retain(|_, (sender, _)| !sender.is_expired());
                        self.next_remote_image_upload_id =
                            self.next_remote_image_upload_id.wrapping_add(1).max(1);
                        let reply_id = self.next_remote_image_upload_id;
                        let source = if let Some(filename) = filename {
                            clipboard_image::ClipboardImageSource::RawFile { bytes, filename }
                        } else {
                            clipboard_image::ClipboardImageSource::EncodedBytes { bytes, extension }
                        };
                        if let Some(ssh_user) = ssh_user {
                            let remote_dir = clipboard_image::paste_directory_for_user(&ssh_user);
                            let worker = self.sftp_workers.get(&pane_id).and_then(|worker| {
                                (worker.tab_id() == tab_id
                                    && worker.pane_id() == pane_id
                                    && worker.session() == &session)
                                    .then_some(worker)
                            });
                            let Some(worker) = worker else {
                                let _ = response.respond(Err(api::ApiError::unavailable(
                                    "SSH 尚未建立 SFTP 通道，暂无法上传图片",
                                )));
                                return true;
                            };
                            if let Err(error) =
                                worker.send(sftp::SftpCommand::UploadClipboardImage {
                                    session,
                                    remote_dir,
                                    reply_id: Some(reply_id),
                                    source,
                                })
                            {
                                let _ = response.respond(Err(api::ApiError::unavailable(format!(
                                    "提交 SFTP 上传任务失败：{error}"
                                ))));
                                return true;
                            }
                            self.pending_remote_image_uploads
                                .insert(reply_id, (response, paste_to_terminal));
                            return true;
                        }
                        let proxy = self.proxy.clone();
                        match std::thread::Builder::new()
                            .name("liteterm-web-image".to_string())
                            .spawn(move || {
                                let result = clipboard_image::save_local_clipboard_image(source);
                                let _ = proxy.send_event(UserEvent::ClipboardImageSaved {
                                    tab_id,
                                    pane_id,
                                    session,
                                    reply_id: Some(reply_id),
                                    result,
                                });
                            }) {
                            Ok(_) => {
                                self.pending_remote_image_uploads
                                    .insert(reply_id, (response, paste_to_terminal));
                            }
                            Err(error) => {
                                let _ = response.respond(Err(api::ApiError::new(
                                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                                    "internal_error",
                                    format!("启动本地图片保存线程失败：{error}"),
                                )));
                            }
                        }
                        return true;
                    }
                }
            }
            api::ApiOperation::Resize {
                tab_id,
                pane_id,
                owner_id,
                cols,
                rows,
            } => {
                let cols = cols.clamp(20, 400);
                let rows = rows.clamp(5, 200);
                self.resolve_api_pane(&tab_id, pane_id.as_deref())
                    .and_then(|resolved_pane_id| {
                        if response.is_expired() {
                            return Err(api::ApiError::timeout());
                        }
                        let index = self
                            .tab_manager
                            .find_by_id(&tab_id)
                            .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                        let tab = &self.tab_manager.tabs[index];
                        if !tab.tab_type.is_terminal() {
                            return Err(api::ApiError::not_found("标签没有终端面板"));
                        }
                        let pane = tab
                            .pane(&resolved_pane_id)
                            .ok_or_else(|| api::ApiError::not_found("终端面板不存在"))?;
                        if !matches!(pane.status, tab_manager::PaneStatus::Connected) {
                            return Err(api::ApiError::not_found("终端尚未就绪"));
                        }
                        self.remote_resize_overrides
                            .insert(resolved_pane_id.clone(), (owner_id, cols, rows));
                        pane.terminal
                            .lock()
                            .map_err(|_| api_internal("终端状态不可用"))?
                            .resize(cols, rows);
                        Ok(api::ApiReply::Resized { cols, rows })
                    })
            }
            api::ApiOperation::ReleaseResize {
                tab_id,
                pane_id,
                owner_id,
            } => {
                if let Ok(resolved_pane_id) = self.resolve_api_pane(&tab_id, pane_id.as_deref()) {
                    if self
                        .remote_resize_overrides
                        .get(&resolved_pane_id)
                        .is_some_and(|&(owner, _, _)| owner == owner_id)
                    {
                        self.remote_resize_overrides.remove(&resolved_pane_id);
                        let (restore_cols, restore_rows) = self
                            .last_desktop_pane_sizes
                            .get(&resolved_pane_id)
                            .copied()
                            .unwrap_or_else(|| self.grid_size());
                        if let Some(index) = self.tab_manager.find_by_id(&tab_id) {
                            if let Some(pane) = self.tab_manager.tabs[index].pane(&resolved_pane_id)
                            {
                                if let Ok(mut terminal) = pane.terminal.lock() {
                                    terminal.resize(restore_cols.max(1), restore_rows.max(1));
                                }
                            }
                        }
                    }
                } else {
                    self.remote_resize_overrides
                        .retain(|_, &mut (owner, _, _)| owner != owner_id);
                }
                Ok(api::ApiReply::ResizeReleased)
            }
            api::ApiOperation::Close { tab_id, pane_id } => {
                let validation = self.resolve_api_pane(&tab_id, pane_id.as_deref());
                validation.and_then(|_| {
                    if response.is_expired() {
                        return Err(api::ApiError::timeout());
                    }
                    let index = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                    self.close_tab(index);
                    Ok(api::ApiReply::Closed)
                })
            }
            api::ApiOperation::ResolvePane { tab_id } => {
                self.resolve_api_pane(&tab_id, None).and_then(|pane_id| {
                    let index = self
                        .tab_manager
                        .find_by_id(&tab_id)
                        .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                    if !self.tab_manager.tabs[index].tab_type.is_terminal() {
                        return Err(api::ApiError::not_found("标签没有终端面板"));
                    }
                    Ok(api::ApiReply::PaneResolved { pane_id })
                })
            }
            api::ApiOperation::AgySessions {
                tab_id,
                pane_id,
                provider,
            } => {
                let parsed_provider =
                    match agent_transcript::AgentProvider::parse(provider.as_deref()) {
                        Ok(p) => p,
                        Err(msg) => {
                            let _ = response.respond(Err(api::ApiError::bad_request(msg)));
                            return true;
                        }
                    };
                let prepared = self.resolve_api_pane(&tab_id, pane_id.as_deref()).and_then(
                    |resolved_pane_id| {
                        let index = self
                            .tab_manager
                            .find_by_id(&tab_id)
                            .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                        let tab = &self.tab_manager.tabs[index];
                        if !tab.tab_type.is_terminal() {
                            return Err(api::ApiError::not_found("标签没有终端面板"));
                        }
                        let pane = tab
                            .pane(&resolved_pane_id)
                            .ok_or_else(|| api::ApiError::not_found("终端面板不存在"))?;
                        let mut tab_hint = tab.label.clone();
                        if let Ok(terminal) = pane.terminal.lock() {
                            if let Some(snap) = terminal.api_snapshot(0) {
                                if !snap.text.is_empty() {
                                    tab_hint.push('\n');
                                    tab_hint.push_str(&snap.text);
                                }
                            }
                        }
                        let is_ssh = match &tab.tab_type {
                            TabType::Local { .. } => false,
                            TabType::Ssh { .. } => true,
                            _ => {
                                return Err(api::ApiError::bad_request(
                                    "当前会话类型暂不支持 Agent 对话视图（仅本地与 SSH 终端支持）",
                                ));
                            }
                        };
                        Ok((
                            resolved_pane_id,
                            pane.completion.session().clone(),
                            is_ssh,
                            tab_hint,
                        ))
                    },
                );
                match prepared {
                    Err(error) => Err(error),
                    Ok((resolved_pane_id, session, is_ssh, tab_hint)) => {
                        let request = agent_transcript::AgyReadRequest::ListSessions {
                            provider: parsed_provider,
                            tab_hint,
                        };
                        if is_ssh {
                            let worker =
                                self.sftp_workers.get(&resolved_pane_id).and_then(|worker| {
                                    (worker.tab_id() == tab_id
                                        && worker.pane_id() == resolved_pane_id
                                        && worker.session() == &session)
                                        .then_some(worker)
                                });
                            let Some(worker) = worker else {
                                let _ = response.respond(Err(api::ApiError::unavailable(
                                    "SSH 尚未建立 SFTP 通道，暂无法读取远端 Agent 会话",
                                )));
                                return true;
                            };
                            if let Err(error) =
                                worker.send(sftp::SftpCommand::AgyRead { request, response })
                            {
                                log::warn!("提交 SFTP 读取 Agent 会话列表失败: {error}");
                            }
                            return true;
                        }
                        let _ = std::thread::Builder::new()
                            .name("liteterm-agent-local".to_string())
                            .spawn(move || {
                                let reply = agent_transcript::execute_local(request)
                                    .map(api::ApiReply::JsonPayload)
                                    .map_err(|msg| api::ApiError::unavailable(msg));
                                let _ = response.respond(reply);
                            });
                        return true;
                    }
                }
            }
            api::ApiOperation::AgyCommands {
                tab_id,
                pane_id,
                provider,
            } => {
                let parsed_provider =
                    match agent_transcript::AgentProvider::parse(provider.as_deref()) {
                        Ok(p) => p,
                        Err(msg) => {
                            let _ = response.respond(Err(api::ApiError::bad_request(msg)));
                            return true;
                        }
                    };
                let prepared = self.resolve_api_pane(&tab_id, pane_id.as_deref()).and_then(
                    |resolved_pane_id| {
                        let index = self
                            .tab_manager
                            .find_by_id(&tab_id)
                            .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                        let tab = &self.tab_manager.tabs[index];
                        if !tab.tab_type.is_terminal() {
                            return Err(api::ApiError::not_found("标签没有终端面板"));
                        }
                        let pane = tab
                            .pane(&resolved_pane_id)
                            .ok_or_else(|| api::ApiError::not_found("终端面板不存在"))?;
                        let is_ssh = match &tab.tab_type {
                            TabType::Local { .. } => false,
                            TabType::Ssh { .. } => true,
                            _ => {
                                return Err(api::ApiError::bad_request(
                                    "当前会话类型暂不支持 Agent 技能列表（仅本地与 SSH 终端支持）",
                                ));
                            }
                        };
                        Ok((resolved_pane_id, pane.completion.session().clone(), is_ssh))
                    },
                );
                match prepared {
                    Err(error) => Err(error),
                    Ok((resolved_pane_id, session, is_ssh)) => {
                        let request = agent_transcript::AgyReadRequest::ListCommands {
                            provider: parsed_provider,
                        };
                        if is_ssh {
                            let worker =
                                self.sftp_workers.get(&resolved_pane_id).and_then(|worker| {
                                    (worker.tab_id() == tab_id
                                        && worker.pane_id() == resolved_pane_id
                                        && worker.session() == &session)
                                        .then_some(worker)
                                });
                            let Some(worker) = worker else {
                                let _ = response.respond(Err(api::ApiError::unavailable(
                                    "SSH 尚未建立 SFTP 通道，暂无法读取远端 Agent 技能",
                                )));
                                return true;
                            };
                            if let Err(error) =
                                worker.send(sftp::SftpCommand::AgyRead { request, response })
                            {
                                log::warn!("提交 SFTP 读取 Agent 技能列表失败: {error}");
                            }
                            return true;
                        }
                        let _ = std::thread::Builder::new()
                            .name("liteterm-agent-cmds-local".to_string())
                            .spawn(move || {
                                let reply = agent_transcript::execute_local(request)
                                    .map(api::ApiReply::JsonPayload)
                                    .map_err(|msg| api::ApiError::unavailable(msg));
                                let _ = response.respond(reply);
                            });
                        return true;
                    }
                }
            }
            api::ApiOperation::AgyTranscript {
                tab_id,
                pane_id,
                provider,
                conversation_id,
                source_hint,
                since_offset,
                before_offset,
                max_bytes,
            } => {
                let parsed_provider =
                    match agent_transcript::AgentProvider::parse(provider.as_deref()) {
                        Ok(p) => p,
                        Err(msg) => {
                            let _ = response.respond(Err(api::ApiError::bad_request(msg)));
                            return true;
                        }
                    };
                if let Err(msg) = agent_transcript::validate_conversation_id(&conversation_id) {
                    let _ = response.respond(Err(api::ApiError::bad_request(msg)));
                    return true;
                }
                let prepared = self.resolve_api_pane(&tab_id, pane_id.as_deref()).and_then(
                    |resolved_pane_id| {
                        let index = self
                            .tab_manager
                            .find_by_id(&tab_id)
                            .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                        let tab = &self.tab_manager.tabs[index];
                        if !tab.tab_type.is_terminal() {
                            return Err(api::ApiError::not_found("标签没有终端面板"));
                        }
                        let pane = tab
                            .pane(&resolved_pane_id)
                            .ok_or_else(|| api::ApiError::not_found("终端面板不存在"))?;
                        let is_ssh = match &tab.tab_type {
                            TabType::Local { .. } => false,
                            TabType::Ssh { .. } => true,
                            _ => {
                                return Err(api::ApiError::bad_request(
                                    "当前会话类型暂不支持 Agent 对话视图（仅本地与 SSH 终端支持）",
                                ));
                            }
                        };
                        Ok((resolved_pane_id, pane.completion.session().clone(), is_ssh))
                    },
                );
                match prepared {
                    Err(error) => Err(error),
                    Ok((resolved_pane_id, session, is_ssh)) => {
                        let request = agent_transcript::AgyReadRequest::ReadTranscript {
                            tab_id: tab_id.clone(),
                            provider: parsed_provider,
                            conversation_id,
                            source_hint,
                            since_offset,
                            before_offset,
                            max_bytes: agent_transcript::clamp_max_bytes(max_bytes),
                        };
                        if is_ssh {
                            let worker =
                                self.sftp_workers.get(&resolved_pane_id).and_then(|worker| {
                                    (worker.tab_id() == tab_id
                                        && worker.pane_id() == resolved_pane_id
                                        && worker.session() == &session)
                                        .then_some(worker)
                                });
                            let Some(worker) = worker else {
                                let _ = response.respond(Err(api::ApiError::unavailable(
                                    "SSH 尚未建立 SFTP 通道，暂无法读取远端 Agent 对话",
                                )));
                                return true;
                            };
                            if let Err(error) =
                                worker.send(sftp::SftpCommand::AgyRead { request, response })
                            {
                                log::warn!("提交 SFTP 读取 Agent 对话失败: {error}");
                            }
                            return true;
                        }
                        let _ = std::thread::Builder::new()
                            .name("liteterm-agent-local".to_string())
                            .spawn(move || {
                                let reply = agent_transcript::execute_local(request)
                                    .map(api::ApiReply::JsonPayload)
                                    .map_err(|msg| {
                                        if msg.contains("未找到") {
                                            api::ApiError::not_found(msg)
                                        } else {
                                            api::ApiError::unavailable(msg)
                                        }
                                    });
                                let _ = response.respond(reply);
                            });
                        return true;
                    }
                }
            }
            api::ApiOperation::AgySend {
                tab_id,
                pane_id,
                provider,
                conversation_id,
                workspace,
                prompt,
            } => {
                let parsed_provider =
                    match agent_transcript::AgentProvider::parse(provider.as_deref()) {
                        Ok(p) => p,
                        Err(msg) => {
                            let _ = response.respond(Err(api::ApiError::bad_request(msg)));
                            return true;
                        }
                    };
                self.resolve_api_pane(&tab_id, pane_id.as_deref())
                    .and_then(|_| {
                        let index = self
                            .tab_manager
                            .find_by_id(&tab_id)
                            .ok_or_else(|| api::ApiError::not_found("标签不存在"))?;
                        let tab = &self.tab_manager.tabs[index];
                        if !tab.tab_type.is_terminal() {
                            return Err(api::ApiError::not_found("标签没有终端面板"));
                        }
                        let start_result = match &tab.tab_type {
                            TabType::Local { .. } => agent_transcript::runner().start_local(
                                tab_id.clone(),
                                parsed_provider,
                                conversation_id.clone(),
                                workspace,
                                prompt,
                            ),
                            TabType::Ssh { params, .. } => agent_transcript::runner().start_ssh(
                                tab_id.clone(),
                                parsed_provider,
                                params.clone(),
                                conversation_id.clone(),
                                workspace,
                                prompt,
                            ),
                            _ => {
                                return Err(api::ApiError::bad_request(
                                    "当前会话类型不支持后台直连 Agent（仅本地与 SSH 终端支持）",
                                ));
                            }
                        };
                        match start_result {
                            Ok(()) => Ok(api::ApiReply::JsonPayload(serde_json::json!({
                                "ok": true,
                                "provider": parsed_provider.as_str(),
                                "conversation_id": conversation_id,
                                "running": true,
                            }))),
                            Err(msg) if msg.contains("正在执行") => {
                                Err(api_conflict("agent_busy", "该会话正在执行上一条消息"))
                            }
                            Err(msg) => Err(api::ApiError::bad_request(msg)),
                        }
                    })
            }
        };
        let _ = response.respond(reply);
        true
    }
}
