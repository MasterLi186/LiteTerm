use super::*;
use crate::tab_manager::PaneStatus;

impl App {
    pub(super) fn open_settings_tab(&mut self) {
        if let Some(renderer) = &self.renderer {
            self.settings_panel
                .set_font_families(renderer.monospace_font_families());
        }
        if self
            .tab_manager
            .active()
            .is_some_and(|tab| matches!(tab.tab_type, TabType::Settings))
        {
            return;
        }
        self.prepare_for_active_tab_change();
        let (_, created) = self.tab_manager.open_settings();
        if created {
            self.settings_panel.open(&self.settings);
            if let Some(renderer) = &self.renderer {
                self.settings_panel
                    .set_font_families(renderer.monospace_font_families());
            }
        } else {
            self.settings_panel.visible = true;
        }
    }

    pub(super) fn new_local_tab_with_shell(&mut self, shell: &str) {
        self.prepare_for_active_tab_change();
        let (cols, rows) = self.grid_size();
        let (tab_id, terminal) = self.tab_manager.new_local(shell, cols, rows);
        let pane_session = self
            .tab_manager
            .active()
            .filter(|tab| tab.id == tab_id)
            .map(|tab| tab.completion.session().clone())
            .expect("新建本地标签缺少补全会话");
        let history_request = self
            .tab_manager
            .active()
            .filter(|tab| tab.id == tab_id)
            .and_then(|tab| {
                tab.completion.history_path().map(|path| {
                    (
                        tab.completion.session().clone(),
                        std::path::PathBuf::from(path),
                    )
                })
            });
        self.start_read_loop(tab_id.clone(), tab_id.clone(), pane_session, terminal);
        if let Some((session, path)) = history_request {
            self.request_local_history(tab_id.clone(), tab_id, session, path);
        }
    }

    /// Create a new local terminal tab with default shell
    pub(super) fn new_local_tab(&mut self) {
        let shell = crate::terminal::default_shell_path();
        self.new_local_tab_with_shell(&shell);
    }

    /// Create a new SSH tab (connects in background)
    pub(super) fn new_ssh_tab(&mut self, conn: &sidebar::SshConnection) -> String {
        self.prepare_for_active_tab_change();
        // 统一在这里补齐 keyring 密码，所有 UI 入口（侧栏、右键、新标签选择器、
        // 恢复会话、密码重试）都经过本函数，避免某个入口漏读已保存的密码。
        let conn = conn.clone().with_saved_password();
        let tab_id = self.tab_manager.new_ssh_placeholder(&conn);
        let params = crate::ssh::ConnectionParams::from(&conn);
        let session = self
            .tab_manager
            .tabs
            .iter()
            .find(|tab| tab.id == tab_id)
            .map(|tab| tab.completion.session().clone())
            .expect("新建 SSH 标签缺少补全会话");
        self.spawn_ssh_connect(tab_id.clone(), tab_id.clone(), params, session);
        tab_id
    }

    pub(super) fn handle_new_tab_selector_action(
        &mut self,
        action: new_tab_selector::NewTabAction,
        connections: &[sidebar::SshConnection],
    ) -> bool {
        // 弹窗内容高度变化（展开/折叠分组、串口扫描结果）后需要立即补一帧，
        // 让 Area 按新尺寸重新居中；否则要等下一次输入事件或光标闪烁。
        let repaint_requested = self.new_tab_selector.take_repaint_request();
        match action {
            new_tab_selector::NewTabAction::None => repaint_requested,
            new_tab_selector::NewTabAction::Close => {
                self.new_tab_selector.close();
                true
            }
            new_tab_selector::NewTabAction::OpenShell(path) => {
                if let Some(shell) = path.to_str() {
                    self.new_local_tab_with_shell(shell);
                    self.new_tab_selector.close();
                }
                true
            }
            new_tab_selector::NewTabAction::OpenSsh(key) => {
                if let Some(connection) =
                    new_tab_selector::resolve_ssh_connection(connections, &key).cloned()
                {
                    self.new_ssh_tab(&connection);
                    self.new_tab_selector.close();
                }
                true
            }
            new_tab_selector::NewTabAction::OpenSerial(spec) => {
                self.new_serial_tab(spec);
                self.new_tab_selector.close();
                true
            }
            new_tab_selector::NewTabAction::RefreshSerial(_) => {
                let generation = self.new_tab_selector.begin_serial_scan();
                self.serial_scan(generation);
                true
            }
            new_tab_selector::NewTabAction::NewSsh => {
                self.invalidate_completion_popup_snapshot();
                self.new_tab_selector.close();
                self.sidebar.new_conn = sidebar::NewConnForm::default();
                self.sidebar.show_new_connection = true;
                true
            }
        }
    }

    pub(super) fn spawn_ssh_connect(
        &self,
        tab_id: String,
        pane_id: String,
        params: ssh::ConnectionParams,
        session: CompletionSessionKey,
    ) {
        let (cols, rows) = self.grid_size_for_tab_pane(&tab_id, &pane_id);
        // 应用层保活：间隔来自设置（0 表示禁用），用于防止 VPN/NAT 空闲超时断连。
        let keepalive_interval_secs = self.settings.ssh.keepalive_interval_secs;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = crate::ssh::connect(
                &params,
                cols,
                rows,
                Some(session.clone()),
                keepalive_interval_secs,
            );
            let event = UserEvent::SshReady {
                tab_id,
                pane_id,
                session,
                result,
            };
            if let Err(winit::event_loop::EventLoopClosed(event)) = proxy.send_event(event) {
                cleanup_undelivered_user_event(event);
            }
        });
    }

    pub(super) fn reconnect_ssh_tab(&mut self, index: usize) {
        let Some(pane_id) = self
            .tab_manager
            .tabs
            .get(index)
            .filter(|tab| matches!(tab.tab_type, TabType::Ssh { .. }))
            .map(|tab| tab.active_pane_id().to_string())
        else {
            return;
        };
        self.end_api_pane_stream(&pane_id);
        self.remove_zmodem_pane(&pane_id);
        let Some(plan) = self.tab_manager.reset_ssh_for_reconnect(index) else {
            return;
        };
        plan.old_terminal.lock().unwrap().shutdown();
        self.remove_sftp_pane(&plan.pane_id);
        self.spawn_ssh_connect(plan.tab_id, plan.pane_id, plan.params, plan.session);
    }

    pub(super) fn reconnect_serial_tab(&mut self, index: usize) {
        let Some(pane_id) = self
            .tab_manager
            .tabs
            .get(index)
            .filter(|tab| matches!(tab.tab_type, TabType::Serial { .. }))
            .map(|tab| tab.active_pane_id().to_string())
        else {
            return;
        };
        self.end_api_pane_stream(&pane_id);
        self.remove_zmodem_pane(&pane_id);
        let Some(plan) = self.tab_manager.reset_serial_for_reconnect(index) else {
            return;
        };
        plan.old_terminal.lock().unwrap().shutdown();
        self.spawn_serial_open(plan.open);
    }

    pub(super) fn disconnect_serial_tab(&mut self, index: usize) {
        let Some(pane_id) = self
            .tab_manager
            .tabs
            .get(index)
            .filter(|tab| matches!(tab.tab_type, TabType::Serial { .. }))
            .map(|tab| tab.active_pane_id().to_string())
        else {
            return;
        };
        self.end_api_pane_stream(&pane_id);
        self.remove_zmodem_pane(&pane_id);
        let Some(plan) = self.tab_manager.disconnect_serial(index) else {
            return;
        };
        plan.old_terminal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .shutdown();
        debug_assert_eq!(plan.pane_id, pane_id);
        self.clear_selection();
        self.invalidate_completion_popup_snapshot();
        self.terminal_notice = Some("串口已断开".into());
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    pub(super) fn request_listing(
        &mut self,
        tab_id: &str,
        side: sftp::FileSide,
        path: Option<String>,
    ) {
        let Some(pane_id) = self.tab_manager.find_by_id(tab_id).and_then(|index| {
            let tab = &self.tab_manager.tabs[index];
            self.sftp_workers
                .contains_key(tab.active_pane_id())
                .then(|| tab.active_pane_id().to_string())
        }) else {
            return;
        };
        self.request_listing_for_pane(tab_id, &pane_id, side, path);
    }

    pub(super) fn request_listing_for_pane(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        side: sftp::FileSide,
        path: Option<String>,
    ) {
        let Some(state) = self.file_browsers.get_mut(tab_id) else {
            return;
        };
        let path = path.unwrap_or_else(|| match side {
            sftp::FileSide::Local => state.local.path.clone(),
            sftp::FileSide::Remote => state.remote.path.clone(),
        });
        let request_id = state.next_request(side, path.clone());
        let command = match side {
            sftp::FileSide::Local => sftp::SftpCommand::ListLocal { request_id, path },
            sftp::FileSide::Remote => sftp::SftpCommand::ListRemote { request_id, path },
        };
        let result = self
            .sftp_workers
            .get(pane_id)
            .ok_or_else(|| "SFTP worker 不存在".to_string())
            .and_then(|worker| worker.send(command));
        if let Err(error) = result {
            let pane = match side {
                sftp::FileSide::Local => &mut state.local,
                sftp::FileSide::Remote => &mut state.remote,
            };
            pane.loading = false;
            pane.error = Some(error);
        }
    }

    pub(super) fn handle_file_browser_action(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        action: file_browser::FileBrowserAction,
    ) {
        match action {
            file_browser::FileBrowserAction::Toggle => {}
            file_browser::FileBrowserAction::List { side, path } => {
                self.request_listing_for_pane(tab_id, pane_id, side, Some(path));
            }
            file_browser::FileBrowserAction::Reconnect => {
                if let Some(index) = self.tab_manager.find_by_id(tab_id) {
                    if let Some(pane) = self.tab_manager.tabs[index].pane_mut(pane_id) {
                        prepare_sftp_reconnect_state(&mut pane.completion);
                    }
                }
                if let Some(worker) = self.sftp_workers.get(pane_id) {
                    let _ = worker.send(sftp::SftpCommand::Reconnect);
                }
            }
            file_browser::FileBrowserAction::Upload {
                local_path,
                remote_path,
            } => {
                let id = uuid::Uuid::new_v4().to_string();
                let filename = std::path::Path::new(&local_path).file_name().map_or_else(
                    || local_path.clone(),
                    |name| name.to_string_lossy().into_owned(),
                );
                if let Some(state) = self.file_browsers.get_mut(tab_id) {
                    state.start_transfer(id.clone(), filename, sftp::TransferDirection::Upload);
                }
                let result = self
                    .sftp_workers
                    .get(pane_id)
                    .ok_or_else(|| "SFTP worker 不存在".to_string())
                    .and_then(|worker| {
                        worker.send(sftp::SftpCommand::Upload {
                            transfer_id: id.clone(),
                            local_path,
                            remote_path,
                        })
                    });
                if let Err(error) = result {
                    if let Some(state) = self.file_browsers.get_mut(tab_id) {
                        state.apply_event(&sftp::SftpEvent::TransferFinished {
                            tab_id: tab_id.to_string(),
                            transfer_id: id,
                            direction: sftp::TransferDirection::Upload,
                            result: Err(error),
                        });
                    }
                }
            }
            file_browser::FileBrowserAction::Download {
                remote_path,
                local_path,
            } => {
                let id = uuid::Uuid::new_v4().to_string();
                let filename = std::path::Path::new(&remote_path).file_name().map_or_else(
                    || remote_path.clone(),
                    |name| name.to_string_lossy().into_owned(),
                );
                if let Some(state) = self.file_browsers.get_mut(tab_id) {
                    state.start_transfer(id.clone(), filename, sftp::TransferDirection::Download);
                }
                let result = self
                    .sftp_workers
                    .get(pane_id)
                    .ok_or_else(|| "SFTP worker 不存在".to_string())
                    .and_then(|worker| {
                        worker.send(sftp::SftpCommand::Download {
                            transfer_id: id.clone(),
                            remote_path,
                            local_path,
                        })
                    });
                if let Err(error) = result {
                    if let Some(state) = self.file_browsers.get_mut(tab_id) {
                        state.apply_event(&sftp::SftpEvent::TransferFinished {
                            tab_id: tab_id.to_string(),
                            transfer_id: id,
                            direction: sftp::TransferDirection::Download,
                            result: Err(error),
                        });
                    }
                }
            }
            file_browser::FileBrowserAction::Rename {
                side,
                old_path,
                new_path,
            } => {
                let result = self
                    .sftp_workers
                    .get(pane_id)
                    .ok_or_else(|| "SFTP worker 不存在".to_string())
                    .and_then(|worker| {
                        worker.send(sftp::SftpCommand::Rename {
                            side,
                            old_path,
                            new_path,
                        })
                    });
                if let Err(error) = result {
                    if let Some(state) = self.file_browsers.get_mut(tab_id) {
                        state.apply_event(&sftp::SftpEvent::MutationFinished {
                            tab_id: tab_id.to_string(),
                            side,
                            operation: sftp::FileOperation::Rename,
                            result: Err(error),
                        });
                    }
                }
            }
            file_browser::FileBrowserAction::Create { side, path, kind } => {
                let result = self
                    .sftp_workers
                    .get(pane_id)
                    .ok_or_else(|| "SFTP worker 不存在".to_string())
                    .and_then(|worker| worker.send(sftp::SftpCommand::Create { side, path, kind }));
                if let Err(error) = result {
                    if let Some(state) = self.file_browsers.get_mut(tab_id) {
                        state.apply_event(&sftp::SftpEvent::MutationFinished {
                            tab_id: tab_id.to_string(),
                            side,
                            operation: sftp::FileOperation::Create,
                            result: Err(error),
                        });
                    }
                }
            }
            file_browser::FileBrowserAction::Delete { side, path, is_dir } => {
                let result = self
                    .sftp_workers
                    .get(pane_id)
                    .ok_or_else(|| "SFTP worker 不存在".to_string())
                    .and_then(|worker| {
                        worker.send(sftp::SftpCommand::Delete { side, path, is_dir })
                    });
                if let Err(error) = result {
                    if let Some(state) = self.file_browsers.get_mut(tab_id) {
                        state.apply_event(&sftp::SftpEvent::MutationFinished {
                            tab_id: tab_id.to_string(),
                            side,
                            operation: sftp::FileOperation::Delete,
                            result: Err(error),
                        });
                    }
                }
            }
        }
    }

    pub(super) fn remove_sftp_tab(&mut self, tab_id: &str) {
        shutdown_and_remove_tab_scoped_resources(
            &mut self.file_browsers,
            &mut self.sftp_workers,
            tab_id,
        );
    }

    pub(super) fn remove_sftp_pane(&mut self, pane_id: &str) {
        shutdown_and_remove_pane_worker(&mut self.sftp_workers, pane_id);
    }

    pub(super) fn split_active_terminal(&mut self, direction: SplitDirection) {
        let (cols, rows) = self.grid_size();
        let split = self.tab_manager.split_active_pane(direction, cols, rows);
        if split.is_ok() {
            self.clear_terminal_ime_composition();
        }
        match split {
            Ok(tab_manager::SplitPanePlan::Local {
                tab_id,
                pane_id,
                terminal,
                session,
                history_path,
            }) => {
                self.start_read_loop(tab_id.clone(), pane_id.clone(), session.clone(), terminal);
                if let Some(path) = history_path {
                    self.request_local_history(tab_id, pane_id, session, path);
                }
                self.refresh_pane_layout();
            }
            Ok(tab_manager::SplitPanePlan::Ssh {
                tab_id,
                pane_id,
                params,
                session,
            }) => {
                self.spawn_ssh_connect(tab_id, pane_id, params, session);
                self.refresh_pane_layout();
            }
            Err(error) => {
                self.terminal_notice = Some(error);
            }
        }
    }

    pub(super) fn close_active_terminal_pane(&mut self) {
        self.clear_terminal_ime_composition();
        // 单 pane 标签页的“关闭面板”等价于关闭标签页，先走确认流程。
        let closes_whole_tab = self
            .tab_manager
            .active()
            .is_some_and(|tab| tab.tab_type.is_terminal() && tab.panes().count() == 1);
        if closes_whole_tab {
            let index = self.tab_manager.active_idx;
            let programs = self.tab_foreground_programs(index);
            if !programs.is_empty() {
                self.request_close_tab_with_programs(index, programs);
                return;
            }
        }
        if let Some(pane_id) = self
            .tab_manager
            .active()
            .filter(|tab| tab.tab_type.is_terminal())
            .map(|tab| tab.active_pane_id().to_string())
        {
            let _ = self.recordings.stop(&pane_id);
            let _ = self.terminal_logs.stop(&pane_id);
            self.remove_zmodem_pane(&pane_id);
        }
        match self.tab_manager.close_active_pane() {
            tab_manager::CloseActivePaneResult::NotTerminal => {
                self.terminal_notice = Some("当前标签不是可关闭的终端面板".into());
            }
            tab_manager::CloseActivePaneResult::CloseTab => {
                self.close_tab(self.tab_manager.active_idx);
            }
            tab_manager::CloseActivePaneResult::Closed { pane_id, .. } => {
                self.end_api_pane_stream(&pane_id);
                self.remove_sftp_pane(&pane_id);
                self.left_mouse_pane_id = None;
                self.clear_selection();
                self.refresh_pane_layout();
            }
        }
    }

    /// 收集标签页内所有前台子程序名（去重）。
    fn tab_foreground_programs(&self, index: usize) -> Vec<String> {
        let Some(tab) = self.tab_manager.tabs.get(index) else {
            return Vec::new();
        };
        if !tab.tab_type.is_terminal() {
            return Vec::new();
        }
        let mut programs: Vec<String> = Vec::new();
        for pane in tab.panes() {
            let terminal = pane
                .terminal
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(name) = terminal.foreground_program_name() {
                if !programs.contains(&name) {
                    programs.push(name);
                }
            }
        }
        programs
    }

    /// 用户主动关闭单个标签页；有前台程序时先弹确认框。
    pub(super) fn request_close_tab(&mut self, index: usize) {
        let programs = self.tab_foreground_programs(index);
        self.request_close_tab_with_programs(index, programs);
    }

    /// 使用调用方已探测到的前台程序，避免同一帧内重复加锁读取 `/proc`。
    fn request_close_tab_with_programs(&mut self, index: usize, programs: Vec<String>) {
        let Some(tab) = self.tab_manager.tabs.get(index) else {
            return;
        };
        let tab_id = tab.id.clone();
        let label = tab.label.clone();
        if programs.is_empty() {
            self.close_tab(index);
            return;
        }
        let separator = if crate::i18n::is_english() {
            ", "
        } else {
            "、"
        };
        let message = crate::i18n::tr(
            "标签页「{label}」中仍有程序正在运行：{programs}。关闭后会终止这些程序。",
        )
        .replace("{programs}", &programs.join(separator))
        .replace("{label}", &label);
        self.close_tab_confirmation = Some(CloseTabConfirmation {
            pending: PendingTabClose::Tab(tab_id),
            message,
        });
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// 用户主动“关闭其他”标签页；有前台程序时先弹确认框。
    pub(super) fn request_close_other_tabs(&mut self, keep_index: usize) {
        let Some(keep) = self.tab_manager.tabs.get(keep_index) else {
            return;
        };
        let keep_id = keep.id.clone();
        let english = crate::i18n::is_english();
        let program_separator = if english { ", " } else { "、" };
        let busy: Vec<String> = self
            .tab_manager
            .tabs
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != keep_index)
            .filter_map(|(index, tab)| {
                let programs = self.tab_foreground_programs(index);
                if programs.is_empty() {
                    return None;
                }
                let programs = programs.join(program_separator);
                Some(if english {
                    format!("{} ({programs})", tab.label)
                } else {
                    format!("{}（{programs}）", tab.label)
                })
            })
            .collect();
        if busy.is_empty() {
            self.close_other_tabs(keep_index);
            return;
        }
        let tab_separator = if english { "; " } else { "；" };
        let message =
            crate::i18n::tr("以下标签页中仍有程序正在运行：{tabs}。关闭后会终止这些程序。")
                .replace("{tabs}", &busy.join(tab_separator));
        self.close_tab_confirmation = Some(CloseTabConfirmation {
            pending: PendingTabClose::OtherTabs(keep_id),
            message,
        });
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// 确认关闭（对话框“仍然关闭”）。
    pub(super) fn confirm_pending_tab_close(&mut self) {
        let Some(pending) = self.close_tab_confirmation.take() else {
            return;
        };
        match pending.pending {
            PendingTabClose::Tab(tab_id) => {
                if let Some(index) = self
                    .tab_manager
                    .tabs
                    .iter()
                    .position(|tab| tab.id == tab_id)
                {
                    self.close_tab(index);
                }
            }
            PendingTabClose::OtherTabs(keep_id) => {
                if let Some(index) = self
                    .tab_manager
                    .tabs
                    .iter()
                    .position(|tab| tab.id == keep_id)
                {
                    self.close_other_tabs(index);
                }
            }
        }
        // 目标标签已不存在时也要重绘一帧，让模态及时消失。
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// 取消关闭。
    pub(super) fn cancel_pending_tab_close(&mut self) {
        if self.close_tab_confirmation.take().is_some() {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    pub(super) fn close_tab(&mut self, index: usize) {
        cancel_pending_fill_for_tab(&mut self.tab_manager, index);
        if self.tab_manager.tabs.get(index).is_none() {
            return;
        }
        let closing_settings = matches!(self.tab_manager.tabs[index].tab_type, TabType::Settings);
        let closed_tab_id = self.tab_manager.tabs[index].id.clone();
        let closed_pane_ids = self.tab_manager.tabs[index]
            .panes()
            .map(|pane| pane.id().to_string())
            .collect::<Vec<_>>();
        for pane_id in closed_pane_ids {
            let _ = self.recordings.stop(&pane_id);
            let _ = self.terminal_logs.stop(&pane_id);
        }
        self.recording_playbacks.remove(&closed_tab_id);
        self.end_api_tab_streams(&closed_tab_id);
        self.remove_zmodem_tab(&closed_tab_id);
        if index == self.tab_manager.active_idx {
            self.prepare_for_active_tab_change();
        }
        self.process_managers.remove(&closed_tab_id);
        self.network_details.remove(&closed_tab_id);
        let actions = close_tab_scoped_resources_and_plan(
            &mut self.tab_manager,
            &mut self.file_browsers,
            &mut self.sftp_workers,
            &self.remote_monitor_params,
            index,
        )
        .expect("标签索引已在同一同步调用中验证");
        if self.tab_manager.is_empty() {
            self.new_local_tab();
        }
        if closing_settings {
            self.settings_panel.close();
        }
        self.apply_remote_monitor_actions(actions);
    }

    pub(super) fn close_other_tabs(&mut self, keep_index: usize) {
        let Some(keep_id) = self
            .tab_manager
            .tabs
            .get(keep_index)
            .map(|tab| tab.id.clone())
        else {
            return;
        };
        let keeping_settings = self
            .tab_manager
            .tabs
            .get(keep_index)
            .is_some_and(|tab| matches!(tab.tab_type, TabType::Settings));
        assert_tab_scoped_resource_invariant(&self.file_browsers, &self.sftp_workers);
        let removed_ids: Vec<String> = self
            .tab_manager
            .tabs
            .iter()
            .filter(|tab| tab.id != keep_id)
            .map(|tab| tab.id.clone())
            .collect();
        for tab_id in &removed_ids {
            self.end_api_tab_streams(tab_id);
            self.remove_zmodem_tab(tab_id);
            self.recording_playbacks.remove(tab_id);
        }
        for tab in self.tab_manager.tabs.iter().filter(|tab| tab.id != keep_id) {
            for pane in tab.panes() {
                let _ = self.recordings.stop(pane.id());
                let _ = self.terminal_logs.stop(pane.id());
            }
        }
        for tab in self
            .tab_manager
            .tabs
            .iter_mut()
            .filter(|tab| tab.id != keep_id)
        {
            tab.completion.cancel_pending_fill();
        }
        let removed_terminals = self
            .tab_manager
            .tabs
            .iter()
            .filter(|tab| tab.id != keep_id && tab.tab_type.is_terminal())
            .map(|tab| tab.terminal.clone())
            .collect::<Vec<_>>();
        if keep_index != self.tab_manager.active_idx {
            self.prepare_for_active_tab_change();
        }
        for terminal in removed_terminals {
            terminal.lock().unwrap().shutdown();
        }
        self.tab_manager.close_others(keep_index);
        if !keeping_settings {
            self.settings_panel.close();
        }
        self.process_managers.retain(|tab_id, _| tab_id == &keep_id);
        self.network_details.retain(|tab_id, _| tab_id == &keep_id);
        for tab_id in removed_ids {
            self.remove_sftp_tab(&tab_id);
        }
        assert_tab_scoped_resource_invariant(&self.file_browsers, &self.sftp_workers);
        self.reconcile_remote_monitors();
    }
}

impl App {
    /// 传输侧已结束（本地 shell 退出 / SSH、串口断开）：标记面板状态并释放附属资源。
    /// 返回是否真的更新了状态（调用方据此补一帧）。
    pub(super) fn apply_session_exited(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        session: &CompletionSessionKey,
        reason: Option<String>,
    ) -> bool {
        let Some(index) = self.tab_manager.find_by_id(tab_id) else {
            return false;
        };
        // 旧会话（重连/重启后）或重复通知一律丢弃：读线程结束时间可能晚于状态切换。
        let (is_local, is_ssh, is_current) = {
            let tab = &self.tab_manager.tabs[index];
            let Some(pane) = tab.pane(pane_id) else {
                return false;
            };
            (
                matches!(tab.tab_type, TabType::Local { .. }),
                matches!(tab.tab_type, TabType::Ssh { .. }),
                // 只有“曾经建立、正在运行”的会话才可能结束：重连/重启流程会先换
                // 会话再停旧读线程，若再加上状态约束，旧线程迟到的通知一律被丢弃。
                pane.completion.session() == session
                    && matches!(pane.status, PaneStatus::Connected),
            )
        };
        if !is_current {
            return false;
        }
        let Some(pane) = self.tab_manager.tabs[index].pane_mut(pane_id) else {
            return false;
        };
        // 本地 shell 退出时底层是 EIO 之类的读取错误，对用户没有意义，不当作提示展示。
        pane.status = PaneStatus::Exited(if is_local {
            String::new()
        } else {
            reason.unwrap_or_default()
        });
        pane.ssh_connected = false;
        // 该面板的 ZMODEM 控制槽与 API 输出流都已失效。
        self.end_api_pane_stream(pane_id);
        self.remove_zmodem_pane(pane_id);
        if is_ssh {
            self.remove_sftp_pane(pane_id);
        }
        self.invalidate_completion_popup_snapshot();
        // 分屏中的子面板结束（例如在里面 exit）：直接关掉这个子面板，和常见终端一致；
        // 只有标签页最后一个面板结束才保留“会话结束”卡片，让用户选择重新打开或关闭。
        if self.tab_manager.tabs[index].panes().len() > 1 {
            self.close_ended_pane(tab_id, pane_id);
        }
        true
    }

    /// 面板进程结束后直接关闭该面板，并清理录制/日志/输入法/鼠标手势相关状态。
    fn close_ended_pane(&mut self, tab_id: &str, pane_id: &str) {
        let _ = self.recordings.stop(pane_id);
        let _ = self.terminal_logs.stop(pane_id);
        self.remove_zmodem_pane(pane_id);
        self.remove_sftp_pane(pane_id);
        self.clear_terminal_ime_composition();
        self.cancel_left_mouse_gesture();
        if let tab_manager::CloseActivePaneResult::Closed { .. } =
            self.tab_manager.close_pane(tab_id, pane_id)
        {
            self.refresh_pane_layout();
            self.invalidate_completion_popup_snapshot();
        }
    }

    /// 对已结束/失败的面板执行“重新打开 / 重连”。Enter 与弹窗主按钮都走这里。
    /// 只是“发起”恢复动作：真正的成功/失败由后续状态或事件体现。
    pub(super) fn restart_ended_tab(&mut self, index: usize) {
        let Some(tab) = self.tab_manager.tabs.get(index) else {
            return;
        };
        if !matches!(tab.status, PaneStatus::Exited(_) | PaneStatus::Failed(_)) {
            return;
        }
        match &tab.tab_type {
            TabType::Local { .. } => self.restart_local_terminal(index),
            TabType::Ssh { .. } => self.reconnect_ssh_tab(index),
            TabType::Serial { .. } => self.reconnect_serial_tab(index),
            _ => {}
        }
    }

    /// 本地 shell 退出的面板：原地启动一个新 shell，并重新挂上读线程。
    /// 复用同一个 TerminalState（屏幕内容由 spawn 清空），外部持有的 Arc 不会失效。
    pub(super) fn restart_local_terminal(&mut self, index: usize) {
        let Some(tab) = self.tab_manager.tabs.get(index) else {
            return;
        };
        let TabType::Local { shell_path } = &tab.tab_type else {
            return;
        };
        let shell = shell_path.clone();
        let tab_id = tab.id.clone();
        let pane_id = tab.active_pane_id().to_string();
        let Some(pane) = tab.pane(&pane_id) else {
            return;
        };
        if !matches!(pane.status, PaneStatus::Exited(_) | PaneStatus::Failed(_)) {
            return;
        }
        let session = pane.completion.session().successor();
        let history_path = pane.completion.history_path().map(str::to_owned);
        let terminal = pane.terminal.clone();
        let (cols, rows) = self.grid_size_for_tab_pane(&tab_id, &pane_id);

        self.end_api_pane_stream(&pane_id);
        self.remove_zmodem_pane(&pane_id);

        let spawn = terminal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .try_spawn_shell_with_path(&shell, cols, rows, session.clone());
        let started = {
            let Some(pane) = self.tab_manager.tabs[index].pane_mut(&pane_id) else {
                // 面板在启动期间消失：把刚启动的 shell 收掉，避免悬挂。
                terminal
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .shutdown();
                return;
            };
            match spawn {
                Ok(()) => {
                    // 新会话让旧读线程残留的事件全部失效；补全历史路径保留。
                    pane.completion.reset_session(session.clone());
                    if let Some(path) = history_path {
                        pane.completion.set_history_path(path);
                    }
                    pane.status = PaneStatus::Connected;
                    pane.ssh_connected = false;
                    pane.dynamic_label = None;
                    true
                }
                Err(error) => {
                    // 保持 Exited（而不是 Failed），提示卡片与 Enter 重试入口才不会消失。
                    pane.status = PaneStatus::Exited(
                        crate::i18n::tr("重新打开终端失败：{error}").replace("{error}", &error),
                    );
                    false
                }
            }
        };
        self.invalidate_completion_popup_snapshot();
        if started {
            self.tab_manager.tabs[index].sync_label_from_active_pane();
            self.start_read_loop(tab_id, pane_id, session, terminal);
        }
    }

    /// 当前活动标签的面板是否可以“重新打开/重连”（用于拦截 Enter/键盘输入）。
    /// 已结束（Exited）与打开失败（Failed）都允许；其余状态照常写终端。
    pub(super) fn active_tab_can_restart(&self) -> bool {
        self.tab_manager
            .active()
            .is_some_and(|tab| matches!(tab.status, PaneStatus::Exited(_) | PaneStatus::Failed(_)))
    }

    /// 终端通过 OSC 0/2 设置了标题（Claude 等 agent 用它标注当前任务）：
    /// 按子屏缓存最新标题；只有当该子屏仍是活动子屏时才立刻同步到标签栏并触发重绘，
    /// 后台子屏切回焦点时再同步，既避免后台抢标题又能随时反映焦点子屏状态。
    pub(super) fn apply_terminal_title(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        session: &CompletionSessionKey,
        title: &str,
    ) -> bool {
        /// 与 terminal-title 脚本的 80 字符上限一致，避免超长标题撑坏标签栏。
        const MAX_TITLE_CHARS: usize = 80;
        let Some(index) = self.tab_manager.find_by_id(tab_id) else {
            return false;
        };
        let cleaned: String = title
            .chars()
            .filter(|ch| !ch.is_control())
            .take(MAX_TITLE_CHARS)
            .collect();
        let cleaned = cleaned.trim();
        if cleaned.is_empty() {
            return false;
        }
        let tab = &mut self.tab_manager.tabs[index];
        let Some(pane) = tab.pane_mut(pane_id) else {
            return false;
        };
        if pane.completion.session() != session {
            return false;
        }
        if pane.dynamic_label.as_deref() != Some(cleaned) {
            pane.dynamic_label = Some(cleaned.to_string());
        }
        if tab.active_pane_id() != pane_id {
            return false;
        }
        // SSH 标签保留连接名，标题只替换名称后面的动态部分（与 cwd 按到达顺序互相覆盖）。
        if !tab.sync_label_from_active_pane() {
            return false;
        }
        self.invalidate_completion_popup_snapshot();
        true
    }

    /// Bash 集成在每次提示符前上报工作目录：SSH 标签在连接名后跟随焦点子屏的远端当前目录，
    /// 例如 `生产机 · ~/16t`。后台子屏同样缓存最新目录，切回焦点时立即同步到标签栏；
    /// 非 SSH 标签（本地、串口等）保持原有命名。
    pub(super) fn apply_terminal_cwd(
        &mut self,
        tab_id: &str,
        pane_id: &str,
        session: &CompletionSessionKey,
        cwd: &str,
    ) -> bool {
        /// 与标题一致的长度上限，避免超长路径撑坏标签栏。
        const MAX_CWD_CHARS: usize = 80;
        let Some(index) = self.tab_manager.find_by_id(tab_id) else {
            return false;
        };
        if !matches!(self.tab_manager.tabs[index].tab_type, TabType::Ssh { .. }) {
            return false;
        }
        let cleaned: String = cwd.chars().filter(|ch| !ch.is_control()).collect();
        let cleaned = cleaned.trim();
        if cleaned.is_empty() {
            return false;
        }
        let detail = fit_cwd_label(cleaned, MAX_CWD_CHARS);
        let tab = &mut self.tab_manager.tabs[index];
        let Some(pane) = tab.pane_mut(pane_id) else {
            return false;
        };
        if pane.completion.session() != session {
            return false;
        }
        if pane.dynamic_label.as_deref() != Some(detail.as_str()) {
            pane.dynamic_label = Some(detail);
        }
        if tab.active_pane_id() != pane_id {
            return false;
        }
        if !tab.sync_label_from_active_pane() {
            return false;
        }
        self.invalidate_completion_popup_snapshot();
        true
    }
}

/// 标签名最多保留末尾 3 级目录，更早的部分用省略号代替：
/// `~/16t/code/aosp15/build/bazel` → `…/aosp15/build/bazel`。
/// 避免长路径被标签宽度截断后只剩开头，看不到当前目录。
fn fit_cwd_label(path: &str, max_chars: usize) -> String {
    const KEEP_LEVELS: usize = 3;
    let (prefix, rest) = if path == "~" || path == "~/" {
        return "~/".to_owned();
    } else if let Some(rest) = path.strip_prefix("~/") {
        ("~/", rest)
    } else if let Some(rest) = path.strip_prefix('/') {
        ("/", rest)
    } else {
        return truncate_label_tail(path, max_chars);
    };
    let components: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    if components.is_empty() {
        return prefix.to_owned();
    }
    let label = if components.len() <= KEEP_LEVELS {
        format!("{prefix}{}", components.join("/"))
    } else {
        let tail = components[components.len() - KEEP_LEVELS..].join("/");
        format!("…/{tail}")
    };
    truncate_label_tail(&label, max_chars)
}

/// 极端长的单级目录名兜底：保留末尾字符并加省略号。
fn truncate_label_tail(path: &str, max_chars: usize) -> String {
    let count = path.chars().count();
    if count <= max_chars {
        return path.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let tail: String = path.chars().skip(count - keep).collect();
    format!("…{tail}")
}
