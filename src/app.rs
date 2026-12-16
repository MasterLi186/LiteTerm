use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) mod api_ops;
mod events;
mod layout;
mod pointer_motion;
mod render;
mod render_actions;
mod render_overlays;
mod runtime;
mod session;
mod tabs;
mod terminal_interaction;
mod ui_state;
mod user_events;
mod window_events;

pub(crate) use api_ops::*;

/// Linux 上 egui 界面的整体缩放（见 `App::new` 中的说明）。
#[cfg(target_os = "linux")]
const LINUX_UI_ZOOM_FACTOR: f32 = 1.15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SerialTerminalMenuState {
    Connecting,
    Connected,
    Disconnected,
}

/// 关闭确认对话框要执行的挂起操作。
pub(super) enum PendingTabClose {
    Tab(String),
    OtherTabs(String),
}

/// 用户主动关闭标签页时，若仍有前台程序在运行，展示二次确认。
pub(super) struct CloseTabConfirmation {
    pub(super) pending: PendingTabClose,
    pub(super) message: String,
}

pub(super) struct App {
    window: Option<Arc<Window>>,
    gpu: Option<GpuState>,
    renderer: Option<Renderer>,
    tab_manager: TabManager,
    sftp_workers: HashMap<String, sftp::SftpHandle>,
    file_browsers: HashMap<String, file_browser::FileBrowserState>,
    process_managers: HashMap<String, process_manager::ProcessManagerState>,
    network_details: HashMap<String, network_detail::NetworkDetailState>,
    remote_monitors: HashMap<monitor::MonitorKey, remote_monitor::RemoteMonitorHandle>,
    remote_monitor_params: HashMap<monitor::MonitorKey, ssh::ConnectionParams>,
    remote_monitor_generations: HashMap<monitor::MonitorKey, u64>,
    monitor_slots: HashMap<monitor::MonitorKey, monitor::MonitorSlot>,
    local_monitor_refresh: Option<mpsc::SyncSender<()>>,
    /// 后台本机监控采集开关：仅在窗口未最小化且界面展示本机监控/进程/网络页时开启。
    local_monitor_active: Arc<AtomicBool>,
    /// 后台光标闪烁开关：仅在窗口获焦、未最小化且终端启用闪烁时唤醒重绘。
    cursor_blink_active: Arc<AtomicBool>,
    /// 通知后台采集与光标闪烁线程随应用退出停止。
    background_threads_stop: Arc<AtomicBool>,
    next_remote_monitor_generation: u64,
    completion_request_id: u64,
    next_remote_image_upload_id: u64,
    pending_remote_image_uploads: HashMap<u64, (api::ApiResponseSender, bool)>,
    completion_popup_snapshot: Option<completion_popup::CompletionPopupSnapshot>,
    completion_popup_epoch: u64,
    zmodem_controls: HashMap<String, ZmodemControlSlot>,
    zmodem_views: HashMap<String, zmodem::ui::PaneZmodemView>,
    zmodem_settings_source: zmodem::runtime::RuntimeSettingsSource,
    next_zmodem_transfer_id: Option<u64>,
    adb_history_writer: adb_history::AdbHistoryWriter,
    cursor_visible: bool,
    last_render_time: Instant,
    /// 终端输出合并出帧：静默窗口内到达的多个读块只呈现一次。
    pending_terminal_redraw: Option<PendingTerminalRedraw>,
    /// 静默窗口/硬截止到期后，强制下一帧按最新终端状态重建（避免连续输出时
    /// 新读块立即重新挂起，导致终端 pane 一直被冻结）。
    force_terminal_render: bool,
    cursor_timer: Instant,
    startup_time: Instant,
    proxy: EventLoopProxy<UserEvent>,
    modifiers: Modifiers,
    // egui
    egui_ctx: egui::Context,
    egui_state: Option<egui_winit::State>,
    egui_renderer: Option<egui_wgpu::Renderer>,
    sidebar: Sidebar,
    sidebar_width: f32,
    tab_bar_height: f32,
    command_bar: command_bar::CommandBar,
    command_bar_height: f32,
    // Mouse state
    left_mouse_gesture: Option<LeftMouseGesture>,
    left_mouse_pane_id: Option<PaneId>,
    dragged_split: Option<DraggedSplit>,
    drag_upload: drag_upload::DragUploadState,
    drag_upload_transfer_ids: HashSet<String>,
    pane_layout: LayoutSnapshot,
    /// Last winit cursor position in physical surface pixels.
    mouse_position: (f64, f64),
    terminal_wheel_accumulator: TerminalWheelAccumulator,
    terminal_wheel_pane_id: Option<PaneId>,
    /// Ctrl+滚轮字号缩放的像素滚动余量（触控板平滑滚动用）。
    font_zoom_remainder: f32,
    selection_auto_scroll_lines: i32,
    selection_auto_scroll_at: Instant,
    pending_terminal_link: Option<(String, String, terminal_links::TerminalLink)>,
    hovered_link_cache: Option<(String, String, (usize, usize), (u64, usize), bool)>,
    clipboard: Option<arboard::Clipboard>,
    // Click detection
    last_click_time: Instant,
    last_click_pos: (usize, usize),
    click_state: ClickState,
    // 终端右键菜单
    show_terminal_menu: bool,
    terminal_menu_pos: egui::Pos2,
    terminal_menu_ignore_pointer_press_once: bool,
    // 窗口焦点与最小化状态
    window_focused: bool,
    window_minimized: bool,
    // 设置
    settings: settings::Settings,
    settings_panel: settings_panel::SettingsPanel,
    new_tab_selector: new_tab_selector::NewTabSelector,
    close_tab_confirmation: Option<CloseTabConfirmation>,
    tab_rename_dialog: tab_bar::TabRenameDialog,
    tab_drag_state: tab_bar::TabDragState,
    pending_window_drag_origin: Option<(f64, f64)>,
    window_resize_interaction: Option<WindowResizeInteraction>,
    pending_workspace_session: Option<workspace_session::WorkspaceSession>,
    workspace_session_saved: bool,
    /// 上次退出时记录的窗口状态（尺寸与最大化），用于创建窗口。
    window_state: window_state::WindowState,
    /// 最近一次处于正常（非最大化/全屏）状态时的逻辑尺寸，退出时写回。
    window_normal_size: Option<(f32, f32)>,
    window_state_saved: bool,
    batch_dialog: batch_command::BatchCommandDialog,
    tunnel_registry: tunnel::TunnelRegistry,
    tunnel_manager: tunnel_manager::TunnelManager,
    recordings: recording::RecordingRegistry,
    terminal_logs: terminal_log::TerminalLogRegistry,
    recording_dialog: recording::RecordingDialog,
    recording_playbacks: HashMap<String, recording::PlaybackState>,
    settings_load_warning: Option<String>,
    /// Request focus on the search query TextEdit next frame.
    search_request_focus: bool,
    /// Defense-in-depth: search TextEdit owns keyboard (suppresses PTY keys).
    search_field_owns_focus: bool,
    /// Native IME composition / duplicate-suppression state (pure machine in `ime`).
    ime: ime::ImeState,
    /// Terminal pane that owned the currently active preedit.
    ime_terminal_owner: Option<TerminalImeIdentity>,
    terminal_notice: Option<String>,
    api_outputs: api::OutputRegistry,
    api_streams: HashMap<String, (String, u64)>,
    api_ephemeral_tabs: HashSet<String>,
    /// 远程 Web 端显式接管的面板 PTY 尺寸（pane_id -> (ws_owner_id, cols, rows)）。
    remote_resize_overrides: HashMap<String, (u64, u16, u16)>,
    /// 桌面端最近一次计算得到的面板网格尺寸，用于远程释放尺寸同步时立即还原。
    last_desktop_pane_sizes: HashMap<String, (u16, u16)>,
    api_server: Option<HttpApiServer>,
    remote_controller: remote::RemoteController,
    /// Custom title-bar close button requests a normal event-loop shutdown.
    exit_requested: bool,
}

/// 终端输出合并出帧的挂起状态。
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingTerminalRedraw {
    /// 自首次挂起后允许的最晚出帧时间（持续输出时兜底）。
    hard_due: Instant,
    /// 最近一次终端数据到达后的静默窗口截止时间。
    quiet_until: Instant,
}

/// 终端数据到达后的静默窗口；窗口内到达的后续读块并入同一帧。
const TERMINAL_REDRAW_QUIET: Duration = Duration::from_millis(20);
/// 持续输出时允许的最长合并时间，保证画面不会因静默窗口无限延后。
const TERMINAL_REDRAW_MAX_DELAY: Duration = Duration::from_millis(32);

impl App {
    pub(super) fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        let (settings, settings_load_warning) = match settings::Settings::load() {
            Ok(mut settings) => {
                let warnings = settings.sanitize_loaded();
                let warning = settings::format_settings_load_warnings(&warnings);
                let warning = if warning.is_empty() {
                    None
                } else {
                    log::warn!("[SETTINGS] {warning}");
                    Some(warning)
                };
                (settings, warning)
            }
            Err(e) => {
                let warning = format!("加载设置失败，已使用默认值：{e}");
                log::warn!("[SETTINGS] {warning}");
                (settings::Settings::default(), Some(warning))
            }
        };
        let initial_zmodem_settings = zmodem_runtime_settings(&settings).unwrap_or_else(|_| {
            zmodem::runtime::RuntimeSettings {
                enabled: false,
                auto_detect: settings.zmodem.auto_detect,
                receive_directory: std::env::temp_dir(),
                transfer_timeout: Some(Duration::from_secs(settings.zmodem.timeout_secs.into())),
            }
        });
        let zmodem_settings_source =
            zmodem::runtime::RuntimeSettingsSource::new(initial_zmodem_settings);
        let api_outputs = api::OutputRegistry::new();
        let (api_server, api_start_warning) = match HttpApiServer::start(
            api::ApiServerConfig::default(),
            proxy.clone(),
            api_outputs.clone(),
        ) {
            Ok(server) => (Some(server), None),
            Err(error) => {
                log::warn!("{error}");
                (
                    None,
                    Some("HTTP API 未能启动，图形终端仍可正常使用".to_string()),
                )
            }
        };
        let mut remote_controller =
            remote::RemoteController::new(proxy.clone(), api_outputs.clone());
        remote_controller.apply_settings(&settings.remote);
        let mut sidebar = Sidebar::new();
        sidebar.width = settings.appearance.sidebar_width as f32;
        sidebar.visible = settings.appearance.show_sidebar;
        let sidebar_width = if sidebar.visible { sidebar.width } else { 0.0 };
        let pending_workspace_session = match workspace_session::WorkspaceSession::load() {
            Ok(session) => Some(session),
            Err(error) => {
                log::warn!("加载上次标签页会话失败：{error}");
                None
            }
        };
        let initial_window_state = match window_state::WindowState::load() {
            Ok(state) => state,
            Err(error) => {
                log::warn!("加载窗口状态失败：{error}");
                window_state::WindowState::default()
            }
        };
        let window_normal_size = Some((initial_window_state.width, initial_window_state.height));
        Self {
            window: None,
            gpu: None,
            renderer: None,
            tab_manager: TabManager::new(),
            sftp_workers: HashMap::new(),
            file_browsers: HashMap::new(),
            process_managers: HashMap::new(),
            network_details: HashMap::new(),
            remote_monitors: HashMap::new(),
            remote_monitor_params: HashMap::new(),
            remote_monitor_generations: HashMap::new(),
            monitor_slots: HashMap::new(),
            local_monitor_refresh: None,
            local_monitor_active: Arc::new(AtomicBool::new(false)),
            cursor_blink_active: Arc::new(AtomicBool::new(false)),
            background_threads_stop: Arc::new(AtomicBool::new(false)),
            next_remote_monitor_generation: 0,
            completion_request_id: 0,
            next_remote_image_upload_id: 0,
            pending_remote_image_uploads: HashMap::new(),
            completion_popup_snapshot: None,
            completion_popup_epoch: 0,
            zmodem_controls: HashMap::new(),
            zmodem_views: HashMap::new(),
            zmodem_settings_source,
            next_zmodem_transfer_id: Some(1),
            adb_history_writer: adb_history::AdbHistoryWriter::start(),
            cursor_visible: true,
            cursor_timer: Instant::now(),
            last_render_time: Instant::now(),
            pending_terminal_redraw: None,
            force_terminal_render: false,
            startup_time: Instant::now(),
            proxy,
            modifiers: Modifiers::default(),
            egui_ctx: {
                let ctx = egui::Context::default();
                let mut fonts = egui::FontDefinitions::default();
                if let Some(font_path) = crate::font_support::find_cjk_font() {
                    if let Ok(font_data) = std::fs::read(&font_path) {
                        // from_owned 时 epaint 解析字体会再 clone 一份整个文件（微软雅黑约 19MB）；
                        // 改用 'static 借用避免重复。字体整个进程期间都在用，且只加载这一次，泄漏不会累积。
                        let font_data: &'static [u8] = Box::leak(font_data.into_boxed_slice());
                        // 比例字体与等宽字体的首选字体度量不同，各注册一份（共用同一份字体字节），
                        // 分别校正基线，使中文与英文/数字在同一基线上。
                        for (family, key) in [
                            (egui::FontFamily::Proportional, "liteterm_cjk"),
                            (egui::FontFamily::Monospace, "liteterm_cjk_mono"),
                        ] {
                            let tweak = crate::font_support::egui_fallback_tweak(
                                &fonts, &family, font_data,
                            );
                            log::debug!(
                                "CJK UI 字体基线校正 {family:?}: y_offset_factor={:.4}",
                                tweak.y_offset_factor
                            );
                            fonts.font_data.insert(
                                key.to_owned(),
                                egui::FontData::from_static(font_data).tweak(tweak).into(),
                            );
                            fonts
                                .families
                                .entry(family)
                                .or_default()
                                .push(key.to_owned());
                        }
                        log::debug!("加载 CJK UI 字体：{}", font_path.display());
                    } else {
                        log::debug!("读取 CJK UI 字体失败：{}", font_path.display());
                    }
                }
                ctx.set_fonts(fonts);
                // GNOME 界面字体是 Ubuntu Sans 11pt（≈14.7 逻辑像素），egui 控件按 ≈12.5 设计，
                // Linux 上整体放大一档以贴近系统原生应用；zoom 同时缩放文字与布局，
                // 不影响终端字号（终端按设置字号 × 窗口缩放比绘制）。
                #[cfg(target_os = "linux")]
                ctx.set_zoom_factor(LINUX_UI_ZOOM_FACTOR);
                ctx
            },
            egui_state: None,
            egui_renderer: None,
            sidebar,
            sidebar_width,
            tab_bar_height: tab_bar::TAB_BAR_HEIGHT,
            command_bar: command_bar::CommandBar::new(),
            command_bar_height: command_bar::COMMAND_BAR_HEIGHT,
            left_mouse_gesture: None,
            left_mouse_pane_id: None,
            dragged_split: None,
            drag_upload: drag_upload::DragUploadState::default(),
            drag_upload_transfer_ids: HashSet::new(),
            pane_layout: LayoutSnapshot::default(),
            mouse_position: (0.0, 0.0),
            terminal_wheel_accumulator: TerminalWheelAccumulator::default(),
            terminal_wheel_pane_id: None,
            font_zoom_remainder: 0.0,
            selection_auto_scroll_lines: 0,
            selection_auto_scroll_at: Instant::now(),
            pending_terminal_link: None,
            hovered_link_cache: None,
            clipboard: arboard::Clipboard::new().ok(),
            last_click_time: Instant::now() - std::time::Duration::from_secs(10),
            last_click_pos: (0, 0),
            click_state: ClickState::None,
            show_terminal_menu: false,
            terminal_menu_pos: egui::Pos2::ZERO,
            terminal_menu_ignore_pointer_press_once: false,
            window_focused: true,
            window_minimized: false,
            settings,
            settings_panel: settings_panel::SettingsPanel::default(),
            new_tab_selector: new_tab_selector::NewTabSelector::new(),
            close_tab_confirmation: None,
            tab_rename_dialog: tab_bar::TabRenameDialog::default(),
            tab_drag_state: tab_bar::TabDragState::default(),
            pending_window_drag_origin: None,
            window_resize_interaction: None,
            pending_workspace_session,
            workspace_session_saved: false,
            window_state: initial_window_state,
            window_normal_size,
            window_state_saved: false,
            batch_dialog: batch_command::BatchCommandDialog::default(),
            tunnel_registry: tunnel::TunnelRegistry::new(),
            tunnel_manager: tunnel_manager::TunnelManager::new(),
            recordings: recording::RecordingRegistry::default(),
            terminal_logs: terminal_log::TerminalLogRegistry::default(),
            recording_dialog: recording::RecordingDialog::default(),
            recording_playbacks: HashMap::new(),
            settings_load_warning,
            search_request_focus: false,
            search_field_owns_focus: false,
            ime: ime::ImeState::default(),
            ime_terminal_owner: None,
            terminal_notice: api_start_warning,
            api_outputs,
            api_streams: HashMap::new(),
            api_ephemeral_tabs: HashSet::new(),
            remote_resize_overrides: HashMap::new(),
            last_desktop_pane_sizes: HashMap::new(),
            api_server,
            remote_controller,
            exit_requested: false,
        }
    }
}
