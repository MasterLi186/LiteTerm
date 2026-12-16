use super::*;
use alacritty_terminal::term::TermMode;

impl App {
    /// 切换 macOS 原生全屏（独立 Space）。窗口无边框、没有系统绿色按钮，
    /// winit 的 Borderless 全屏会临时补上标题栏样式再调用 toggleFullScreen。
    #[cfg(target_os = "macos")]
    pub(super) fn toggle_fullscreen(&mut self) {
        if let Some(window) = &self.window {
            let next = if window.fullscreen().is_some() {
                None
            } else {
                Some(winit::window::Fullscreen::Borderless(None))
            };
            window.set_fullscreen(next);
        }
    }

    pub(super) fn window_resize_direction_at(
        &self,
        position: (f64, f64),
    ) -> Option<winit::window::ResizeDirection> {
        let window = self.window.as_ref()?;
        // 带系统装饰的窗口（macOS）由系统处理边缘缩放。
        if window.is_decorated() || window.is_maximized() || window.fullscreen().is_some() {
            return None;
        }
        let size = window.inner_size();
        window_resize_direction(
            position,
            (size.width, size.height),
            window_resize_border_physical(window.scale_factor()),
        )
    }

    fn start_window_resize(&mut self, direction: winit::window::ResizeDirection) -> bool {
        let Some(window) = self.window.clone() else {
            return false;
        };
        if window.is_maximized() || window.fullscreen().is_some() {
            return false;
        }
        window.set_cursor(CursorIcon::from(direction));

        match window.drag_resize_window(direction) {
            Ok(()) => {
                self.window_resize_interaction = Some(WindowResizeInteraction::System);
                true
            }
            Err(error) => {
                // macOS currently reports NotSupported for winit's native
                // resize drag on borderless windows. Keep the same edge UX by
                // falling back to a pointer-driven resize there (and on any
                // backend that cannot provide a system grab).
                log::debug!("原生窗口缩放不可用，使用手动缩放: {error}");
                let Ok(outer_position) = window.outer_position() else {
                    log::debug!("无法读取窗口外部位置，取消窗口缩放");
                    return false;
                };
                let inner_size = window.inner_size();
                let drag = WindowResizeDrag {
                    direction,
                    start_cursor: self.mouse_position,
                    start_outer_position: (outer_position.x, outer_position.y),
                    start_inner_size: (inner_size.width, inner_size.height),
                    min_inner_size: min_window_inner_size_physical(window.scale_factor()),
                };
                self.window_resize_interaction = Some(WindowResizeInteraction::Manual(drag));
                true
            }
        }
    }

    fn update_manual_window_resize(&mut self, cursor: (f64, f64)) {
        self.mouse_position = cursor;
        let Some(WindowResizeInteraction::Manual(drag)) = self.window_resize_interaction else {
            return;
        };
        let Some(window) = self.window.clone() else {
            return;
        };
        let (outer_position, inner_size) = drag.geometry_for_cursor(cursor);
        if matches!(
            drag.direction,
            winit::window::ResizeDirection::West
                | winit::window::ResizeDirection::NorthWest
                | winit::window::ResizeDirection::SouthWest
                | winit::window::ResizeDirection::North
                | winit::window::ResizeDirection::NorthEast
        ) {
            window.set_outer_position(winit::dpi::PhysicalPosition::new(
                outer_position.0,
                outer_position.1,
            ));
        }
        let _ =
            window.request_inner_size(winit::dpi::PhysicalSize::new(inner_size.0, inner_size.1));
        window.request_redraw();
    }

    pub(super) fn handle_window_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        // X11：winit 的 XIM 重连回调只能由 XFilterEvent 派发，而它只对按键事件调用；
        // 在用户按键时补一次派发，让崩溃重启后的系统输入法能被自动重新接上。
        if let WindowEvent::KeyboardInput {
            event: key_event, ..
        } = &event
        {
            if key_event.state == ElementState::Pressed {
                if let Some(window) = &self.window {
                    x11_ime_reattach::dispatch_pending(window);
                }
            }
        }
        match &event {
            WindowEvent::HoveredFile(_) => {
                let changed = if let Some(target) = self.active_drag_upload_target() {
                    self.drag_upload.hover(target)
                } else {
                    self.drag_upload.cancel_hover()
                };
                if changed {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
                return;
            }
            WindowEvent::HoveredFileCancelled => {
                if self.drag_upload.cancel_hover() {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
                return;
            }
            WindowEvent::DroppedFile(path) => {
                if let Some(target) = self.drag_upload.drop_target().cloned() {
                    if self.drag_upload.push_drop(target, path.clone())
                        == drag_upload::PushDropOutcome::RejectedDifferentTarget
                    {
                        self.terminal_notice =
                            Some("一次拖拽只能上传到同一个 SSH 终端，请重新拖入文件".into());
                    }
                } else {
                    self.drag_upload.cancel_hover();
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                return;
            }
            _ => {}
        }
        let keyboard_route = if let WindowEvent::KeyboardInput {
            event,
            is_synthetic,
            ..
        } = &event
        {
            Some(keyboard_input_route(event.state, *is_synthetic))
        } else {
            None
        };
        if keyboard_route == Some(KeyboardInputRoute::Drop) {
            return;
        }
        if let (
            Some(keyboard_route),
            WindowEvent::KeyboardInput {
                event: key_event, ..
            },
        ) = (keyboard_route, &event)
        {
            if selector_keyboard_input_scheduling(
                self.new_tab_selector.is_open(),
                keyboard_route,
                &key_event.logical_key,
            )
            .or_else(|| {
                rename_keyboard_input_scheduling(
                    self.tab_rename_dialog.is_open(),
                    keyboard_route,
                    &key_event.logical_key,
                )
            })
            .is_some()
            {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
        }

        let settings_panel_visible = self.is_settings_tab_active();
        let has_blocking_dialog = self.has_blocking_dialog();
        let has_dialog = terminal_input_blocked(settings_panel_visible, has_blocking_dialog)
            || completion_blocking_egui_overlay_visible(&self.egui_ctx);
        if has_dialog {
            self.invalidate_completion_popup_snapshot();
            self.pending_terminal_link = None;
        }
        let ime_owner = resolve_ime_input_owner(
            settings_panel_visible,
            has_blocking_dialog,
            completion_blocking_egui_overlay_visible(&self.egui_ctx),
            self.search_field_owns_focus,
            self.egui_ctx.wants_keyboard_input(),
        );
        self.sync_ime_owner(ime_owner);
        let ime_input_kind = match &event {
            WindowEvent::KeyboardInput { .. } => ImeOwnedInputKind::Keyboard,
            WindowEvent::ModifiersChanged(_) => ImeOwnedInputKind::ModifiersChanged,
            WindowEvent::Ime(_) => ImeOwnedInputKind::Ime,
            _ => ImeOwnedInputKind::Other,
        };
        if terminal_preedit_blocks_input(ime_owner, self.ime.has_active_preedit(), ime_input_kind) {
            return;
        }

        // 注意：搜索快捷键只走下方可配置的 ShortcutSettings::Search 匹配，
        // 不再硬编码拦截 Ctrl/Cmd+F —— vim 等程序里 Ctrl+F 是翻页，必须放行。

        match &event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(direction) = self.window_resize_direction_at(self.mouse_position) {
                    self.pending_window_drag_origin = None;
                    if self.start_window_resize(direction) {
                        return;
                    }
                }
                let logical_position =
                    physical_to_egui_position(self.mouse_position, self.pixels_per_point());
                // 侧边栏顶部为 macOS 红黄绿按钮留出的空白条同样作为标题栏拖动区域。
                let in_sidebar_titlebar = self.sidebar.visible
                    && self.sidebar.top_inset > 0.0
                    && logical_position.y < self.sidebar.top_inset
                    && logical_position.x < self.sidebar_width - 4.0;
                // 仅被真正模态弹窗遮挡时禁止拖窗；设置页作为普通标签页仍允许拖动标题栏。
                self.pending_window_drag_origin = (!has_blocking_dialog
                    && (in_sidebar_titlebar
                        || self.tab_drag_state.title_drag_contains(logical_position)))
                .then_some(self.mouse_position);
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if self.window_resize_interaction.take().is_some() {
                    self.pending_window_drag_origin = None;
                    return;
                }
                self.pending_window_drag_origin = None;
            }
            WindowEvent::CursorMoved { position, .. }
                if self.window_resize_interaction.is_some() =>
            {
                let current = (position.x, position.y);
                match self.window_resize_interaction {
                    Some(WindowResizeInteraction::Manual(_)) => {
                        self.update_manual_window_resize(current);
                    }
                    Some(WindowResizeInteraction::System) => {
                        self.mouse_position = current;
                    }
                    None => {}
                }
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let current = (position.x, position.y);
                // 必须在 egui 消费事件提前返回之前同步最新鼠标位置，否则指针移入标签栏/
                // 侧边栏/窗口边缘时 mouse_position 会停留在旧坐标（或初始 0,0），导致点击
                // 标题栏空白区无法命中 title_drag_rect（或误触发左上角边缘缩放）而无法拖窗。
                self.mouse_position = current;
                if self
                    .pending_window_drag_origin
                    .is_some_and(|origin| window_drag_threshold_reached(origin, current, 3.0))
                {
                    self.pending_window_drag_origin = None;
                    if let Some(window) = &self.window {
                        match window.drag_window() {
                            Ok(()) => return,
                            Err(error) => log::warn!("启动窗口拖拽失败: {error}"),
                        }
                    }
                }
            }
            WindowEvent::Focused(false) => {
                self.pending_window_drag_origin = None;
                self.window_resize_interaction = None;
            }
            _ => {}
        }
        if keyboard_route == Some(KeyboardInputRoute::App) {
            if let WindowEvent::KeyboardInput { event, .. } = &event {
                let completion_surface_safe = self
                    .tab_manager
                    .active()
                    .filter(|tab| tab.tab_type.is_terminal())
                    .and_then(|tab| tab.terminal.lock().ok())
                    .is_some_and(|terminal| terminal.completion_surface_safe());
                if !completion_surface_safe {
                    self.invalidate_completion_popup_snapshot();
                }
                let popup_snapshot = completion_surface_safe
                    .then(|| {
                        current_completion_popup_snapshot(
                            &self.tab_manager,
                            &self.completion_popup_snapshot,
                        )
                        .cloned()
                    })
                    .flatten();
                let live_completion_popup = completion_surface_safe
                    && self
                        .tab_manager
                        .active()
                        .filter(|tab| tab.tab_type.is_terminal())
                        .is_some_and(|tab| tab.completion.is_popup_visible());
                let fill_pending = self
                    .tab_manager
                    .active()
                    .is_some_and(|tab| tab.completion.fill_pending());
                let action = completion_key_action(
                    &event.logical_key,
                    self.modifiers.state(),
                    popup_snapshot.is_some() || live_completion_popup,
                    fill_pending,
                    self.egui_ctx.wants_keyboard_input(),
                    has_dialog,
                    self.search_field_owns_focus,
                );
                match action {
                    CompletionKeyAction::Previous | CompletionKeyAction::Next => {
                        self.invalidate_completion_popup_snapshot();
                        if let Some(tab) =
                            self.tab_manager.tabs.get_mut(self.tab_manager.active_idx)
                        {
                            let delta = if action == CompletionKeyAction::Previous {
                                -1
                            } else {
                                1
                            };
                            tab.completion.move_selection(delta);
                        }
                        self.do_render();
                        return;
                    }
                    CompletionKeyAction::Dismiss => {
                        self.invalidate_completion_popup_snapshot();
                        if let Some(tab) =
                            self.tab_manager.tabs.get_mut(self.tab_manager.active_idx)
                        {
                            tab.completion.dismiss();
                        }
                        self.do_render();
                        return;
                    }
                    CompletionKeyAction::Accept => {
                        self.invalidate_completion_popup_snapshot();
                        let selection = popup_snapshot
                            .as_ref()
                            .and_then(completion_snapshot_selection)
                            .or_else(|| {
                                self.tab_manager.active().and_then(|tab| {
                                    if !tab.tab_type.is_terminal() {
                                        return None;
                                    }
                                    tab.completion.selected_candidate().map(|candidate| {
                                        (
                                            tab.id.clone(),
                                            tab.active_pane_id().to_string(),
                                            candidate.to_owned(),
                                        )
                                    })
                                })
                            });
                        if let Some((tab_id, pane_id, candidate)) = selection {
                            if let Err(error) =
                                self.stage_completion_fill(&tab_id, &pane_id, &candidate)
                            {
                                log::warn!("Bash 补全填充暂存失败: {error}");
                            }
                        }
                        self.do_render();
                        return;
                    }
                    CompletionKeyAction::PassThrough => {}
                }
            }
        }

        let active_left_release = matches!(
            &event,
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            }
        ) && self.left_mouse_gesture.is_some();

        // Tab 键不传给 egui（egui 用 Tab 切焦点会收起侧边栏）
        // 只拦截 Pressed 的 Tab，Released 不处理
        let is_tab_key_event = keyboard_route == Some(KeyboardInputRoute::App)
            && matches!(
                &event,
                WindowEvent::KeyboardInput { event, .. }
                    if is_tab_key(&event.logical_key)
            );

        let mut egui_consumed = false;

        // Tab 键在没有弹窗时跳过 egui，直接给终端
        if is_tab_key_event && !has_dialog {
            // 不传给 egui，直接走下面的 KeyboardInput 处理
        } else {
            // Pass events to egui first
            if let Some(egui_state) = &mut self.egui_state {
                if let Some(window) = &self.window {
                    let response = egui_state.on_window_event(window, &event);
                    if response.consumed {
                        egui_consumed = true;
                        match consumed_event_frame_scheduling(
                            matches!(
                                event,
                                WindowEvent::MouseInput {
                                    button: MouseButton::Right,
                                    ..
                                }
                            ),
                            matches!(event, WindowEvent::MouseWheel { .. }),
                            matches!(event, WindowEvent::CursorMoved { .. }),
                        ) {
                            InputFrameScheduling::RenderNow => self.do_render(),
                            InputFrameScheduling::RequestRedraw => window.request_redraw(),
                        }
                        self.check_ssh_connect();
                        // 滚轮/指针与键盘事件即使 egui 消费了也可能继续传给终端
                        // MouseWheel/MouseInput 经 should_pass_pointer_to_terminal 门控 modal
                        // 键盘经 should_pass_keyboard_to_terminal 判定
                        let in_terminal =
                            self.is_in_terminal(self.mouse_position.0, self.mouse_position.1);
                        // 拖拽选区期间滚轮要能继续扩展选区，即使指针已移出终端区域。
                        let selection_wheel_active = self.local_selection_pane_id().is_some();
                        // 检查 egui 是否有文本框获焦（命令输入栏/弹窗输入框）
                        let egui_wants_keyboard = self.egui_ctx.wants_keyboard_input();
                        let pass_through = if matches!(event, WindowEvent::MouseWheel { .. }) {
                            should_pass_pointer_to_terminal(
                                settings_panel_visible,
                                has_blocking_dialog,
                                in_terminal || selection_wheel_active,
                            )
                        } else if matches!(event, WindowEvent::MouseInput { .. }) {
                            // helper 门控 modal（in_terminal=true 仅取 modal 语义）；
                            // consumed 普通点击不二次投递，仅 active left release 可穿透收尾
                            should_pass_pointer_to_terminal(
                                settings_panel_visible,
                                has_blocking_dialog,
                                true,
                            ) && should_pass_consumed_mouse_input(in_terminal, active_left_release)
                        } else if matches!(event, WindowEvent::KeyboardInput { .. }) {
                            should_pass_keyboard_to_terminal(
                                settings_panel_visible,
                                has_blocking_dialog,
                                egui_wants_keyboard,
                                self.search_field_owns_focus,
                            )
                        } else if matches!(event, WindowEvent::Ime(_)) {
                            // Always continue to our IME state machine after egui saw
                            // the event (TextEdits still receive IME; no double-feed).
                            true
                        } else if matches!(event, WindowEvent::ScaleFactorChanged { .. }) {
                            // egui updates its scale first; App still must resize all
                            // pane grids even when the platform emits no Resized event.
                            true
                        } else {
                            false
                        };
                        if !pass_through {
                            if matches!(event, WindowEvent::CursorMoved { .. }) {
                                if let Some(direction) =
                                    self.window_resize_direction_at(self.mouse_position)
                                {
                                    if let Some(window) = &self.window {
                                        window.set_cursor(CursorIcon::from(direction));
                                    }
                                }
                            }
                            // modal 阻断 MouseInput 时取消手势，避免 stale left_mouse_gesture
                            if matches!(event, WindowEvent::MouseInput { .. })
                                && terminal_input_blocked(
                                    settings_panel_visible,
                                    has_blocking_dialog,
                                )
                            {
                                self.cancel_left_mouse_gesture();
                            }
                            return;
                        }
                    }
                }
            }
        } // end else (Tab key bypass)

        match event {
            WindowEvent::CloseRequested => {
                self.save_workspace_session();
                self.save_window_state();
                if let Some(mut server) = self.api_server.take() {
                    server.stop();
                }
                self.shutdown_all_zmodem();
                for tab in &self.tab_manager.tabs {
                    if tab.tab_type.is_terminal() {
                        for pane in tab.panes() {
                            pane.terminal
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .shutdown();
                        }
                    }
                }
                for worker in self.sftp_workers.values() {
                    let _ = worker.send(sftp::SftpCommand::Shutdown);
                }
                self.shutdown_remote_monitors();
                self.tunnel_registry.close_all();
                event_loop.exit();
            }

            WindowEvent::Resized(size) => {
                let minimized = self
                    .window
                    .as_ref()
                    .is_some_and(|window| window.is_minimized() == Some(true))
                    || size.width == 0
                    || size.height == 0;
                if minimized {
                    self.window_minimized = true;
                    self.pending_terminal_redraw = None;
                    self.sync_background_activity();
                    return;
                }
                let was_minimized = self.window_minimized;
                self.window_minimized = false;
                debug_assert_eq!(
                    plan_window_geometry_update(WindowGeometryEventKind::Resized),
                    WindowGeometryUpdatePlan::ResizeSurfaceAndSyncAndRender,
                );
                // 只有正常状态下的尺寸才作为下次启动的默认窗口大小；最大化/全屏时
                // 的尺寸不能覆盖它。
                let keep_normal_size = !self
                    .window
                    .as_ref()
                    .is_some_and(|window| window.is_maximized() || window.fullscreen().is_some());
                if keep_normal_size {
                    self.remember_normal_window_size(size);
                }
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size.width, size.height);
                }
                if !was_minimized && !self.remote_resize_overrides.is_empty() {
                    self.release_all_remote_resizes();
                }
                self.sync_terminal_size();
                if was_minimized {
                    self.force_terminal_render = true;
                }
                self.sync_background_activity();
                self.do_render();
            }

            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                debug_assert_eq!(
                    plan_window_geometry_update(WindowGeometryEventKind::ScaleFactorChanged),
                    WindowGeometryUpdatePlan::SyncAndRender,
                );
                // egui_winit::State::on_window_event 已把新缩放比写入 native_pixels_per_point。
                // 这里不能再调 set_pixels_per_point：egui 会按上一帧的 native 值把差额记成
                // zoom_factor（Wayland 建窗时缩放比先是 1.0，随后变为 2.0），界面就成了 4 倍。
                if let (Some(renderer), Some(gpu)) = (self.renderer.as_mut(), self.gpu.as_ref()) {
                    renderer.set_font(
                        gpu,
                        &self.settings.terminal.font,
                        crate::font_support::terminal_font_physical_size(
                            self.settings.terminal.font_size,
                            scale_factor,
                        ),
                    );
                }
                if let (Some(window), Some(gpu)) = (&self.window, &mut self.gpu) {
                    let size = window.inner_size();
                    gpu.resize(size.width, size.height);
                }
                self.sync_terminal_size();
                self.do_render();
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }

            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = mods;
                if !terminal_input_blocked(settings_panel_visible, has_blocking_dialog)
                    && self.dragged_split.is_none()
                    && self.left_mouse_gesture.is_none()
                {
                    if let Some(pane_id) =
                        self.pane_id_at(self.mouse_position.0, self.mouse_position.1)
                    {
                        let hover_hit = terminal_link_modifier_active(self.modifiers.state())
                            && self
                                .pixel_to_cell_for_pane(
                                    &pane_id,
                                    self.mouse_position.0,
                                    self.mouse_position.1,
                                )
                                .is_some_and(|cell| self.has_terminal_link_hover(&pane_id, cell));
                        let cursor = if hover_hit {
                            CursorIcon::Pointer
                        } else {
                            self.default_non_link_cursor_at(self.mouse_position)
                        };
                        if let Some(window) = &self.window {
                            window.set_cursor(cursor);
                        }
                    }
                }
            }

            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                if focused {
                    if let Some(window) = &self.window {
                        let size = window.inner_size();
                        if window.is_minimized() != Some(true)
                            && size.width > 0
                            && size.height > 0
                            && self.window_minimized
                        {
                            self.window_minimized = false;
                            self.force_terminal_render = true;
                        }
                    }
                    // 窗口获得焦点后重置修饰键状态（避免 Alt+Tab 残留）
                    self.modifiers = Modifiers::default();
                    // Native file dialogs temporarily disable platform IME.
                    // Restore it immediately when focus returns to a terminal;
                    // the requested redraw also refreshes the cursor area.
                    let terminal_owns_ime =
                        self.resolve_current_ime_owner() == ime::InputOwner::Terminal;
                    if let Some(window) = &self.window {
                        if terminal_owns_ime {
                            window.set_ime_allowed(true);
                        }
                        // 输入法可能在失焦期间崩溃并重启：补一次 XIM 派发以重新接上。
                        x11_ime_reattach::dispatch_pending(window);
                        window.request_redraw();
                    }
                } else {
                    // Drop composition without committing on focus loss.
                    self.clear_terminal_ime_composition();
                    let clear_selection =
                        should_clear_selection_on_focus_loss(self.left_mouse_gesture);
                    self.cancel_left_mouse_gesture();
                    self.pending_terminal_link = None;
                    self.reset_click_sequence();
                    if clear_selection {
                        self.clear_selection();
                    }
                }
                self.sync_background_activity();
            }

            WindowEvent::Ime(ime_event) => {
                // egui already received this event above (when not Tab-bypassed).
                // Update our state machine and write Terminal commits exactly once.
                self.handle_ime_event(ime_event);
            }

            WindowEvent::MouseInput { state, button, .. } => {
                // modal 打开时阻断指针进终端，并取消已有 left_mouse_gesture
                if terminal_input_blocked(settings_panel_visible, has_blocking_dialog) {
                    self.cancel_left_mouse_gesture();
                    self.dragged_split = None;
                    return;
                }
                let pointer =
                    physical_to_egui_position(self.mouse_position, self.pixels_per_point());
                let hovered_pane_id = self.pane_id_at(self.mouse_position.0, self.mouse_position.1);
                let in_terminal = hovered_pane_id.is_some();
                let mouse_mode = hovered_pane_id
                    .as_deref()
                    .is_some_and(|pane_id| self.is_mouse_mode_for_pane(pane_id));
                if let Some(frame_action) = open_terminal_menu_mouse_press_gate(
                    self.show_terminal_menu,
                    state,
                    button,
                    mouse_mode,
                ) {
                    self.show_terminal_menu = false;
                    self.terminal_menu_ignore_pointer_press_once = false;
                    debug_assert_eq!(frame_action, InputFrameScheduling::RequestRedraw);
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                    return;
                }
                if button == MouseButton::Left && state == ElementState::Released {
                    if self.dragged_split.take().is_some() {
                        if let Some(window) = &self.window {
                            window.set_cursor(CursorIcon::Default);
                        }
                        return;
                    }
                }
                if button == MouseButton::Left && state == ElementState::Pressed {
                    if let Some(divider) = self.pane_layout.divider_at(pointer) {
                        self.cancel_left_mouse_gesture();
                        if let Some(tab_id) = self.tab_manager.active().map(|tab| tab.id.clone()) {
                            self.dragged_split = Some(DraggedSplit {
                                tab_id,
                                split_id: divider.split_id,
                            });
                        }
                        if let Some(window) = &self.window {
                            window.set_cursor(match divider.direction {
                                SplitDirection::Horizontal => CursorIcon::RowResize,
                                SplitDirection::Vertical => CursorIcon::ColResize,
                            });
                        }
                        return;
                    }
                }
                if state == ElementState::Pressed {
                    if let Some(pane_id) = hovered_pane_id.as_deref() {
                        self.focus_pane(pane_id);
                    }
                }
                if button == MouseButton::Left && state == ElementState::Released {
                    let gesture_pane_id = self.left_mouse_pane_id.take();
                    if let Some(pending) = self.pending_terminal_link.take() {
                        if !terminal_link_modifier_active(self.modifiers.state()) {
                            return;
                        }
                        let current = gesture_pane_id
                            .as_deref()
                            .filter(|pane_id| hovered_pane_id.as_deref() == Some(*pane_id))
                            .and_then(|pane_id| {
                                self.pixel_to_cell_for_pane(
                                    pane_id,
                                    self.mouse_position.0,
                                    self.mouse_position.1,
                                )
                                .and_then(|cell| self.terminal_link_at_cell(pane_id, cell))
                            });
                        if let Some((cur_tab, cur_pane, cur_link)) = current {
                            if cur_tab == pending.0
                                && cur_pane == pending.1
                                && cur_link.target == pending.2.target
                            {
                                if let Err(error) = self.activate_terminal_link(&pending.2) {
                                    log::warn!("{error}");
                                }
                            }
                        }
                        return;
                    }
                    if !should_process_left_release(in_terminal, self.left_mouse_gesture.is_some())
                    {
                        return;
                    }

                    let gesture = self.left_mouse_gesture.take();
                    let current_cell = gesture_pane_id.as_deref().and_then(|pane_id| {
                        self.pixel_to_cell_for_pane(
                            pane_id,
                            self.mouse_position.0,
                            self.mouse_position.1,
                        )
                    });
                    let terminal_release_cell = terminal_report_release_cell(gesture, current_cell);
                    let copy_selection = should_copy_left_selection(gesture);
                    self.selection_auto_scroll_lines = 0;

                    if let Some(cell) = terminal_release_cell {
                        if let Some(pane_id) = gesture_pane_id.as_deref() {
                            self.send_mouse_event_to_pane(pane_id, 0, cell.0, cell.1, false);
                        }
                    }
                    if copy_selection {
                        self.copy_selection();
                    }
                    return;
                }

                if !in_terminal {
                    return;
                }

                let shift = self.modifiers.state().shift_key();
                let block = self.modifiers.state().alt_key();
                let pane_id = hovered_pane_id.expect("terminal hit must identify a pane");
                let cell = self
                    .pixel_to_cell_for_pane(&pane_id, self.mouse_position.0, self.mouse_position.1)
                    .unwrap_or((0, 0));

                if button == MouseButton::Left {
                    if state == ElementState::Pressed {
                        if terminal_link_modifier_active(self.modifiers.state()) {
                            self.cancel_left_mouse_gesture();
                            self.left_mouse_pane_id = Some(pane_id.clone());
                            self.pending_terminal_link = self.terminal_link_at_cell(&pane_id, cell);
                            return;
                        }
                        self.cancel_left_mouse_gesture();
                        self.left_mouse_pane_id = Some(pane_id.clone());
                        let gesture = left_mouse_gesture(mouse_mode, shift || block, cell);
                        self.left_mouse_gesture = Some(gesture);
                        if matches!(gesture, LeftMouseGesture::TerminalReport { .. }) {
                            self.send_mouse_event_to_pane(&pane_id, 0, cell.0, cell.1, true);
                            return;
                        }
                        let now = Instant::now();
                        let elapsed = now.duration_since(self.last_click_time).as_millis();
                        let same_pos = cell == self.last_click_pos;
                        let next_click_state =
                            click_state_after_press(self.click_state, elapsed, same_pos);
                        let is_multi_click =
                            matches!(next_click_state, ClickState::Double | ClickState::Triple);
                        // 非鼠标模式下已有可见选区时，Shift+左键从原锚点扩展；
                        // 鼠标模式（tmux 等）下 Shift 仅绕过终端鼠标捕获，保持普通单击/双击/三击行为。
                        if should_extend_selection_on_shift_press(
                            mouse_mode,
                            shift,
                            block,
                            self.pane_has_selection(&pane_id),
                            is_multi_click,
                        ) {
                            self.reset_click_sequence();
                            self.update_selection_for_pane(&pane_id, cell);
                            self.do_render();
                            return;
                        }

                        self.click_state = next_click_state;
                        let kind = selection_kind_for_press(self.click_state, block);
                        self.begin_selection_for_pane(&pane_id, cell, kind);
                        self.last_click_time = now;
                        self.last_click_pos = cell;
                        self.do_render();
                    }
                }

                if button == MouseButton::Middle && state == ElementState::Pressed {
                    if mouse_mode && !shift {
                        self.send_mouse_event_to_pane(&pane_id, 1, cell.0, cell.1, true);
                    } else {
                        let text = self
                            .clipboard
                            .as_mut()
                            .and_then(|clipboard| clipboard.get_text().ok());
                        if let Some(text) = text {
                            self.write_active_user_paste(&text);
                        }
                    }
                    self.do_render();
                }

                if button == MouseButton::Right && state == ElementState::Pressed {
                    let transition = terminal_context_menu_press_transition(
                        self.mouse_position,
                        self.egui_ctx.pixels_per_point(),
                    );
                    let window = self.window.clone();
                    apply_terminal_context_menu_transition(
                        &mut self.show_terminal_menu,
                        &mut self.terminal_menu_pos,
                        &mut self.terminal_menu_ignore_pointer_press_once,
                        transition,
                        move || {
                            if let Some(window) = &window {
                                window.request_redraw();
                            }
                        },
                    );
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                self.handle_cursor_moved(position, settings_panel_visible, has_blocking_dialog)
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.pending_terminal_link = None;
                // Ctrl+滚轮：只调整本窗口的运行期字号（不写配置、不影响其它实例），
                // 与 Terminator 的 Ctrl+滚轮缩放一致。
                if self.modifiers.state().control_key()
                    && self.zoom_terminal_font(&delta, settings_panel_visible, has_blocking_dialog)
                {
                    self.do_render();
                    return;
                }
                let hovered_pane_id = self.pane_id_at(self.mouse_position.0, self.mouse_position.1);
                // 拖拽选区期间滚轮锁定在选区所在 pane（指针移出该区域也继续扩展），
                // 这是有意压过“滚轮跟随指针所在 pane”的默认行为。
                let selection_pane_id = self.local_selection_pane_id();
                let pane_id = selection_pane_id.or(hovered_pane_id);
                let in_term = pane_id.is_some();
                if !should_pass_pointer_to_terminal(
                    settings_panel_visible,
                    has_blocking_dialog,
                    in_term,
                ) {
                    self.terminal_wheel_accumulator.reset();
                    self.terminal_wheel_pane_id = None;
                    return;
                }
                let pane_id = pane_id.expect("selection or hit must identify a pane");
                if self.terminal_wheel_pane_id.as_ref() != Some(&pane_id) {
                    self.terminal_wheel_accumulator.reset();
                    self.terminal_wheel_pane_id = Some(pane_id.clone());
                }
                let lines = self.terminal_wheel_accumulator.scroll_lines(&delta);
                log::trace!(
                    "[SCROLL] delta={:?} lines={} in_term={} mouse=({:.0},{:.0}) egui_consumed={}",
                    delta,
                    lines,
                    in_term,
                    self.mouse_position.0,
                    self.mouse_position.1,
                    egui_consumed
                );
                if lines == 0 {
                    return;
                }
                let local_selection_active = matches!(
                    self.left_mouse_gesture,
                    Some(LeftMouseGesture::LocalSelection)
                ) && self.left_mouse_pane_id.as_ref()
                    == Some(&pane_id);
                let mouse_mode = self.is_mouse_mode_for_pane(&pane_id);
                if mouse_mode && !local_selection_active {
                    let cell = self
                        .pixel_to_cell_for_pane(
                            &pane_id,
                            self.mouse_position.0,
                            self.mouse_position.1,
                        )
                        .unwrap_or((0, 0));
                    let btn = if lines > 0 { 64 } else { 65 };
                    for _ in 0..lines.unsigned_abs() {
                        self.send_mouse_event_to_pane(&pane_id, btn, cell.0, cell.1, true);
                    }
                } else if let Some(terminal) = self.terminal_for_pane(&pane_id) {
                    let mut term = terminal.lock().unwrap();
                    let mut changed = false;
                    let current_cell = self.pixel_to_cell_for_pane(
                        &pane_id,
                        self.mouse_position.0,
                        self.mouse_position.1,
                    );
                    if let Some(t) = term.term_mut() {
                        use alacritty_terminal::grid::Scroll;
                        let before = t.grid().display_offset();
                        t.scroll_display(Scroll::Delta(lines));
                        let after = t.grid().display_offset();
                        changed = before != after;
                        use alacritty_terminal::grid::Dimensions;
                        let history = t
                            .grid()
                            .total_lines()
                            .saturating_sub(t.grid().screen_lines());
                        log::trace!(
                            "[SCROLL] display_offset: {} → {} (history={}, lines={})",
                            before,
                            after,
                            history,
                            lines
                        );
                    }
                    if changed {
                        term.mark_render_dirty();
                    }
                    drop(term);
                    if local_selection_active {
                        if let Some(cell) = current_cell {
                            self.update_selection_for_pane(&pane_id, cell);
                        }
                    }
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }

            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                // 关闭确认框打开时只处理 Esc/Enter，其余按键不进入终端。
                // 放在路由判断之前，避免模态/IME 抢走键盘时按键失效。
                if self.close_tab_confirmation.is_some() {
                    match &event.logical_key {
                        Key::Named(NamedKey::Escape) => {
                            self.cancel_pending_tab_close();
                            self.do_render();
                        }
                        Key::Named(NamedKey::Enter) => {
                            self.confirm_pending_tab_close();
                            self.do_render();
                        }
                        _ => {}
                    }
                    return;
                }
                // kitty report-event-types：释放事件按协议上报（不参与文本/补全）。
                if event.state == ElementState::Released {
                    if !is_synthetic {
                        let egui_wants_keyboard = self.egui_ctx.wants_keyboard_input();
                        if !self.show_terminal_menu
                            && should_pass_keyboard_to_terminal(
                                settings_panel_visible,
                                has_blocking_dialog,
                                egui_wants_keyboard,
                                self.search_field_owns_focus,
                            )
                        {
                            self.handle_terminal_key_release(&event);
                        }
                    }
                    return;
                }
                if keyboard_route != Some(KeyboardInputRoute::App) {
                    return;
                }
                // 右键菜单打开时支持键盘选择：H 水平分屏、V 垂直分屏（兼容
                // Terminator 的 O/E 加速键）、X 最大化/还原面板、C 关闭当前面板，
                // Esc 关闭菜单；与菜单标签里的提示一致。
                if self.show_terminal_menu {
                    let close_menu = matches!(&event.logical_key, Key::Named(NamedKey::Escape));
                    // 只接受无 Ctrl/Alt/Super 的普通按键，避免误触其它组合键。
                    let menu_modifiers = self.modifiers.state();
                    let plain_key = !menu_modifiers.control_key()
                        && !menu_modifiers.alt_key()
                        && !menu_modifiers.super_key();
                    let menu_action = if plain_key {
                        match &event.logical_key {
                            Key::Character(text)
                                if text.eq_ignore_ascii_case("h")
                                    || text.eq_ignore_ascii_case("o") =>
                            {
                                Some("split_h")
                            }
                            Key::Character(text)
                                if text.eq_ignore_ascii_case("v")
                                    || text.eq_ignore_ascii_case("e") =>
                            {
                                Some("split_v")
                            }
                            Key::Character(text) if text.eq_ignore_ascii_case("x") => {
                                Some("toggle_maximize")
                            }
                            Key::Character(text) if text.eq_ignore_ascii_case("c") => {
                                Some("close_pane")
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    if close_menu || menu_action.is_some() {
                        self.show_terminal_menu = false;
                        if let Some(action) = menu_action {
                            // 分屏与菜单项一样要求当前标签支持分屏；
                            // 最大化/关闭面板自身另有条件检查。
                            if !matches!(action, "split_h" | "split_v")
                                || self.active_tab_supports_split()
                            {
                                self.handle_terminal_context_action(Some(action));
                            }
                        }
                        self.do_render();
                        return;
                    }
                }
                // NOTE: Do NOT scroll-to-bottom here. Search open/nav/typing and
                // shortcuts must not yank the viewport. Only terminal-directed
                // keyboard input (below the pass gate) scrolls to bottom.

                let ctrl = self.modifiers.state().control_key();
                let shift = self.modifiers.state().shift_key();
                let alt = self.modifiers.state().alt_key();
                let egui_wants_keyboard = self.egui_ctx.wants_keyboard_input();
                let search_owns = self.search_field_owns_focus;
                // 当前终端应用请求的键盘协议（kitty keyboard protocol）。
                let (keyboard_mode, application_cursor) = self
                    .active_terminal()
                    .and_then(|terminal| {
                        terminal
                            .lock()
                            .ok()
                            .map(|term| (term.keyboard_mode(), term.application_cursor_keys()))
                    })
                    .unwrap_or((TermMode::empty(), false));
                let kitty_keyboard = keyboard_mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL);

                // macOS 标准全屏快捷键 Ctrl+Cmd+F；窗口级操作，不受对话框/输入框影响。
                #[cfg(target_os = "macos")]
                if ctrl
                    && self.modifiers.state().super_key()
                    && !shift
                    && !alt
                    && event.physical_key == PhysicalKey::Code(KeyCode::KeyF)
                {
                    self.toggle_fullscreen();
                    return;
                }

                // Alt+Shift + ←/→：切换标签页。刻意避开 Ctrl+Shift/Alt+方向键
                // 的分屏焦点切换，也不占用 shell/TUI 的 Alt+←/→ 按词移动。
                if alt
                    && shift
                    && !ctrl
                    && !self.modifiers.state().super_key()
                    && !has_dialog
                    && !egui_wants_keyboard
                    && !search_owns
                {
                    match &event.logical_key {
                        Key::Named(NamedKey::ArrowLeft) => {
                            self.show_terminal_menu = false;
                            self.prev_tab();
                            self.do_render();
                            return;
                        }
                        Key::Named(NamedKey::ArrowRight) => {
                            self.show_terminal_menu = false;
                            self.next_tab();
                            self.do_render();
                            return;
                        }
                        _ => {}
                    }
                }

                // Ctrl+Shift + X/O/E：最大化、水平分屏、垂直分屏（Terminator 默认键）。
                if ctrl && shift && !alt && !has_dialog && !egui_wants_keyboard && !search_owns {
                    match event.physical_key {
                        PhysicalKey::Code(KeyCode::KeyX) => {
                            // 菜单打开时也走这里；先收起菜单避免残留在旧位置。
                            self.show_terminal_menu = false;
                            if self.toggle_maximized_active_pane() {
                                self.do_render();
                                return;
                            }
                        }
                        PhysicalKey::Code(KeyCode::KeyO) => {
                            self.show_terminal_menu = false;
                            if self.active_tab_supports_split() {
                                self.split_active_terminal(SplitDirection::Horizontal);
                                self.do_render();
                                return;
                            }
                        }
                        PhysicalKey::Code(KeyCode::KeyE) => {
                            self.show_terminal_menu = false;
                            if self.active_tab_supports_split() {
                                self.split_active_terminal(SplitDirection::Vertical);
                                self.do_render();
                                return;
                            }
                        }
                        _ => {}
                    }
                }

                // Ctrl+Shift / Ctrl+Alt + 方向键：切换分屏焦点。只有该方向确实存在
                // 邻居时才拦截，否则保留原有按键行为。GNOME 等桌面会用
                // Ctrl+Alt+方向键切换工作区，因此以 Ctrl+Shift 为主。
                if ctrl && (alt || shift) && !has_dialog && !egui_wants_keyboard && !search_owns {
                    let direction = match &event.logical_key {
                        Key::Named(NamedKey::ArrowLeft) => Some(PaneFocusDirection::Left),
                        Key::Named(NamedKey::ArrowRight) => Some(PaneFocusDirection::Right),
                        Key::Named(NamedKey::ArrowUp) => Some(PaneFocusDirection::Up),
                        Key::Named(NamedKey::ArrowDown) => Some(PaneFocusDirection::Down),
                        _ => None,
                    };
                    if let Some(direction) = direction {
                        if self.focus_pane_in_direction(direction) {
                            self.do_render();
                            return;
                        }
                    }
                }

                // Egui normally consumes these while TextEdit is focused. This fallback
                // covers the frame after clicking a search-bar button, without PTY input.
                if let Some(action) = search_keyboard_fallback_action(
                    &event.logical_key,
                    shift,
                    search_owns,
                    has_dialog,
                ) {
                    let effect = self
                        .active_tab_mut()
                        .map(|tab| {
                            terminal_search::apply_search_bar_action(&mut tab.search, action)
                        })
                        .unwrap_or(terminal_search::SearchBarEffect::None);
                    self.apply_search_bar_effect(effect);
                    self.do_render();
                    return;
                }

                // Search shortcut: allow even when the search field owns focus
                // (re-open / re-focus). Other shortcuts require no egui grab.
                if !has_dialog {
                    if let Some(action) = self
                        .settings
                        .shortcuts
                        .match_action(&event.logical_key, self.modifiers.state())
                    {
                        let allow = matches!(action, shortcuts::ShortcutAction::Search)
                            || !egui_wants_keyboard;
                        if allow {
                            match action {
                                shortcuts::ShortcutAction::NewTab => {
                                    self.invalidate_completion_popup_snapshot();
                                    let generation = self.new_tab_selector.open();
                                    self.serial_scan(generation);
                                    if let Some(window) = &self.window {
                                        window.request_redraw();
                                    }
                                    return;
                                }
                                shortcuts::ShortcutAction::CloseTab => {
                                    let idx = self.tab_manager.active_idx;
                                    self.request_close_tab(idx);
                                    self.do_render();
                                    return;
                                }
                                shortcuts::ShortcutAction::Copy => {
                                    self.copy_selection();
                                    return;
                                }
                                shortcuts::ShortcutAction::Paste => {
                                    self.paste_from_clipboard(false);
                                    self.do_render();
                                    return;
                                }
                                shortcuts::ShortcutAction::NextTab => {
                                    self.next_tab();
                                    self.do_render();
                                    return;
                                }
                                shortcuts::ShortcutAction::PreviousTab => {
                                    self.prev_tab();
                                    self.do_render();
                                    return;
                                }
                                shortcuts::ShortcutAction::Search => {
                                    self.open_active_tab_search();
                                    self.do_render();
                                    return;
                                }
                            }
                        }
                    }
                }

                // Ctrl+1~9 switch to tab N（保留直达标签行为）
                if ctrl && !shift && !has_dialog && !egui_wants_keyboard && !search_owns {
                    if let PhysicalKey::Code(code) = event.physical_key {
                        let tab_num = match code {
                            KeyCode::Digit1 => Some(0),
                            KeyCode::Digit2 => Some(1),
                            KeyCode::Digit3 => Some(2),
                            KeyCode::Digit4 => Some(3),
                            KeyCode::Digit5 => Some(4),
                            KeyCode::Digit6 => Some(5),
                            KeyCode::Digit7 => Some(6),
                            KeyCode::Digit8 => Some(7),
                            KeyCode::Digit9 => Some(8),
                            _ => None,
                        };
                        if let Some(n) = tab_num {
                            if n < self.tab_manager.len() {
                                self.switch_to_tab(n);
                                self.do_render();
                                return;
                            }
                        }
                    }
                }

                // 设置面板 / 侧栏弹窗 / egui 抢键 / 搜索框获焦时绝不落入 PTY
                if !should_pass_keyboard_to_terminal(
                    settings_panel_visible,
                    has_blocking_dialog,
                    egui_wants_keyboard,
                    search_owns,
                ) {
                    return;
                }

                // Modifier presses alter subsequent keys only. They must not cancel a mouse
                // selection or yank a scrollback viewport back to the live prompt.
                // kitty report-all 模式下修饰键本身也要作为按键事件上报。
                let kitty_all_keys = keyboard_mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
                if is_modifier_only_key(&event.logical_key) && !kitty_all_keys {
                    return;
                }

                // SSH 标签页下按 Ctrl+V 且剪贴板命中图片（或本地图片文件 URI/路径）时，
                // 自动经 SFTP 上传到远端临时目录并粘贴远端路径（同时兼容 Kitty 键盘协议下的 Claude/Codex/agy）；
                // 剪贴板为普通文本或空时放行原始 Ctrl+V，不影响 Vim 块选择等终端快捷键。
                if ctrl
                    && !shift
                    && !alt
                    && !self.modifiers.state().super_key()
                    && matches!(event.physical_key, PhysicalKey::Code(KeyCode::KeyV))
                    && self.active_tab_is_ssh()
                    && self.paste_from_clipboard(true)
                {
                    self.do_render();
                    return;
                }

                // Ctrl+letter → control character（kitty 模式下交给通用编码器）
                if ctrl && !shift && !kitty_keyboard {
                    if let PhysicalKey::Code(code) = event.physical_key {
                        let ctrl_byte = match code {
                            KeyCode::KeyA => 0x01,
                            KeyCode::KeyB => 0x02,
                            KeyCode::KeyC => 0x03,
                            KeyCode::KeyD => 0x04,
                            KeyCode::KeyE => 0x05,
                            KeyCode::KeyF => 0x06,
                            KeyCode::KeyG => 0x07,
                            KeyCode::KeyH => 0x08,
                            KeyCode::KeyI => 0x09,
                            KeyCode::KeyJ => 0x0a,
                            KeyCode::KeyK => 0x0b,
                            KeyCode::KeyL => 0x0c,
                            KeyCode::KeyM => 0x0d,
                            KeyCode::KeyN => 0x0e,
                            KeyCode::KeyO => 0x0f,
                            KeyCode::KeyP => 0x10,
                            KeyCode::KeyQ => 0x11,
                            KeyCode::KeyR => 0x12,
                            KeyCode::KeyS => 0x13,
                            KeyCode::KeyT => 0x14,
                            KeyCode::KeyU => 0x15,
                            KeyCode::KeyV => 0x16,
                            KeyCode::KeyW => 0x17,
                            KeyCode::KeyX => 0x18,
                            KeyCode::KeyY => 0x19,
                            KeyCode::KeyZ => 0x1a,
                            _ => 0u8,
                        };
                        if ctrl_byte > 0 {
                            self.prepare_for_terminal_user_input();
                            match ctrl_terminal_input_action(ctrl_byte) {
                                CtrlTerminalInputAction::Submit => {
                                    self.submit_active_bash_line();
                                }
                                CtrlTerminalInputAction::Write(character) => {
                                    self.write_active_user_input(&character.to_string());
                                }
                            }
                            self.do_render();
                            return;
                        }
                    }
                }

                if matches!(event.logical_key, Key::Named(NamedKey::Enter))
                    && (!kitty_keyboard || self.active_tab_can_restart())
                {
                    self.prepare_for_terminal_user_input();
                    self.submit_active_bash_line();
                    self.do_render();
                    return;
                }

                // 传统 xterm 规则 + kitty keyboard protocol 统一由编码器处理：
                // Alt→ESC 前缀、Shift+Tab→CSI Z、命名键 modifier 参数，以及
                // 应用请求扩展模式后的 CSI u（Shift+Enter、Ctrl+Shift+字母等）。
                let key_kind = if event.repeat {
                    key_encoding::KeyEventKind::Repeat
                } else {
                    key_encoding::KeyEventKind::Press
                };
                let encoded = key_encoding::encode_key(
                    &event.logical_key,
                    event.physical_key,
                    event.text.as_deref(),
                    self.modifiers.state(),
                    keyboard_mode,
                    application_cursor,
                    key_kind,
                );

                if let Some(encoded) = encoded {
                    self.prepare_for_terminal_user_input();
                    self.write_active_user_input(&encoded.sequence);
                } else if let Some(text) = &event.text {
                    // Filter only raw text through IME echo/preedit suppression.
                    // Named control / shortcut sequences above are unchanged.
                    if !text.as_str().is_empty() {
                        if let Some(filtered) = self.ime.filter_keyboard_text(text.as_str()) {
                            if !filtered.is_empty() {
                                self.prepare_for_terminal_user_input();
                                self.write_active_user_input(&filtered);
                            }
                        }
                    }
                }
                self.do_render();
            }

            WindowEvent::RedrawRequested => {
                self.do_render();
                self.check_ssh_connect();
            }
            _ => {}
        }
    }

    /// kitty report-event-types 的释放事件：只上报 escape 编码的键，
    /// 不参与补全、历史或滚动状态更新。
    fn handle_terminal_key_release(&mut self, event: &winit::event::KeyEvent) {
        if self.active_tab_can_restart() {
            return;
        }
        let Some(tab) = self.tab_manager.active() else {
            return;
        };
        if !tab.tab_type.is_terminal() || matches!(tab.tab_type, TabType::Recording { .. }) {
            return;
        }
        let terminal = tab.terminal.clone();
        let (mode, application_cursor) = match terminal.lock() {
            Ok(term) => (term.keyboard_mode(), term.application_cursor_keys()),
            Err(_) => return,
        };
        if !mode.contains(TermMode::REPORT_EVENT_TYPES) {
            return;
        }
        let encoded = key_encoding::encode_key(
            &event.logical_key,
            event.physical_key,
            event.text.as_deref(),
            self.modifiers.state(),
            mode,
            application_cursor,
            key_encoding::KeyEventKind::Release,
        );
        if let Some(encoded) = encoded.filter(|encoded| encoded.escape_encoded) {
            self.write_active_terminal_raw(&encoded.sequence);
        }
    }
}

impl App {
    /// Ctrl+滚轮缩放当前窗口字号。返回 true 表示本次滚轮已被消费（不再滚动终端）。
    ///
    /// 只改运行期字号：本实例的所有标签共享新字号，其它 LiteTerm 窗口/实例不受影响，
    /// 也不会写回 `native-settings.toml`，重启后仍按配置字号显示。
    fn zoom_terminal_font(
        &mut self,
        delta: &winit::event::MouseScrollDelta,
        settings_panel_visible: bool,
        has_blocking_dialog: bool,
    ) -> bool {
        // 只在指针位于终端面板内、且没有设置面板/模态框时缩放。
        let over_terminal = self
            .pane_id_at(self.mouse_position.0, self.mouse_position.1)
            .is_some();
        if !over_terminal
            || !should_pass_pointer_to_terminal(settings_panel_visible, has_blocking_dialog, true)
        {
            return false;
        }
        let steps = match delta {
            winit::event::MouseScrollDelta::LineDelta(_, y) => *y,
            winit::event::MouseScrollDelta::PixelDelta(position) => {
                // 触控板平滑滚动：按 24 逻辑像素一档折算，避免一次滑动跳很多级。
                self.font_zoom_remainder += position.y as f32 / 24.0;
                let whole = self.font_zoom_remainder.trunc();
                self.font_zoom_remainder -= whole;
                whole
            }
        };
        if steps == 0.0 {
            return true;
        }
        let current = self.settings.terminal.font_size;
        let next = (current + steps).clamp(
            crate::settings_panel::MIN_FONT_SIZE,
            crate::settings_panel::MAX_FONT_SIZE,
        );
        if (next - current).abs() < 0.01 {
            return true;
        }
        self.settings.terminal.font_size = next;
        let scale_factor = self
            .window
            .as_ref()
            .map(|window| window.scale_factor())
            .unwrap_or(1.0);
        if let (Some(renderer), Some(gpu)) = (self.renderer.as_mut(), self.gpu.as_ref()) {
            renderer.set_font(
                gpu,
                &self.settings.terminal.font,
                crate::font_support::terminal_font_physical_size(next, scale_factor),
            );
        }
        self.sync_terminal_size();
        self.invalidate_completion_popup_snapshot();
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        true
    }
}
