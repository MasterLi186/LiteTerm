use super::*;

const BACKGROUND: egui::Color32 = egui::Color32::from_rgb(0x0d, 0x11, 0x17);
const PANEL: egui::Color32 = egui::Color32::from_rgb(0x16, 0x1b, 0x22);
const PANEL_ALT: egui::Color32 = egui::Color32::from_rgb(0x21, 0x26, 0x2d);
const BORDER: egui::Color32 = egui::Color32::from_rgb(0x30, 0x36, 0x3d);
const TEXT: egui::Color32 = egui::Color32::from_rgb(0xe6, 0xed, 0xf3);
const MUTED: egui::Color32 = egui::Color32::from_rgb(0x8b, 0x94, 0x9e);
const DIM: egui::Color32 = egui::Color32::from_rgb(0x48, 0x4f, 0x58);
const CYAN: egui::Color32 = egui::Color32::from_rgb(0x00, 0xd4, 0xff);
const GREEN: egui::Color32 = egui::Color32::from_rgb(0x3f, 0xb9, 0x50);
const RED: egui::Color32 = egui::Color32::from_rgb(0xf8, 0x51, 0x49);
const YELLOW: egui::Color32 = egui::Color32::from_rgb(0xd2, 0x99, 0x22);
pub fn render(ctx: &egui::Context, state: &mut NetworkDetailState) -> Vec<NetworkDetailAction> {
    let mut actions = Vec::new();
    // 页面可见时每 2 秒自动采样一次；进程速率依赖相邻两次累计值。
    if state.auto_refresh_due(Instant::now()) {
        if let Some(action) = state.request_refresh() {
            actions.push(action);
        }
    }
    if state.error().is_none() {
        ctx.request_repaint_after(AUTO_REFRESH_INTERVAL);
    }
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(BACKGROUND)
                .inner_margin(egui::Margin::same(0)),
        )
        .show(ctx, |ui| {
            render_toolbar(ui, state, &mut actions);
            render_request_state(ui, state);
            render_process_traffic(ui, state);
            render_table(ui, state);
        });
    actions
}

fn render_toolbar(
    ui: &mut egui::Ui,
    state: &mut NetworkDetailState,
    actions: &mut Vec<NetworkDetailAction>,
) {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(if crate::i18n::is_english() {
                        format!("Network connections - {}", state.target.status_text())
                    } else {
                        format!("网络连接 - {}", state.target.status_text())
                    })
                    .strong()
                    .color(TEXT),
                );

                let interfaces = state
                    .snapshot
                    .as_ref()
                    .map(|snapshot| {
                        snapshot
                            .interfaces()
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !interfaces.is_empty() {
                    ui.label(
                        egui::RichText::new(crate::i18n::tr("网卡").into_owned())
                            .size(10.0)
                            .color(MUTED),
                    );
                    let selected = state
                        .selected_interface
                        .as_deref()
                        .map(str::to_owned)
                        .unwrap_or_else(|| crate::i18n::tr("全部").into_owned());
                    egui::ComboBox::from_id_salt("network_detail_interface")
                        .selected_text(selected)
                        .width(130.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut state.selected_interface,
                                None,
                                crate::i18n::tr("全部").into_owned(),
                            );
                            for interface in interfaces {
                                let label = state
                                    .snapshot
                                    .as_ref()
                                    .and_then(|snapshot| snapshot.primary_address(&interface))
                                    .map(|address| format!("{interface} ({address})"))
                                    .unwrap_or_else(|| interface.clone());
                                ui.selectable_value(
                                    &mut state.selected_interface,
                                    Some(interface),
                                    label,
                                );
                            }
                        });
                }

                match state.selected_rates() {
                    Some(rates) => {
                        ui.label(
                            egui::RichText::new(format!("↑ {}/s", format_rate(rates.tx_rate)))
                                .size(10.0)
                                .color(GREEN),
                        );
                        ui.label(
                            egui::RichText::new(format!("↓ {}/s", format_rate(rates.rx_rate)))
                                .size(10.0)
                                .color(CYAN),
                        );
                    }
                    None => {
                        ui.label(egui::RichText::new("↑ —/s").size(10.0).color(DIM));
                        ui.label(egui::RichText::new("↓ —/s").size(10.0).color(DIM));
                    }
                }

                let connections_supported = state
                    .snapshot
                    .as_ref()
                    .is_none_or(|snapshot| snapshot.connections_supported);
                if connections_supported {
                    let count = state.visible_connections().len();
                    ui.label(
                        egui::RichText::new(if crate::i18n::is_english() {
                            format!("{count} connections")
                        } else {
                            format!("{count} 条连接")
                        })
                        .size(10.0)
                        .color(DIM),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let refresh = ui.add_enabled(
                        state.pending_request_id.is_none(),
                        egui::Button::new(
                            egui::RichText::new(crate::i18n::tr("刷新").into_owned())
                                .size(11.0)
                                .color(MUTED),
                        )
                        .fill(PANEL_ALT)
                        .stroke(egui::Stroke::new(1.0, BORDER)),
                    );
                    if refresh
                        .on_hover_text(
                            crate::i18n::tr("通过当前监控连接立即刷新网络详情").into_owned(),
                        )
                        .clicked()
                    {
                        if let Some(action) = state.request_refresh() {
                            actions.push(action);
                        }
                    }
                });
            });
        });
}

fn format_rate(bytes: u64) -> String {
    const KIB: u64 = 1_024;
    const MIB: u64 = 1_048_576;
    const GIB: u64 = 1_073_741_824;

    if bytes >= GIB {
        format!("{:.1}G", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1}M", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1}K", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes}B")
    }
}

fn render_request_state(ui: &mut egui::Ui, state: &NetworkDetailState) {
    match (
        state.snapshot.as_ref(),
        state.pending_request_id,
        state.error.as_deref(),
    ) {
        (None, Some(_), _) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new(crate::i18n::tr("正在加载网络连接…").into_owned())
                        .color(MUTED),
                );
            });
        }
        (None, None, Some(error)) => {
            state_banner(
                ui,
                RED,
                crate::i18n::tr(&format!("加载网络连接失败：{error}")).into_owned(),
            );
        }
        (Some(_), Some(_), _) => {
            state_banner(ui, CYAN, crate::i18n::tr("正在刷新网络连接…").into_owned());
        }
        (Some(_), None, Some(error)) => {
            state_banner(
                ui,
                YELLOW,
                crate::i18n::tr(&format!("⚠ 当前显示的是上次成功结果，刷新失败：{error}"))
                    .into_owned(),
            );
        }
        _ => {}
    }
}

fn state_banner(ui: &mut egui::Ui, color: egui::Color32, text: String) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.12))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.45)))
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(crate::i18n::tr(&text).into_owned())
                    .size(10.0)
                    .color(color),
            );
        });
}

fn render_process_traffic(ui: &mut egui::Ui, state: &mut NetworkDetailState) {
    if state.snapshot.is_none() {
        return;
    }
    let traffic_error = state
        .snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.process_traffic_error.clone());
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(PANEL)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(crate::i18n::tr("进程流量").into_owned())
                        .strong()
                        .color(TEXT),
                );
                ui.label(
                    egui::RichText::new(crate::i18n::tr("每 2 秒自动刷新").into_owned())
                        .size(10.0)
                        .color(DIM),
                );
            });
            if let Some(error) = traffic_error {
                ui.label(
                    egui::RichText::new(crate::i18n::tr(&error).into_owned())
                        .size(10.0)
                        .color(YELLOW),
                );
                return;
            }
            let rows = state.visible_process_traffic();
            if rows.is_empty() {
                ui.label(
                    egui::RichText::new(crate::i18n::tr("暂无进程流量").into_owned())
                        .size(10.0)
                        .color(MUTED),
                );
                return;
            }
            render_traffic_headers(ui, state);
            egui::ScrollArea::vertical()
                .id_salt("network_process_traffic_rows")
                .max_height(170.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for row in &rows {
                        render_process_traffic_row(ui, row);
                    }
                });
        });
}

fn render_traffic_headers(ui: &mut egui::Ui, state: &mut NetworkDetailState) {
    ui.horizontal(|ui| {
        traffic_sort_header(ui, state, "进程", TrafficSortKey::Process, 190.0);
        traffic_sort_header(ui, state, "PID", TrafficSortKey::Pid, 70.0);
        traffic_sort_header(ui, state, "↑ 速率", TrafficSortKey::TxRate, 100.0);
        traffic_sort_header(ui, state, "↓ 速率", TrafficSortKey::RxRate, 100.0);
        traffic_sort_header(ui, state, "总速率", TrafficSortKey::TotalRate, 110.0);
    });
}

fn traffic_sort_header(
    ui: &mut egui::Ui,
    state: &mut NetworkDetailState,
    label: &str,
    key: TrafficSortKey,
    width: f32,
) {
    let selected = state.traffic_sort_key() == key;
    let arrow = if selected {
        match state.traffic_sort_direction() {
            SortDirection::Ascending => " ↑",
            SortDirection::Descending => " ↓",
        }
    } else {
        ""
    };
    let text = format!("{}{arrow}", crate::i18n::tr(label));
    if ui
        .add_sized(
            egui::vec2(width, 20.0),
            egui::Button::new(egui::RichText::new(text).size(10.0).color(if selected {
                CYAN
            } else {
                MUTED
            }))
            .frame(false),
        )
        .clicked()
    {
        state.select_traffic_sort(key);
    }
}

fn render_process_traffic_row(ui: &mut egui::Ui, row: &ProcessTrafficRate) {
    let row_height = 22.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(1.0), row_height),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(
        rect,
        0.0,
        if response.hovered() { PANEL_ALT } else { PANEL },
    );
    let total = row.tx_rate + row.rx_rate;
    let columns = [
        (190.0, row.process.clone(), TEXT),
        (70.0, row.pid.to_string(), DIM),
        (
            100.0,
            format!("↑ {}/s", format_rate(row.tx_rate.max(0.0) as u64)),
            GREEN,
        ),
        (
            100.0,
            format!("↓ {}/s", format_rate(row.rx_rate.max(0.0) as u64)),
            CYAN,
        ),
        (
            110.0,
            format!("{}/s", format_rate(total.max(0.0) as u64)),
            MUTED,
        ),
    ];
    let mut left = rect.left() + 4.0;
    for (width, text, color) in columns {
        let clip =
            egui::Rect::from_min_size(egui::pos2(left, rect.top()), egui::vec2(width, row_height));
        ui.painter().with_clip_rect(clip).text(
            egui::pos2(left + 2.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::monospace(10.0),
            color,
        );
        left += width + ui.spacing().item_spacing.x;
    }
    response.on_hover_text(format!(
        "累计 ↑ {}  ↓ {}",
        format_rate(row.tx_total),
        format_rate(row.rx_total)
    ));
}

fn render_table(ui: &mut egui::Ui, state: &mut NetworkDetailState) {
    if state
        .snapshot
        .as_ref()
        .is_some_and(|snapshot| !snapshot.connections_supported)
    {
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(crate::i18n::tr("当前平台暂不支持连接列表").into_owned())
                    .size(10.0)
                    .color(MUTED),
            );
        });
        return;
    }
    egui::ScrollArea::horizontal()
        .id_salt("network_detail_table")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(850.0);
            render_headers(ui, state);
            let rows = state.visible_connections();
            if state.snapshot.is_some() && rows.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(32.0);
                    let message = if crate::i18n::is_english() {
                        state
                            .selected_interface
                            .as_deref()
                            .map(|interface| format!("No active TCP connections on {interface}"))
                            .unwrap_or_else(|| "No active TCP connections".to_string())
                    } else {
                        state
                            .selected_interface
                            .as_deref()
                            .map(|interface| format!("{interface} 上没有活跃 TCP 连接"))
                            .unwrap_or_else(|| "没有活跃 TCP 连接".to_string())
                    };
                    ui.label(egui::RichText::new(message).color(MUTED));
                });
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("network_detail_rows")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for connection in rows {
                        render_row(ui, connection);
                    }
                });
        });
}

fn render_headers(ui: &mut egui::Ui, state: &mut NetworkDetailState) {
    egui::Frame::new()
        .fill(PANEL_ALT)
        .stroke(egui::Stroke::new(1.0, BORDER))
        .inner_margin(egui::Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.set_min_width(850.0);
            ui.horizontal(|ui| {
                sort_header(ui, state, "状态", NetworkSortKey::State, 70.0);
                sort_header(ui, state, "本地地址", NetworkSortKey::LocalAddress, 230.0);
                sort_header(ui, state, "远端地址", NetworkSortKey::RemoteAddress, 230.0);
                sort_header(ui, state, "PID", NetworkSortKey::Pid, 70.0);
                sort_header(ui, state, "进程", NetworkSortKey::Process, 190.0);
            });
        });
}

fn sort_header(
    ui: &mut egui::Ui,
    state: &mut NetworkDetailState,
    label: &str,
    key: NetworkSortKey,
    width: f32,
) {
    let arrow = if state.sort_key == key {
        match state.sort_direction {
            SortDirection::Ascending => " ↑",
            SortDirection::Descending => " ↓",
        }
    } else {
        ""
    };
    if ui
        .add_sized(
            egui::vec2(width, 20.0),
            egui::Button::new(
                egui::RichText::new(format!("{}{arrow}", crate::i18n::tr(label)))
                    .size(10.0)
                    .color(if state.sort_key == key { CYAN } else { MUTED }),
            )
            .frame(false),
        )
        .clicked()
    {
        state.select_sort(key);
    }
}

fn render_row(ui: &mut egui::Ui, connection: &NetConnection) {
    let row_height = 22.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), row_height),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(
        rect,
        0.0,
        if response.hovered() {
            PANEL_ALT
        } else {
            BACKGROUND
        },
    );
    let state_color = match connection.state.as_str() {
        "ESTAB" => GREEN,
        "LISTEN" => CYAN,
        _ => MUTED,
    };
    let columns = [
        (70.0, connection.state.clone(), state_color),
        (230.0, connection.local_address.clone(), TEXT),
        (230.0, connection.remote_address.clone(), TEXT),
        (
            70.0,
            connection
                .pid
                .map(|pid| pid.to_string())
                .unwrap_or_else(|| "—".to_string()),
            DIM,
        ),
        (
            190.0,
            if connection.process.is_empty() {
                "—".to_string()
            } else {
                connection.process.clone()
            },
            if connection.process.is_empty() {
                DIM
            } else {
                TEXT
            },
        ),
    ];
    let mut left = rect.left() + 4.0;
    for (width, text, color) in columns {
        let clip =
            egui::Rect::from_min_size(egui::pos2(left, rect.top()), egui::vec2(width, row_height));
        ui.painter().with_clip_rect(clip).text(
            egui::pos2(left + 2.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::monospace(10.0),
            color,
        );
        left += width + ui.spacing().item_spacing.x;
    }
}
