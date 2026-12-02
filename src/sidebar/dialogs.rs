use super::*;

impl Sidebar {
    pub fn render_dialogs(&mut self, ctx: &egui::Context) {
        self.dialog_new_connection(ctx);
        self.dialog_key_manager(ctx);
    }

    // ── 新建连接 ──
    fn dialog_new_connection(&mut self, ctx: &egui::Context) {
        if !self.show_new_connection {
            return;
        }
        let mut open = true;
        let mut save_and_connect = false;
        let mut save_only = false;

        let screen = ctx.input(|input| input.screen_rect());
        let max_width = (screen.width() - 32.0).max(160.0);
        let max_height = (screen.height() - 32.0).max(160.0);
        let default_width = (screen.width() * 0.45).clamp(160.0, max_width.min(520.0));
        egui::Window::new(crate::i18n::tr("新建 SSH 连接").into_owned())
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .resizable(true)
            .vscroll(true)
            .default_width(default_width)
            .max_width(max_width)
            .max_height(max_height)
            .show(ctx, |ui| {
                ui.add_space(4.0);

                ui.label(crate::i18n::tr("标签:").into_owned());
                let field_width = ui.available_width();
                ui.add_sized(
                    [field_width, 0.0],
                    egui::TextEdit::singleline(&mut self.new_conn.label),
                );

                ui.label(crate::i18n::tr("主机:").into_owned());
                let field_width = ui.available_width();
                ui.add_sized(
                    [field_width, 0.0],
                    egui::TextEdit::singleline(&mut self.new_conn.host).hint_text("192.168.1.1"),
                );

                ui.label(crate::i18n::tr("端口:").into_owned());
                let field_width = ui.available_width();
                ui.add_sized(
                    [field_width, 0.0],
                    egui::TextEdit::singleline(&mut self.new_conn.port),
                );

                ui.label(crate::i18n::tr("用户名:").into_owned());
                let field_width = ui.available_width();
                ui.add_sized(
                    [field_width, 0.0],
                    egui::TextEdit::singleline(&mut self.new_conn.user),
                );

                ui.label(crate::i18n::tr("认证:").into_owned());
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut self.new_conn.auth_idx,
                        0,
                        crate::i18n::tr("密钥").into_owned(),
                    );
                    ui.selectable_value(
                        &mut self.new_conn.auth_idx,
                        1,
                        crate::i18n::tr("密码").into_owned(),
                    );
                });

                if self.new_conn.auth_idx == 0 {
                    ui.label(crate::i18n::tr("密钥路径:").into_owned());
                    let field_width = ui.available_width();
                    ui.add_sized(
                        [field_width, 0.0],
                        egui::TextEdit::singleline(&mut self.new_conn.key_path),
                    );
                    if ui.button("浏览…").clicked() {
                        let mut dialog = rfd::FileDialog::new()
                            .set_title(crate::i18n::tr("选择 SSH 私钥文件").into_owned());
                        if let Some(ssh_dir) = dirs::home_dir().map(|home| home.join(".ssh")) {
                            dialog = dialog.set_directory(ssh_dir);
                        }
                        if let Some(path) = dialog.pick_file() {
                            self.new_conn.key_path = path.to_string_lossy().into_owned();
                        }
                    }
                } else {
                    ui.label(crate::i18n::tr("密码:").into_owned());
                    let field_width = ui.available_width();
                    ui.add_sized(
                        [field_width, 0.0],
                        egui::TextEdit::singleline(&mut self.new_conn.password).password(true),
                    );
                }

                // X11 转发仅 Linux 实现；其它平台显示为禁用，避免出现无效果的开关。
                if cfg!(target_os = "linux") {
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut self.new_conn.x11_forward,
                        crate::i18n::tr("X11 转发").into_owned(),
                    );
                    ui.add_enabled_ui(self.new_conn.x11_forward, |ui| {
                        ui.checkbox(
                            &mut self.new_conn.x11_trusted,
                            crate::i18n::tr("信任此连接（等同 ssh -Y，仅用于可信服务器）")
                                .into_owned(),
                        );
                    });
                    ui.label(
                        egui::RichText::new(
                            crate::i18n::tr(
                                "需要本机 X server 与 xauth；远端 sshd 需开启 X11Forwarding。",
                            )
                            .into_owned(),
                        )
                        .size(11.0)
                        .color(egui::Color32::from_rgb(0x7d, 0x89, 0x97)),
                    );
                    if self.new_conn.x11_forward && self.new_conn.x11_trusted {
                        ui.label(
                            egui::RichText::new(
                                crate::i18n::tr(
                                    "受信任的 X11 转发允许远端程序读取本机其他 X 客户端数据并注入输入。",
                                )
                                .into_owned(),
                            )
                            .size(11.0)
                            .color(egui::Color32::from_rgb(0xd2, 0x99, 0x22)),
                        );
                    }
                } else {
                    ui.add_space(4.0);
                    ui.add_enabled(
                        false,
                        egui::Checkbox::new(
                            &mut self.new_conn.x11_forward,
                            crate::i18n::tr("X11 转发").into_owned(),
                        ),
                    );
                    ui.label(
                        egui::RichText::new(
                            crate::i18n::tr("当前平台暂不支持 X11 转发").into_owned(),
                        )
                        .size(11.0)
                        .color(egui::Color32::from_rgb(0x7d, 0x89, 0x97)),
                    );
                }

                ui.label(crate::i18n::tr("分组:").into_owned());
                let store = ConnectionStore::load();
                let groups: Vec<String> = store.groups.keys().cloned().collect();
                egui::ComboBox::from_id_salt("group_combo")
                    .selected_text(&self.new_conn.group)
                    .width(ui.available_width())
                    .wrap_mode(egui::TextWrapMode::Wrap)
                    .show_ui(ui, |ui| {
                        for g in &groups {
                            ui.selectable_value(&mut self.new_conn.group, g.clone(), g);
                        }
                        ui.selectable_value(
                            &mut self.new_conn.group,
                            "__new__".to_string(),
                            crate::i18n::tr("+ 新建分组").into_owned(),
                        );
                    });

                if self.new_conn.group == "__new__" {
                    ui.label(crate::i18n::tr("新分组名:").into_owned());
                    let field_width = ui.available_width();
                    ui.add_sized(
                        [field_width, 0.0],
                        egui::TextEdit::singleline(&mut self.new_conn.new_group),
                    );
                }

                if !self.new_conn.status.is_empty() {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&self.new_conn.status)
                                .color(egui::Color32::from_rgb(0xf8, 0x51, 0x49)),
                        )
                        .wrap(),
                    );
                }

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(crate::i18n::tr("保存并连接").into_owned())
                        .clicked()
                    {
                        save_and_connect = true;
                    }
                    if ui.button(crate::i18n::tr("仅保存").into_owned()).clicked() {
                        save_only = true;
                    }
                    if ui.button(crate::i18n::tr("取消").into_owned()).clicked() {
                        open = false;
                    }
                });
            });

        if save_and_connect || save_only {
            if let Err(e) = self.do_save_connection() {
                self.new_conn.status = e;
            } else {
                self.reload();
                if save_and_connect {
                    // Trigger connection
                    let port = self.new_conn.port.parse().unwrap_or(22);
                    let auth = if self.new_conn.auth_idx == 0 {
                        "key"
                    } else {
                        "password"
                    };
                    self.on_connect = Some(SshConnection {
                        label: self.new_conn.label.clone(),
                        host: self.new_conn.host.clone(),
                        port,
                        user: self.new_conn.user.clone(),
                        auth: auth.to_string(),
                        key_path: self.new_conn.key_path.clone(),
                        password: self.new_conn.password.clone(),
                        group: self.new_conn.group.clone(),
                        group_color: [0x58, 0xa6, 0xff],
                        x11_forward: self.new_conn.x11_forward,
                        x11_trusted: self.new_conn.x11_forward && self.new_conn.x11_trusted,
                    });
                }
                open = false;
            }
        }
        if !open {
            self.show_new_connection = false;
        }
    }

    fn do_save_connection(&mut self) -> Result<(), String> {
        let f = &self.new_conn;
        if f.host.is_empty() {
            return Err(crate::i18n::tr("主机不能为空").into_owned());
        }
        let port: u16 = f
            .port
            .parse()
            .map_err(|_| crate::i18n::tr("端口格式无效").into_owned())?;
        let label = if f.label.is_empty() {
            f.host.clone()
        } else {
            f.label.clone()
        };
        let group_id = if f.group == "__new__" {
            if f.new_group.is_empty() {
                return Err(crate::i18n::tr("分组名不能为空").into_owned());
            }
            f.new_group.clone()
        } else {
            f.group.clone()
        };

        let auth = if f.auth_idx == 0 {
            AuthMethod::Key
        } else {
            AuthMethod::Password
        };
        let host_id = format!("{}:{}", f.host, port);

        let mut store = ConnectionStore::load();
        if !store.groups.contains_key(&group_id) {
            store.add_group(&group_id, &group_id, "#58a6ff");
        }
        store.add_host(
            &group_id,
            &host_id,
            HostConfig {
                label,
                host: f.host.clone(),
                port,
                user: f.user.clone(),
                auth,
                key_path: f.key_path.clone(),
                charset: "UTF-8".to_string(),
                proxy_jump: String::new(),
                x11_forward: f.x11_forward,
                // 未启用转发时忽略信任模式，避免无意义的持久化配置。
                x11_trusted: f.x11_forward && f.x11_trusted,
            },
        );
        store.save()?;
        // 连接配置保存成功后立即保存密码：不能等 SSH 认证成功，
        // 否则主机离线/超时时密码会丢失，下次双击仍要重新输入。
        let mut keyring_warning = None;
        if f.auth_idx == 1 && !f.password.is_empty() {
            let entry = crate::keyring::KeyringEntry::new(&f.user, &f.host, port);
            if let Err(error) = entry.store_password(&f.password) {
                log::warn!("[KEYRING] 连接配置已保存，但密码保存失败: {error}");
                keyring_warning = Some(
                    crate::i18n::tr("连接配置已保存，但密码保存失败：{error}")
                        .replace("{error}", &error.to_string()),
                );
            }
        }
        self.connection_notice = keyring_warning;
        Ok(())
    }

    // ── SSH 密钥管理 ──
    fn dialog_key_manager(&mut self, ctx: &egui::Context) {
        if !self.show_key_manager {
            return;
        }

        // Load keys on first show
        if !self.ssh_keys_loaded {
            self.ssh_keys = list_ssh_keys();
            self.ssh_keys_loaded = true;
            self.keygen_status.clear();
        }

        let mut open = true;
        let screen = ctx.input(|input| input.screen_rect());
        let max_width = (screen.width() - 32.0).max(180.0);
        let max_height = (screen.height() - 32.0).max(180.0);
        let default_width = (screen.width() * 0.6).clamp(180.0, max_width.min(720.0));
        let default_height = (screen.height() * 0.65).clamp(180.0, max_height.min(640.0));
        egui::Window::new(crate::i18n::tr("SSH 密钥管理").into_owned())
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .resizable(true)
            .vscroll(true)
            .default_size(egui::vec2(default_width, default_height))
            .max_width(max_width)
            .max_height(max_height)
            .show(ctx, |ui| {
                // Key list
                ui.heading(crate::i18n::tr("已有密钥").into_owned());
                let key_list_height = (ui.available_height() * 0.5).max(100.0);
                egui::ScrollArea::vertical()
                    .max_height(key_list_height)
                    .show(ui, |ui| {
                        for key in &self.ssh_keys {
                            ui.horizontal_wrapped(|ui| {
                                let icon = if key.is_public { "🔓" } else { "🔑" };
                                ui.label(egui::RichText::new(icon).size(12.0));
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&key.name)
                                            .size(11.0)
                                            .color(egui::Color32::from_rgb(0xc9, 0xd1, 0xd9)),
                                    )
                                    .wrap(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&key.key_type)
                                            .size(10.0)
                                            .color(egui::Color32::from_rgb(0x8b, 0x94, 0x9e)),
                                    )
                                    .wrap(),
                                );
                                if !key.fingerprint.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&key.fingerprint)
                                                .size(9.0)
                                                .color(egui::Color32::from_rgb(0x48, 0x4f, 0x58)),
                                        )
                                        .wrap(),
                                    );
                                }
                                if key.is_public {
                                    if ui
                                        .small_button(crate::i18n::tr("复制").into_owned())
                                        .clicked()
                                    {
                                        if let Ok(content) = std::fs::read_to_string(&key.path) {
                                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                                let _ = cb.set_text(&content);
                                            }
                                        }
                                    }
                                }
                            });
                        }
                    });

                ui.separator();
                ui.heading(crate::i18n::tr("生成新密钥").into_owned());
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::i18n::tr("类型:").into_owned());
                    egui::ComboBox::from_id_salt("keygen_type")
                        .selected_text(&self.keygen_type)
                        .wrap_mode(egui::TextWrapMode::Wrap)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.keygen_type,
                                "ed25519".to_string(),
                                crate::i18n::tr("ed25519 (推荐)").into_owned(),
                            );
                            ui.selectable_value(&mut self.keygen_type, "rsa".to_string(), "rsa");
                            ui.selectable_value(
                                &mut self.keygen_type,
                                "ecdsa".to_string(),
                                "ecdsa",
                            );
                        });
                });
                ui.label(crate::i18n::tr("备注:").into_owned());
                let comment_width = ui.available_width();
                ui.add_sized(
                    [comment_width, 0.0],
                    egui::TextEdit::singleline(&mut self.keygen_comment).hint_text("user@host"),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(crate::i18n::tr("生成密钥").into_owned())
                        .clicked()
                    {
                        match generate_ssh_key(&self.keygen_type, &self.keygen_comment) {
                            Ok(pub_key) => {
                                self.keygen_status =
                                    format!("✓ 已生成 id_{}\n{}", self.keygen_type, pub_key.trim());
                                self.ssh_keys = list_ssh_keys(); // reload
                            }
                            Err(e) => {
                                self.keygen_status = format!("✗ {}", e);
                            }
                        }
                    }
                });
                if !self.keygen_status.is_empty() {
                    ui.add(
                        egui::Label::new(egui::RichText::new(&self.keygen_status).size(10.0))
                            .wrap(),
                    );
                }
                ui.add_space(8.0);
                if ui.button(crate::i18n::tr("关闭").into_owned()).clicked() {
                    open = false;
                }
            });
        if !open {
            self.show_key_manager = false;
        }
    }

    // 导入/导出使用系统原生文件对话框，见 file_dialogs.rs。
}

fn list_ssh_keys() -> Vec<SshKeyInfo> {
    let ssh_dir = match dirs::home_dir() {
        Some(h) => h.join(".ssh"),
        None => return Vec::new(),
    };
    if !ssh_dir.exists() {
        return Vec::new();
    }

    let mut keys = Vec::new();
    let entries = match std::fs::read_dir(&ssh_dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let is_public = name.ends_with(".pub");
        let is_private = name.starts_with("id_") && !is_public;
        if !is_public && !is_private {
            continue;
        }

        let key_type = if name.contains("ed25519") {
            "ed25519"
        } else if name.contains("ecdsa") {
            "ecdsa"
        } else if name.contains("rsa") {
            "rsa"
        } else if name.contains("dsa") {
            "dsa"
        } else {
            "unknown"
        }
        .to_string();

        let fingerprint = if is_public {
            get_fingerprint(&path)
        } else {
            let pub_path = path.with_extension("pub");
            if pub_path.exists() {
                get_fingerprint(&pub_path)
            } else {
                String::new()
            }
        };

        keys.push(SshKeyInfo {
            name,
            path: path.to_string_lossy().to_string(),
            key_type,
            is_public,
            fingerprint,
        });
    }
    keys.sort_by(|a, b| a.name.cmp(&b.name));
    keys
}

fn get_fingerprint(pub_key_path: &std::path::Path) -> String {
    let output = match std::process::Command::new("ssh-keygen")
        .args(["-lf", &pub_key_path.to_string_lossy()])
        .output()
    {
        Ok(o) => o,
        Err(_) => return String::new(),
    };
    if output.status.success() {
        let line = String::from_utf8_lossy(&output.stdout);
        let parts: Vec<&str> = line.trim().splitn(3, ' ').collect();
        if parts.len() >= 2 {
            return parts[1].to_string();
        }
    }
    String::new()
}

fn generate_ssh_key(key_type: &str, comment: &str) -> Result<String, String> {
    let ssh_dir = dirs::home_dir().ok_or("无法获取用户目录")?.join(".ssh");
    std::fs::create_dir_all(&ssh_dir).map_err(|e| format!("创建 .ssh 失败: {}", e))?;

    let key_name = format!("id_{}", key_type);
    let key_path = ssh_dir.join(&key_name);
    if key_path.exists() {
        return Err(format!("密钥 {} 已存在", key_name));
    }

    let comment = if comment.is_empty() {
        "generated-by-liteterm"
    } else {
        comment
    };
    let output = std::process::Command::new("ssh-keygen")
        .args([
            "-t",
            key_type,
            "-C",
            comment,
            "-f",
            &key_path.to_string_lossy(),
            "-N",
            "",
        ])
        .output()
        .map_err(|e| format!("执行 ssh-keygen 失败: {}", e))?;

    if !output.status.success() {
        return Err(format!(
            "ssh-keygen 失败: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    std::fs::read_to_string(key_path.with_extension("pub"))
        .map_err(|e| format!("读取公钥失败: {}", e))
}
