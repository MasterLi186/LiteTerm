use super::*;

impl App {
    pub(super) fn pixel_to_cell(&self, x: f64, y: f64) -> (usize, usize) {
        self.tab_manager
            .active()
            .and_then(|tab| self.pixel_to_cell_for_pane(tab.active_pane_id(), x, y))
            .unwrap_or((0, 0))
    }

    pub(super) fn is_in_terminal(&self, x: f64, y: f64) -> bool {
        self.pane_id_at(x, y).is_some()
    }

    /// 该 pane 当前是否已有可见非空选区（用于非鼠标模式下 Shift+左键扩展选区）。
    ///
    /// 普通单击未拖动只留下不可见空锚点，`selection_range()` 返回 `None`，
    /// 避免“点选 A 再点选 B”误把两处点选拉成区间（对齐 Terminator/VTE）。
    pub(super) fn pane_has_selection(&self, pane_id: &str) -> bool {
        self.terminal_for_pane(pane_id).is_some_and(|terminal| {
            terminal
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .selection_range()
                .is_some()
        })
    }

    /// 正在拖拽本地选区时返回选区的 pane；pane 已不存在则返回 `None`。
    pub(super) fn local_selection_pane_id(&self) -> Option<String> {
        if !matches!(
            self.left_mouse_gesture,
            Some(LeftMouseGesture::LocalSelection)
        ) {
            return None;
        }
        let pane_id = self.left_mouse_pane_id.as_ref()?;
        self.terminal_for_pane(pane_id).map(|_| pane_id.clone())
    }

    pub(super) fn get_selection_text(&self) -> String {
        let terminal = match self.active_terminal() {
            Some(t) => t,
            None => return String::new(),
        };
        let terminal = terminal.lock().unwrap();
        terminal.current_selection_text()
    }

    pub(super) fn visual_cell_to_selection_point_for_pane(
        &self,
        pane_id: &str,
        cell: (usize, usize),
    ) -> Option<SelectionPoint> {
        let terminal = self.terminal_for_pane(pane_id)?;
        let point = terminal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .visual_point_to_grid_point(cell);
        point
    }

    pub(super) fn begin_selection_for_pane(
        &mut self,
        pane_id: &str,
        cell: (usize, usize),
        kind: terminal::TerminalSelectionKind,
    ) -> bool {
        let Some(point) = self.visual_cell_to_selection_point_for_pane(pane_id, cell) else {
            return false;
        };
        let Some(terminal) = self.terminal_for_pane(pane_id) else {
            return false;
        };
        let updated = terminal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .begin_selection(point, kind);
        updated
    }

    pub(super) fn update_selection_for_pane(
        &mut self,
        pane_id: &str,
        cell: (usize, usize),
    ) -> bool {
        let Some(point) = self.visual_cell_to_selection_point_for_pane(pane_id, cell) else {
            return false;
        };
        let Some(terminal) = self.terminal_for_pane(pane_id) else {
            return false;
        };
        let updated = terminal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .update_selection(point);
        updated
    }

    pub(super) fn copy_selection(&mut self) {
        let text = self.get_selection_text();
        if !text.is_empty() {
            if let Some(cb) = &mut self.clipboard {
                let _ = cb.set_text(&text);
            }
        }
    }

    pub(super) fn is_mouse_mode(&self) -> bool {
        let Some(pane_id) = self
            .tab_manager
            .active()
            .map(|tab| tab.active_pane_id().to_string())
        else {
            return false;
        };
        self.is_mouse_mode_for_pane(&pane_id)
    }

    pub(super) fn is_mouse_mode_for_pane(&self, pane_id: &str) -> bool {
        let terminal = match self.terminal_for_pane(pane_id) {
            Some(t) => t,
            None => return false,
        };
        let term = terminal.lock().unwrap();
        Renderer::is_mouse_mode(&term)
    }

    pub(super) fn send_mouse_event(&mut self, btn: u32, col: usize, row: usize, pressed: bool) {
        let Some(pane_id) = self
            .tab_manager
            .active()
            .map(|tab| tab.active_pane_id().to_string())
        else {
            return;
        };
        self.send_mouse_event_to_pane(&pane_id, btn, col, row, pressed);
    }

    pub(super) fn send_mouse_event_to_pane(
        &mut self,
        pane_id: &str,
        btn: u32,
        col: usize,
        row: usize,
        pressed: bool,
    ) {
        self.invalidate_completion_popup_snapshot();
        let c = if pressed { 'M' } else { 'm' };
        // pixel_to_cell 的可视行号已把首行画在视口第 1 行（第 0 行留作字形上伸
        // 余量），与 SGR 鼠标的 1 基行号一致；再 +1 会让 TUI（Claude 等）选到
        // 下一行。顶部上伸余量落在可视行 0，SGR 没有第 0 行，夹到 1。
        let seq = format!("\x1b[<{};{};{}{}", btn, col + 1, row.max(1), c);
        if let Some(tab) = self.tab_manager.tabs.get_mut(self.tab_manager.active_idx) {
            if !tab.tab_type.is_terminal() {
                return;
            }
            let Some(pane) = tab.pane_mut(pane_id) else {
                return;
            };
            let terminal = pane.terminal.clone();
            let mut terminal = terminal.lock().unwrap();
            write_completion_invalidating_control_sequence(
                &mut pane.completion,
                &mut terminal,
                &seq,
            );
        }
    }

    pub(super) fn check_ssh_connect(&mut self) {
        if let Some(conn) = self.sidebar.take_connect() {
            log::debug!(
                "[MAIN] check_ssh_connect: 新连接 {} ({}:{})",
                conn.label,
                conn.host,
                conn.port
            );
            self.new_ssh_tab(&conn);
        }
        if let Some(conn) = self.sidebar.password_connect.take() {
            log::debug!(
                "[MAIN] check_ssh_connect: 密码重试 {} ({}:{})",
                conn.label,
                conn.host,
                conn.port
            );
            self.new_ssh_tab(&conn);
        }
    }

    pub(super) fn sync_terminal_size(&mut self) {
        let Some(bounds) = self.terminal_layout_rect() else {
            return;
        };
        let Some((cell_width, cell_height)) = self.renderer.as_ref().map(Renderer::cell_size)
        else {
            return;
        };
        let pixels_per_point = self.pixels_per_point();

        for tab in self
            .tab_manager
            .tabs
            .iter()
            .filter(|tab| tab.tab_type.is_terminal())
        {
            let layout = tab.layout.layout(bounds);
            for viewport in &layout.panes {
                let Some(pane) = tab.pane(&viewport.pane_id) else {
                    continue;
                };
                let physical =
                    logical_to_physical_pane_content_rect(viewport.rect, pixels_per_point);
                let desktop_cols = ((physical.width.max(0.0) / cell_width).floor() as u16).max(1);
                let desktop_rows = (((physical.height.max(0.0) / cell_height).floor() as u16)
                    .saturating_sub(1))
                .max(1);
                self.last_desktop_pane_sizes
                    .insert(viewport.pane_id.clone(), (desktop_cols, desktop_rows));
                let (cols, rows) = self
                    .remote_resize_overrides
                    .get(&viewport.pane_id)
                    .map(|&(_, c, r)| (c, r))
                    .unwrap_or((desktop_cols, desktop_rows));
                pane.terminal
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .resize(cols.max(1), rows.max(1));
            }
        }

        self.refresh_pane_layout();
        let active_rect = self
            .tab_manager
            .active()
            .and_then(|tab| self.pane_layout.pane(tab.active_pane_id()))
            .map(|pane| pane.rect);
        if let (Some(rect), Some(renderer), Some(gpu)) =
            (active_rect, &mut self.renderer, &self.gpu)
        {
            let rect = logical_to_physical_pane_content_rect(rect, pixels_per_point);
            renderer.set_viewport(rect.x, rect.y, rect.width, rect.height, gpu);
        }
    }
}
