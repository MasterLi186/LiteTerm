use super::*;

impl TerminalState {
    pub fn begin_selection(&mut self, point: (usize, i32), kind: TerminalSelectionKind) -> bool {
        let Some(term) = self.term.as_mut() else {
            return false;
        };
        let point = Point::new(Line(point.1), Column(point.0));
        term.selection = Some(Selection::new(kind.into(), point, Side::Left));
        self.mark_render_dirty();
        true
    }

    pub fn update_selection(&mut self, point: (usize, i32)) -> bool {
        let Some(term) = self.term.as_mut() else {
            return false;
        };
        let Some(selection) = term.selection.as_ref() else {
            return false;
        };
        let was_empty = selection.is_empty();
        let mut updated = selection.clone();
        updated.update(Point::new(Line(point.1), Column(point.0)), Side::Right);
        updated.include_all();
        let same_cell_jitter = was_empty
            && updated
                .to_range(term)
                .is_some_and(|range| range.start == range.end);
        if same_cell_jitter {
            return false;
        }
        term.selection = Some(updated);
        self.mark_render_dirty();
        true
    }

    pub fn clear_selection(&mut self) {
        let Some(term) = self.term.as_mut() else {
            return;
        };
        if term.selection.take().is_some() {
            self.mark_render_dirty();
        }
    }

    /// 是否已有选区锚点。选区在鼠标释放后仍保留，Shift+点击据此继续扩展。
    pub fn has_selection_anchor(&self) -> bool {
        self.term
            .as_ref()
            .is_some_and(|term| term.selection.is_some())
    }

    pub fn selection_range(&self) -> Option<SelectionRange> {
        let term = self.term.as_ref()?;
        term.selection
            .as_ref()
            .and_then(|selection| selection.to_range(term))
    }

    pub fn current_selection_text(&self) -> String {
        self.term
            .as_ref()
            .and_then(Term::selection_to_string)
            .unwrap_or_default()
    }

    pub(super) fn prune_invalid_selection(&mut self) {
        let Some(term) = self.term.as_mut() else {
            return;
        };
        let invalid = term.selection.as_ref().is_some_and(|selection| {
            let mut probe = selection.clone();
            probe.include_all();
            probe.to_range(term).is_none()
        });
        if invalid {
            term.selection = None;
            self.mark_render_dirty();
        }
    }

    /// Snapshot all grid lines (history + screen) as search cells.
    /// Spacers are marked `is_spacer` and never contribute haystack text.
    pub fn search_lines(&self) -> Vec<crate::terminal_search::SearchLine> {
        use crate::terminal_search::{SearchCell, SearchLine};

        let Some(term) = self.term.as_ref() else {
            return Vec::new();
        };

        let grid = term.grid();
        let top = grid.topmost_line().0;
        let bottom = grid.bottommost_line().0;
        let columns = grid.columns();
        let mut lines = Vec::with_capacity(bottom.saturating_sub(top).saturating_add(1) as usize);

        for line_idx in top..=bottom {
            let line = Line(line_idx);
            let mut cells = Vec::with_capacity(columns);
            for col in 0..columns {
                let cell = &grid[line][Column(col)];
                let flags = cell.flags;
                let is_spacer =
                    flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
                let width = if is_spacer {
                    1
                } else if flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                let zerowidth = if is_spacer {
                    Vec::new()
                } else {
                    cell.zerowidth().map(|z| z.to_vec()).unwrap_or_default()
                };
                cells.push(SearchCell {
                    col,
                    ch: cell.c,
                    width,
                    is_spacer,
                    zerowidth,
                });
            }
            lines.push(SearchLine::new(line_idx, cells));
        }
        lines
    }

    pub fn visual_row_to_grid_line(&self, visual_row: usize) -> Option<Line> {
        let grid = self.term.as_ref()?.grid();
        let line = visual_row as i32 - grid.display_offset() as i32 - 1;
        (line >= grid.topmost_line().0 && line <= grid.bottommost_line().0).then_some(Line(line))
    }

    pub fn visual_point_to_grid_point(&self, point: (usize, usize)) -> Option<(usize, i32)> {
        let grid = self.term.as_ref()?.grid();
        let last_column = grid.columns().saturating_sub(1);
        let line = self.visual_row_to_grid_line(point.1)?;
        Some((point.0.min(last_column), line.0))
    }

    /// 终端输出与滚动状态指纹，用于悬停链接探测去重（内容或视口未变时免重复探测）。
    pub fn visual_link_epoch(&self) -> (u64, usize) {
        let display_offset = self
            .term
            .as_ref()
            .map(|term| term.grid().display_offset())
            .unwrap_or(0);
        (self.api_output_cursor, display_offset)
    }

    /// 持锁期间只提取内存网格与进程 PID，不执行 `/proc` 读链或磁盘 `stat`，
    /// 由调用方释放终端互斥锁后再调用 [`resolve_visual_link_probe`] 完成解析。
    pub fn probe_link_at_visual(
        &self,
        visual_row: usize,
        column: usize,
        allow_local_paths: bool,
    ) -> Option<VisualLinkProbe> {
        let term = self.term.as_ref()?;
        let grid = term.grid();
        let clicked_line = self.visual_row_to_grid_line(visual_row)?;
        if column >= grid.columns() {
            return None;
        }
        let mut first_line = clicked_line.0;
        while first_line > grid.topmost_line().0 {
            let previous = Line(first_line - 1);
            if !grid[previous][Column(grid.columns().saturating_sub(1))]
                .flags
                .contains(Flags::WRAPLINE)
            {
                break;
            }
            first_line -= 1;
        }
        let mut last_line = clicked_line.0;
        while last_line < grid.bottommost_line().0
            && grid[Line(last_line)][Column(grid.columns().saturating_sub(1))]
                .flags
                .contains(Flags::WRAPLINE)
        {
            last_line += 1;
        }

        // 点击宽字符（中文等）右半格时，回退到主字符列读取 OSC 8 链接与下划线属性。
        let mut resolved_col = column;
        if grid[clicked_line][Column(resolved_col)]
            .flags
            .contains(Flags::WIDE_CHAR_SPACER)
            && resolved_col > 0
        {
            resolved_col -= 1;
        }
        let clicked = &grid[clicked_line][Column(resolved_col)];
        let explicit_osc8 = clicked.hyperlink();
        let osc8_uri = explicit_osc8.as_ref().map(|link| link.uri());

        let mut cells = Vec::new();
        let mut cell_underlined = Vec::new();
        let mut cell_matches_osc8 = Vec::new();
        for line_index in first_line..=last_line {
            let logical_offset = (line_index - first_line) as usize * grid.columns();
            for col in 0..grid.columns() {
                let cell = &grid[Line(line_index)][Column(col)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                cells.push(crate::terminal_links::LinkCell {
                    ch: cell.c,
                    start_col: logical_offset + col,
                    width: if cell.flags.contains(Flags::WIDE_CHAR) {
                        2
                    } else {
                        1
                    },
                });
                if allow_local_paths {
                    cell_underlined.push(cell.flags.intersects(Flags::ALL_UNDERLINES));
                }
                if let Some(target_uri) = osc8_uri {
                    cell_matches_osc8.push(
                        cell.hyperlink()
                            .is_some_and(|link| link.uri() == target_uri),
                    );
                }
            }
        }
        let logical_point_col =
            (clicked_line.0 - first_line) as usize * grid.columns() + resolved_col;
        let point_index = cells.iter().position(|cell| {
            logical_point_col >= cell.start_col
                && logical_point_col < cell.start_col.saturating_add(cell.width.max(1))
        });

        // 1) 优先处理显式 OSC 8：仅当 OSC 8 URI 本身通过校验时，才把 span 扩展到同一 URI 的连续范围，
        //    避免被拒绝的 OSC 8（如 SSH 下的 file://）覆盖后续纯文本 URL 的 span。
        if let Some(uri) = osc8_uri {
            if let Some(mut link) = crate::terminal_links::osc8_link_at(
                &cells,
                logical_point_col,
                uri,
                allow_local_paths,
            ) {
                if let Some(idx) = point_index {
                    if cell_matches_osc8.get(idx).copied().unwrap_or(false) {
                        let mut start_idx = idx;
                        while start_idx > 0 && cell_matches_osc8[start_idx - 1] {
                            start_idx -= 1;
                        }
                        let mut end_idx = idx + 1;
                        while end_idx < cell_matches_osc8.len() && cell_matches_osc8[end_idx] {
                            end_idx += 1;
                        }
                        if let (Some(first_cell), Some(last_cell)) =
                            (cells.get(start_idx), cells.get(end_idx - 1))
                        {
                            link.span = crate::terminal_links::GridSpan {
                                start_col: first_cell.start_col,
                                end_col: last_cell.start_col.saturating_add(last_cell.width.max(1)),
                            };
                        }
                    }
                }
                return Some(VisualLinkProbe::Direct(link));
            }
        }

        // 2) 纯文本 HTTP(S) / file:// / 绝对路径（纯内存解析，无系统调用）。
        if let Some(link) = crate::terminal_links::link_at(
            &cells,
            logical_point_col,
            None,
            allow_local_paths,
            false,
        ) {
            return Some(VisualLinkProbe::Direct(link));
        }

        // 3) 本地终端相对路径/裸文件名候选：仅收集 PID 与下划线片段，把磁盘探测推迟到解锁后。
        if allow_local_paths {
            let underlined_span = point_index.and_then(|idx| {
                if !cell_underlined.get(idx).copied().unwrap_or(false) {
                    return None;
                }
                let mut start_idx = idx;
                while start_idx > 0 && cell_underlined[start_idx - 1] {
                    start_idx -= 1;
                }
                let mut end_idx = idx + 1;
                while end_idx < cell_underlined.len() && cell_underlined[end_idx] {
                    end_idx += 1;
                }
                Some((start_idx, end_idx))
            });
            let (foreground_pid, shell_pid) = self.local_cwd_candidate_pids();
            if foreground_pid.is_some() || shell_pid.is_some() {
                return Some(VisualLinkProbe::RelativeCandidate {
                    cells,
                    logical_point_col,
                    underlined_span,
                    foreground_pid,
                    shell_pid,
                });
            }
        }
        None
    }

    pub fn link_at_visual(
        &self,
        visual_row: usize,
        column: usize,
        allow_local_paths: bool,
    ) -> Option<crate::terminal_links::TerminalLink> {
        let probe = self.probe_link_at_visual(visual_row, column, allow_local_paths)?;
        resolve_visual_link_probe(probe)
    }

    fn local_cwd_candidate_pids(&self) -> (Option<u32>, Option<u32>) {
        #[cfg(target_os = "linux")]
        {
            let foreground_pid = self
                .pty_master
                .as_ref()
                .and_then(|master| master.as_raw_fd())
                .and_then(|fd| {
                    // SAFETY: fd 属于仍然存活的 PTY master。
                    let pgid = unsafe { libc::tcgetpgrp(fd) };
                    (pgid > 0).then_some(pgid as u32)
                });
            let shell_pid = self
                .local_child
                .as_ref()
                .and_then(|child| child.process_id());
            (foreground_pid, shell_pid)
        }
        #[cfg(not(target_os = "linux"))]
        {
            (None, None)
        }
    }

    /// Scroll the display so `line` (absolute Line.0) is visible.
    /// Above viewport → pin to top; below → pin to bottom; already visible → no-op.
    pub fn reveal_search_line(&mut self, line: i32) {
        use alacritty_terminal::grid::Scroll;

        let Some(term) = self.term.as_mut() else {
            return;
        };

        let grid = term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let screen = grid.screen_lines() as i32;
        let offset = grid.display_offset() as i32;

        let line = line.clamp(topmost, bottommost);
        let view_top = offset.saturating_neg();
        let view_bottom = view_top.saturating_add(screen.saturating_sub(1));

        if line >= view_top && line <= view_bottom {
            return;
        }

        // view_top = -display_offset  ⇒  display_offset = -view_top
        let new_offset = if line < view_top {
            // Pin target to top of viewport.
            line.saturating_neg()
        } else {
            // Pin target to bottom: view_top = line - (screen - 1)
            let pin_top = line.saturating_sub(screen.saturating_sub(1));
            pin_top.saturating_neg()
        };

        let delta = new_offset.saturating_sub(offset);
        if delta != 0 {
            term.scroll_display(Scroll::Delta(delta));
            self.mark_render_dirty();
        }
    }

    pub fn term(&self) -> Option<&Term<Listener>> {
        self.term.as_ref()
    }

    /// 是否处于应用光标键模式（DECCKM）：方向键需使用 SS3 形式 `ESC O x`。
    pub fn application_cursor_keys(&self) -> bool {
        self.term
            .as_ref()
            .is_some_and(|term| term.mode().contains(TermMode::APP_CURSOR))
    }

    /// 当前终端模式位（含 kitty keyboard protocol 标志）。
    pub fn keyboard_mode(&self) -> TermMode {
        self.term
            .as_ref()
            .map(|term| *term.mode())
            .unwrap_or_else(TermMode::empty)
    }

    /// 本地 PTY 当前前台子程序名；停在空闲 shell 提示符时返回 `None`。
    ///
    /// 通过 `tcgetpgrp` 与 shell 所在进程组比较，再读取 `/proc/<pgid>/comm`。
    /// SSH、串口以及非 Linux 平台无法可靠探测，返回 `None`。
    pub fn foreground_program_name(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            let master = self.pty_master.as_ref()?;
            let shell_pid = self.local_child.as_ref()?.process_id()? as libc::pid_t;
            let fd = master.as_raw_fd()?;
            // SAFETY: fd 属于仍然存活的 PTY master。
            let foreground = unsafe { libc::tcgetpgrp(fd) };
            if foreground <= 0 {
                log::debug!("[CLOSE] tcgetpgrp 失败，跳过程序检测 (fd={fd})");
                return None;
            }
            // portable-pty 的 process_group_leader() 本身就是 tcgetpgrp，不能拿它
            // 与前台进程组比较；这里显式读 shell 的 pgrp
            //（/proc/<pid>/stat 中 comm 之后的第 3 个字段）。
            let shell_pgrp = std::fs::read_to_string(format!("/proc/{shell_pid}/stat"))
                .ok()
                .and_then(|stat| {
                    let rest = stat.rsplit_once(')')?.1;
                    rest.split_whitespace().nth(2)?.parse::<libc::pid_t>().ok()
                })
                .unwrap_or(shell_pid);
            if foreground == shell_pgrp {
                return None;
            }
            let Ok(comm) = std::fs::read_to_string(format!("/proc/{foreground}/comm")) else {
                log::debug!("[CLOSE] 无法读取 /proc/{foreground}/comm，跳过关闭确认");
                return None;
            };
            let name = comm.trim();
            (!name.is_empty()).then(|| name.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    pub fn term_mut(&mut self) -> Option<&mut Term<Listener>> {
        self.term.as_mut()
    }

    pub fn take_reader(&mut self) -> Option<Box<dyn Read + Send>> {
        self.pty_reader.take()
    }

    pub(crate) fn zmodem_protocol_writer(&self) -> Option<crate::zmodem::runtime::ProtocolWriter> {
        self.zmodem_protocol_writer.clone()
    }

    pub(crate) fn zmodem_input_gate(&self) -> Arc<crate::zmodem::runtime::ProtocolGate> {
        Arc::clone(&self.zmodem_input_gate)
    }

    pub fn zmodem_active(&self) -> bool {
        self.zmodem_input_gate.is_active()
    }

    pub(super) fn install_transport_writer(
        &mut self,
        writer: crate::zmodem::runtime::TransportWriter,
    ) {
        if let Some(sink) = &self.terminal_reply_sink {
            let mut sink = sink.lock().unwrap();
            // Replies generated before the transport existed are no longer timely. Sending them
            // after attachment would inject stale control bytes into the new session.
            sink.discard_pending();
            sink.discard_deferred();
            sink.writer = Some(
                crate::zmodem::runtime::TerminalReplyWriter::from_transport_writer(writer.clone()),
            );
        }
        self.writer = Some(writer);
    }

    pub(super) fn refresh_terminal_reply_policy(&self) {
        // A canonical PTY consumer (for example `cat`) cannot be waiting for a
        // terminal report. Writing DA/DSR replies there only leaves control
        // bytes for the next shell prompt. Interactive programs switch the PTY
        // to raw mode; shell integration additionally closes the short race in
        // which Bash has regained the foreground but has not emitted PS1 yet.
        // Nested adb/SSH shells keep the outer PTY raw, so primary-screen bulk
        // output is bounded as a second signal; alternate-screen TUIs remain
        // unrestricted.
        let alternate_screen = self
            .term
            .as_ref()
            .is_some_and(|term| term.mode().contains(TermMode::ALT_SCREEN));
        let bounded_primary_output =
            self.output_bytes_since_user_input <= MAX_COMPAT_PRIMARY_REPLY_OUTPUT_BYTES;
        #[cfg(unix)]
        let interactive_local = self
            .pty_master
            .as_ref()
            .and_then(|master| {
                let fd = master.as_raw_fd()?;
                let mut attributes = std::mem::MaybeUninit::<libc::termios>::uninit();
                if unsafe { libc::tcgetattr(fd, attributes.as_mut_ptr()) } != 0 {
                    return None;
                }
                let attributes = unsafe { attributes.assume_init() };
                let raw_mode = attributes.c_lflag & libc::ICANON == 0;
                let Some(shell_pid) = self
                    .local_child
                    .as_ref()
                    .and_then(|child| child.process_id())
                    .map(|pid| pid as libc::pid_t)
                else {
                    return Some(raw_mode);
                };
                let Some(prompt) = self.prompt_tracking.as_ref() else {
                    return Some(raw_mode);
                };
                let foreground_is_shell = master.process_group_leader() == Some(shell_pid);
                Some(raw_mode && (prompt.active || !foreground_is_shell))
            })
            .unwrap_or(true);
        #[cfg(not(unix))]
        let interactive_local = self
            .prompt_tracking
            .as_ref()
            // Windows does not expose a portable termios/foreground-process
            // probe through portable-pty.  Bash integration gives us an
            // authenticated prompt boundary instead: only answer primary
            // screen queries while readline is waiting for input.  Once a
            // line is submitted, command output must not feed DA/DSR replies
            // back into the shell's input queue.
            .is_none_or(|tracking| tracking.active);
        let allowed = alternate_screen || (bounded_primary_output && interactive_local);

        if let Some(sink) = &self.terminal_reply_sink {
            sink.lock().unwrap().allowed = allowed;
        }
    }

    pub(super) fn begin_terminal_reply_batch(&self) {
        if let Some(sink) = &self.terminal_reply_sink {
            sink.lock().unwrap().begin_deferred_batch();
        }
    }

    pub(super) fn observe_terminal_reply_input(&self, data: &[u8]) {
        if let Some(sink) = &self.terminal_reply_sink {
            sink.lock().unwrap().observe_input(data);
        }
    }

    pub(super) fn finish_terminal_reply_batch(&self) {
        self.refresh_terminal_reply_policy();
        let alternate_screen = self
            .term
            .as_ref()
            .is_some_and(|term| term.mode().contains(TermMode::ALT_SCREEN));
        let deferred = self
            .terminal_reply_sink
            .as_ref()
            .and_then(|sink| sink.lock().unwrap().finish_deferred_batch(alternate_screen));
        if let Some((writer, replies)) = deferred {
            for reply in replies {
                super::enqueue_terminal_reply(&writer, &reply);
            }
        }
    }

    pub(super) fn take_pty_write_events(&mut self) -> Vec<String> {
        let Some(sink) = &self.terminal_reply_sink else {
            return Vec::new();
        };
        sink.lock().unwrap().take_pending()
    }

    /// 从当前 `alacritty_terminal::Term` 网格导出精准屏幕快照（含真实尺寸、颜色样式与光标状态）。
    pub fn api_snapshot(&self, history_lines: usize) -> Option<liteterm_native_api::PaneSnapshot> {
        use alacritty_terminal::vte::ansi::{Color, NamedColor};
        use std::fmt::Write as _;

        let term = self.term.as_ref()?;
        let grid = term.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 {
            return None;
        }

        let mode = *term.mode();
        let alt_screen = mode.contains(TermMode::ALT_SCREEN);
        let cursor_visible = mode.contains(TermMode::SHOW_CURSOR);
        let app_cursor = mode.contains(TermMode::APP_CURSOR);
        let bracketed_paste = mode.contains(TermMode::BRACKETED_PASTE);
        let mouse_mode = mode.intersects(TermMode::MOUSE_MODE);
        let sgr_mouse = mode.contains(TermMode::SGR_MOUSE);
        let cursor_point = grid.cursor.point;
        let cursor_row = cursor_point.line.0.clamp(0, rows.saturating_sub(1) as i32) as u16;
        let cursor_col = cursor_point.column.0.min(cols.saturating_sub(1)) as u16;

        let history_total = if alt_screen { 0 } else { grid.history_size() };
        let history_take = history_total.min(history_lines);
        let first_line = -(history_take as i32);
        let last_line = rows.saturating_sub(1) as i32;

        #[derive(Clone, Copy, PartialEq, Eq)]
        struct CellStyle {
            fg: Color,
            bg: Color,
            attrs: u8,
        }

        const ATTR_BOLD: u8 = 1 << 0;
        const ATTR_DIM: u8 = 1 << 1;
        const ATTR_ITALIC: u8 = 1 << 2;
        const ATTR_UNDERLINE: u8 = 1 << 3;
        const ATTR_INVERSE: u8 = 1 << 4;
        const ATTR_HIDDEN: u8 = 1 << 5;
        const ATTR_STRIKEOUT: u8 = 1 << 6;

        fn extract_attrs(flags: Flags) -> u8 {
            let mut attrs = 0;
            if flags.contains(Flags::BOLD) {
                attrs |= ATTR_BOLD;
            }
            if flags.contains(Flags::DIM) {
                attrs |= ATTR_DIM;
            }
            if flags.contains(Flags::ITALIC) {
                attrs |= ATTR_ITALIC;
            }
            if flags.intersects(
                Flags::UNDERLINE
                    | Flags::DOUBLE_UNDERLINE
                    | Flags::UNDERCURL
                    | Flags::DOTTED_UNDERLINE
                    | Flags::DASHED_UNDERLINE,
            ) {
                attrs |= ATTR_UNDERLINE;
            }
            if flags.contains(Flags::INVERSE) {
                attrs |= ATTR_INVERSE;
            }
            if flags.contains(Flags::HIDDEN) {
                attrs |= ATTR_HIDDEN;
            }
            if flags.contains(Flags::STRIKEOUT) {
                attrs |= ATTR_STRIKEOUT;
            }
            attrs
        }

        fn push_sgr_color(out: &mut String, color: Color, is_fg: bool) {
            match color {
                Color::Named(named) => {
                    let base = if is_fg { 30 } else { 40 };
                    let bright = if is_fg { 90 } else { 100 };
                    let code = match named {
                        NamedColor::Black | NamedColor::DimBlack => Some(base),
                        NamedColor::Red | NamedColor::DimRed => Some(base + 1),
                        NamedColor::Green | NamedColor::DimGreen => Some(base + 2),
                        NamedColor::Yellow | NamedColor::DimYellow => Some(base + 3),
                        NamedColor::Blue | NamedColor::DimBlue => Some(base + 4),
                        NamedColor::Magenta | NamedColor::DimMagenta => Some(base + 5),
                        NamedColor::Cyan | NamedColor::DimCyan => Some(base + 6),
                        NamedColor::White | NamedColor::DimWhite => Some(base + 7),
                        NamedColor::BrightBlack => Some(bright),
                        NamedColor::BrightRed => Some(bright + 1),
                        NamedColor::BrightGreen => Some(bright + 2),
                        NamedColor::BrightYellow => Some(bright + 3),
                        NamedColor::BrightBlue => Some(bright + 4),
                        NamedColor::BrightMagenta => Some(bright + 5),
                        NamedColor::BrightCyan => Some(bright + 6),
                        NamedColor::BrightWhite => Some(bright + 7),
                        _ => None,
                    };
                    if let Some(code) = code {
                        let _ = write!(out, ";{code}");
                    }
                }
                Color::Indexed(index) => {
                    let prefix = if is_fg { 38 } else { 48 };
                    let _ = write!(out, ";{prefix};5;{index}");
                }
                Color::Spec(rgb) => {
                    let prefix = if is_fg { 38 } else { 48 };
                    let _ = write!(out, ";{prefix};2;{};{};{}", rgb.r, rgb.g, rgb.b);
                }
            }
        }

        fn write_style(out: &mut String, style: CellStyle) {
            out.push_str("\x1b[0");
            if style.attrs & ATTR_BOLD != 0 {
                out.push_str(";1");
            }
            if style.attrs & ATTR_DIM != 0 {
                out.push_str(";2");
            }
            if style.attrs & ATTR_ITALIC != 0 {
                out.push_str(";3");
            }
            if style.attrs & ATTR_UNDERLINE != 0 {
                out.push_str(";4");
            }
            if style.attrs & ATTR_INVERSE != 0 {
                out.push_str(";7");
            }
            if style.attrs & ATTR_HIDDEN != 0 {
                out.push_str(";8");
            }
            if style.attrs & ATTR_STRIKEOUT != 0 {
                out.push_str(";9");
            }
            if style.fg != Color::Named(NamedColor::Foreground) {
                push_sgr_color(out, style.fg, true);
            }
            if style.bg != Color::Named(NamedColor::Background) {
                push_sgr_color(out, style.bg, false);
            }
            out.push('m');
        }

        let default_style = CellStyle {
            fg: Color::Named(NamedColor::Foreground),
            bg: Color::Named(NamedColor::Background),
            attrs: 0,
        };

        let line_count = (last_line - first_line + 1).max(0) as usize;
        let mut ansi = String::with_capacity(line_count * cols.min(256) + 128);
        let mut text = String::with_capacity(line_count * 64);

        if alt_screen {
            ansi.push_str("\x1b[?1049h\x1b[0m\x1b[2J\x1b[H\x1b[?25l");
        } else {
            ansi.push_str("\x1b[?1049l\x1b[0m\x1b[2J\x1b[3J\x1b[H\x1b[?25l");
        }

        let mut active_style = default_style;

        for line_idx in first_line..=last_line {
            let line = Line(line_idx);
            let last_cell_flags = grid[line][Column(cols - 1)].flags;
            let soft_wrap = !alt_screen
                && line_idx < last_line
                && last_cell_flags.contains(Flags::WRAPLINE)
                && !last_cell_flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);

            let ansi_end_col = if soft_wrap {
                cols
            } else {
                let mut end = cols;
                while end > 0 {
                    let cell = &grid[line][Column(end - 1)];
                    let attrs = extract_attrs(cell.flags);
                    let plain_space = cell.c == ' '
                        && cell.zerowidth().is_none()
                        && cell.bg == Color::Named(NamedColor::Background)
                        && (attrs & (ATTR_INVERSE | ATTR_UNDERLINE | ATTR_STRIKEOUT)) == 0
                        && !cell
                            .flags
                            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
                    if plain_space {
                        end -= 1;
                    } else {
                        break;
                    }
                }
                end
            };

            if alt_screen {
                if active_style != default_style {
                    ansi.push_str("\x1b[0m");
                    active_style = default_style;
                }
                let _ = write!(ansi, "\x1b[{};1H", line_idx + 1);
            }

            let mut text_line = String::new();
            for col in 0..ansi_end_col {
                let cell = &grid[line][Column(col)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let style = CellStyle {
                    fg: cell.fg,
                    bg: cell.bg,
                    attrs: extract_attrs(cell.flags),
                };
                if style != active_style {
                    write_style(&mut ansi, style);
                    active_style = style;
                }
                let ch = if cell.c.is_control() { ' ' } else { cell.c };
                ansi.push(ch);
                text_line.push(ch);
                if let Some(zerowidth) = cell.zerowidth() {
                    for &extra in zerowidth {
                        if !extra.is_control() {
                            ansi.push(extra);
                            text_line.push(extra);
                        }
                    }
                }
            }

            if !alt_screen && line_idx < last_line && !soft_wrap {
                if active_style != default_style {
                    ansi.push_str("\x1b[0m");
                    active_style = default_style;
                }
                ansi.push_str("\r\n");
            }

            if soft_wrap {
                text.push_str(&text_line);
            } else {
                text.push_str(text_line.trim_end_matches(' '));
                if line_idx < last_line {
                    text.push('\n');
                }
            }
        }

        if active_style != default_style {
            ansi.push_str("\x1b[0m");
        }
        ansi.push_str(if app_cursor { "\x1b[?1h" } else { "\x1b[?1l" });
        ansi.push_str(if bracketed_paste {
            "\x1b[?2004h"
        } else {
            "\x1b[?2004l"
        });
        ansi.push_str(if mouse_mode {
            "\x1b[?1000h"
        } else {
            "\x1b[?1000l"
        });
        ansi.push_str(if sgr_mouse {
            "\x1b[?1006h"
        } else {
            "\x1b[?1006l"
        });
        let _ = write!(ansi, "\x1b[{};{}H", cursor_row + 1, cursor_col + 1);
        if cursor_visible {
            ansi.push_str("\x1b[?25h");
        }

        Some(liteterm_native_api::PaneSnapshot {
            cols: u16::try_from(cols).unwrap_or(u16::MAX),
            rows: u16::try_from(rows).unwrap_or(u16::MAX),
            cursor_col,
            cursor_row,
            cursor_visible,
            alt_screen,
            app_cursor,
            bracketed_paste,
            mouse_mode,
            sgr_mouse,
            stream_id: self.api_stream_id,
            cursor: self.api_output_cursor,
            history_included: history_take,
            history_total,
            ansi,
            text,
        })
    }
}

pub enum VisualLinkProbe {
    Direct(crate::terminal_links::TerminalLink),
    RelativeCandidate {
        cells: Vec<crate::terminal_links::LinkCell>,
        logical_point_col: usize,
        underlined_span: Option<(usize, usize)>,
        foreground_pid: Option<u32>,
        shell_pid: Option<u32>,
    },
}

/// 在已释放终端锁的情况下完成相对路径/裸文件名候选的目录解析与存在性校验。
pub fn resolve_visual_link_probe(
    probe: VisualLinkProbe,
) -> Option<crate::terminal_links::TerminalLink> {
    match probe {
        VisualLinkProbe::Direct(link) => Some(link),
        VisualLinkProbe::RelativeCandidate {
            cells,
            logical_point_col,
            underlined_span,
            foreground_pid,
            shell_pid,
        } => {
            #[cfg(target_os = "linux")]
            {
                let cwd = foreground_pid
                    .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/cwd")).ok())
                    .filter(|cwd| cwd.is_dir())
                    .or_else(|| {
                        shell_pid
                            .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/cwd")).ok())
                            .filter(|cwd| cwd.is_dir())
                    })?;
                crate::terminal_links::resolve_local_relative_link(
                    &cells,
                    logical_point_col,
                    underlined_span,
                    &cwd,
                )
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = (
                    cells,
                    logical_point_col,
                    underlined_span,
                    foreground_pid,
                    shell_pid,
                );
                None
            }
        }
    }
}
