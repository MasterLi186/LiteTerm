use super::*;

impl ApplicationHandler<UserEvent> for App {
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.exit_requested {
            event_loop.exit();
            return;
        }
        // X11：系统输入法可能在后台崩溃/重启。按键被 XIM 吞掉时本程序收不到
        // KeyboardInput，所以这里也要周期性检查一次（内部 250ms 节流），
        // 保证输入法回来时不需要等用户按键就能自动接上。
        if let Some(window) = &self.window {
            x11_ime_reattach::dispatch_pending(window);
        }
        if let Some(batch) = self.drag_upload.take_batch() {
            self.dispatch_drag_upload(batch);
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        if self.window_minimized {
            event_loop.set_control_flow(winit::event_loop::ControlFlow::Wait);
            return;
        }
        let now = Instant::now();
        let selection_scrolled = self.tick_selection_auto_scroll(now);
        let selection_auto_scroll_active = self.selection_auto_scroll_lines != 0;
        if selection_scrolled {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        let playback_active = self
            .recording_playbacks
            .values()
            .any(recording::PlaybackState::is_playing);
        let mut next_wake: Option<Instant> = None;
        if playback_active || selection_auto_scroll_active {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            next_wake = Some(now + Duration::from_millis(if playback_active { 16 } else { 32 }));
        }
        // 新建标签页弹窗的折叠动画按墙钟时间推进，需要稳定的出帧节奏：
        // 只在渲染帧里 request_redraw 依赖 RedrawRequested 的补发，实测会出现
        // 几十到上百毫秒的空档；这里在事件循环层直接按 16ms 唤醒并补帧。
        // 若最近 500ms 根本没有渲染（窗口不可见等原因），就不再补帧：
        // 动画状态只能靠渲染推进，继续空转只会白白耗电。
        if self.new_tab_selector.is_animating()
            && now.duration_since(self.last_render_time) < Duration::from_millis(500)
        {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            let anim_wake = now + Duration::from_millis(16);
            next_wake = Some(next_wake.map_or(anim_wake, |current| current.min(anim_wake)));
        }
        if let Some(pending) = self.pending_terminal_redraw {
            if now >= pending.quiet_until || now >= pending.hard_due {
                self.pending_terminal_redraw = None;
                // 连续输出时下一块数据会立刻重新挂起；必须让到期后的这一帧
                // 真正按最新状态重建，否则终端 pane 会被无限冻结。
                self.force_terminal_render = true;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            } else {
                let wake = pending.quiet_until.min(pending.hard_due);
                next_wake = Some(next_wake.map_or(wake, |current| current.min(wake)));
            }
        }
        if x11_ime_reattach::needs_attention() {
            // 输入法尚未接上：短间隔醒来重试，避免按键被 XIM 吞掉后没人触发恢复。
            // 取较早的 deadline，不能把动画/滚动的下一次唤醒推迟到 300ms 之后。
            let ime_wake = now + Duration::from_millis(300);
            next_wake = Some(next_wake.map_or(ime_wake, |current| current.min(ime_wake)));
        }
        event_loop.set_control_flow(match next_wake {
            Some(deadline) => winit::event_loop::ControlFlow::WaitUntil(deadline),
            None => winit::event_loop::ControlFlow::Wait,
        });
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // 恢复上次退出时的窗口尺寸/最大化状态；没有记录时才使用默认尺寸。
        let mut attrs = Window::default_attributes()
            .with_title("LiteTerm")
            .with_min_inner_size(winit::dpi::LogicalSize::new(
                crate::window_state::MIN_WIDTH,
                crate::window_state::MIN_HEIGHT,
            ))
            .with_inner_size(winit::dpi::LogicalSize::new(
                self.window_state.width,
                self.window_state.height,
            ))
            .with_maximized(self.window_state.maximized);

        // macOS 使用系统红黄绿按钮（全屏/缩放/边缘缩放都由系统处理）：标题栏透明、
        // 隐藏标题文字、内容延伸到标题栏下方，标签栏仍画在窗口最顶部。
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attrs = attrs
                .with_titlebar_transparent(true)
                .with_title_hidden(true)
                .with_fullsize_content_view(true);
        }
        // 其他平台使用自绘标题栏（标签栏右侧的最小化/最大化/关闭）。
        #[cfg(not(target_os = "macos"))]
        {
            attrs = attrs.with_decorations(false);
        }

        #[cfg(target_os = "linux")]
        {
            // Keep the Wayland application ID and the X11 WM_CLASS values in
            // sync with the desktop entry installed by the Debian package.
            attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(
                attrs,
                "liteterm-native",
                "liteterm-native",
            );
            attrs = winit::platform::x11::WindowAttributesExtX11::with_name(
                attrs,
                "liteterm-native",
                "liteterm-native",
            );
        }

        if let Some(icon) = crate::window_icon::load() {
            attrs = attrs.with_window_icon(Some(icon));
        }

        let window = Arc::new(event_loop.create_window(attrs).unwrap());
        // Enable platform IME so Preedit/Commit events are delivered.
        window.set_ime_allowed(true);

        let gpu = pollster::block_on(GpuState::new(window.clone()));
        let egui_state = egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let egui_renderer = egui_wgpu::Renderer::new(&gpu.device, gpu.format(), None, 1, false);
        let mut renderer = Renderer::new(&gpu);

        // 应用持久化主题/字体（创建首个本地终端之前）
        let theme = match themes::theme_by_name(&self.settings.terminal.color_scheme) {
            Some(theme) => theme,
            None => {
                let warning = format!(
                    "未知配色方案「{}」，已回落为 AdventureTime",
                    self.settings.terminal.color_scheme
                );
                log::warn!("[SETTINGS] {warning}");
                match &mut self.settings_load_warning {
                    Some(existing) => {
                        existing.push_str("；");
                        existing.push_str(&warning);
                    }
                    None => self.settings_load_warning = Some(warning),
                }
                self.settings.terminal.color_scheme = "AdventureTime".to_string();
                themes::theme_by_name("AdventureTime")
                    .expect("AdventureTime theme must exist in catalog")
            }
        };
        renderer.set_theme(theme);
        renderer.set_font(
            &gpu,
            &self.settings.terminal.font,
            crate::font_support::terminal_font_physical_size(
                self.settings.terminal.font_size,
                window.scale_factor(),
            ),
        );

        self.egui_state = Some(egui_state);
        self.egui_renderer = Some(egui_renderer);
        self.renderer = Some(renderer);
        self.gpu = Some(gpu);

        // 先初始化 viewport（减去标签栏和侧边栏）再创建终端
        self.sync_terminal_size();
        let (cols, rows) = self.grid_size();
        log::debug!(
            "[INIT] window={}x{} sidebar={} tabbar={} grid={}x{}",
            self.gpu.as_ref().map(|g| g.width).unwrap_or(0),
            self.gpu.as_ref().map(|g| g.height).unwrap_or(0),
            self.sidebar_width,
            self.tab_bar_height,
            cols,
            rows
        );
        if let Some(r) = &self.renderer {
            log::debug!(
                "[INIT] viewport: w={} h={} cell_w={} cell_h={}",
                r.viewport_width,
                r.viewport_height,
                r.cell_size().0,
                r.cell_size().1
            );
        }
        if !self.restore_workspace_session() {
            self.new_local_tab();
        }

        // A single local collector owns both periodic and manual refreshes so an
        // older snapshot can never race a newer, separately spawned collector.
        let proxy_mon = self.proxy.clone();
        let (local_refresh_tx, local_refresh_rx) = mpsc::sync_channel(1);
        self.local_monitor_refresh = Some(local_refresh_tx);
        let monitor_active = Arc::clone(&self.local_monitor_active);
        let monitor_stop = Arc::clone(&self.background_threads_stop);
        std::thread::spawn(move || {
            let mut collector: Option<monitor::MonitorCollector> = None;
            loop {
                if monitor_stop.load(Ordering::Acquire) {
                    break;
                }
                if !monitor_active.load(Ordering::Acquire) {
                    // 未展示本机监控或窗口已最小化时彻底休眠，避免无谓系统调用与资源占用。
                    match local_refresh_rx.recv() {
                        Ok(()) => {}
                        Err(_) => break,
                    }
                    if monitor_stop.load(Ordering::Acquire) {
                        break;
                    }
                    if !monitor_active.load(Ordering::Acquire) {
                        continue;
                    }
                } else {
                    match local_refresh_rx.recv_timeout(std::time::Duration::from_secs(2)) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    if monitor_stop.load(Ordering::Acquire) {
                        break;
                    }
                    if !monitor_active.load(Ordering::Acquire) {
                        continue;
                    }
                }
                let data = collector
                    .get_or_insert_with(monitor::MonitorCollector::new)
                    .collect();
                if proxy_mon
                    .send_event(UserEvent::Monitor(monitor::MonitorEvent {
                        key: monitor::MonitorKey::Local,
                        generation: 0,
                        result: Ok(Box::new(data)),
                    }))
                    .is_err()
                {
                    break;
                }
            }
        });

        // Cursor blink thread
        let proxy2 = self.proxy.clone();
        let blink_active = Arc::clone(&self.cursor_blink_active);
        let blink_stop = Arc::clone(&self.background_threads_stop);
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(530));
            if blink_stop.load(Ordering::Acquire) {
                break;
            }
            if !blink_active.load(Ordering::Acquire) {
                continue;
            }
            if proxy2.send_event(UserEvent::Redraw).is_err() {
                break;
            }
        });

        self.window = Some(window);
        self.sync_background_activity();
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.background_threads_stop.store(true, Ordering::Release);
        self.local_monitor_active.store(false, Ordering::Release);
        self.cursor_blink_active.store(false, Ordering::Release);
        self.local_monitor_refresh = None;
        self.save_workspace_session();
        self.save_window_state();
        if let Some(mut server) = self.api_server.take() {
            server.stop();
        }
        self.shutdown_all_zmodem();
        self.recordings.stop_all();
        self.terminal_logs.stop_all();
        self.tunnel_registry.close_all();
        self.shutdown_remote_monitors();
        self.adb_history_writer.shutdown();
        // Wayland：egui_winit::State 内的 smithay-clipboard 线程和 wgpu 的 EGL 实例都只借用
        // winit 的 wl_display，不持有连接。若留到 App 析构时才释放，连接可能已先断开，
        // 销毁协议对象会 SIGSEGV（崩溃栈 wl_proxy_destroy / eglTerminate）。
        // 趁窗口和连接仍在时按依赖顺序先释放：egui 状态 → 渲染器 → GPU（surface/device）。
        self.egui_state = None;
        self.egui_renderer = None;
        self.renderer = None;
        self.gpu = None;
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        self.handle_user_event(event);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        self.handle_window_event(event_loop, event);
    }
}
