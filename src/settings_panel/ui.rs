use super::*;

const BACKGROUND: egui::Color32 = egui::Color32::from_rgb(0x0b, 0x0f, 0x15);
const NAV_BACKGROUND: egui::Color32 = egui::Color32::from_rgb(0x0f, 0x13, 0x1a);
const PANEL: egui::Color32 = egui::Color32::from_rgb(0x11, 0x16, 0x1e);
const PANEL_RAISED: egui::Color32 = egui::Color32::from_rgb(0x17, 0x1d, 0x26);
const INPUT: egui::Color32 = egui::Color32::from_rgb(0x0b, 0x10, 0x16);
const BORDER: egui::Color32 = egui::Color32::from_rgb(0x26, 0x30, 0x3b);
const BORDER_HOVER: egui::Color32 = egui::Color32::from_rgb(0x3b, 0x4a, 0x58);
const TEXT: egui::Color32 = egui::Color32::from_rgb(0xe3, 0xe9, 0xef);
const MUTED: egui::Color32 = egui::Color32::from_rgb(0x7d, 0x89, 0x97);
const DIM: egui::Color32 = egui::Color32::from_rgb(0x53, 0x5e, 0x6b);
const CYAN: egui::Color32 = egui::Color32::from_rgb(0x40, 0xcb, 0xd9);
const CYAN_HOVER: egui::Color32 = egui::Color32::from_rgb(0x57, 0xdc, 0xe9);
/// 滑块轨道：默认视觉里轨道与输入框同色，在深色卡片上几乎不可见。
const SLIDER_TRACK: egui::Color32 = egui::Color32::from_rgb(0x2c, 0x3a, 0x47);
/// 滑块已填充段（左半段）的青色半透明层。
const SLIDER_FILL: egui::Color32 = egui::Color32::from_rgba_premultiplied(0x18, 0x4d, 0x52, 0x60);
const GREEN: egui::Color32 = egui::Color32::from_rgb(0x40, 0xd9, 0x87);
const RED: egui::Color32 = egui::Color32::from_rgb(0xf0, 0x6a, 0x6a);
const NAV_WIDTH: f32 = 220.0;
/// 外观页滑块与 ± 按钮共用的步长（px）。
const LAYOUT_STEP: u32 = 10;

const SECTIONS: &[(SettingsSection, &str, &str)] = &[
    (SettingsSection::Terminal, "终端", "字体、配色与行为"),
    (SettingsSection::Appearance, "外观", "界面与布局"),
    (SettingsSection::Shortcuts, "快捷键", "键盘操作"),
    (SettingsSection::Ssh, "SSH", "连接与字符集"),
    (SettingsSection::Transfer, "文件传输", "下载与并发"),
    (SettingsSection::Zmodem, "ZMODEM", "终端文件传输"),
    (SettingsSection::Remote, "远程控制", "手机 Web 与公网中转"),
    (SettingsSection::About, "关于", "版本与运行环境"),
];

pub(super) fn show_page(panel: &mut SettingsPanel, ctx: &egui::Context) -> SettingsPanelAction {
    if !panel.visible {
        return SettingsPanelAction::None;
    }

    handle_shortcut_capture(panel, ctx);
    let mut action = SettingsPanelAction::None;

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(BACKGROUND)
                .inner_margin(egui::Margin::same(0)),
        )
        .show(ctx, |ui| {
            apply_page_style(ui);
            let full = ui.available_rect_before_wrap();
            let nav_width = NAV_WIDTH.min((full.width() * 0.32).max(132.0));
            let nav_rect = egui::Rect::from_min_max(
                full.min,
                egui::pos2(full.left() + nav_width, full.bottom()),
            );
            let content_rect =
                egui::Rect::from_min_max(egui::pos2(nav_rect.right(), full.top()), full.max);

            ui.painter().rect_filled(nav_rect, 0.0, NAV_BACKGROUND);
            ui.painter().line_segment(
                [nav_rect.right_top(), nav_rect.right_bottom()],
                egui::Stroke::new(1.0, BORDER),
            );

            ui.scope_builder(egui::UiBuilder::new().max_rect(nav_rect), |ui| {
                render_navigation(ui, panel);
            });
            ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                render_content(ui, panel, &mut action);
            });
        });

    action
}

fn apply_page_style(ui: &mut egui::Ui) {
    let text_styles = &mut ui.style_mut().text_styles;
    text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
    text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(13.0));
    text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(13.0));
    let visuals = &mut ui.style_mut().visuals;
    visuals.override_text_color = Some(TEXT);
    visuals.widgets.inactive.bg_fill = INPUT;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.corner_radius = 6.0.into();
    visuals.widgets.hovered.bg_fill = PANEL_RAISED;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, BORDER_HOVER);
    visuals.widgets.hovered.corner_radius = 6.0.into();
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(0x1b, 0x2c, 0x33);
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, CYAN);
    visuals.widgets.active.corner_radius = 6.0.into();
    visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(0x40, 0xcb, 0xd9, 70);
    visuals.selection.stroke = egui::Stroke::new(1.0, CYAN);
    ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
}

/// 设置页滑块。
///
/// egui 默认用 `widgets.inactive.bg_fill`（本页为输入框底色）绘制轨道，
/// 在深色卡片上几乎看不见，只剩一个圆形手柄。这里只在滑块自身的作用域内
/// 加亮轨道、开启已填充段，并把手柄描边/着色，避免影响输入框等其它控件。
fn settings_slider(ui: &mut egui::Ui, slider: egui::Slider<'_>) -> egui::Response {
    ui.scope(|ui| {
        let style = ui.style_mut();
        style.visuals.slider_trailing_fill = true;
        style.visuals.selection.bg_fill = SLIDER_FILL;
        let widgets = &mut style.visuals.widgets;
        widgets.inactive.bg_fill = SLIDER_TRACK;
        widgets.inactive.bg_stroke = egui::Stroke::NONE;
        widgets.inactive.fg_stroke = egui::Stroke::new(2.0, TEXT);
        widgets.hovered.bg_fill = CYAN;
        widgets.hovered.bg_stroke = egui::Stroke::NONE;
        widgets.hovered.fg_stroke = egui::Stroke::NONE;
        widgets.active.bg_fill = CYAN_HOVER;
        widgets.active.bg_stroke = egui::Stroke::NONE;
        widgets.active.fg_stroke = egui::Stroke::NONE;
        ui.add(slider)
    })
    .inner
}

fn render_navigation(ui: &mut egui::Ui, panel: &mut SettingsPanel) {
    ui.set_min_size(ui.available_size());
    ui.add_space(22.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        let (logo_rect, _) = ui.allocate_exact_size(egui::vec2(42.0, 42.0), egui::Sense::hover());
        ui.painter().rect(
            logo_rect,
            8.0,
            egui::Color32::from_rgb(0x17, 0x20, 0x2a),
            egui::Stroke::new(1.0, egui::Color32::from_rgb(0x2c, 0x39, 0x45)),
            egui::epaint::StrokeKind::Inside,
        );
        ui.painter().text(
            logo_rect.center(),
            egui::Align2::CENTER_CENTER,
            "LT",
            egui::FontId::proportional(15.0),
            CYAN,
        );
        ui.vertical(|ui| {
            ui.label(egui::RichText::new("LiteTerm").size(17.0).color(TEXT));
            ui.label(egui::RichText::new("NATIVE SETTINGS").size(11.0).color(DIM));
        });
    });
    ui.add_space(20.0);

    for (section, title, subtitle) in SECTIONS {
        let selected = panel.section == *section;
        let available = (ui.available_width() - 16.0).max(80.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(available, 54.0), egui::Sense::click());
            let hovered = response.hovered();
            if selected || hovered {
                ui.painter().rect(
                    rect,
                    6.0,
                    if selected {
                        egui::Color32::from_rgb(0x17, 0x24, 0x2a)
                    } else {
                        PANEL
                    },
                    egui::Stroke::new(
                        1.0,
                        if selected {
                            egui::Color32::from_rgb(0x28, 0x3c, 0x45)
                        } else {
                            BORDER
                        },
                    ),
                    egui::epaint::StrokeKind::Inside,
                );
            }
            if selected {
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(rect.left(), rect.top() + 10.0),
                        egui::pos2(rect.left() + 3.0, rect.bottom() - 10.0),
                    ),
                    1.0,
                    CYAN,
                );
            }
            ui.painter().text(
                egui::pos2(rect.left() + 15.0, rect.top() + 17.0),
                egui::Align2::LEFT_CENTER,
                crate::i18n::tr(title).as_ref(),
                egui::FontId::proportional(14.0),
                if selected { CYAN_HOVER } else { TEXT },
            );
            ui.painter().text(
                egui::pos2(rect.left() + 15.0, rect.top() + 39.0),
                egui::Align2::LEFT_CENTER,
                crate::i18n::tr(subtitle).as_ref(),
                egui::FontId::proportional(11.0),
                DIM,
            );
            if response.clicked() {
                panel.section = *section;
                panel.error = None;
                panel.feedback = None;
                panel.capturing_shortcut = None;
            }
        });
    }
}

fn render_content(ui: &mut egui::Ui, panel: &mut SettingsPanel, action: &mut SettingsPanelAction) {
    let size = ui.available_size();
    ui.set_min_size(size);
    let compact = size.x < 620.0;

    egui::TopBottomPanel::top("settings_page_header")
        .exact_height(if compact { 116.0 } else { 100.0 })
        .frame(
            egui::Frame::new()
                .fill(BACKGROUND)
                .inner_margin(egui::Margin::symmetric(24, 14)),
        )
        .show_inside(ui, |ui| render_header(ui, panel, action, compact));

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(BACKGROUND)
                .inner_margin(egui::Margin::symmetric(24, 10)),
        )
        .show_inside(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("settings_section_scroll", panel.section))
                .animated(false)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match panel.section {
                        SettingsSection::Terminal => render_terminal(ui, panel),
                        SettingsSection::Appearance => render_appearance(ui, panel),
                        SettingsSection::Shortcuts => render_shortcuts(ui, panel),
                        SettingsSection::Ssh => render_ssh(ui, panel),
                        SettingsSection::Transfer => render_transfer(ui, panel),
                        SettingsSection::Zmodem => render_zmodem(ui, panel),
                        SettingsSection::Remote => render_remote(ui, panel, action),
                        SettingsSection::About => render_about(ui),
                    }
                    ui.add_space(24.0);
                });
        });
}

fn render_header(
    ui: &mut egui::Ui,
    panel: &mut SettingsPanel,
    action: &mut SettingsPanelAction,
    compact: bool,
) {
    let (title, description) = section_heading(panel.section);
    if compact {
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(crate::i18n::tr(title).into_owned())
                    .size(26.0)
                    .color(TEXT),
            );
            ui.label(
                egui::RichText::new(crate::i18n::tr(description).into_owned())
                    .size(13.0)
                    .color(MUTED),
            );
            ui.horizontal(|ui| render_header_actions(ui, panel, action));
        });
    } else {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::tr(title).into_owned())
                        .size(26.0)
                        .color(TEXT),
                );
                ui.label(
                    egui::RichText::new(crate::i18n::tr(description).into_owned())
                        .size(13.0)
                        .color(MUTED),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                render_header_actions(ui, panel, action);
            });
        });
    }
    ui.add_space(6.0);
    if let Some(error) = &panel.error {
        ui.label(
            egui::RichText::new(crate::i18n::tr(error).into_owned())
                .size(12.5)
                .color(RED),
        );
    } else if let Some(feedback) = &panel.feedback {
        ui.label(
            egui::RichText::new(crate::i18n::tr(feedback).into_owned())
                .size(12.5)
                .color(GREEN),
        );
    } else if panel.is_dirty() {
        ui.label(
            egui::RichText::new(crate::i18n::tr("● 有尚未保存的修改").into_owned())
                .size(11.5)
                .color(egui::Color32::from_rgb(0xd2, 0x99, 0x22)),
        );
    }
}

fn render_header_actions(
    ui: &mut egui::Ui,
    panel: &mut SettingsPanel,
    action: &mut SettingsPanelAction,
) {
    let dirty = panel.is_dirty();
    if ui
        .add_enabled(
            dirty,
            egui::Button::new(
                egui::RichText::new(crate::i18n::tr("保存设置").into_owned())
                    .size(13.0)
                    .color(BACKGROUND),
            )
            .fill(CYAN)
            .stroke(egui::Stroke::NONE)
            .corner_radius(6.0)
            .min_size(egui::vec2(100.0, 36.0)),
        )
        .clicked()
    {
        match panel.build_settings(&panel.base) {
            Ok(settings) => *action = SettingsPanelAction::Apply(settings),
            Err(error) => panel.set_error(error),
        }
    }
    if ui
        .add_enabled(
            dirty,
            egui::Button::new(
                egui::RichText::new(crate::i18n::tr("撤销修改").into_owned())
                    .size(13.0)
                    .color(MUTED),
            )
            .fill(PANEL)
            .stroke(egui::Stroke::new(1.0, BORDER))
            .corner_radius(6.0)
            .min_size(egui::vec2(96.0, 36.0)),
        )
        .clicked()
    {
        panel.reset_draft();
    }
}

fn section_heading(section: SettingsSection) -> (&'static str, &'static str) {
    match section {
        SettingsSection::Terminal => ("终端体验", "管理字体、字号、配色和终端行为。"),
        SettingsSection::Appearance => ("界面外观", "调整侧边栏与文件管理器的布局。"),
        SettingsSection::Shortcuts => ("快捷键", "点击录入新的组合键，冲突会在保存前提示。"),
        SettingsSection::Ssh => ("SSH 连接", "配置新连接默认使用的超时、保活与字符集。"),
        SettingsSection::Transfer => ("文件传输", "管理默认下载位置、并发任务和失败重试。"),
        SettingsSection::Zmodem => ("ZMODEM", "配置终端内文件传输检测和接收行为。"),
        SettingsSection::Remote => ("远程控制", "手机 Web 控制台与自建公网中转设置。"),
        SettingsSection::About => ("关于 LiteTerm", "多协议终端与远程管理工具。"),
    }
}

fn card<R>(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let response = egui::Frame::new()
        .fill(PANEL)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(crate::i18n::tr(title).into_owned())
                    .size(16.0)
                    .color(TEXT),
            );
            ui.label(
                egui::RichText::new(crate::i18n::tr(description).into_owned())
                    .size(12.5)
                    .color(MUTED),
            );
            ui.add_space(16.0);
            add_contents(ui)
        });
    response.inner
}

fn render_terminal(ui: &mut egui::Ui, panel: &mut SettingsPanel) {
    card(
        ui,
        "字体与字号",
        "选择适合长时间使用的等宽字体。",
        |ui| {
            let columns = if ui.available_width() >= 620.0 { 2 } else { 1 };
            ui.columns(columns, |columns_ui| {
                setting_label(&mut columns_ui[0], "字体族", "用于终端网格渲染");
                font_family_picker(&mut columns_ui[0], panel);
                let index = columns.saturating_sub(1);
                setting_label(&mut columns_ui[index], "字号", "8–48 px");
                columns_ui[index].horizontal(|ui| {
                    if small_button(ui, "−", panel.draft.font_size > MIN_FONT_SIZE).clicked() {
                        panel.draft.font_size = step_font_size(panel.draft.font_size, -1.0);
                    }
                    settings_slider(
                        ui,
                        egui::Slider::new(
                            &mut panel.draft.font_size,
                            MIN_FONT_SIZE..=MAX_FONT_SIZE,
                        )
                        .show_value(false),
                    );
                    ui.label(
                        egui::RichText::new(format!("{:.0} px", panel.draft.font_size))
                            .size(13.0)
                            .color(TEXT),
                    );
                    if small_button(ui, "+", panel.draft.font_size < MAX_FONT_SIZE).clicked() {
                        panel.draft.font_size = step_font_size(panel.draft.font_size, 1.0);
                    }
                });
            });
        },
    );
    ui.add_space(14.0);

    card(
        ui,
        "终端配色",
        "搜索并预览 191 套内置终端主题。",
        |ui| {
            ui.add_sized(
                [ui.available_width().min(420.0), 36.0],
                egui::TextEdit::singleline(&mut panel.theme_filter)
                    .hint_text(crate::i18n::tr("搜索配色方案…").into_owned())
                    .vertical_align(egui::Align::Center)
                    .margin(egui::Margin::symmetric(10, 7)),
            );
            ui.add_space(10.0);
            let filter = panel.theme_filter.trim().to_ascii_lowercase();
            let themes = all_themes()
                .iter()
                .filter(|theme| {
                    filter.is_empty()
                        || theme.name.to_ascii_lowercase().contains(&filter)
                        || crate::i18n::tr(theme.name)
                            .to_ascii_lowercase()
                            .contains(&filter)
                })
                .collect::<Vec<_>>();
            let columns = if ui.available_width() >= 700.0 { 2 } else { 1 };
            let rows = themes.len().div_ceil(columns);
            render_theme_catalog(ui, &themes, columns, rows, &mut panel.draft.theme);
        },
    );
    ui.add_space(14.0);

    card(
        ui,
        "终端行为",
        "控制光标状态与本地滚动历史。",
        |ui| {
            toggle_row(
                ui,
                "光标闪烁",
                "让当前输入位置更加醒目",
                &mut panel.draft.cursor_blink,
            );
            divider(ui);
            value_row(
                ui,
                "滚动历史",
                "终端保留的最大历史行数",
                |ui| {
                    ui.add(
                        egui::DragValue::new(&mut panel.draft.scrollback_lines)
                            .range(MIN_SCROLLBACK_LINES..=MAX_SCROLLBACK_LINES)
                            .suffix(crate::i18n::tr(" 行").into_owned()),
                    );
                },
            );
        },
    );
}

fn render_appearance(ui: &mut egui::Ui, panel: &mut SettingsPanel) {
    card(
        ui,
        "工作区布局",
        "尺寸修改实时预览，保存后持久化。",
        |ui| {
            toggle_row(
                ui,
                "显示侧边栏",
                "连接与系统监控区域",
                &mut panel.draft.show_sidebar,
            );
            divider(ui);
            let width_description = if crate::i18n::is_english() {
                format!("Range {MIN_SIDEBAR_WIDTH}–{MAX_SIDEBAR_WIDTH} px")
            } else {
                format!("可调范围 {MIN_SIDEBAR_WIDTH}–{MAX_SIDEBAR_WIDTH} px")
            };
            value_row(ui, "侧边栏宽度", &width_description, |ui| {
                // value_row 右侧是 RTL 布局：按“+、数值、滑块、−”的顺序添加，
                // 视觉上从左到右即“− 滑块 数值 +”，与终端页字号行保持一致。
                if small_button(ui, "+", panel.draft.sidebar_width < MAX_SIDEBAR_WIDTH).clicked() {
                    panel.draft.sidebar_width =
                        (panel.draft.sidebar_width + LAYOUT_STEP).min(MAX_SIDEBAR_WIDTH);
                }
                ui.label(
                    egui::RichText::new(format!("{} px", panel.draft.sidebar_width))
                        .size(13.0)
                        .color(TEXT),
                );
                settings_slider(
                    ui,
                    egui::Slider::new(
                        &mut panel.draft.sidebar_width,
                        MIN_SIDEBAR_WIDTH..=MAX_SIDEBAR_WIDTH,
                    )
                    .step_by(LAYOUT_STEP as f64)
                    .show_value(false),
                );
                if small_button(ui, "−", panel.draft.sidebar_width > MIN_SIDEBAR_WIDTH).clicked()
                {
                    panel.draft.sidebar_width = panel
                        .draft
                        .sidebar_width
                        .saturating_sub(LAYOUT_STEP)
                        .max(MIN_SIDEBAR_WIDTH);
                }
            });
            divider(ui);
            toggle_row(
                ui,
                "显示文件管理器",
                "SSH 标签底部的本地/远端双栏",
                &mut panel.draft.show_file_browser,
            );
            divider(ui);
            value_row(
                ui,
                "文件管理器高度",
                "展开后的默认高度",
                |ui| {
                    // 同样是 RTL 内容区，添加顺序与视觉顺序相反。
                    if small_button(
                        ui,
                        "+",
                        panel.draft.file_browser_height < MAX_FILE_BROWSER_HEIGHT,
                    )
                    .clicked()
                    {
                        panel.draft.file_browser_height = (panel.draft.file_browser_height
                            + LAYOUT_STEP)
                            .min(MAX_FILE_BROWSER_HEIGHT);
                    }
                    ui.label(
                        egui::RichText::new(format!("{} px", panel.draft.file_browser_height))
                            .size(13.0)
                            .color(TEXT),
                    );
                    settings_slider(
                        ui,
                        egui::Slider::new(
                            &mut panel.draft.file_browser_height,
                            MIN_FILE_BROWSER_HEIGHT..=MAX_FILE_BROWSER_HEIGHT,
                        )
                        .step_by(LAYOUT_STEP as f64)
                        .show_value(false),
                    );
                    if small_button(
                        ui,
                        "−",
                        panel.draft.file_browser_height > MIN_FILE_BROWSER_HEIGHT,
                    )
                    .clicked()
                    {
                        panel.draft.file_browser_height = panel
                            .draft
                            .file_browser_height
                            .saturating_sub(LAYOUT_STEP)
                            .max(MIN_FILE_BROWSER_HEIGHT);
                    }
                },
            );
        },
    );
}

fn render_shortcuts(ui: &mut egui::Ui, panel: &mut SettingsPanel) {
    card(
        ui,
        "键盘映射",
        "点击右侧按钮后直接按下新的组合键；Esc 取消录入。",
        |ui| {
            for action in ShortcutAction::all() {
                let capturing = panel.capturing_shortcut == Some(action);
                value_row(
                    ui,
                    action.label(),
                    panel.draft.shortcuts.binding(action),
                    |ui| {
                        let label = if capturing {
                            "等待按键…"
                        } else {
                            "重新录入"
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(crate::i18n::tr(label).into_owned())
                                        .size(12.5)
                                        .color(if capturing { CYAN } else { TEXT }),
                                )
                                .fill(if capturing { PANEL_RAISED } else { INPUT })
                                .stroke(egui::Stroke::new(
                                    1.0,
                                    if capturing { CYAN } else { BORDER },
                                ))
                                .corner_radius(6.0),
                            )
                            .clicked()
                        {
                            panel.capturing_shortcut = Some(action);
                            panel.error = None;
                            panel.feedback = None;
                        }
                    },
                );
                divider(ui);
            }
        },
    );

    ui.add_space(14.0);
    card(
        ui,
        "固定快捷键",
        "以下快捷键固定，不可在设置中修改。",
        |ui| {
            fixed_shortcut_row(ui, "水平分屏", "Ctrl+Shift+O");
            divider(ui);
            fixed_shortcut_row(ui, "垂直分屏", "Ctrl+Shift+E");
            divider(ui);
            fixed_shortcut_row(ui, "最大化/还原面板", "Ctrl+Shift+X");
            divider(ui);
            fixed_shortcut_row(ui, "切换分屏焦点", "Ctrl+Shift+↑↓←→ / Ctrl+Alt+↑↓←→");
            divider(ui);
            fixed_shortcut_row(ui, "按方向切换标签页", "Alt+Shift+←/→");
            divider(ui);
            fixed_shortcut_row(ui, "直达标签页", "Ctrl+1…9");
            divider(ui);
            fixed_shortcut_row(ui, "调整终端字号", "Ctrl+滚轮");
            divider(ui);
            #[cfg(target_os = "macos")]
            {
                fixed_shortcut_row(ui, "全屏", "Ctrl+Cmd+F");
                divider(ui);
            }
            fixed_shortcut_row(ui, "终端右键菜单加速键", "H / V / X / C");
        },
    );
}

/// 只读快捷键行：左侧标题，右侧固定组合键。
fn fixed_shortcut_row(ui: &mut egui::Ui, title: &str, keys: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(crate::i18n::tr(title).into_owned())
                .size(14.0)
                .color(TEXT),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(crate::i18n::tr(keys).into_owned())
                    .size(12.5)
                    .color(MUTED),
            );
        });
    });
}

fn render_ssh(ui: &mut egui::Ui, panel: &mut SettingsPanel) {
    card(
        ui,
        "连接默认值",
        "仅影响保存后新建立的 SSH 会话。",
        |ui| {
            value_row(
                ui,
                "连接超时",
                "建立 TCP/SSH 会话的最长等待时间",
                |ui| {
                    ui.add(
                        egui::DragValue::new(&mut panel.draft.connect_timeout_secs)
                            .range(1..=300)
                            .suffix(crate::i18n::tr(" 秒").into_owned()),
                    );
                },
            );
            divider(ui);
            value_row(ui, "Keepalive", "0 表示禁用应用层保活", |ui| {
                ui.add(
                    egui::DragValue::new(&mut panel.draft.keepalive_interval_secs)
                        .range(0..=3600)
                        .suffix(crate::i18n::tr(" 秒").into_owned()),
                );
            });
            divider(ui);
            value_row(
                ui,
                "默认字符集",
                "新建连接使用的字符编码",
                |ui| {
                    egui::ComboBox::from_id_salt("settings_ssh_charset")
                        .selected_text(&panel.draft.default_charset)
                        .show_ui(ui, |ui| {
                            for charset in ["UTF-8", "GBK", "GB2312"] {
                                ui.selectable_value(
                                    &mut panel.draft.default_charset,
                                    charset.to_string(),
                                    charset,
                                );
                            }
                        });
                },
            );
        },
    );
}

fn render_transfer(ui: &mut egui::Ui, panel: &mut SettingsPanel) {
    card(
        ui,
        "传输策略",
        "适用于文件管理器与批量传输任务。",
        |ui| {
            setting_label(ui, "默认下载目录", "本地接收文件的默认位置");
            path_picker(
                ui,
                &mut panel.draft.default_download_dir,
                "选择默认下载目录",
            );
            divider(ui);
            value_row(
                ui,
                "断点续传阈值",
                "超过该大小时启用续传检查",
                |ui| {
                    ui.add(
                        egui::DragValue::new(&mut panel.draft.resume_threshold_mb)
                            .range(0..=102_400)
                            .suffix(" MB"),
                    );
                },
            );
            divider(ui);
            value_row(
                ui,
                "最大重试次数",
                "单个任务失败后的自动重试",
                |ui| {
                    ui.add(egui::DragValue::new(&mut panel.draft.max_retries).range(0..=20));
                },
            );
            divider(ui);
            value_row(ui, "并发传输数", "同时运行的文件任务", |ui| {
                ui.add(egui::DragValue::new(&mut panel.draft.concurrent_transfers).range(1..=8));
            });
        },
    );
}

fn render_zmodem(ui: &mut egui::Ui, panel: &mut SettingsPanel) {
    card(
        ui,
        "接收与检测",
        "ZMODEM 在终端输出中识别 sz/rz 协议帧。",
        |ui| {
            toggle_row(
                ui,
                "启用 ZMODEM",
                "允许终端发送和接收文件",
                &mut panel.draft.zmodem_enabled,
            );
            divider(ui);
            ui.add_enabled_ui(panel.draft.zmodem_enabled, |ui| {
                toggle_row(
                    ui,
                    "自动接收",
                    "检测远端 sz 后打开接收流程",
                    &mut panel.draft.zmodem_auto_detect,
                );
                divider(ui);
                setting_label(ui, "下载目录", "支持使用 ~/Downloads 形式");
                path_picker(
                    ui,
                    &mut panel.draft.zmodem_download_dir,
                    "选择 ZMODEM 下载目录",
                );
                divider(ui);
                value_row(ui, "传输超时", "无数据活动时中止任务", |ui| {
                    ui.add(
                        egui::DragValue::new(&mut panel.draft.zmodem_timeout_secs)
                            .range(MIN_ZMODEM_TIMEOUT_SECS..=MAX_ZMODEM_TIMEOUT_SECS)
                            .suffix(crate::i18n::tr(" 秒").into_owned()),
                    );
                });
            });
        },
    );
}

fn render_remote(ui: &mut egui::Ui, panel: &mut SettingsPanel, action: &mut SettingsPanelAction) {
    let status = panel.remote_status.clone();
    if status.enabled {
        // 远程服务开启时定期刷新状态（公网中转重连、在线会话数变化等）。
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(800));
    }

    const AMBER: egui::Color32 = egui::Color32::from_rgb(0xf2, 0xc2, 0x5c);

    // 顶部三步流程引导条：先配强口令 → 再启用远程与中转 → 获取固定访问入口
    let step1_done = status.persistent_auth;
    let step2_done = status.running;
    let step3_done = status.running && (!status.relay_enabled || status.public_url.is_some());
    egui::Frame::new()
        .fill(PANEL)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                remote_step_pill(ui, "1", "配置强口令与 2FA", step1_done, !step1_done);
                ui.label(egui::RichText::new("→").size(13.0).color(DIM));
                remote_step_pill(
                    ui,
                    "2",
                    "启用远程与公网中转",
                    step2_done,
                    step1_done && !step2_done,
                );
                ui.label(egui::RichText::new("→").size(13.0).color(DIM));
                remote_step_pill(
                    ui,
                    "3",
                    "复制地址手机接入",
                    step3_done,
                    step2_done && !step3_done,
                );
            });
        });

    // 若已运行或出现异常，顶部显示一行快捷状态栏，日常免滚动直接复制公网地址
    if status.running || status.last_error.is_some() {
        ui.add_space(10.0);
        let accent = if status.last_error.is_some() {
            RED
        } else if status.public_url.is_some() || !status.relay_enabled {
            GREEN
        } else {
            CYAN
        };
        let fill = if status.last_error.is_some() {
            egui::Color32::from_rgb(0x23, 0x15, 0x18)
        } else {
            egui::Color32::from_rgb(0x11, 0x1e, 0x1a)
        };
        egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, accent))
            .corner_radius(8.0)
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    if let Some(error) = status.last_error.as_deref() {
                        ui.label(
                            egui::RichText::new(format!("● 启动异常：{error}"))
                                .size(13.0)
                                .color(RED),
                        );
                    } else {
                        let slot_prefix = match status.device_slot {
                            Some(slot) if slot > 1 => format!("实例 #{slot} · "),
                            None if !status.device_id.is_empty() => "临时实例 · ".to_string(),
                            _ => String::new(),
                        };
                        let port_str = status
                            .bound_port
                            .map(|p| format!("{slot_prefix}端口 {p}"))
                            .unwrap_or_else(|| format!("{slot_prefix}运行中"));
                        let relay_tag = if status.relay_enabled {
                            format!(" · {}", status.relay_state)
                        } else {
                            String::new()
                        };
                        ui.label(
                            egui::RichText::new(format!(
                                "● 远程服务运行中（{port_str}）{relay_tag}"
                            ))
                            .size(13.0)
                            .color(accent),
                        );
                        if let Some(public_url) = status.public_url.as_deref() {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.add(remote_action_button("复制公网地址", true)).clicked()
                                    {
                                        panel.remote_commands.push(RemotePanelCommand::CopyText {
                                            label: "公网访问地址".into(),
                                            text: public_url.to_string(),
                                        });
                                    }
                                    ui.label(
                                        egui::RichText::new(public_url)
                                            .monospace()
                                            .size(12.5)
                                            .color(CYAN_HOVER),
                                    );
                                },
                            );
                        }
                    }
                });
            });
        render_remote_inline_feedback(ui, panel, RemoteFeedbackScope::Status);
    }

    ui.add_space(12.0);

    // 步骤 1：安全与认证（先配置强口令，即时生效）
    remote_step_card(
        ui,
        "1",
        "安全与认证（即时生效）",
        "先设置本机强口令再对外开启远程访问；口令仅以 PBKDF2 哈希保存在 ~/.config/guishell/remote-auth.json，不上传中转。",
        step1_done,
        if status.persistent_auth {
            if status.totp_enabled {
                ("✓ 已配置强口令 · 2FA 已启用", GREEN)
            } else {
                ("✓ 已配置持久化强口令", GREEN)
            }
        } else {
            ("待配置 · 当前仅临时随机口令", AMBER)
        },
        |ui| {
            setting_label(
                ui,
                "持久化登录强口令",
                if status.persistent_auth {
                    "已生效；如需更换，请在下方输入新口令（至少 10 位）并保存"
                } else {
                    "至少 10 位字符；保存后立即取代重启会变化的临时随机口令"
                },
            );
            let mut submit_password = false;
            ui.horizontal(|ui| {
                let half = ((ui.available_width() - 10.0) * 0.5).max(120.0);
                let new_hint = if status.persistent_auth {
                    "输入新强口令以修改（至少 10 位）"
                } else {
                    "输入强口令（至少 10 位）"
                };
                ui.add_sized(
                    [half, 36.0],
                    egui::TextEdit::singleline(&mut panel.remote_new_password)
                        .password(!panel.remote_show_password)
                        .hint_text(new_hint)
                        .vertical_align(egui::Align::Center)
                        .margin(egui::Margin::symmetric(10, 7)),
                );
                let confirm_resp = ui.add_sized(
                    [half, 36.0],
                    egui::TextEdit::singleline(&mut panel.remote_confirm_password)
                        .password(!panel.remote_show_password)
                        .hint_text("再次输入确认口令")
                        .vertical_align(egui::Align::Center)
                        .margin(egui::Margin::symmetric(10, 7)),
                );
                if confirm_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit_password = true;
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.checkbox(&mut panel.remote_show_password, "明文显示口令");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_label = if status.persistent_auth {
                        "更新强口令"
                    } else {
                        "保存强口令"
                    };
                    if ui.add(remote_action_button(btn_label, true)).clicked() {
                        submit_password = true;
                    }
                });
            });

            if submit_password {
                let pwd = panel.remote_new_password.trim().to_string();
                let confirm = panel.remote_confirm_password.trim().to_string();
                if pwd.chars().count() < 10 {
                    panel.set_remote_feedback(
                        RemoteFeedbackScope::Password,
                        "强口令长度至少需要 10 位字符。".into(),
                        true,
                    );
                } else if pwd != confirm {
                    panel.set_remote_feedback(
                        RemoteFeedbackScope::Password,
                        "两次输入的口令不一致，请重新核对。".into(),
                        true,
                    );
                } else {
                    panel.remote_new_password.clear();
                    panel.remote_confirm_password.clear();
                    panel
                        .remote_commands
                        .push(RemotePanelCommand::SetPassword(pwd));
                }
            }

            // 口令保存结果就地内联提示（紧贴按钮下方，立即可见）
            render_remote_inline_feedback(ui, panel, RemoteFeedbackScope::Password);

            divider(ui);

            value_row(
                ui,
                "两步验证（TOTP 2FA，推荐公网开启）",
                "支持 Google / Microsoft Authenticator 等 6 位动态口令",
                |ui| {
                    if status.totp_enabled {
                        if ui.add(remote_danger_button("关闭 2FA")).clicked() {
                            panel.remote_commands.push(RemotePanelCommand::DisableTotp);
                        }
                        if ui
                            .add(remote_action_button("重新生成 2FA 密钥", false))
                            .clicked()
                        {
                            panel.remote_commands.push(RemotePanelCommand::EnableTotp);
                        }
                    } else if ui
                        .add(remote_action_button("启用 2FA 动态口令", false))
                        .clicked()
                    {
                        panel.remote_commands.push(RemotePanelCommand::EnableTotp);
                    }
                },
            );

            render_remote_inline_feedback(ui, panel, RemoteFeedbackScope::Totp);

            if let Some(info) = panel.remote_totp_setup.clone() {
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(PANEL_RAISED)
                    .stroke(egui::Stroke::new(1.0, BORDER))
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let grouped_secret = info
                            .secret
                            .as_bytes()
                            .chunks(4)
                            .filter_map(|chunk| std::str::from_utf8(chunk).ok())
                            .collect::<Vec<_>>()
                            .join(" ");
                        remote_copyable_row(
                            ui,
                            "2FA Base32 密钥",
                            &grouped_secret,
                            CYAN,
                            panel,
                            "2FA 密钥",
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(
                                    "可在手机认证器中选择「手动输入密钥」，或复制 otpauth URI 导入。",
                                )
                                .size(11.5)
                                .color(MUTED),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(remote_action_button("复制 otpauth 链接", false))
                                        .clicked()
                                    {
                                        panel.remote_commands.push(RemotePanelCommand::CopyText {
                                            label: "otpauth 链接".into(),
                                            text: info.uri.clone(),
                                        });
                                    }
                                },
                            );
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [170.0, 34.0],
                                egui::TextEdit::singleline(&mut panel.remote_totp_probe)
                                    .hint_text("输入 6 位动态码测试")
                                    .vertical_align(egui::Align::Center)
                                    .margin(egui::Margin::symmetric(10, 6)),
                            );
                            if ui.add(remote_action_button("测试验证", false)).clicked() {
                                let code = panel.remote_totp_probe.trim().to_string();
                                panel.remote_totp_probe.clear();
                                panel
                                    .remote_commands
                                    .push(RemotePanelCommand::VerifyTotp(code));
                            }
                        });
                    });
            }
        },
    );

    // 步骤 1 → 步骤 2 视觉衔接引导
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        let (arrow_color, hint) = if status.persistent_auth {
            (
                GREEN,
                "↓  强口令已就绪，继续在下方开启远程 Web 控制台与公网中转",
            )
        } else {
            (
                MUTED,
                "↓  建议先完成步骤 1 强口令配置，再开启下方远程 Web 控制台",
            )
        };
        ui.label(egui::RichText::new(hint).size(12.0).color(arrow_color));
    });
    ui.add_space(6.0);

    // 步骤 2：启用远程 Web 控制台与公网中转
    remote_step_card(
        ui,
        "2",
        "启用远程 Web 控制台与公网中转",
        "开启远程服务并配置自建公网中转地址；修改后点击下方「保存并应用」或右上角「保存设置」生效。",
        step2_done,
        if status.running {
            ("✓ 远程服务已启动", GREEN)
        } else if panel.draft.remote_enabled {
            ("待保存生效", CYAN)
        } else {
            ("未启用", MUTED)
        },
        |ui| {
            if !status.persistent_auth && panel.draft.remote_enabled {
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(0x24, 0x1e, 0x12))
                    .stroke(egui::Stroke::new(1.0, AMBER))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(
                                "安全提醒：尚未完成「步骤 1」持久化强口令设置，对外开放公网中转前建议先保存强口令。",
                            )
                            .size(12.0)
                            .color(AMBER),
                        );
                    });
                ui.add_space(10.0);
            }

            toggle_row(
                ui,
                "启用远程 Web 控制台",
                "开启后可用手机浏览器访问本实例的本地与 SSH 标签页",
                &mut panel.draft.remote_enabled,
            );
            divider(ui);

            ui.add_enabled_ui(panel.draft.remote_enabled, |ui| {
                value_row(
                    ui,
                    "本机监听端口",
                    "端口被其他 LiteTerm 实例占用时会自动向后递增尝试",
                    |ui| {
                        ui.add(
                            egui::DragValue::new(&mut panel.draft.remote_port)
                                .range(MIN_REMOTE_PORT..=MAX_REMOTE_PORT),
                        );
                    },
                );
                divider(ui);

                value_row(
                    ui,
                    "监听网卡范围",
                    "仅用公网中转时选「仅本机」更安全；手机同 Wi-Fi 直连选「局域网」",
                    |ui| {
                        let current_label = if panel.draft.remote_bind_mode == "lan" {
                            "局域网可见（0.0.0.0）"
                        } else {
                            "仅本机（127.0.0.1，推荐）"
                        };
                        egui::ComboBox::from_id_salt("settings_remote_bind_mode")
                            .selected_text(current_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut panel.draft.remote_bind_mode,
                                    "loopback".to_string(),
                                    "仅本机（127.0.0.1，推荐）",
                                );
                                ui.selectable_value(
                                    &mut panel.draft.remote_bind_mode,
                                    "lan".to_string(),
                                    "局域网可见（0.0.0.0）",
                                );
                            });
                    },
                );
                divider(ui);

                toggle_row(
                    ui,
                    "启用自建公网中转（多租户固定地址）",
                    "主动出站连接 liteterm-relay 服务器，获取永久固定 /d/<设备ID>/ 公网入口，免注册账号",
                    &mut panel.draft.remote_relay_enabled,
                );
                divider(ui);

                ui.add_enabled_ui(panel.draft.remote_relay_enabled, |ui| {
                    setting_label(
                        ui,
                        "中转服务器地址",
                        "支持 https://relay.example.com 或 wss://relay.example.com/relay/connect",
                    );
                    ui.add_sized(
                        [ui.available_width(), 36.0],
                        egui::TextEdit::singleline(&mut panel.draft.remote_relay_url)
                            .hint_text("例如 https://relay.example.com")
                            .vertical_align(egui::Align::Center)
                            .margin(egui::Margin::symmetric(10, 7)),
                    );

                    ui.add_space(10.0);
                    setting_label(
                        ui,
                        "中转接入令牌（可选）",
                        "仅当中转服务器启动时配置了 --token 时填写；公开社区中转可留空",
                    );
                    ui.horizontal(|ui| {
                        let toggle_width = 64.0;
                        ui.add_sized(
                            [(ui.available_width() - toggle_width - 8.0).max(120.0), 36.0],
                            egui::TextEdit::singleline(&mut panel.draft.remote_relay_token)
                                .password(!panel.remote_show_relay_token)
                                .hint_text("留空表示无需令牌")
                                .vertical_align(egui::Align::Center)
                                .margin(egui::Margin::symmetric(10, 7)),
                        );
                        let toggle_label = if panel.remote_show_relay_token {
                            "隐藏"
                        } else {
                            "显示"
                        };
                        if ui
                            .add_sized(
                                [toggle_width, 36.0],
                                remote_action_button(toggle_label, false),
                            )
                            .clicked()
                        {
                            panel.remote_show_relay_token = !panel.remote_show_relay_token;
                        }
                    });
                });
            });

            divider(ui);
            let dirty = panel.is_dirty();
            ui.horizontal(|ui| {
                let note = if dirty {
                    "检测到网络设置修改，点击右侧按钮保存并立即生效。"
                } else {
                    "当前网络与中转配置已保存。"
                };
                ui.label(
                    egui::RichText::new(note)
                        .size(12.0)
                        .color(if dirty { CYAN } else { MUTED }),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(dirty, remote_action_button("保存并应用网络设置", true))
                        .clicked()
                    {
                        match panel.build_settings(&panel.base) {
                            Ok(settings) => *action = SettingsPanelAction::Apply(settings),
                            Err(error) => panel.set_error(error),
                        }
                    }
                });
            });
        },
    );

    ui.add_space(14.0);

    // 步骤 3：运行状态、访问入口与会话管理
    let (status_badge_text, status_badge_color) = if !status.enabled {
        ("未启用".to_string(), MUTED)
    } else if status.running {
        match status.bound_port {
            Some(port) => (format!("● 运行中（端口 {port}）"), GREEN),
            None => ("● 运行中".to_string(), GREEN),
        }
    } else if status.last_error.is_some() {
        ("● 启动异常".to_string(), RED)
    } else {
        ("● 正在启动…".to_string(), CYAN)
    };
    remote_step_card(
        ui,
        "3",
        "运行状态、访问入口与会话管理",
        "复制固定公网地址或局域网地址到手机浏览器访问，支持随时踢出全部已登录设备。",
        step3_done,
        (&status_badge_text, status_badge_color),
        |ui| {
            render_remote_inline_feedback(ui, panel, RemoteFeedbackScope::Status);

            if let Some(error) = status.last_error.as_deref() {
                ui.label(
                    egui::RichText::new(format!("错误：{error}"))
                        .size(12.0)
                        .color(RED),
                );
                divider(ui);
            }

            let device_id_desc = match status.device_slot {
                Some(slot) if slot > 1 => format!(
                    "多开窗口自动分配独立槽位密钥（实例 #{slot}），与其它窗口各自拥有独立公网地址、互不覆盖"
                ),
                None if !status.device_id.is_empty() => {
                    "同时运行窗口超过槽位上限，当前使用临时身份（仅本次运行有效）".to_string()
                }
                _ => "基于本机 Ed25519 私钥生成，无需注册账号，重连不换地址".to_string(),
            };
            value_row(ui, "设备固定 ID", &device_id_desc, |ui| {
                let device_id = if status.device_id.is_empty() {
                    "（未生成）".to_string()
                } else {
                    status.device_id.clone()
                };
                if !status.device_id.is_empty()
                    && ui.add(remote_action_button("复制", false)).clicked()
                {
                    panel.remote_commands.push(RemotePanelCommand::CopyText {
                        label: "设备 ID".into(),
                        text: status.device_id.clone(),
                    });
                }
                if let Some(slot) = status.device_slot.filter(|&s| s > 1) {
                    ui.label(
                        egui::RichText::new(format!("实例 #{slot}"))
                            .size(11.5)
                            .color(AMBER),
                    );
                } else if status.device_slot.is_none() && !status.device_id.is_empty() {
                    ui.label(egui::RichText::new("临时").size(11.5).color(AMBER));
                }
                ui.label(
                    egui::RichText::new(device_id)
                        .monospace()
                        .size(13.0)
                        .color(CYAN),
                );
            });

            divider(ui);

            let relay_color = if !status.relay_enabled {
                MUTED
            } else if status.public_url.is_some() {
                GREEN
            } else if status.relay_state.contains("失败")
                || status.relay_state.contains("拒绝")
                || status.relay_state.contains("断开")
                || status.relay_state.contains("无效")
            {
                RED
            } else {
                CYAN
            };
            value_row(
                ui,
                "公网中转状态",
                "连接自建 liteterm-relay 后的独立公网访问入口",
                |ui| {
                    ui.label(
                        egui::RichText::new(&status.relay_state)
                            .size(13.0)
                            .color(relay_color),
                    );
                },
            );

            if let Some(public_url) = status.public_url.as_deref() {
                ui.add_space(4.0);
                remote_copyable_row(
                    ui,
                    "固定公网地址",
                    public_url,
                    CYAN_HOVER,
                    panel,
                    "公网访问地址",
                );
            }

            if !status.local_urls.is_empty() {
                divider(ui);
                setting_label(
                    ui,
                    "本机 / 局域网访问地址",
                    "同一 Wi-Fi 下手机可直接访问局域网地址",
                );
                for (index, url) in status.local_urls.iter().enumerate() {
                    let label = if index == 0 {
                        "本机地址"
                    } else {
                        "局域网地址"
                    };
                    remote_copyable_row(ui, label, url, TEXT, panel, label);
                }
            }

            if !status.persistent_auth {
                if let Some(ephemeral) = status.ephemeral_password.as_deref() {
                    divider(ui);
                    remote_copyable_row(ui, "本次临时口令", ephemeral, AMBER, panel, "临时口令");
                    ui.label(
                        egui::RichText::new(
                            "提示：当前未在「步骤 1」设置持久化强口令，重启 LiteTerm 后此临时口令会更换。",
                        )
                        .size(11.5)
                        .color(MUTED),
                    );
                }
            }

            divider(ui);

            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("当前在线会话：{}", status.online_sessions))
                        .size(12.5)
                        .color(MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let revoke_enabled = status.online_sessions > 0;
                    if ui
                        .add_enabled(
                            revoke_enabled,
                            remote_danger_button(&format!(
                                "踢出全部已登录设备 ({})",
                                status.online_sessions
                            )),
                        )
                        .clicked()
                    {
                        panel
                            .remote_commands
                            .push(RemotePanelCommand::RevokeAllSessions);
                    }
                    if ui
                        .add_enabled(status.enabled, remote_action_button("重启远程服务", false))
                        .clicked()
                    {
                        panel
                            .remote_commands
                            .push(RemotePanelCommand::RestartService);
                    }
                });
            });
        },
    );
}

fn remote_step_pill(ui: &mut egui::Ui, step_num: &str, label: &str, completed: bool, active: bool) {
    let (badge_bg, badge_fg, text_color) = if completed {
        (GREEN, BACKGROUND, GREEN)
    } else if active {
        (CYAN, BACKGROUND, TEXT)
    } else {
        (PANEL_RAISED, MUTED, MUTED)
    };
    let badge_text = if completed { "✓" } else { step_num };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 10.0, badge_bg);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            badge_text,
            egui::FontId::proportional(11.5),
            badge_fg,
        );
        ui.label(egui::RichText::new(label).size(12.5).color(text_color));
    });
}

fn remote_step_card<R>(
    ui: &mut egui::Ui,
    step_num: &str,
    title: &str,
    description: &str,
    completed: bool,
    status_badge: (&str, egui::Color32),
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (circle_bg, circle_fg, circle_text) = if completed {
                    (GREEN, BACKGROUND, "✓")
                } else {
                    (CYAN, BACKGROUND, step_num)
                };
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 12.0, circle_bg);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    circle_text,
                    egui::FontId::proportional(12.5),
                    circle_fg,
                );
                ui.label(egui::RichText::new(title).size(16.0).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (badge_text, badge_color) = status_badge;
                    egui::Frame::new()
                        .fill(PANEL_RAISED)
                        .stroke(egui::Stroke::new(1.0, badge_color))
                        .corner_radius(12.0)
                        .inner_margin(egui::Margin::symmetric(10, 3))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(badge_text)
                                    .size(11.5)
                                    .color(badge_color),
                            );
                        });
                });
            });
            ui.add_space(4.0);
            ui.label(egui::RichText::new(description).size(12.5).color(MUTED));
            ui.add_space(14.0);
            add_contents(ui)
        })
        .inner
}

fn render_remote_inline_feedback(
    ui: &mut egui::Ui,
    panel: &mut SettingsPanel,
    target_scope: RemoteFeedbackScope,
) {
    let Some((scope, message, is_error)) = panel.remote_feedback.clone() else {
        return;
    };
    if scope != target_scope {
        return;
    }
    let accent = if is_error { RED } else { GREEN };
    let fill = if is_error {
        egui::Color32::from_rgb(0x25, 0x16, 0x1a)
    } else {
        egui::Color32::from_rgb(0x13, 0x24, 0x1c)
    };
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, accent))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&message).size(12.5).color(accent));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("关闭").size(11.5).color(MUTED))
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(egui::Stroke::NONE),
                        )
                        .clicked()
                    {
                        panel.remote_feedback = None;
                    }
                });
            });
        });
}

fn remote_copyable_row(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    value_color: egui::Color32,
    panel: &mut SettingsPanel,
    copy_label: &str,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(12.5).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(remote_action_button("复制", false)).clicked() {
                panel.remote_commands.push(RemotePanelCommand::CopyText {
                    label: copy_label.to_string(),
                    text: value.to_string(),
                });
            }
            ui.label(
                egui::RichText::new(value)
                    .monospace()
                    .size(12.5)
                    .color(value_color),
            );
        });
    });
}

fn remote_action_button(label: &str, primary: bool) -> egui::Button<'static> {
    if primary {
        egui::Button::new(
            egui::RichText::new(label.to_string())
                .size(12.5)
                .color(BACKGROUND),
        )
        .fill(CYAN)
        .stroke(egui::Stroke::NONE)
        .corner_radius(6.0)
        .min_size(egui::vec2(64.0, 30.0))
    } else {
        egui::Button::new(
            egui::RichText::new(label.to_string())
                .size(12.5)
                .color(TEXT),
        )
        .fill(INPUT)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .corner_radius(6.0)
        .min_size(egui::vec2(56.0, 30.0))
    }
}

fn remote_danger_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label.to_string()).size(12.5).color(RED))
        .fill(egui::Color32::from_rgb(0x24, 0x15, 0x18))
        .stroke(egui::Stroke::new(1.0, RED))
        .corner_radius(6.0)
        .min_size(egui::vec2(72.0, 30.0))
}

fn render_about(ui: &mut egui::Ui) {
    card(
        ui,
        "LiteTerm",
        "轻量、跨平台的多协议终端工作区。",
        |ui| {
            ui.horizontal(|ui| {
                let (logo, _) =
                    ui.allocate_exact_size(egui::vec2(58.0, 58.0), egui::Sense::hover());
                ui.painter().rect(
                    logo,
                    12.0,
                    egui::Color32::from_rgb(0x17, 0x24, 0x2a),
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(0x2c, 0x42, 0x4a)),
                    egui::epaint::StrokeKind::Inside,
                );
                ui.painter().text(
                    logo.center(),
                    egui::Align2::CENTER_CENTER,
                    ">_",
                    egui::FontId::monospace(20.0),
                    CYAN,
                );
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(if crate::i18n::is_english() {
                            format!("Version {}", env!("CARGO_PKG_VERSION"))
                        } else {
                            format!("版本 {}", env!("CARGO_PKG_VERSION"))
                        })
                        .size(15.0)
                        .color(TEXT),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · {}",
                            std::env::consts::OS,
                            std::env::consts::ARCH
                        ))
                        .size(13.0)
                        .color(MUTED),
                    );
                    ui.label(
                        egui::RichText::new("Rust · WGPU · egui")
                            .size(12.0)
                            .color(DIM),
                    );
                });
            });
            ui.add_space(14.0);
            ui.label(
            egui::RichText::new(crate::i18n::tr("配置保存在用户配置目录中，写入采用临时文件与原子替换，避免异常退出造成配置损坏。").into_owned())
                .size(13.0)
                .color(MUTED),
        );
        },
    );
}

fn render_theme_catalog(
    ui: &mut egui::Ui,
    themes: &[&crate::themes::TerminalTheme],
    columns: usize,
    rows: usize,
    selected_theme: &mut String,
) {
    const ROW_HEIGHT: f32 = 132.0;
    for row in 0..rows {
        let predicted = egui::Rect::from_min_size(
            ui.next_widget_position(),
            egui::vec2(ui.available_width(), ROW_HEIGHT),
        );
        if ui.clip_rect().expand(ROW_HEIGHT).intersects(predicted) {
            ui.columns(columns, |column_ui| {
                for (column, target) in column_ui.iter_mut().enumerate() {
                    let index = row * columns + column;
                    if let Some(theme) = themes.get(index) {
                        if theme_preview(target, theme, *selected_theme == theme.name) {
                            *selected_theme = theme.name.to_string();
                        }
                    } else {
                        target.allocate_space(egui::vec2(target.available_width(), ROW_HEIGHT));
                    }
                }
            });
        } else {
            ui.allocate_space(egui::vec2(ui.available_width(), ROW_HEIGHT));
        }
    }
}

fn theme_preview(ui: &mut egui::Ui, theme: &crate::themes::TerminalTheme, selected: bool) -> bool {
    let width = ui.available_width().max(180.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 132.0), egui::Sense::click());
    let stroke = if selected || response.hovered() {
        egui::Stroke::new(1.0, if selected { CYAN } else { BORDER_HOVER })
    } else {
        egui::Stroke::new(1.0, BORDER)
    };
    ui.painter().rect(
        rect,
        8.0,
        PANEL_RAISED,
        stroke,
        egui::epaint::StrokeKind::Inside,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 12.0, rect.top() + 16.0),
        egui::Align2::LEFT_CENTER,
        if selected {
            format!("✓ {}", crate::i18n::tr(theme.name))
        } else {
            crate::i18n::tr(theme.name).into_owned()
        },
        egui::FontId::proportional(13.0),
        if selected { CYAN } else { TEXT },
    );
    let dot_y = rect.top() + 16.0;
    for (index, color) in theme.ansi.iter().take(8).enumerate() {
        let x = rect.right() - 12.0 - (7 - index) as f32 * 10.0;
        ui.painter()
            .circle_filled(egui::pos2(x, dot_y), 3.0, rgb_to_color32(*color));
    }
    let preview = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 8.0, rect.top() + 32.0),
        egui::pos2(rect.right() - 8.0, rect.bottom() - 8.0),
    );
    ui.painter()
        .rect_filled(preview, 5.0, rgb_to_color32(theme.background));
    let font = egui::FontId::monospace(12.0);
    ui.painter().text(
        egui::pos2(preview.left() + 10.0, preview.top() + 18.0),
        egui::Align2::LEFT_CENTER,
        "lfl@host:~/workspace$ ls -al",
        font.clone(),
        rgb_to_color32(theme.ansi[2]),
    );
    ui.painter().text(
        egui::pos2(preview.left() + 10.0, preview.top() + 42.0),
        egui::Align2::LEFT_CENTER,
        "drwxr-xr-x  Documents",
        font.clone(),
        rgb_to_color32(theme.foreground),
    );
    ui.painter().text(
        egui::pos2(preview.left() + 10.0, preview.top() + 66.0),
        egui::Align2::LEFT_CENTER,
        "-rw-r--r--  README.md",
        font,
        rgb_to_color32(theme.ansi[6]),
    );
    response.clicked()
}

fn handle_shortcut_capture(panel: &mut SettingsPanel, ctx: &egui::Context) {
    if panel.capturing_shortcut.is_none() {
        return;
    }
    let mut captured = None;
    ctx.input(|input| {
        for event in &input.events {
            if let egui::Event::Key {
                key,
                pressed,
                repeat,
                modifiers,
                ..
            } = event
            {
                if !*pressed || *repeat {
                    continue;
                }
                captured = Some(if *key == egui::Key::Escape {
                    None
                } else {
                    Some(shortcut_from_egui_key(*key, *modifiers))
                });
                break;
            }
        }
    });
    match captured {
        Some(None) => {
            panel.capturing_shortcut = None;
            panel.error = None;
        }
        Some(Some(Ok(binding))) => {
            if let Some(action) = panel.capturing_shortcut.take() {
                panel.draft.shortcuts.set_binding(action, binding);
            }
            panel.error = None;
            panel.feedback = None;
        }
        Some(Some(Err(error))) => panel.set_error(error),
        None => {}
    }
}

fn setting_label(ui: &mut egui::Ui, title: &str, description: &str) {
    ui.label(
        egui::RichText::new(crate::i18n::tr(title).into_owned())
            .size(14.0)
            .color(TEXT),
    );
    ui.label(
        egui::RichText::new(crate::i18n::tr(description).into_owned())
            .size(11.5)
            .color(MUTED),
    );
    ui.add_space(6.0);
}

fn font_family_picker(ui: &mut egui::Ui, panel: &mut SettingsPanel) {
    let selected = panel.draft.font_family.clone();
    egui::ComboBox::from_id_salt("settings_terminal_font_family")
        .selected_text(egui::RichText::new(selected).size(14.0).color(TEXT))
        .width(ui.available_width())
        .height(320.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.set_min_width(320.0_f32.min(ui.available_width().max(220.0)));
            ui.add_sized(
                [ui.available_width(), 34.0],
                egui::TextEdit::singleline(&mut panel.font_filter)
                    .hint_text(crate::i18n::tr("搜索已安装的等宽字体…").into_owned())
                    .vertical_align(egui::Align::Center)
                    .margin(egui::Margin::symmetric(9, 6)),
            );
            ui.separator();

            let filter = panel.font_filter.trim().to_lowercase();
            let visible = panel
                .font_families
                .iter()
                .filter(|family| filter.is_empty() || family.to_lowercase().contains(&filter))
                .cloned()
                .collect::<Vec<_>>();
            if visible.is_empty() {
                ui.label(
                    egui::RichText::new(crate::i18n::tr("没有匹配的系统等宽字体").into_owned())
                        .size(12.0)
                        .color(MUTED),
                );
            } else {
                for family in visible {
                    if ui
                        .selectable_label(panel.draft.font_family == family, &family)
                        .clicked()
                    {
                        panel.draft.font_family = family;
                        panel.font_filter.clear();
                        ui.close_menu();
                    }
                }
            }

            ui.separator();
            ui.label(
                egui::RichText::new(
                    crate::i18n::tr("自定义字体族（系统列表未收录时使用）").into_owned(),
                )
                .size(11.5)
                .color(MUTED),
            );
            ui.add_sized(
                [ui.available_width(), 34.0],
                egui::TextEdit::singleline(&mut panel.draft.font_family)
                    .hint_text(if crate::i18n::is_english() {
                        format!(
                            "For example, {}",
                            crate::settings::DEFAULT_TERMINAL_FONT_FAMILY
                        )
                    } else {
                        format!("例如 {}", crate::settings::DEFAULT_TERMINAL_FONT_FAMILY)
                    })
                    .vertical_align(egui::Align::Center)
                    .margin(egui::Margin::symmetric(9, 6)),
            );
        });
}

fn value_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    add_value: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| setting_label(ui, title, description));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add_value);
    });
}

fn toggle_row(ui: &mut egui::Ui, title: &str, description: &str, value: &mut bool) {
    value_row(ui, title, description, |ui| {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(40.0, 22.0), egui::Sense::click());
        if response.clicked() {
            *value = !*value;
        }
        ui.painter().rect_filled(
            rect,
            11.0,
            if *value {
                CYAN
            } else {
                egui::Color32::from_rgb(0x30, 0x39, 0x45)
            },
        );
        let center_x = if *value {
            rect.right() - 11.0
        } else {
            rect.left() + 11.0
        };
        ui.painter().circle_filled(
            egui::pos2(center_x, rect.center().y),
            8.0,
            if *value { BACKGROUND } else { MUTED },
        );
    });
}

fn divider(ui: &mut egui::Ui) {
    ui.add_space(7.0);
    let rect = ui.available_rect_before_wrap();
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.top()),
            egui::pos2(rect.right(), rect.top()),
        ],
        egui::Stroke::new(1.0, egui::Color32::from_rgb(0x20, 0x28, 0x32)),
    );
    ui.add_space(8.0);
}

fn small_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(egui::RichText::new(label).size(14.0).color(TEXT))
            .fill(INPUT)
            .stroke(egui::Stroke::new(1.0, BORDER))
            .corner_radius(5.0)
            .min_size(egui::vec2(28.0, 26.0)),
    )
}

fn path_picker(ui: &mut egui::Ui, value: &mut String, title: &str) {
    ui.horizontal(|ui| {
        let button_width = 68.0;
        ui.add_sized(
            [(ui.available_width() - button_width - 8.0).max(100.0), 36.0],
            egui::TextEdit::singleline(value)
                .hint_text(crate::i18n::tr("选择一个已存在的目录").into_owned())
                .vertical_align(egui::Align::Center)
                .margin(egui::Margin::symmetric(10, 7)),
        );
        if ui
            .add_sized(
                [button_width, 36.0],
                egui::Button::new(crate::i18n::tr("浏览…").into_owned()),
            )
            .clicked()
        {
            let current = shellexpand::tilde(value).into_owned();
            let mut dialog = rfd::FileDialog::new().set_title(title);
            if std::path::Path::new(&current).is_dir() {
                dialog = dialog.set_directory(current);
            }
            if let Some(path) = dialog.pick_folder() {
                *value = path.to_string_lossy().into_owned();
            }
        }
    });
}
