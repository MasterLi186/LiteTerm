//! 编译期嵌入远程 Web 控制台静态资源（单二进制零外部文件依赖）。

pub const INDEX_HTML: &[u8] = include_bytes!("../../assets/remote/index.html");
pub const APP_JS: &[u8] = include_bytes!("../../assets/remote/app.js");
pub const XTERM_JS: &[u8] = include_bytes!("../../assets/remote/xterm.min.js");
pub const XTERM_CSS: &[u8] = include_bytes!("../../assets/remote/xterm.css");
pub const ICON_256_PNG: &[u8] = include_bytes!("../../assets/icons/256x256.png");
pub const ICON_512_PNG: &[u8] = include_bytes!("../../assets/icons/512x512.png");

/// 根据访问路径前缀（直连为 `/`、经中转为 `/d/<device_id>/`）生成对应 PWA manifest，
/// 确保手机“添加到主屏幕”后直接打开该设备的固定入口。
pub fn render_manifest(base_path: &str) -> Vec<u8> {
    let normalized = if base_path.is_empty() || base_path == "/" {
        "/".to_string()
    } else {
        let trimmed = base_path.trim_end_matches('/');
        format!("{trimmed}/")
    };
    let manifest = serde_json::json!({
        "name": "LiteTerm 远程控制台",
        "short_name": "LiteTerm",
        "description": "远程查看并交互操控本机与 SSH 终端会话",
        "start_url": normalized,
        "scope": normalized,
        "display": "standalone",
        "background_color": "#12141a",
        "theme_color": "#12141a",
        "icons": [
            {
                "src": "./icon-256.png",
                "sizes": "256x256",
                "type": "image/png",
                "purpose": "any"
            },
            {
                "src": "./icon-512.png",
                "sizes": "512x512",
                "type": "image/png",
                "purpose": "any maskable"
            }
        ]
    });
    serde_json::to_vec_pretty(&manifest).unwrap_or_default()
}
