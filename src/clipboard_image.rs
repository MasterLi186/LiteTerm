//! 剪贴板图片识别、PNG 编码与本机临时落地工具。
//!
//! 用于支持在 SSH（及本地）终端中把系统/微信/钉钉截图或剪贴板里的本机图片路径
//! 上传到远端 `/tmp/liteterm-paste-<user>/` 并把远端绝对路径粘贴进终端（供 Claude/Codex/agy 识别）。

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use chrono::Local;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
use uuid::Uuid;

/// 编码后 PNG 或直接读取的本地图片文件上限（20 MiB）。
pub const MAX_CLIPBOARD_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// 原始 RGBA 位图上限（64 MiB，足以覆盖 4K 截图，同时防止误粘贴超大位图撑爆内存）。
pub const MAX_CLIPBOARD_RGBA_BYTES: usize = 64 * 1024 * 1024;
/// 临时目录内最多保留的历史粘贴截图数量，超出后按时间从旧到新清理。
pub const MAX_CACHED_PASTE_IMAGES: usize = 50;
pub const PASTE_FILE_PREFIX: &str = "paste-";

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];

#[derive(Clone)]
pub enum ClipboardImageSource {
    /// 直接从剪贴板读取的 RGBA 位图数据（在后台线程编码为 PNG，不阻塞 UI）。
    Rgba {
        width: u32,
        height: u32,
        bytes: Vec<u8>,
    },
    /// 剪贴板文本或 URI 指向的本机图片文件（如微信/钉钉/文件管理器复制的图片路径）。
    LocalFile { path: PathBuf, extension: String },
    /// 已编码的图片字节流（如远程 Web 端经 WebSocket 分片上传的 PNG/JPEG/WebP 等）。
    EncodedBytes { bytes: Vec<u8>, extension: String },
    /// 任意普通文件字节流（如远程 Web 端上传的 `.txt` / `.log` / `.json` 等）。
    RawFile { bytes: Vec<u8>, filename: String },
}

impl std::fmt::Debug for ClipboardImageSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rgba {
                width,
                height,
                bytes,
            } => formatter
                .debug_struct("Rgba")
                .field("width", width)
                .field("height", height)
                .field("bytes_len", &bytes.len())
                .finish(),
            Self::LocalFile { extension, .. } => formatter
                .debug_struct("LocalFile")
                .field("extension", extension)
                .finish_non_exhaustive(),
            Self::EncodedBytes { bytes, extension } => formatter
                .debug_struct("EncodedBytes")
                .field("extension", extension)
                .field("bytes_len", &bytes.len())
                .finish(),
            Self::RawFile { bytes, filename } => formatter
                .debug_struct("RawFile")
                .field("filename", filename)
                .field("bytes_len", &bytes.len())
                .finish(),
        }
    }
}

pub enum ClipboardPastePayload {
    Image(ClipboardImageSource),
    Text(String),
    Empty,
}

pub struct PreparedClipboardImage {
    pub bytes: Vec<u8>,
    pub filename: String,
}

/// 读取剪贴板待粘贴内容：
/// - `prefer_image = true`（SSH 场景）：只要剪贴板存在图像数据，或文本是本机图片文件 URI/路径，
///   均优先返回 `Image`，以便上传远端并回填远端路径；
/// - `prefer_image = false`（本地场景）：优先粘贴普通文本，剪贴板无文本时才回退读取图像数据。
pub fn read_clipboard_paste_payload(
    clipboard: &mut arboard::Clipboard,
    prefer_image: bool,
) -> ClipboardPastePayload {
    if prefer_image {
        if let Some(source) = read_clipboard_rgba_image(clipboard) {
            return ClipboardPastePayload::Image(source);
        }
        if let Ok(text) = clipboard.get_text() {
            if let Some(source) = extract_local_image_file(&text) {
                return ClipboardPastePayload::Image(source);
            }
            if !text.is_empty() {
                return ClipboardPastePayload::Text(text);
            }
        }
        return ClipboardPastePayload::Empty;
    }

    if let Ok(text) = clipboard.get_text() {
        if !text.is_empty() {
            return ClipboardPastePayload::Text(text);
        }
    }
    if let Some(source) = read_clipboard_rgba_image(clipboard) {
        return ClipboardPastePayload::Image(source);
    }
    ClipboardPastePayload::Empty
}

fn read_clipboard_rgba_image(clipboard: &mut arboard::Clipboard) -> Option<ClipboardImageSource> {
    let image = clipboard.get_image().ok()?;
    let width = u32::try_from(image.width).ok()?;
    let height = u32::try_from(image.height).ok()?;
    if width == 0 || height == 0 || image.bytes.is_empty() {
        return None;
    }
    Some(ClipboardImageSource::Rgba {
        width,
        height,
        bytes: image.bytes.into_owned(),
    })
}

/// 解析单行文本是否为本机已存在的图片文件（支持 `file://` URI、绝对路径、`~/` 路径与首尾引号）。
pub fn extract_local_image_file(raw_text: &str) -> Option<ClipboardImageSource> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        return None;
    }
    let unquoted = strip_matching_quotes(trimmed).trim();
    if unquoted.is_empty() {
        return None;
    }
    let path_str = if let Some(uri_path) = parse_file_uri(unquoted) {
        uri_path
    } else if unquoted.starts_with('/') || unquoted.starts_with("~/") {
        shellexpand::tilde(unquoted).into_owned()
    } else {
        return None;
    };
    let path = PathBuf::from(&path_str);
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())?;
    if !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return None;
    }
    let metadata = fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return None;
    }
    Some(ClipboardImageSource::LocalFile { path, extension })
}

fn strip_matching_quotes(input: &str) -> &str {
    if input.len() >= 2 {
        let bytes = input.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'\'' && last == b'\'') || (first == b'"' && last == b'"') {
            return &input[1..input.len() - 1];
        }
    }
    input
}

fn parse_file_uri(input: &str) -> Option<String> {
    let rest = input
        .strip_prefix("file://localhost/")
        .map(|tail| format!("/{tail}"))
        .or_else(|| {
            input
                .strip_prefix("file:///")
                .map(|tail| format!("/{tail}"))
        })?;
    // 去掉可能附带的 query / fragment
    let without_query = rest.split(['?', '#']).next().unwrap_or(&rest);
    percent_decode_utf8(without_query)
}

fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_nibble(bytes[idx + 1])?;
            let lo = hex_nibble(bytes[idx + 2])?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn sanitize_paste_user(username: &str) -> String {
    let sanitized: String = username
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
        .take(32)
        .collect();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        "user".to_string()
    } else {
        sanitized
    }
}

/// 生成远端 Linux SSH 主机上的纯 ASCII 私有临时目录：`/tmp/liteterm-paste-<user>`。
pub fn paste_directory_for_user(username: &str) -> String {
    format!("/tmp/liteterm-paste-{}", sanitize_paste_user(username))
}

/// 生成本机跨平台私有临时目录（Linux 为 `/tmp/liteterm-paste-<user>`，macOS/Windows 使用系统临时目录）。
fn local_paste_directory() -> PathBuf {
    std::env::temp_dir().join(format!(
        "liteterm-paste-{}",
        sanitize_paste_user(&whoami::username())
    ))
}

/// 校验图片扩展名是否在允许白名单内，返回小写规范扩展名。
pub fn normalize_image_extension(ext: &str) -> Option<&'static str> {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    IMAGE_EXTENSIONS
        .iter()
        .copied()
        .find(|allowed| *allowed == lower)
}

/// 根据文件头魔数识别常见图片格式，返回与实际内容匹配的规范扩展名。
pub fn detect_image_extension_from_magic(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some("png");
    }
    if bytes.len() >= 3 && bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some("jpg");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some("gif");
    }
    if bytes.len() >= 2 && bytes.starts_with(b"BM") {
        return Some("bmp");
    }
    None
}

/// 校验已编码字节流的文件头魔数是否属于常见图片格式（PNG/JPEG/WebP/GIF/BMP）。
pub fn has_valid_image_magic(bytes: &[u8]) -> bool {
    detect_image_extension_from_magic(bytes).is_some()
}

/// 在后台线程将剪贴板图片转为待写入字节与纯 ASCII 文件名（无空格、无中文）。
pub fn prepare_clipboard_image(
    source: ClipboardImageSource,
) -> Result<PreparedClipboardImage, String> {
    match source {
        ClipboardImageSource::Rgba {
            width,
            height,
            bytes,
        } => {
            if bytes.len() > MAX_CLIPBOARD_RGBA_BYTES {
                return Err(format!(
                    "剪贴板图片过大（原始位图 {:.1} MiB，超过 {} MiB 上限）",
                    bytes.len() as f64 / (1024.0 * 1024.0),
                    MAX_CLIPBOARD_RGBA_BYTES / (1024 * 1024)
                ));
            }
            let expected = (width as usize)
                .checked_mul(height as usize)
                .and_then(|pixels| pixels.checked_mul(4))
                .ok_or_else(|| "剪贴板图片尺寸溢出".to_string())?;
            if bytes.len() != expected {
                return Err(format!(
                    "剪贴板图像像素长度不匹配（期望 {expected} 字节，实际 {} 字节）",
                    bytes.len()
                ));
            }
            let mut png_bytes = Vec::with_capacity((bytes.len() / 8).max(4096));
            let encoder = PngEncoder::new_with_quality(
                &mut png_bytes,
                CompressionType::Fast,
                FilterType::Adaptive,
            );
            encoder
                .write_image(&bytes, width, height, ExtendedColorType::Rgba8)
                .map_err(|error| format!("编码剪贴板 PNG 失败: {error}"))?;
            if png_bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
                return Err(format!(
                    "编码后的 PNG 过大（{:.1} MiB，超过 {} MiB 上限）",
                    png_bytes.len() as f64 / (1024.0 * 1024.0),
                    MAX_CLIPBOARD_IMAGE_BYTES / (1024 * 1024)
                ));
            }
            Ok(PreparedClipboardImage {
                bytes: png_bytes,
                filename: build_paste_filename("png"),
            })
        }
        ClipboardImageSource::LocalFile { path, extension } => {
            let metadata = fs::metadata(&path)
                .map_err(|error| format!("无法读取本地图片 {}: {error}", path.display()))?;
            if !metadata.is_file() {
                return Err(format!("目标不是普通文件: {}", path.display()));
            }
            if metadata.len() as usize > MAX_CLIPBOARD_IMAGE_BYTES {
                return Err(format!(
                    "本地图片过大（{:.1} MiB，超过 {} MiB 上限）",
                    metadata.len() as f64 / (1024.0 * 1024.0),
                    MAX_CLIPBOARD_IMAGE_BYTES / (1024 * 1024)
                ));
            }
            let file = File::open(&path)
                .map_err(|error| format!("打开本地图片 {} 失败: {error}", path.display()))?;
            let mut bytes = Vec::with_capacity((metadata.len() as usize).min(4 * 1024 * 1024));
            file.take((MAX_CLIPBOARD_IMAGE_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("读取本地图片 {} 失败: {error}", path.display()))?;
            if bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
                return Err(format!(
                    "本地图片过大（超过 {} MiB 上限）",
                    MAX_CLIPBOARD_IMAGE_BYTES / (1024 * 1024)
                ));
            }
            if bytes.is_empty() {
                return Err(format!("本地图片为空: {}", path.display()));
            }
            let safe_ext = if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
                extension.as_str()
            } else {
                "png"
            };
            Ok(PreparedClipboardImage {
                bytes,
                filename: build_paste_filename(safe_ext),
            })
        }
        ClipboardImageSource::EncodedBytes {
            bytes,
            extension: _,
        } => {
            if bytes.is_empty() {
                return Err("上传的图片数据为空".to_string());
            }
            if bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
                return Err(format!(
                    "上传的图片过大（{:.1} MiB，超过 {} MiB 上限）",
                    bytes.len() as f64 / (1024.0 * 1024.0),
                    MAX_CLIPBOARD_IMAGE_BYTES / (1024 * 1024)
                ));
            }
            // 以实际二进制魔数决定落盘扩展名，避免前端文件名扩展名与内容编码不一致。
            let Some(safe_ext) = detect_image_extension_from_magic(&bytes) else {
                return Err("不支持的图片内容格式（仅支持 PNG/JPEG/WebP/GIF/BMP）".to_string());
            };
            Ok(PreparedClipboardImage {
                bytes,
                filename: build_paste_filename(safe_ext),
            })
        }
        ClipboardImageSource::RawFile { bytes, filename } => {
            if bytes.is_empty() {
                return Err("上传的文件内容为空".to_string());
            }
            if bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
                return Err(format!(
                    "上传的文件过大（{:.1} MiB，超过 {} MiB 上限）",
                    bytes.len() as f64 / (1024.0 * 1024.0),
                    MAX_CLIPBOARD_IMAGE_BYTES / (1024 * 1024)
                ));
            }
            Ok(PreparedClipboardImage {
                bytes,
                filename: build_uploaded_filename(&filename),
            })
        }
    }
}

fn build_paste_filename(ext: &str) -> String {
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let token = Uuid::new_v4().simple().to_string();
    format!("{PASTE_FILE_PREFIX}{stamp}-{}.{ext}", &token[..6])
}

/// 将用户上传的原始文件名净化为仅含安全 ASCII 的纯文件名（保留常见单/双后缀如 `.log`、`.tar.gz`），
/// 避免路径穿越、空格及 Shell 元字符，并带上 `paste-YYYYMMDD-HHMMSS-` 前缀纳入自动清理。
fn sanitize_upload_basename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();

    let mut rest = base;
    let mut exts: Vec<String> = Vec::new();
    for _ in 0..2 {
        let Some((left, right)) = rest.rsplit_once('.') else {
            break;
        };
        if right.is_empty() || right.len() > 10 || !right.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            break;
        }
        exts.push(right.to_ascii_lowercase());
        rest = left;
        if rest.is_empty() {
            break;
        }
    }
    exts.reverse();

    let mut stem = String::new();
    let mut prev_underscore = false;
    for ch in rest.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            stem.push(ch);
            prev_underscore = ch == '_';
        } else if !prev_underscore && !stem.is_empty() {
            stem.push('_');
            prev_underscore = true;
        }
        if stem.len() >= 40 {
            break;
        }
    }
    let clean_stem = stem.trim_matches(|c| c == '_' || c == '-');
    let final_stem = if clean_stem.is_empty() {
        "file"
    } else {
        clean_stem
    };

    if exts.is_empty() {
        final_stem.to_string()
    } else {
        format!("{final_stem}.{}", exts.join("."))
    }
}

fn build_uploaded_filename(raw_name: &str) -> String {
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let token = Uuid::new_v4().simple().to_string();
    let clean = sanitize_upload_basename(raw_name);
    format!("{PASTE_FILE_PREFIX}{stamp}-{}-{clean}", &token[..6])
}

/// 将剪贴板截图原子保存到本机私有临时目录，返回绝对路径。
pub fn save_local_clipboard_image(source: ClipboardImageSource) -> Result<String, String> {
    let prepared = prepare_clipboard_image(source)?;
    let dir = local_paste_directory();
    ensure_local_private_dir(&dir)?;
    prune_old_local_paste_images(&dir);

    let target = dir.join(&prepared.filename);
    let temp = dir.join(format!(".{}.tmp", prepared.filename));
    let write_res = (|| -> Result<(), String> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&temp)
            .map_err(|error| format!("创建临时截图文件失败: {error}"))?;
        file.write_all(&prepared.bytes)
            .map_err(|error| format!("写入临时截图文件失败: {error}"))?;
        file.flush()
            .map_err(|error| format!("刷新临时截图文件失败: {error}"))?;
        drop(file);
        fs::rename(&temp, &target).map_err(|error| format!("保存截图文件失败: {error}"))
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_res?;
    Ok(target.to_string_lossy().into_owned())
}

fn ensure_local_private_dir(dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!("本地截图目录异常（非普通目录）: {}", dir.display()));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir)
                    .map_err(|err| format!("创建本地截图目录失败: {err}"))?;
            }
            #[cfg(not(unix))]
            fs::create_dir_all(dir).map_err(|err| format!("创建本地截图目录失败: {err}"))?;
        }
        Err(error) => return Err(format!("检查本地截图目录失败: {error}")),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn prune_old_local_paste_images(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(PASTE_FILE_PREFIX) {
                Some((name, entry.path()))
            } else {
                None
            }
        })
        .collect();
    if files.len() < MAX_CACHED_PASTE_IMAGES {
        return;
    }
    // 文件名包含 YYYYMMDD-HHMMSS 前缀，按字典序排序即按生成时间从旧到新。
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let remove_count = files.len().saturating_sub(MAX_CACHED_PASTE_IMAGES - 1);
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}
