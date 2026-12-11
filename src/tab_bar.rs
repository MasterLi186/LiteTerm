use crate::tab_manager::{PaneStatus, Tab, TabManager, TabPlacement, TabType, MAX_TAB_LABEL_CHARS};
use egui;

/// 标签右侧关闭按钮的宽度。
const CLOSE_SIZE: f32 = 20.0;
/// 最大化标签还原图标的命中宽度（在关闭按钮左侧）。
const RESTORE_SIZE: f32 = 20.0;
/// 图标与标签右边缘之间的留白，避免误触。
const TAB_EDGE_GAP: f32 = 2.0;
/// 标签文字的左边距（在类型圆点之后）。
const TAB_LABEL_LEFT: f32 = 22.0;
/// 标签文字裁剪区的左边界。
const TAB_LABEL_CLIP_LEFT: f32 = 20.0;
/// 面板最大化状态的强调色（与新建标签页弹窗的强调色一致）。
const ACCENT_MAXIMIZED: egui::Color32 = egui::Color32::from_rgb(0x00, 0xd4, 0xff);
/// 最大化标签底部的指示条高度。
const MAXIMIZED_BAR_HEIGHT: f32 = 2.0;

pub enum TabBarAction {
    None,
    SwitchTo(usize),
    RestoreMaximized(usize),
    Close(usize),
    CloseOthers(usize),
    Duplicate(usize),
    Rename(usize),
    Reconnect(usize),
    Reorder {
        dragged_id: String,
        target_id: String,
        placement: TabPlacement,
    },
    OpenBatch,
    OpenTunnels,
    OpenSettings,
    ToggleSidebar,
    NewTab,
    ToggleMaximize,
    MinimizeWindow,
    CloseWindow,
}

#[derive(Default, Debug)]
pub struct TabDragState {
    dragged_id: Option<String>,
    insertion: Option<(String, TabPlacement, f32)>,
    title_drag_rect: Option<egui::Rect>,
}

impl TabDragState {
    pub(crate) fn title_drag_contains(&self, position: egui::Pos2) -> bool {
        self.title_drag_rect
            .is_some_and(|rect| rect.contains(position))
    }
}

pub const TAB_BAR_HEIGHT: f32 = 38.0;
const TITLE_ACTION_WIDTH: f32 = 40.0;
const TITLE_ACTIONS_RESERVED_WIDTH: f32 = 210.0;
/// 使用系统窗口按钮时右侧只保留“工具/设置”两个按钮的宽度。
const TITLE_ACTIONS_RESERVED_WIDTH_SYSTEM_CONTROLS: f32 = 2.0 * TITLE_ACTION_WIDTH + 2.0;
/// macOS 系统标题栏高度；红黄绿按钮位于窗口左上角 x 7..61、y 6..22（逻辑像素）。
pub const MACOS_TITLEBAR_HEIGHT: f32 = 28.0;
/// 侧边栏隐藏时标签栏左侧为红黄绿按钮让出的宽度。
const MACOS_TRAFFIC_LIGHTS_WIDTH: f32 = 72.0;
/// 标签栏最左侧“显示/隐藏侧边栏”按钮的宽度。
const SIDEBAR_TOGGLE_WIDTH: f32 = 34.0;
const TAB_ITEM_SPACING: f32 = 2.0;
const TAB_PLUS_WIDTH: f32 = 42.0;
const TAB_WIDTH_MIN: f32 = 72.0;
const TAB_WIDTH_MAX: f32 = 176.0;
/// 标签名较长（例如 SSH 的 3 级 cwd）时允许的更大宽度上限；
/// 只有内容确实需要且标签栏空间足够时才扩展。
const TAB_WIDTH_MAX_EXPANDED: f32 = 320.0;

/// Compute a tab width that fills the tab strip without encroaching on the
/// fixed action area at the right side of the title bar.
///
/// `TAB_WIDTH_MIN` is the preferred lower bound for normal layouts. If the
/// window is narrower than that allows, the width is reduced further instead
/// of allowing the tab row to overlap the global controls.
fn responsive_tab_width(strip_width: f32, tab_count: usize) -> f32 {
    if tab_count == 0 {
        return TAB_WIDTH_MAX;
    }

    let count = tab_count as f32;
    let gaps = count * TAB_ITEM_SPACING;
    let fitting_width = (strip_width - TAB_PLUS_WIDTH - gaps).max(0.0) / count;
    if fitting_width >= TAB_WIDTH_MIN {
        fitting_width.min(TAB_WIDTH_MAX)
    } else {
        fitting_width
    }
}

/// 标签宽度：默认沿用 `responsive_tab_width`；如果最长标签内容放不下，
/// 在标签栏空间允许时扩展到内容所需宽度（上限 `TAB_WIDTH_MAX_EXPANDED`）。
/// 这样短标签保持原宽度，长路径（如 SSH 的 3 级 cwd）才有机会完整显示。
fn tab_width_for_labels(strip_width: f32, tab_count: usize, max_label_width: f32) -> f32 {
    let base = responsive_tab_width(strip_width, tab_count);
    if tab_count == 0 {
        return base;
    }
    let count = tab_count as f32;
    let gaps = count * TAB_ITEM_SPACING;
    let fitting_width = (strip_width - TAB_PLUS_WIDTH - gaps).max(0.0) / count;
    let needed = max_label_width + TAB_LABEL_LEFT + CLOSE_SIZE + TAB_EDGE_GAP + 4.0;
    base.max(needed.min(TAB_WIDTH_MAX_EXPANDED).min(fitting_width))
}

const TAB_LABEL_ELLIPSIS: &str = "…";
/// SSH 标签名与动态后缀（当前目录/终端标题）之间的分隔符。
const TAB_LABEL_DETAIL_SEPARATOR: &str = " · ";

/// 标签栏上显示的完整文本：有动态后缀时为「标签名 · 后缀」。
fn tab_display_label(tab: &Tab) -> String {
    match &tab.label_detail {
        Some(detail) => format!("{}{TAB_LABEL_DETAIL_SEPARATOR}{detail}", tab.label),
        None => tab.label.clone(),
    }
}

/// 带后缀的标签放不下时先省略后缀（仍从左侧省略，保留目录末尾），标签名
/// 保持完整，多个 SSH 标签才分得清；连接名本身都放不下时只显示连接名，
/// 从右侧省略。没有后缀时沿用 `elide_tab_label_left`。
fn elide_tab_label_with_detail(
    painter: &egui::Painter,
    label: &str,
    detail: Option<&str>,
    font_id: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> String {
    let Some(detail) = detail else {
        return elide_tab_label_left(painter, label, font_id, color, max_width);
    };
    let text_width = |text: &str| {
        painter
            .layout_no_wrap(text.to_owned(), font_id.clone(), color)
            .size()
            .x
    };
    let prefix = format!("{label}{TAB_LABEL_DETAIL_SEPARATOR}");
    let full = format!("{prefix}{detail}");
    if text_width(&full) <= max_width {
        return full;
    }
    let detail_width = max_width - text_width(&prefix);
    // 后缀只剩一个省略号时没有信息量，不如把空间都留给连接名。
    if detail_width >= text_width(TAB_LABEL_ELLIPSIS) * 3.0 {
        let detail = elide_tab_label_left(painter, detail, font_id.clone(), color, detail_width);
        return format!("{prefix}{detail}");
    }
    elide_tab_label_right(painter, label, font_id, color, max_width)
}

/// 标签名放不下时从右侧省略，保留开头：`RTX40…`。
fn elide_tab_label_right(
    painter: &egui::Painter,
    label: &str,
    font_id: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> String {
    let full = painter.layout_no_wrap(label.to_owned(), font_id.clone(), color);
    if full.size().x <= max_width {
        return label.to_owned();
    }
    let ellipsis_width = painter
        .layout_no_wrap(TAB_LABEL_ELLIPSIS.to_owned(), font_id, color)
        .size()
        .x;
    let target = (max_width - ellipsis_width).max(0.0);
    let cursor = full.cursor_from_pos(egui::vec2(target, full.size().y * 0.5));
    let end = cursor.ccursor.index.min(label.chars().count());
    let head: String = label.chars().take(end).collect();
    format!("{head}{TAB_LABEL_ELLIPSIS}")
}

/// 标签名放不下时从左侧省略，优先保留路径末尾（当前目录最重要）：
/// `[……]aosp15/build/bazel`。能放下时保持原样。
fn elide_tab_label_left(
    painter: &egui::Painter,
    label: &str,
    font_id: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> String {
    let full = painter.layout_no_wrap(label.to_owned(), font_id.clone(), color);
    if full.size().x <= max_width {
        return label.to_owned();
    }
    const ELLIPSIS: &str = "…";
    let ellipsis_width = painter
        .layout_no_wrap(ELLIPSIS.to_owned(), font_id, color)
        .size()
        .x;
    let target = (max_width - ellipsis_width).max(0.0);
    let cursor = full.cursor_from_pos(egui::vec2(
        (full.size().x - target).max(0.0),
        full.size().y * 0.5,
    ));
    let total = label.chars().count();
    let start = cursor.ccursor.index.min(total);
    let tail: String = label.chars().skip(start).collect();
    format!("{ELLIPSIS}{tail}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabRenameRequest {
    pub tab_id: String,
    pub label: String,
}

#[derive(Default)]
pub struct TabRenameDialog {
    target_id: Option<String>,
    value: String,
    request_focus: bool,
    ime_composing: bool,
}

impl TabRenameDialog {
    pub fn open(&mut self, tab_id: String, label: String) {
        self.target_id = Some(tab_id);
        self.value = label;
        self.request_focus = true;
        self.ime_composing = false;
    }

    pub fn is_open(&self) -> bool {
        self.target_id.is_some()
    }

    fn close(&mut self) {
        self.target_id = None;
        self.value.clear();
        self.request_focus = false;
        self.ime_composing = false;
    }

    pub fn render(&mut self, ctx: &egui::Context) -> Option<TabRenameRequest> {
        let target_id = self.target_id.as_ref()?.clone();
        let (escape_pressed, enter_pressed) = ctx.input_mut(|input| {
            let mut ime_active_this_frame = self.ime_composing;
            for event in &input.events {
                if let egui::Event::Ime(ime_event) = event {
                    match ime_event {
                        egui::ImeEvent::Preedit(text) => {
                            self.ime_composing = !text.is_empty();
                            ime_active_this_frame = true;
                        }
                        egui::ImeEvent::Commit(_) => {
                            self.ime_composing = false;
                            ime_active_this_frame = true;
                        }
                        egui::ImeEvent::Disabled => {
                            self.ime_composing = false;
                        }
                        egui::ImeEvent::Enabled => {}
                    }
                }
            }
            if ime_active_this_frame {
                return (false, false);
            }
            let escape = input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            let enter = input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            (escape, enter)
        });
        let screen = ctx.input(|input| input.screen_rect);
        let mut submit = false;
        let mut cancel = escape_pressed;

        egui::Area::new(egui::Id::new("tab_rename_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .sense(egui::Sense::click())
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 110),
                );
            });

        egui::Window::new(crate::i18n::tr("重命名标签页").into_owned())
            .id(egui::Id::new("tab_rename_dialog"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .fixed_size(egui::vec2(360.0, 124.0))
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::tr("标签名称").into_owned())
                        .size(12.0)
                        .color(egui::Color32::from_rgb(0x8b, 0x94, 0x9e)),
                );
                let response = ui.add_sized(
                    egui::vec2(ui.available_width(), 28.0),
                    egui::TextEdit::singleline(&mut self.value)
                        .desired_width(f32::INFINITY)
                        .char_limit(MAX_TAB_LABEL_CHARS)
                        .text_color(egui::Color32::from_rgb(0xe6, 0xed, 0xf3))
                        .margin(egui::Margin::symmetric(8, 4)),
                );
                if self.request_focus {
                    response.request_focus();
                    if let Some(mut edit_state) = egui::TextEdit::load_state(ui.ctx(), response.id)
                    {
                        edit_state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(self.value.chars().count()),
                            )));
                        egui::TextEdit::store_state(ui.ctx(), response.id, edit_state);
                    }
                    self.request_focus = false;
                }

                let valid = !self.value.trim().is_empty();
                if enter_pressed && valid {
                    submit = true;
                }
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            valid,
                            egui::Button::new(crate::i18n::tr("确定").into_owned()),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                    if ui.button(crate::i18n::tr("取消").into_owned()).clicked() {
                        cancel = true;
                    }
                });
            });

        if cancel {
            self.close();
            return None;
        }
        if submit {
            let request = TabRenameRequest {
                tab_id: target_id,
                label: self.value.clone(),
            };
            self.close();
            return Some(request);
        }
        None
    }
}

/// 右键菜单状态
struct ContextMenuState {
    tab_idx: usize,
    capabilities: ContextMenuCapabilities,
}

#[derive(Clone, Copy)]
struct ContextMenuCapabilities {
    can_duplicate_terminal: bool,
    can_reconnect: bool,
}

fn context_menu_capabilities(tab_type: &TabType) -> ContextMenuCapabilities {
    ContextMenuCapabilities {
        can_duplicate_terminal: matches!(tab_type, TabType::Local { .. } | TabType::Ssh { .. }),
        can_reconnect: matches!(tab_type, TabType::Ssh { .. } | TabType::Serial { .. }),
    }
}

fn tab_dot_color(tab_type: &TabType, status: &PaneStatus) -> egui::Color32 {
    // 会话已经结束（本地 shell 退出 / 远端断开）：所有类型统一红点提示。
    if matches!(status, PaneStatus::Exited(_)) {
        return egui::Color32::from_rgb(0xf8, 0x51, 0x49);
    }
    match tab_type {
        TabType::Local { .. } => egui::Color32::from_rgb(0x3f, 0xb9, 0x50),
        TabType::Ssh { .. } => egui::Color32::from_rgb(0x00, 0xd4, 0xff),
        TabType::Process { .. } => egui::Color32::from_rgb(0xbc, 0x8c, 0xff),
        TabType::Network { .. } => egui::Color32::from_rgb(0xbc, 0x8c, 0xff),
        TabType::Serial { .. } => match status {
            PaneStatus::Connected => egui::Color32::from_rgb(0x3f, 0xb9, 0x50),
            PaneStatus::Connecting => egui::Color32::from_rgb(0xf1, 0xc4, 0x0f),
            PaneStatus::Idle => egui::Color32::from_rgb(0x6e, 0x76, 0x81),
            PaneStatus::Failed(_) | PaneStatus::Exited(_) => {
                egui::Color32::from_rgb(0xf8, 0x51, 0x49)
            }
        },
        TabType::Recording { .. } => egui::Color32::from_rgb(0xff, 0x7b, 0x72),
        TabType::Settings => egui::Color32::from_rgb(0x40, 0xcb, 0xd9),
    }
}

/// 绘制“还原最大化”图标：两个重叠的方框。
fn paint_restore_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    color: egui::Color32,
    background: egui::Color32,
) {
    let stroke = egui::Stroke::new(1.2, color);
    let radius = egui::CornerRadius::same(1);
    let back = egui::Rect::from_center_size(center + egui::vec2(2.0, -2.0), egui::vec2(8.0, 8.0));
    let front = egui::Rect::from_center_size(center + egui::vec2(-1.5, 1.5), egui::vec2(8.0, 8.0));
    painter.rect_stroke(back, radius, stroke, egui::StrokeKind::Inside);
    painter.rect_filled(front, radius, background);
    painter.rect_stroke(front, radius, stroke, egui::StrokeKind::Inside);
}

#[derive(Clone, Copy)]
enum TopActionIcon {
    Tools,
    Settings,
}

#[derive(Clone, Copy)]
enum WindowActionIcon {
    Minimize,
    Maximize,
    Close,
}

fn window_action_button(ui: &mut egui::Ui, icon: WindowActionIcon) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(TITLE_ACTION_WIDTH, TAB_BAR_HEIGHT),
        egui::Sense::click(),
    );
    let hovered = response.hovered();
    let close = matches!(icon, WindowActionIcon::Close);
    if hovered {
        ui.painter().rect_filled(
            rect,
            0.0,
            if close {
                egui::Color32::from_rgb(0xc4, 0x2b, 0x1c)
            } else {
                egui::Color32::from_rgb(0x2a, 0x31, 0x3a)
            },
        );
    }
    let color = if hovered {
        egui::Color32::WHITE
    } else {
        egui::Color32::from_rgb(0xb7, 0xc0, 0xca)
    };
    let stroke = egui::Stroke::new(1.2, color);
    let center = rect.center();
    match icon {
        WindowActionIcon::Minimize => {
            ui.painter().line_segment(
                [
                    center + egui::vec2(-6.0, 3.0),
                    center + egui::vec2(6.0, 3.0),
                ],
                stroke,
            );
        }
        WindowActionIcon::Maximize => {
            ui.painter().rect_stroke(
                egui::Rect::from_center_size(center, egui::vec2(11.0, 10.0)),
                0.0,
                stroke,
                egui::epaint::StrokeKind::Inside,
            );
        }
        WindowActionIcon::Close => {
            ui.painter().line_segment(
                [
                    center + egui::vec2(-5.0, -5.0),
                    center + egui::vec2(5.0, 5.0),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    center + egui::vec2(5.0, -5.0),
                    center + egui::vec2(-5.0, 5.0),
                ],
                stroke,
            );
        }
    }
    response
}

fn top_action_button(
    ui: &mut egui::Ui,
    icon: TopActionIcon,
    tooltip: &'static str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(TITLE_ACTION_WIDTH, TAB_BAR_HEIGHT),
        egui::Sense::click(),
    );
    let response = response.on_hover_text(crate::i18n::tr(tooltip).into_owned());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, 0.0, egui::Color32::from_rgb(0x2a, 0x31, 0x3a));
    }
    let color = if response.hovered() {
        egui::Color32::from_rgb(0x00, 0xd4, 0xff)
    } else {
        egui::Color32::from_rgb(0x8b, 0x94, 0x9e)
    };
    let stroke = egui::Stroke::new(1.25, color);
    let center = rect.center();
    match icon {
        TopActionIcon::Tools => {
            let body =
                egui::Rect::from_center_size(center + egui::vec2(0.0, 2.0), egui::vec2(15.0, 10.0));
            ui.painter()
                .rect_stroke(body, 2.0, stroke, egui::epaint::StrokeKind::Inside);
            ui.painter().line_segment(
                [
                    center + egui::vec2(-4.0, -5.0),
                    center + egui::vec2(-2.0, -7.0),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    center + egui::vec2(-2.0, -7.0),
                    center + egui::vec2(2.0, -7.0),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    center + egui::vec2(2.0, -7.0),
                    center + egui::vec2(4.0, -5.0),
                ],
                stroke,
            );
        }
        TopActionIcon::Settings => {
            ui.painter().text(
                center,
                egui::Align2::CENTER_CENTER,
                "⚙",
                egui::FontId::proportional(15.0),
                color,
            );
        }
    }
    response
}

/// 侧边栏开关图标：外框 + 左侧分栏线；侧边栏可见时填充左栏。
fn sidebar_toggle_button(ui: &mut egui::Ui, rect: egui::Rect, sidebar_visible: bool) -> bool {
    let response = ui.interact(
        rect,
        egui::Id::new("tab_bar_sidebar_toggle"),
        egui::Sense::click(),
    );
    let tooltip = if sidebar_visible {
        "隐藏侧边栏"
    } else {
        "显示侧边栏"
    };
    let response = response.on_hover_text(crate::i18n::tr(tooltip).into_owned());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, 0.0, egui::Color32::from_rgb(0x2a, 0x31, 0x3a));
    }
    let color = if response.hovered() {
        egui::Color32::from_rgb(0x00, 0xd4, 0xff)
    } else {
        egui::Color32::from_rgb(0x8b, 0x94, 0x9e)
    };
    let frame = egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 13.0));
    let divider_x = frame.left() + 5.0;
    if sidebar_visible {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(frame.left_top(), egui::pos2(divider_x, frame.bottom())),
            2.0,
            color,
        );
    }
    ui.painter().rect_stroke(
        frame,
        2.0,
        egui::Stroke::new(1.25_f32, color),
        egui::epaint::StrokeKind::Inside,
    );
    ui.painter().line_segment(
        [
            egui::pos2(divider_x, frame.top()),
            egui::pos2(divider_x, frame.bottom()),
        ],
        egui::Stroke::new(1.25_f32, color),
    );
    response.clicked()
}

pub fn render_tab_bar(
    ctx: &egui::Context,
    tab_manager: &TabManager,
    drag: &mut TabDragState,
    sidebar_visible: bool,
    system_window_controls: bool,
    reserve_traffic_lights: bool,
) -> TabBarAction {
    let mut action = TabBarAction::None;
    drag.title_drag_rect = None;
    let actions_reserved_width = if system_window_controls {
        TITLE_ACTIONS_RESERVED_WIDTH_SYSTEM_CONTROLS
    } else {
        TITLE_ACTIONS_RESERVED_WIDTH
    };

    // 持久化的右键菜单状态
    let menu_id = egui::Id::new("tab_context_menu");
    let mut show_menu: Option<ContextMenuState> = None;

    egui::TopBottomPanel::top("tab_bar")
        .exact_height(TAB_BAR_HEIGHT)
        .frame(
            egui::Frame::new()
                .fill(egui::Color32::from_rgb(0x16, 0x1b, 0x22))
                .inner_margin(egui::Margin::symmetric(4, 0)),
        )
        .show(ctx, |ui| {
            let panel_rect = ui.max_rect();
            let tabs_right =
                (panel_rect.right() - actions_reserved_width).max(panel_rect.left() + 1.0);
            // 侧边栏隐藏时标签栏顶到窗口左边，需避开 macOS 红黄绿按钮。
            let toggle_left = if reserve_traffic_lights && !sidebar_visible {
                (panel_rect.left() + MACOS_TRAFFIC_LIGHTS_WIDTH).min(tabs_right - 2.0)
            } else {
                panel_rect.left()
            };
            let toggle_right = (toggle_left + SIDEBAR_TOGGLE_WIDTH).min(tabs_right - 1.0);
            let toggle_rect = egui::Rect::from_min_max(
                egui::pos2(toggle_left, panel_rect.top()),
                egui::pos2(toggle_right, panel_rect.bottom()),
            );
            if sidebar_toggle_button(ui, toggle_rect, sidebar_visible) {
                action = TabBarAction::ToggleSidebar;
            }
            let tabs_rect = egui::Rect::from_min_max(
                egui::pos2(toggle_right, panel_rect.top()),
                egui::pos2(tabs_right, panel_rect.bottom()),
            );
            let controls_rect = egui::Rect::from_min_max(
                egui::pos2(tabs_right, panel_rect.top()),
                panel_rect.right_bottom(),
            );
            ui.painter().rect_filled(
                controls_rect,
                0.0,
                egui::Color32::from_rgb(0x13, 0x18, 0x20),
            );
            ui.painter().line_segment(
                [
                    egui::pos2(tabs_right, panel_rect.top() + 5.0),
                    egui::pos2(tabs_right, panel_rect.bottom() - 5.0),
                ],
                egui::Stroke::new(1.0, egui::Color32::from_rgb(0x30, 0x36, 0x3d)),
            );

            let max_label_width = tab_manager
                .tabs
                .iter()
                .map(|tab| {
                    ui.painter()
                        .layout_no_wrap(
                            tab_display_label(tab),
                            egui::FontId::proportional(13.0),
                            egui::Color32::PLACEHOLDER,
                        )
                        .size()
                        .x
                })
                .fold(0.0_f32, f32::max);
            let tab_width =
                tab_width_for_labels(tabs_rect.width(), tab_manager.tabs.len(), max_label_width);
            let mut strip_right = tabs_rect.left();
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(tabs_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.spacing_mut().item_spacing.x = TAB_ITEM_SPACING;
                    ui.set_clip_rect(ui.clip_rect().intersect(tabs_rect));
                    let mut drag_target_seen = false;

                    for (i, tab) in tab_manager.tabs.iter().enumerate() {
                        let is_active = i == tab_manager.active_idx;

                        // 分屏中任何面板结束都提示红点（活动面板可能仍是正常状态）。
                        let any_pane_exited = tab
                            .panes()
                            .any(|pane| matches!(pane.status, PaneStatus::Exited(_)));
                        let dot_color = if any_pane_exited {
                            egui::Color32::from_rgb(0xf8, 0x51, 0x49)
                        } else {
                            tab_dot_color(&tab.tab_type, &tab.status)
                        };

                        // 面板最大化是容易被忽略的状态：强调色底条 + 更亮的标题 +
                        // 强调色还原图标三重提示；标签被压窄、图标放不下时底条仍然可见。
                        let maximized = tab.layout.is_maximized();
                        let bg = if is_active {
                            egui::Color32::from_rgb(0x21, 0x26, 0x2d)
                        } else {
                            egui::Color32::from_rgb(0x16, 0x1b, 0x22)
                        };
                        let text_color = if is_active {
                            egui::Color32::from_rgb(0xe6, 0xed, 0xf3)
                        } else if maximized {
                            egui::Color32::from_rgb(0xd6, 0xe4, 0xf0)
                        } else {
                            egui::Color32::from_rgb(0x8b, 0x94, 0x9e)
                        };

                        let (tab_rect, tab_resp) = ui.allocate_exact_size(
                            egui::vec2(tab_width, TAB_BAR_HEIGHT - 6.0),
                            egui::Sense::click_and_drag(),
                        );

                        // 背景
                        ui.painter().rect_filled(tab_rect, 4.0, bg);
                        if tab_resp.hovered() && !is_active {
                            ui.painter().rect_filled(
                                tab_rect,
                                4.0,
                                egui::Color32::from_rgba_unmultiplied(0x30, 0x36, 0x3d, 0x60),
                            );
                        }
                        if maximized {
                            // 淡强调色底 + 底部实心条：远距离也能看出哪个标签处于面板最大化。
                            ui.painter().rect_filled(
                                tab_rect,
                                4.0,
                                egui::Color32::from_rgba_unmultiplied(0x00, 0xd4, 0xff, 10),
                            );
                            let bar = egui::Rect::from_min_max(
                                egui::pos2(
                                    tab_rect.left() + 6.0,
                                    tab_rect.bottom() - MAXIMIZED_BAR_HEIGHT,
                                ),
                                egui::pos2(tab_rect.right() - 6.0, tab_rect.bottom()),
                            );
                            if bar.width() > 0.0 {
                                ui.painter().rect_filled(bar, 1.0, ACCENT_MAXIMIZED);
                            }
                        }

                        // 类型圆点
                        let dot_center = egui::pos2(tab_rect.left() + 12.0, tab_rect.center().y);
                        ui.painter().circle_filled(dot_center, 3.0, dot_color);

                        // 最大化标签在关闭按钮左侧多一个还原图标。
                        // 标签被压到放不下图标时干脆不显示还原入口；
                        // 仍可通过右键菜单或 Ctrl+Shift+X 还原。
                        let show_restore = maximized
                            && tab_rect.width()
                                >= CLOSE_SIZE + TAB_EDGE_GAP + RESTORE_SIZE + TAB_LABEL_CLIP_LEFT;
                        let right_reserve = if show_restore {
                            CLOSE_SIZE + TAB_EDGE_GAP + RESTORE_SIZE
                        } else {
                            CLOSE_SIZE + TAB_EDGE_GAP
                        };
                        // 标签名只允许绘制到关闭按钮/还原图标左侧。长的 SSH/进程标题
                        // 不能覆盖 × 和 +；极窄标签下也保证裁剪区不反向。
                        let text_pos =
                            egui::pos2(tab_rect.left() + TAB_LABEL_LEFT, tab_rect.center().y);
                        let label_clip = egui::Rect::from_min_max(
                            egui::pos2(tab_rect.left() + TAB_LABEL_CLIP_LEFT, tab_rect.top()),
                            egui::pos2(
                                (tab_rect.right() - right_reserve)
                                    .max(tab_rect.left() + TAB_LABEL_CLIP_LEFT),
                                tab_rect.bottom(),
                            ),
                        );
                        let label_font = egui::FontId::proportional(13.0);
                        let label_text = elide_tab_label_with_detail(
                            ui.painter(),
                            &tab.label,
                            tab.label_detail.as_deref(),
                            label_font.clone(),
                            text_color,
                            (label_clip.right() - text_pos.x).max(0.0),
                        );
                        ui.painter().with_clip_rect(label_clip).text(
                            text_pos,
                            egui::Align2::LEFT_CENTER,
                            &label_text,
                            label_font,
                            text_color,
                        );

                        // × 关闭按钮
                        let close_rect = egui::Rect::from_min_size(
                            egui::pos2(tab_rect.right() - CLOSE_SIZE, tab_rect.top()),
                            egui::vec2(CLOSE_SIZE, tab_rect.height()),
                        );
                        let close_resp = ui.interact(
                            close_rect,
                            egui::Id::new(("tab_close", i)),
                            egui::Sense::click(),
                        );

                        let close_color = if close_resp.hovered() {
                            egui::Color32::from_rgb(0xf8, 0x51, 0x49)
                        } else {
                            egui::Color32::from_rgb(0x48, 0x4f, 0x58)
                        };
                        ui.painter().text(
                            close_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "×",
                            egui::FontId::proportional(16.0),
                            close_color,
                        );

                        // 还原图标（仅最大化标签显示）：两个重叠方框。
                        let restore_rect = egui::Rect::from_min_size(
                            egui::pos2(
                                tab_rect.right() - CLOSE_SIZE - TAB_EDGE_GAP - RESTORE_SIZE,
                                tab_rect.top(),
                            ),
                            egui::vec2(RESTORE_SIZE, tab_rect.height()),
                        );
                        let restore_resp = show_restore.then(|| {
                            ui.interact(
                                restore_rect,
                                egui::Id::new(("tab_restore", i)),
                                egui::Sense::click(),
                            )
                            .on_hover_ui(|ui| {
                                ui.label(crate::i18n::tr("已最大化，点击还原").as_ref());
                            })
                        });
                        if let Some(restore_resp) = &restore_resp {
                            // 常态用强调色（最大化状态本身就显眼），悬停提亮。
                            let color = if restore_resp.hovered() {
                                ui.visuals().strong_text_color()
                            } else {
                                ACCENT_MAXIMIZED
                            };
                            paint_restore_icon(ui.painter(), restore_rect.center(), color, bg);
                        }

                        // 事件
                        if restore_resp.as_ref().is_some_and(|resp| resp.clicked()) {
                            action = TabBarAction::RestoreMaximized(i);
                        } else if close_resp.clicked() {
                            action = TabBarAction::Close(i);
                        } else if tab_resp.clicked() {
                            action = TabBarAction::SwitchTo(i);
                        }
                        if tab_resp.drag_started()
                            && ctx.input(|input| input.pointer.press_origin()).is_some_and(
                                |position| {
                                    !close_rect.contains(position)
                                        && !(show_restore && restore_rect.contains(position))
                                },
                            )
                        {
                            drag.dragged_id = Some(tab.id.clone());
                            drag.insertion = None;
                        }
                        if drag.dragged_id.as_deref().is_some_and(|id| id != tab.id)
                            && tab_resp.hovered()
                        {
                            if let Some(position) = ctx.input(|input| input.pointer.interact_pos())
                            {
                                drag_target_seen = true;
                                let placement = if position.x < tab_rect.center().x {
                                    TabPlacement::Before
                                } else {
                                    TabPlacement::After
                                };
                                let x = match placement {
                                    TabPlacement::Before => tab_rect.left(),
                                    TabPlacement::After => tab_rect.right(),
                                };
                                drag.insertion = Some((tab.id.clone(), placement, x));
                            }
                        }
                        // 中键关闭同样是“还原图标优先”，避免在中键点在还原区时误关标签。
                        // 用按下位置判定，与拖拽路径一致。
                        let middle_on_restore = show_restore
                            && ctx
                                .input(|input| input.pointer.press_origin())
                                .is_some_and(|position| restore_rect.contains(position));
                        if tab_resp.middle_clicked() && !middle_on_restore {
                            action = TabBarAction::Close(i);
                        }

                        // 右键菜单触发：记住鼠标位置
                        if tab_resp.secondary_clicked() {
                            let capabilities = context_menu_capabilities(&tab.tab_type);
                            let pos = ctx.input(|i| i.pointer.interact_pos().unwrap_or_default());
                            show_menu = Some(ContextMenuState {
                                tab_idx: i,
                                capabilities,
                            });
                            ctx.memory_mut(|mem| {
                                mem.data.insert_temp(
                                    menu_id,
                                    (
                                        i,
                                        capabilities.can_duplicate_terminal,
                                        capabilities.can_reconnect,
                                        pos,
                                    ),
                                )
                            });
                        }
                    }
                    if drag.dragged_id.is_some() && !drag_target_seen {
                        drag.insertion = None;
                    }

                    // [+] 按钮
                    let (plus_rect, plus_resp) = ui.allocate_exact_size(
                        egui::vec2(TAB_PLUS_WIDTH, TAB_BAR_HEIGHT - 4.0),
                        egui::Sense::click(),
                    );
                    if plus_resp.hovered() {
                        ui.painter().rect_filled(
                            plus_rect,
                            5.0,
                            egui::Color32::from_rgba_unmultiplied(0x00, 0xd4, 0xff, 0x24),
                        );
                    }
                    ui.painter().text(
                        plus_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "+",
                        egui::FontId::proportional(26.0),
                        if plus_resp.hovered() {
                            egui::Color32::from_rgb(0x00, 0xd4, 0xff)
                        } else {
                            egui::Color32::from_rgb(0xc9, 0xd1, 0xd9)
                        },
                    );
                    if plus_resp.clicked() {
                        action = TabBarAction::NewTab;
                    }
                    strip_right = plus_rect.right();
                },
            );
            // Only the genuinely blank part of the bar is draggable. Registering the whole
            // title bar would steal tab reorder and close-button gestures.
            let drag_right = tabs_rect.right();
            if drag_right > strip_right + 4.0 {
                let drag_rect = egui::Rect::from_min_max(
                    egui::pos2(strip_right + 4.0, ui.max_rect().top()),
                    egui::pos2(drag_right, ui.max_rect().bottom()),
                );
                let title_drag = ui.interact(
                    drag_rect,
                    egui::Id::new("custom_title_bar_drag_region"),
                    egui::Sense::click_and_drag(),
                );
                drag.title_drag_rect = Some(drag_rect);
                if title_drag.double_clicked() {
                    action = TabBarAction::ToggleMaximize;
                }
            }
            if let Some((_, _, x)) = &drag.insertion {
                let rect = ui.max_rect();
                ui.painter().line_segment(
                    [
                        egui::pos2(*x, rect.top() + 2.0),
                        egui::pos2(*x, rect.bottom() - 2.0),
                    ],
                    egui::Stroke::new(2.0, egui::Color32::from_rgb(0x00, 0xd4, 0xff)),
                );
            }
        });

    let tools_menu_id = egui::Id::new("tab_bar_tools_menu_open");
    let mut tools_opened_this_frame = false;
    egui::Area::new(egui::Id::new("tab_bar_top_actions"))
        .anchor(egui::Align2::RIGHT_TOP, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if top_action_button(ui, TopActionIcon::Tools, "工具").clicked() {
                    ctx.memory_mut(|memory| {
                        let open = memory.data.get_temp::<bool>(tools_menu_id).unwrap_or(false);
                        memory.data.insert_temp(tools_menu_id, !open);
                    });
                    tools_opened_this_frame = true;
                }
                if top_action_button(ui, TopActionIcon::Settings, "设置").clicked() {
                    action = TabBarAction::OpenSettings;
                }
                // 使用系统窗口按钮（macOS 红黄绿）时不再自绘最小化/最大化/关闭。
                if system_window_controls {
                    return;
                }
                let separator = ui
                    .allocate_exact_size(egui::vec2(8.0, TAB_BAR_HEIGHT), egui::Sense::hover())
                    .0;
                ui.painter().line_segment(
                    [
                        egui::pos2(separator.center().x, separator.center().y - 9.0),
                        egui::pos2(separator.center().x, separator.center().y + 9.0),
                    ],
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(0x30, 0x36, 0x3d)),
                );
                if window_action_button(ui, WindowActionIcon::Minimize)
                    .on_hover_text("最小化")
                    .clicked()
                {
                    action = TabBarAction::MinimizeWindow;
                }
                if window_action_button(ui, WindowActionIcon::Maximize)
                    .on_hover_text("最大化 / 还原")
                    .clicked()
                {
                    action = TabBarAction::ToggleMaximize;
                }
                if window_action_button(ui, WindowActionIcon::Close)
                    .on_hover_text("关闭")
                    .clicked()
                {
                    action = TabBarAction::CloseWindow;
                }
            });
        });

    if ctx.memory(|memory| memory.data.get_temp::<bool>(tools_menu_id).unwrap_or(false)) {
        let screen = ctx.input(|input| input.screen_rect);
        let width = 176.0;
        let position = egui::pos2(
            (screen.right() - actions_reserved_width + TITLE_ACTION_WIDTH - width)
                .max(screen.left()),
            TAB_BAR_HEIGHT,
        );
        let menu = egui::Window::new("tools_menu")
            .id(egui::Id::new("tab_bar_tools_menu"))
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .movable(false)
            .fixed_pos(position)
            .default_width(width)
            .min_width(width)
            .max_width(width)
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(0x1c, 0x20, 0x28))
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgb(0x30, 0x36, 0x3d),
                    ))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::same(4)),
            )
            .show(ctx, |ui| {
                let item = |ui: &mut egui::Ui, label: &str| {
                    ui.add_sized(
                        egui::vec2(width - 8.0, 30.0),
                        egui::Button::new(crate::i18n::tr(label).into_owned()).frame(false),
                    )
                };
                if item(ui, "批量命令").clicked() {
                    action = TabBarAction::OpenBatch;
                }
                if item(ui, "SSH 隧道").clicked() {
                    action = TabBarAction::OpenTunnels;
                }
            });
        let menu_rect = menu.map(|response| response.response.rect);
        let close = matches!(&action, TabBarAction::OpenBatch | TabBarAction::OpenTunnels)
            || (!tools_opened_this_frame
                && ctx.input(|input| {
                    input.pointer.any_pressed()
                        && input.pointer.interact_pos().is_some_and(|position| {
                            menu_rect.is_none_or(|rect| !rect.contains(position))
                        })
                }));
        if close {
            ctx.memory_mut(|memory| memory.data.insert_temp(tools_menu_id, false));
        }
    }

    if ctx.input(|input| input.pointer.any_released()) {
        if let (Some(dragged_id), Some((target_id, placement, _))) =
            (drag.dragged_id.take(), drag.insertion.take())
        {
            action = TabBarAction::Reorder {
                dragged_id,
                target_id,
                placement,
            };
        } else {
            drag.dragged_id = None;
            drag.insertion = None;
        }
    }

    // 右键菜单窗口（在 panel 外渲染，避免被裁剪）
    let menu_state: Option<(usize, bool, bool, egui::Pos2)> =
        ctx.memory(|mem| mem.data.get_temp(menu_id));
    if show_menu.is_some() || menu_state.is_some() {
        let (tab_idx, can_duplicate_terminal, can_reconnect, menu_pos) = show_menu
            .map(|m| {
                let pos = ctx.input(|i| i.pointer.interact_pos().unwrap_or_default());
                (
                    m.tab_idx,
                    m.capabilities.can_duplicate_terminal,
                    m.capabilities.can_reconnect,
                    pos,
                )
            })
            .or(menu_state)
            .unwrap();

        let mut close_menu = false;
        egui::Window::new("tab_menu")
            .id(egui::Id::new("tab_context_menu_window"))
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .movable(false)
            .fixed_pos(menu_pos)
            .fixed_size(egui::vec2(150.0, 0.0))
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(0x1c, 0x20, 0x28))
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgb(0x30, 0x36, 0x3d),
                    ))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::same(4)),
            )
            .show(ctx, |ui| {
                ui.style_mut().visuals.override_text_color =
                    Some(egui::Color32::from_rgb(0xc9, 0xd1, 0xd9));

                let item = |ui: &mut egui::Ui, label: &str| -> bool {
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(142.0, 26.0), egui::Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            3.0,
                            egui::Color32::from_rgb(0x30, 0x36, 0x3d),
                        );
                    }
                    ui.painter().text(
                        rect.left_center() + egui::vec2(8.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        crate::i18n::tr(label).as_ref(),
                        egui::FontId::proportional(12.0),
                        egui::Color32::from_rgb(0xc9, 0xd1, 0xd9),
                    );
                    resp.clicked()
                };

                if item(ui, "重命名") {
                    action = TabBarAction::Rename(tab_idx);
                    close_menu = true;
                }
                if can_duplicate_terminal {
                    if item(ui, "复制标签页") {
                        action = TabBarAction::Duplicate(tab_idx);
                        close_menu = true;
                    }
                }
                if can_reconnect {
                    ui.separator();
                    if item(ui, "重新连接") {
                        action = TabBarAction::Reconnect(tab_idx);
                        close_menu = true;
                    }
                }
                ui.separator();
                if item(ui, "关闭") {
                    action = TabBarAction::Close(tab_idx);
                    close_menu = true;
                }
                if item(ui, "关闭其他") {
                    action = TabBarAction::CloseOthers(tab_idx);
                    close_menu = true;
                }
            });

        // 选择了菜单项 → 关闭
        if close_menu {
            ctx.memory_mut(|mem| mem.data.remove::<(usize, bool, bool, egui::Pos2)>(menu_id));
        }
        // 点击菜单外关闭（下一帧检测到非菜单区域的 click）
        if !close_menu
            && ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().map_or(false, |p| {
                        let menu_rect =
                            egui::Rect::from_min_size(menu_pos, egui::vec2(150.0, 160.0));
                        !menu_rect.contains(p)
                    })
            })
        {
            ctx.memory_mut(|mem| mem.data.remove::<(usize, bool, bool, egui::Pos2)>(menu_id));
        }
    }

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_event(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn render_rename_frame(
        ctx: &egui::Context,
        dialog: &mut TabRenameDialog,
        events: Vec<egui::Event>,
    ) -> Option<TabRenameRequest> {
        let mut request = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| request = dialog.render(ctx),
        );
        request
    }

    fn process_tab_type() -> TabType {
        TabType::Process {
            label: "远端进程".into(),
            key: crate::monitor::MonitorKey::remote("alice", "process.example", 22),
            params: Some(crate::ssh::ConnectionParams {
                host: "process.example".into(),
                port: 22,
                user: "alice".into(),
                auth: "key".into(),
                key_path: String::new(),
                password: String::new(),
                x11_forward: false,
                x11_trusted: false,
            }),
        }
    }

    #[test]
    fn process_tab_has_a_distinct_visual_identity() {
        let process = tab_dot_color(&process_tab_type(), &PaneStatus::Connected);
        let local = tab_dot_color(
            &TabType::Local {
                shell_path: "sh".into(),
            },
            &PaneStatus::Connected,
        );
        let ssh = tab_dot_color(
            &TabType::Ssh {
                label: "SSH".into(),
                params: crate::ssh::ConnectionParams {
                    host: "ssh.example".into(),
                    port: 22,
                    user: "alice".into(),
                    auth: "key".into(),
                    key_path: String::new(),
                    password: String::new(),
                    x11_forward: false,
                    x11_trusted: false,
                },
            },
            &PaneStatus::Connected,
        );

        assert_ne!(process, local);
        assert_ne!(process, ssh);
    }

    #[test]
    fn process_tab_has_no_terminal_duplicate_or_reconnect_actions() {
        let capabilities = context_menu_capabilities(&process_tab_type());

        assert!(!capabilities.can_duplicate_terminal);
        assert!(!capabilities.can_reconnect);
    }

    #[test]
    fn serial_tab_supports_reconnect_without_duplicate() {
        let capabilities = context_menu_capabilities(&TabType::Serial {
            spec: crate::serial::SerialSpec {
                device: "/dev/ttyUSB1".into(),
                display_name: "FT232R USB UART".into(),
                vid: Some(0x0403),
                pid: Some(0x6001),
                serial_number: Some("A10LCL3D".into()),
                usb_interface: Some("1.0".into()),
                baud_rate: crate::serial::DEFAULT_BAUD_RATE,
            },
        });

        assert!(!capabilities.can_duplicate_terminal);
        assert!(capabilities.can_reconnect);
    }

    #[test]
    fn serial_tab_dot_reflects_connection_state() {
        let serial = TabType::Serial {
            spec: crate::serial::SerialSpec {
                device: "/dev/ttyUSB1".into(),
                display_name: "FT232R USB UART".into(),
                vid: Some(0x0403),
                pid: Some(0x6001),
                serial_number: Some("A10LCL3D".into()),
                usb_interface: Some("1.0".into()),
                baud_rate: crate::serial::DEFAULT_BAUD_RATE,
            },
        };

        let connected = tab_dot_color(&serial, &PaneStatus::Connected);
        let connecting = tab_dot_color(&serial, &PaneStatus::Connecting);
        let disconnected = tab_dot_color(&serial, &PaneStatus::Idle);
        let failed = tab_dot_color(&serial, &PaneStatus::Failed("打开失败".into()));

        assert_ne!(connected, connecting);
        assert_ne!(connected, disconnected);
        assert_ne!(disconnected, failed);
    }

    #[test]
    fn title_actions_share_one_hit_target_size_and_vertical_center() {
        let ctx = egui::Context::default();
        let mut rects = Vec::new();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 100.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        rects.push(top_action_button(ui, TopActionIcon::Settings, "设置").rect);
                        rects.push(window_action_button(ui, WindowActionIcon::Minimize).rect);
                        rects.push(window_action_button(ui, WindowActionIcon::Maximize).rect);
                        rects.push(window_action_button(ui, WindowActionIcon::Close).rect);
                    });
                });
            },
        );

        assert!(rects.iter().all(|rect| rect.width() == TITLE_ACTION_WIDTH));
        assert!(rects.iter().all(|rect| rect.height() == TAB_BAR_HEIGHT));
        assert!(rects
            .windows(2)
            .all(|pair| pair[0].center().y == pair[1].center().y));
    }

    #[test]
    fn responsive_tab_width_reserves_plus_button_and_spacing() {
        let strip_width = 1_060.0;
        let tab_count = 9;
        let width = responsive_tab_width(strip_width, tab_count);
        let used = width * tab_count as f32 + TAB_ITEM_SPACING * tab_count as f32 + TAB_PLUS_WIDTH;

        assert!(width < TAB_WIDTH_MAX);
        assert!(width >= TAB_WIDTH_MIN);
        assert!(used <= strip_width + f32::EPSILON);
    }

    #[test]
    fn responsive_tab_width_caps_single_tab_at_the_normal_width() {
        assert_eq!(responsive_tab_width(1_060.0, 1), TAB_WIDTH_MAX);
    }

    #[test]
    fn responsive_tab_width_still_fits_when_the_strip_is_very_tight() {
        let strip_width = 180.0;
        let tab_count = 4;
        let width = responsive_tab_width(strip_width, tab_count);
        let used = width * tab_count as f32 + TAB_ITEM_SPACING * tab_count as f32 + TAB_PLUS_WIDTH;

        assert!(width < TAB_WIDTH_MIN);
        assert!(used <= strip_width + f32::EPSILON);
    }

    #[test]
    fn rename_dialog_open_tracks_target_prefills_label_and_close_resets_state() {
        let mut dialog = TabRenameDialog::default();
        dialog.open("tab-7".into(), "生产环境".into());

        assert!(dialog.is_open());
        assert_eq!(dialog.target_id.as_deref(), Some("tab-7"));
        assert_eq!(dialog.value, "生产环境");
        assert!(dialog.request_focus);

        dialog.close();
        assert!(!dialog.is_open());
        assert!(dialog.value.is_empty());
        assert!(!dialog.request_focus);
    }

    #[test]
    fn rename_dialog_submits_enter_on_its_first_focused_frame_once() {
        let ctx = egui::Context::default();
        let mut dialog = TabRenameDialog::default();
        dialog.open("tab-first".into(), "生产环境".into());

        let request = render_rename_frame(&ctx, &mut dialog, vec![key_event(egui::Key::Enter)]);

        assert_eq!(
            request,
            Some(TabRenameRequest {
                tab_id: "tab-first".into(),
                label: "生产环境".into(),
            })
        );
        assert!(!dialog.is_open());
        assert_eq!(render_rename_frame(&ctx, &mut dialog, Vec::new()), None);
    }

    #[test]
    fn rename_dialog_submits_enter_when_text_edit_already_has_focus() {
        let ctx = egui::Context::default();
        let mut dialog = TabRenameDialog::default();
        dialog.open("tab-focused".into(), "日志".into());

        assert_eq!(render_rename_frame(&ctx, &mut dialog, Vec::new()), None);
        assert!(ctx.memory(|memory| memory.focused().is_some()));

        let request = render_rename_frame(&ctx, &mut dialog, vec![key_event(egui::Key::Enter)]);
        assert_eq!(
            request,
            Some(TabRenameRequest {
                tab_id: "tab-focused".into(),
                label: "日志".into(),
            })
        );
        assert!(!dialog.is_open());
    }

    #[test]
    fn rename_dialog_whitespace_enter_keeps_dialog_open_and_focused() {
        let ctx = egui::Context::default();
        let mut dialog = TabRenameDialog::default();
        dialog.open("tab-blank".into(), " \t ".into());

        let request = render_rename_frame(&ctx, &mut dialog, vec![key_event(egui::Key::Enter)]);

        assert_eq!(request, None);
        assert!(dialog.is_open());
        assert_eq!(dialog.value, " \t ");
        assert!(ctx.memory(|memory| memory.focused().is_some()));
    }

    #[test]
    fn rename_dialog_escape_cancels_with_priority_over_enter() {
        let ctx = egui::Context::default();
        let mut dialog = TabRenameDialog::default();
        dialog.open("tab-cancel".into(), "不可提交".into());

        let request = render_rename_frame(
            &ctx,
            &mut dialog,
            vec![key_event(egui::Key::Enter), key_event(egui::Key::Escape)],
        );

        assert_eq!(request, None);
        assert!(!dialog.is_open());
    }
}
