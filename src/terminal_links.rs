use std::path::Path;
use std::sync::OnceLock;

const MAX_LOGICAL_LINE_CHARS: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    LocalPath {
        path: String,
        line: Option<u32>,
        column: Option<u32>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkCell {
    pub ch: char,
    pub start_col: usize,
    pub width: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSpan {
    pub start_col: usize,
    pub end_col: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalLink {
    pub target: LinkTarget,
    pub span: GridSpan,
}

pub fn osc8_link_at(
    cells: &[LinkCell],
    point_col: usize,
    uri: &str,
    allow_local_paths: bool,
) -> Option<TerminalLink> {
    let cells = bounded_cells(cells);
    let point_index = cells.iter().position(|cell| {
        point_col >= cell.start_col && point_col < cell.start_col.saturating_add(cell.width.max(1))
    })?;
    if let Some(url) = normalize_http_url(uri) {
        return Some(TerminalLink {
            target: LinkTarget::Url(url),
            span: GridSpan {
                start_col: cells[point_index].start_col,
                end_col: cells[point_index]
                    .start_col
                    .saturating_add(cells[point_index].width.max(1)),
            },
        });
    }
    if allow_local_paths {
        if let Some(target) = normalize_file_url(uri).or_else(|| normalize_local_path(uri, false)) {
            return Some(TerminalLink {
                target,
                span: GridSpan {
                    start_col: cells[point_index].start_col,
                    end_col: cells[point_index]
                        .start_col
                        .saturating_add(cells[point_index].width.max(1)),
                },
            });
        }
    }
    None
}

pub fn link_at(
    cells: &[LinkCell],
    point_col: usize,
    explicit_osc8: Option<&str>,
    allow_local_paths: bool,
    allow_relative_paths: bool,
) -> Option<TerminalLink> {
    if let Some(uri) = explicit_osc8 {
        if let Some(link) = osc8_link_at(cells, point_col, uri, allow_local_paths) {
            return Some(link);
        }
    }
    let cells = bounded_cells(cells);
    let point_index = cells.iter().position(|cell| {
        point_col >= cell.start_col && point_col < cell.start_col.saturating_add(cell.width.max(1))
    })?;

    let (token_start, token_end) = token_bounds(cells, point_index);
    let token_cells = &cells[token_start..token_end];
    let token = token_cells.iter().map(|cell| cell.ch).collect::<String>();
    if let Some((url, url_start, url_end)) =
        http_url_at(&token, point_index.saturating_sub(token_start))
    {
        let start = cells.get(token_start + url_start)?.start_col;
        let last = cells.get(token_start + url_end.checked_sub(1)?)?;
        return Some(TerminalLink {
            target: LinkTarget::Url(url),
            span: GridSpan {
                start_col: start,
                end_col: last.start_col.saturating_add(last.width.max(1)),
            },
        });
    }
    let (trimmed, trim_left, trim_right) = trim_token(&token);
    if trimmed.is_empty() {
        return None;
    }
    let target = normalize_http_url(trimmed)
        .map(LinkTarget::Url)
        .or_else(|| {
            allow_local_paths
                .then(|| normalize_file_url(trimmed))
                .flatten()
        })
        .or_else(|| {
            allow_local_paths
                .then(|| normalize_local_path(trimmed, allow_relative_paths))
                .flatten()
        })?;
    let start_index = token_start.saturating_add(trim_left);
    let end_index = token_end.saturating_sub(trim_right);
    let start = cells.get(start_index)?.start_col;
    let last = cells.get(end_index.checked_sub(1)?)?;
    let end = last.start_col.saturating_add(last.width.max(1));
    Some(TerminalLink {
        target,
        span: GridSpan {
            start_col: start,
            end_col: end,
        },
    })
}

fn http_url_at(token: &str, point_char: usize) -> Option<(String, usize, usize)> {
    for (start_byte, _) in token.char_indices() {
        let start_char = token[..start_byte].chars().count();
        let suffix = &token[start_byte..];
        if !(suffix.starts_with("http://") || suffix.starts_with("https://")) {
            continue;
        }
        // RFC 3986 HTTP(S) URL 仅包含可打印 ASCII；在终端中遇到中文正文/非 ASCII 字符即截断，
        // 避免把紧跟在 URL 后的中文标点或说明文字（如「），正在等待」）拼入链接。
        let ascii_end_byte = suffix
            .char_indices()
            .find(|&(_, ch)| !ch.is_ascii() || ch.is_ascii_control())
            .map(|(idx, _)| idx)
            .unwrap_or(suffix.len());
        let raw_suffix = &suffix[..ascii_end_byte];
        let raw_suffix_chars = raw_suffix.chars().count();
        let (candidate, _, trim_right) = trim_token(raw_suffix);
        let end_char = start_char + raw_suffix_chars.saturating_sub(trim_right);
        if point_char < start_char || point_char >= end_char {
            continue;
        }
        if let Some(url) = normalize_http_url(candidate) {
            return Some((url, start_char, end_char));
        }
    }
    None
}

fn bounded_cells(cells: &[LinkCell]) -> &[LinkCell] {
    &cells[..cells.len().min(MAX_LOGICAL_LINE_CHARS)]
}

fn token_bounds(cells: &[LinkCell], point_index: usize) -> (usize, usize) {
    let mut start = point_index;
    while start > 0 && !is_token_separator(cells[start - 1].ch) {
        start -= 1;
    }
    let mut end = point_index + 1;
    while end < cells.len() && !is_token_separator(cells[end].ch) {
        end += 1;
    }
    (start, end)
}

fn is_cjk_or_fullwidth_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '（' | '）'
            | '【'
            | '】'
            | '「'
            | '」'
            | '『'
            | '』'
            | '《'
            | '》'
            | '〈'
            | '〉'
            | '，'
            | '。'
            | '；'
            | '：'
            | '！'
            | '？'
            | '、'
            | '“'
            | '”'
            | '‘'
            | '’'
            | '—'
            | '…'
            | '·'
            | '｜'
    )
}

fn is_token_separator(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(ch, '"' | '\'' | '`' | '<' | '>')
        || is_cjk_or_fullwidth_punctuation(ch)
}

fn trim_token(token: &str) -> (&str, usize, usize) {
    let chars = token.chars().collect::<Vec<_>>();
    let mut start = 0;
    let mut end = chars.len();
    while start < end && matches!(chars[start], '(' | '[' | '{') {
        start += 1;
    }
    while end > start && is_trailing_punctuation(chars[end - 1], &chars[start..end]) {
        end -= 1;
    }
    let start_byte = chars[..start].iter().map(|ch| ch.len_utf8()).sum::<usize>();
    let end_byte = chars[..end].iter().map(|ch| ch.len_utf8()).sum::<usize>();
    (&token[start_byte..end_byte], start, chars.len() - end)
}

fn is_trailing_punctuation(ch: char, token: &[char]) -> bool {
    match ch {
        '.' | ',' | ';' | '!' | '?' => true,
        ')' => {
            token.iter().filter(|item| **item == '(').count()
                < token.iter().filter(|item| **item == ')').count()
        }
        ']' => {
            token.iter().filter(|item| **item == '[').count()
                < token.iter().filter(|item| **item == ']').count()
        }
        '}' => {
            token.iter().filter(|item| **item == '{').count()
                < token.iter().filter(|item| **item == '}').count()
        }
        _ => false,
    }
}

fn normalize_http_url(raw: &str) -> Option<String> {
    if raw.chars().any(char::is_control) || raw.chars().any(char::is_whitespace) {
        return None;
    }
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    if rest.is_empty() {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.starts_with(':') {
        return None;
    }
    if authority.starts_with('[') && !authority.contains(']') {
        return None;
    }
    Some(raw.to_owned())
}

fn local_hostname() -> Option<&'static str> {
    static HOSTNAME: OnceLock<Option<String>> = OnceLock::new();
    HOSTNAME
        .get_or_init(|| {
            #[cfg(unix)]
            {
                let mut buf = [0u8; 256];
                // SAFETY: 传入有效可写缓冲区及长度。
                if unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) }
                    == 0
                {
                    let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                    if let Ok(name) = std::str::from_utf8(&buf[..len]) {
                        let trimmed = name.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_owned());
                        }
                    }
                }
            }
            std::env::var("HOSTNAME")
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        })
        .as_deref()
}

fn parse_line_fragment(fragment: &str) -> Option<(u32, Option<u32>)> {
    let rest = fragment.strip_prefix('L')?;
    let first_part = rest.split('-').next().unwrap_or(rest);
    if let Some((line_str, col_str)) = first_part
        .split_once(':')
        .or_else(|| first_part.split_once('C'))
    {
        let line = line_str.parse::<u32>().ok()?;
        let col = col_str.parse::<u32>().ok()?;
        return Some((line, Some(col)));
    }
    let line = first_part.parse::<u32>().ok()?;
    Some((line, None))
}

fn normalize_file_url(raw: &str) -> Option<LinkTarget> {
    let rest = raw.strip_prefix("file://")?;
    let encoded_with_frag = if rest.starts_with('/') {
        rest
    } else if let Some(path) = rest.strip_prefix("localhost/") {
        &raw[raw.len() - path.len() - 1..]
    } else if let Some((host, path)) = rest.split_once('/') {
        let is_local = local_hostname().is_some_and(|local| host.eq_ignore_ascii_case(local));
        if !is_local {
            return None;
        }
        &raw[raw.len() - path.len() - 1..]
    } else {
        return None;
    };
    if encoded_with_frag.contains('?') {
        return None;
    }
    let (encoded_path, frag_pos) = match encoded_with_frag.split_once('#') {
        Some((path_part, fragment)) => {
            let parsed = parse_line_fragment(fragment)?;
            (path_part, Some(parsed))
        }
        None => (encoded_with_frag, None),
    };
    let path = percent_decode_utf8(encoded_path)?;
    match normalize_local_path(&path, false)? {
        LinkTarget::LocalPath { path, line, column } => Some(LinkTarget::LocalPath {
            path,
            line: line.or_else(|| frag_pos.map(|(l, _)| l)),
            column: column.or_else(|| frag_pos.and_then(|(_, c)| c)),
        }),
        other => Some(other),
    }
}

/// 仅用于本地终端的兜底相对路径/文件名识别：当单元格没有有效 OSC 8 链接，
/// 且不是绝对路径或 HTTP URL 时，基于前台进程真实工作目录校验文件是否实际存在。
///
/// 优先使用点击位置所在的连续下划线片段（避免紧贴在左侧的残余文本粘连，
/// 也支持含空格文件名及 Markdown 渲染下划线变空格的情况），再回退到常规空白分词。
pub fn resolve_local_relative_link(
    cells: &[LinkCell],
    point_col: usize,
    underlined_span: Option<(usize, usize)>,
    cwd: &Path,
) -> Option<TerminalLink> {
    if !cwd.is_absolute() {
        return None;
    }
    let cells = bounded_cells(cells);
    let point_index = cells.iter().position(|cell| {
        point_col >= cell.start_col && point_col < cell.start_col.saturating_add(cell.width.max(1))
    })?;

    if let Some((u_start, u_end)) = underlined_span {
        if u_start <= point_index && point_index < u_end && u_end <= cells.len() {
            let raw = cells[u_start..u_end]
                .iter()
                .map(|cell| cell.ch)
                .collect::<String>();
            if let Some(link) = try_resolve_relative_slice(cells, u_start, u_end, &raw, cwd, true) {
                return Some(link);
            }
        }
    }

    let (token_start, token_end) = token_bounds(cells, point_index);
    let raw = cells[token_start..token_end]
        .iter()
        .map(|cell| cell.ch)
        .collect::<String>();
    try_resolve_relative_slice(cells, token_start, token_end, &raw, cwd, false)
}

fn try_resolve_relative_slice(
    cells: &[LinkCell],
    slice_start: usize,
    slice_end: usize,
    raw: &str,
    cwd: &Path,
    allow_space_underscore_fallback: bool,
) -> Option<TerminalLink> {
    let trimmed_ws = raw.trim();
    if trimmed_ws.is_empty() {
        return None;
    }
    let leading_ws = raw.chars().take_while(|ch| ch.is_whitespace()).count();
    let trailing_ws = raw
        .chars()
        .rev()
        .take_while(|ch| ch.is_whitespace())
        .count();
    let (candidate_raw, trim_left, trim_right) = trim_token(trimmed_ws);
    let candidate_raw = candidate_raw.trim_matches(|ch| matches!(ch, '`' | '\'' | '"'));
    if candidate_raw.is_empty() || candidate_raw.chars().any(char::is_control) {
        return None;
    }
    let (without_frag, frag_pos) = match candidate_raw.split_once('#') {
        Some((before, frag)) => (before, parse_line_fragment(frag)),
        None => (candidate_raw, None),
    };
    let (rel_path, diag_line, diag_col) = split_diagnostic_position(without_frag);
    let rel_path = rel_path.trim();
    if rel_path.is_empty()
        || matches!(rel_path, "." | ".." | "./" | "../" | "/")
        || rel_path.starts_with('/')
        || rel_path.starts_with("~/")
    {
        return None;
    }
    let has_slash = rel_path.contains('/');
    let has_ext = Path::new(rel_path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| !ext.is_empty() && ext.len() <= 16);
    if !has_slash && !has_ext {
        return None;
    }

    let resolved = {
        let direct = cwd.join(rel_path);
        if direct.exists() {
            Some(direct)
        } else if allow_space_underscore_fallback && rel_path.contains(' ') {
            let underscored = cwd.join(rel_path.replace(' ', "_"));
            underscored.exists().then_some(underscored)
        } else {
            None
        }
    }?;
    let final_path = std::fs::canonicalize(&resolved).unwrap_or(resolved);
    let path_str = final_path.to_str()?.to_owned();

    let start_index = slice_start
        .saturating_add(leading_ws)
        .saturating_add(trim_left)
        .min(slice_end.saturating_sub(1));
    let end_index = slice_end
        .saturating_sub(trailing_ws)
        .saturating_sub(trim_right)
        .max(start_index + 1)
        .min(cells.len());
    let start = cells.get(start_index)?.start_col;
    let last = cells.get(end_index.checked_sub(1)?)?;
    let end = last.start_col.saturating_add(last.width.max(1));
    Some(TerminalLink {
        target: LinkTarget::LocalPath {
            path: path_str,
            line: diag_line.or_else(|| frag_pos.map(|(l, _)| l)),
            column: diag_col.or_else(|| frag_pos.and_then(|(_, c)| c)),
        },
        span: GridSpan {
            start_col: start,
            end_col: end,
        },
    })
}

fn percent_decode_utf8(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        let high = hex_value(*bytes.get(index + 1)?)?;
        let low = hex_value(*bytes.get(index + 2)?)?;
        decoded.push((high << 4) | low);
        index += 3;
    }
    let decoded = String::from_utf8(decoded).ok()?;
    if decoded.chars().any(char::is_control) {
        return None;
    }
    Some(decoded)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn normalize_local_path(raw: &str, allow_relative: bool) -> Option<LinkTarget> {
    if raw.starts_with("//") || raw.chars().any(char::is_control) {
        return None;
    }
    let (path, line, column) = split_diagnostic_position(raw);
    let allowed = path.starts_with('/')
        || path.starts_with("~/")
        || (allow_relative && (path.starts_with("./") || path.starts_with("../")));
    if !allowed || matches!(path, "/" | "~/" | "./" | "../") {
        return None;
    }
    Some(LinkTarget::LocalPath {
        path: path.to_owned(),
        line,
        column,
    })
}

fn split_diagnostic_position(raw: &str) -> (&str, Option<u32>, Option<u32>) {
    let Some((before_last, last)) = raw.rsplit_once(':') else {
        return (raw, None, None);
    };
    let Ok(last_number) = last.parse::<u32>() else {
        return (raw, None, None);
    };
    if let Some((path, line)) = before_last.rsplit_once(':') {
        if let Ok(line_number) = line.parse::<u32>() {
            return (path, Some(line_number), Some(last_number));
        }
    }
    (before_last, Some(last_number), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(text: &str) -> Vec<LinkCell> {
        let mut column = 0;
        text.chars()
            .map(|ch| {
                let width = if ch == '终' { 2 } else { 1 };
                let cell = LinkCell {
                    ch,
                    start_col: column,
                    width,
                };
                column += width;
                cell
            })
            .collect()
    }

    #[test]
    fn finds_http_url_and_trims_sentence_punctuation() {
        let line = cells("查看 https://example.com/a?q=1#x).");
        let link = link_at(&line, 10, None, true, false).unwrap();
        assert_eq!(
            link.target,
            LinkTarget::Url("https://example.com/a?q=1#x".into())
        );
    }

    #[test]
    fn accepts_ipv6_authority_and_rejects_unsafe_schemes() {
        let ipv6 = cells("http://[::1]:8080/a");
        assert!(matches!(
            link_at(&ipv6, 2, None, false, false).unwrap().target,
            LinkTarget::Url(_)
        ));
        for unsafe_text in ["javascript:alert(1)", "data:text/plain,x", "ftp://host/x"] {
            assert!(link_at(&cells(unsafe_text), 2, None, true, true).is_none());
        }
    }

    #[test]
    fn path_position_is_separated_from_open_target() {
        let line = cells("/tmp/main.rs:12:4");
        assert_eq!(
            link_at(&line, 2, None, true, false).unwrap().target,
            LinkTarget::LocalPath {
                path: "/tmp/main.rs".into(),
                line: Some(12),
                column: Some(4),
            }
        );
    }

    #[test]
    fn relative_paths_require_explicit_permission() {
        let line = cells("../src/main.rs:9");
        assert!(link_at(&line, 2, None, true, false).is_none());
        assert!(matches!(
            link_at(&line, 2, None, true, true).unwrap().target,
            LinkTarget::LocalPath { .. }
        ));
    }

    #[test]
    fn remote_callers_can_disable_all_path_targets() {
        assert!(link_at(&cells("/etc/passwd"), 3, None, false, false).is_none());
        assert!(matches!(
            link_at(&cells("https://example.com"), 3, None, false, false)
                .unwrap()
                .target,
            LinkTarget::Url(_)
        ));
    }

    #[test]
    fn wide_character_column_mapping_is_preserved() {
        let line = cells("终https://x.test");
        let link = link_at(&line, 4, None, false, false).unwrap();
        assert_eq!(link.span.start_col, 2);
        assert_eq!(link.span.end_col, 16);
    }

    #[test]
    fn osc8_candidate_has_priority_but_still_uses_scheme_allowlist() {
        let line = cells("click");
        assert_eq!(
            link_at(&line, 2, Some("https://osc.example/a"), false, false)
                .unwrap()
                .target,
            LinkTarget::Url("https://osc.example/a".into())
        );
        assert_eq!(
            link_at(&line, 2, Some("file:///tmp/x"), true, false)
                .unwrap()
                .target,
            LinkTarget::LocalPath {
                path: "/tmp/x".into(),
                line: None,
                column: None,
            }
        );
        assert!(link_at(&line, 2, Some("file:///tmp/x"), false, false).is_none());
    }

    #[test]
    fn file_urls_are_local_only_and_decode_safe_absolute_paths() {
        let line = cells("file:///tmp/a%20b.txt");
        assert_eq!(
            link_at(&line, 8, None, true, false).unwrap().target,
            LinkTarget::LocalPath {
                path: "/tmp/a b.txt".into(),
                line: None,
                column: None,
            }
        );
        let localhost = cells("file://localhost/tmp/x");
        assert!(matches!(
            link_at(&localhost, 8, None, true, false).unwrap().target,
            LinkTarget::LocalPath { path, .. } if path == "/tmp/x"
        ));
        for rejected in [
            "file://remote/tmp/x",
            "file:///tmp/x?query",
            "file:///tmp/x#fragment",
            "file:///tmp/%00x",
            "file:///tmp/%zz",
        ] {
            assert!(link_at(&cells(rejected), 8, None, true, false).is_none());
        }
    }

    #[test]
    fn logical_line_scan_is_bounded() {
        let mut line = cells(&"x".repeat(MAX_LOGICAL_LINE_CHARS));
        let url_start = line.len();
        line.extend(
            cells("https://outside.example")
                .into_iter()
                .map(|mut cell| {
                    cell.start_col += url_start;
                    cell
                }),
        );
        assert!(link_at(&line, url_start + 2, None, false, false).is_none());
    }

    #[test]
    fn diagnostic_suffix_does_not_turn_path_roots_into_openable_targets() {
        for root in ["/:12", "~/:12", "./:12", "../:12:3"] {
            assert!(
                link_at(&cells(root), 1, None, true, true).is_none(),
                "{root} must remain a rejected root path"
            );
        }
    }

    fn wide_cells(text: &str) -> Vec<LinkCell> {
        let mut column = 0;
        text.chars()
            .map(|ch| {
                let width = if ch.is_ascii() { 1 } else { 2 };
                let cell = LinkCell {
                    ch,
                    start_col: column,
                    width,
                };
                column += width;
                cell
            })
            .collect()
    }

    #[test]
    fn http_url_stops_before_cjk_punctuation_and_prose() {
        let line = wide_cells(
            "产物已发布至 http://192.168.110.81:5550/files/tool/csbuildos/14_20261216/），正在等待 Spec Review",
        );
        let url_col = line
            .iter()
            .find(|cell| cell.ch == 'h')
            .expect("url start")
            .start_col
            + 10;
        let link = link_at(&line, url_col, None, true, false).expect("should match http url");
        assert_eq!(
            link.target,
            LinkTarget::Url("http://192.168.110.81:5550/files/tool/csbuildos/14_20261216/".into())
        );

        let ascii_paren_cjk = wide_cells("(http://192.168.110.81:5550/a),正在等待");
        let link2 = link_at(&ascii_paren_cjk, 5, None, true, false).expect("should match url");
        assert_eq!(
            link2.target,
            LinkTarget::Url("http://192.168.110.81:5550/a".into())
        );

        let backtick_cjk = wide_cells("`https://example.com/x`，见上");
        let link3 = link_at(&backtick_cjk, 6, None, true, false).expect("should match url");
        assert_eq!(
            link3.target,
            LinkTarget::Url("https://example.com/x".into())
        );
    }

    #[test]
    fn file_url_accepts_local_hostname_and_line_anchors() {
        let anchored = cells("file:///tmp/demo.md#L12-L34");
        assert_eq!(
            link_at(&anchored, 5, None, true, false).unwrap().target,
            LinkTarget::LocalPath {
                path: "/tmp/demo.md".into(),
                line: Some(12),
                column: None,
            }
        );

        let line_col = cells("file:///tmp/demo.md#L5:9");
        assert_eq!(
            link_at(&line_col, 5, None, true, false).unwrap().target,
            LinkTarget::LocalPath {
                path: "/tmp/demo.md".into(),
                line: Some(5),
                column: Some(9),
            }
        );

        if let Some(host) = local_hostname() {
            let local_host_url = format!("file://{host}/tmp/demo.md#L8");
            assert_eq!(
                link_at(&cells(&local_host_url), 5, None, true, false)
                    .unwrap()
                    .target,
                LinkTarget::LocalPath {
                    path: "/tmp/demo.md".into(),
                    line: Some(8),
                    column: None,
                }
            );
        }
    }

    #[test]
    fn resolve_local_relative_link_handles_glued_underlined_md_and_space_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let filename = "CR10_Android12_Mali_g21p0_源码编译期补丁集成操作指南.md";
        let md_path = dir.path().join(filename);
        std::fs::write(&md_path, "# guide\n").unwrap();
        let sub_dir = dir.path().join("docs");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let sub_md = sub_dir.join("guide.md");
        std::fs::write(&sub_md, "# sub\n").unwrap();

        let expected = std::fs::canonicalize(&md_path)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let expected_sub = std::fs::canonicalize(&sub_md)
            .unwrap()
            .to_string_lossy()
            .into_owned();

        // 1) 紧贴在残余白字「指南.md」右侧的下划线文件名（完全复现真实截图）
        let prefix = "指南.md";
        let glued = format!("{prefix}{filename}");
        let line = wide_cells(&glued);
        let u_start = prefix.chars().count();
        let u_end = line.len();
        let click_col = line[u_start + 5].start_col;
        let resolved =
            resolve_local_relative_link(&line, click_col, Some((u_start, u_end)), dir.path())
                .expect("glued underlined md should resolve");
        assert_eq!(
            resolved.target,
            LinkTarget::LocalPath {
                path: expected.clone(),
                line: None,
                column: None,
            }
        );

        // 2) 下划线被渲染为空格时的回退解析
        let spaced = filename.replace('_', " ");
        let spaced_line = wide_cells(&format!("{prefix}{spaced}"));
        let spaced_click = spaced_line[u_start + 5].start_col;
        let resolved_spaced = resolve_local_relative_link(
            &spaced_line,
            spaced_click,
            Some((u_start, spaced_line.len())),
            dir.path(),
        )
        .expect("space-substituted underlined md should resolve");
        assert_eq!(
            resolved_spaced.target,
            LinkTarget::LocalPath {
                path: expected,
                line: None,
                column: None,
            }
        );

        // 3) 常规相对路径带行号（无下划线）
        let rel_line = wide_cells("查看 docs/guide.md:12 内容");
        let rel_col = rel_line
            .iter()
            .find(|c| c.ch == 'd')
            .expect("docs start")
            .start_col
            + 2;
        let resolved_rel = resolve_local_relative_link(&rel_line, rel_col, None, dir.path())
            .expect("relative docs/guide.md:12 should resolve");
        assert_eq!(
            resolved_rel.target,
            LinkTarget::LocalPath {
                path: expected_sub,
                line: Some(12),
                column: None,
            }
        );

        // 4) 普通正文词不误触
        let prose = wide_cells("普通中文说明文字");
        assert!(resolve_local_relative_link(&prose, 2, None, dir.path()).is_none());
    }
}
