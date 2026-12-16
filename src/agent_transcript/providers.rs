use super::{
    read_local_range, read_local_tail, read_sftp_range, read_sftp_tail, truncate_chars,
    validate_conversation_id, AgySessionSummary, AgyToolCall, AgyTranscriptEvent,
    HISTORY_TAIL_BYTES, MAX_ASSISTANT_CONTENT_CHARS, MAX_SESSIONS, MAX_THINKING_CHARS,
    MAX_TOOL_OUTPUT_CHARS, MAX_USER_CONTENT_CHARS,
};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SFTP_SCAN_BUDGET_MS: u64 = 1800;

pub(super) fn validate_single_segment(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 255
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err("无效的会话目录标识".to_string());
    }
    Ok(trimmed)
}

pub(super) fn validate_codex_source_hint(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 4 {
        return Err("无效的 Codex 会话路径".to_string());
    }
    let valid_digits =
        |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_digit());
    if !valid_digits(parts[0], 4) || !valid_digits(parts[1], 2) || !valid_digits(parts[2], 2) {
        return Err("无效的 Codex 日期目录".to_string());
    }
    let file_name = validate_single_segment(parts[3])?;
    if !file_name.ends_with(".jsonl") {
        return Err("无效的 Codex 会话文件名".to_string());
    }
    Ok(trimmed)
}

// ===========================================================================
// 1. Claude Code (~/.claude/history.jsonl + ~/.claude/projects/<dir>/<id>.jsonl)
// ===========================================================================

#[derive(Deserialize)]
struct RawClaudeHistoryLine {
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    project: Option<String>,
    display: Option<String>,
    timestamp: Option<u64>,
}

fn encode_claude_project_dir(project: &str) -> String {
    project
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

pub(super) fn list_claude_sessions_local(home: &Path) -> Vec<AgySessionSummary> {
    let claude_root = home.join(".claude");
    let projects_root = claude_root.join("projects");
    let project_dirs: HashSet<String> = std::fs::read_dir(&projects_root)
        .ok()
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();

    let mut sessions = read_local_tail(&claude_root.join("history.jsonl"), HISTORY_TAIL_BYTES)
        .ok()
        .map(|bytes| parse_claude_history(&bytes, &project_dirs))
        .unwrap_or_default();

    if sessions.is_empty() {
        sessions = scan_claude_projects_local(&projects_root);
    }
    sessions
}

pub(super) fn list_claude_sessions_sftp(
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
) -> Vec<AgySessionSummary> {
    let claude_root = if home_trimmed.is_empty() {
        "/.claude".to_string()
    } else {
        format!("{home_trimmed}/.claude")
    };
    let projects_root = format!("{claude_root}/projects");
    let project_dirs: HashSet<String> = sftp
        .readdir(Path::new(&projects_root))
        .ok()
        .map(|entries| {
            entries
                .into_iter()
                .filter(|(_, stat)| stat.is_dir())
                .filter_map(|(p, _)| p.file_name()?.to_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let mut sessions = read_sftp_tail(
        sftp,
        Path::new(&format!("{claude_root}/history.jsonl")),
        HISTORY_TAIL_BYTES,
    )
    .ok()
    .map(|bytes| parse_claude_history(&bytes, &project_dirs))
    .unwrap_or_default();

    if sessions.is_empty() {
        sessions = scan_claude_projects_sftp(sftp, &projects_root);
    }
    sessions
}

fn parse_claude_history(bytes: &[u8], known_dirs: &HashSet<String>) -> Vec<AgySessionSummary> {
    let text = String::from_utf8_lossy(bytes);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in text.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<RawClaudeHistoryLine>(trimmed) else {
            continue;
        };
        let Some(id) = parsed.session_id else {
            continue;
        };
        let Ok(valid_id) = validate_conversation_id(&id) else {
            continue;
        };
        if !seen.insert(valid_id.to_string()) {
            continue;
        }
        let workspace = parsed.project.filter(|p| !p.trim().is_empty());
        let source_hint = workspace.as_deref().and_then(|ws| {
            let encoded = encode_claude_project_dir(ws);
            if known_dirs.is_empty() || known_dirs.contains(&encoded) {
                Some(encoded)
            } else {
                None
            }
        });
        let prompt = parsed
            .display
            .unwrap_or_default()
            .replace(['\r', '\n'], " ");
        let prompt = truncate_chars(prompt.trim(), 96);
        out.push(AgySessionSummary {
            provider: "claude".to_string(),
            conversation_id: valid_id.to_string(),
            workspace,
            source_hint,
            last_prompt: if prompt.is_empty() {
                "（Claude 会话）".to_string()
            } else {
                prompt
            },
            updated_at_ms: parsed.timestamp.unwrap_or(0),
        });
        if out.len() >= MAX_SESSIONS {
            break;
        }
    }
    out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    out
}

fn scan_claude_projects_local(projects_root: &Path) -> Vec<AgySessionSummary> {
    let Ok(dirs) = std::fs::read_dir(projects_root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for dir in dirs.flatten() {
        if !dir.path().is_dir() {
            continue;
        }
        let dir_name = dir.file_name().to_string_lossy().to_string();
        let Ok(files) = std::fs::read_dir(dir.path()) else {
            continue;
        };
        for file in files.flatten() {
            let fname = file.file_name().to_string_lossy().to_string();
            let Some(stem) = fname.strip_suffix(".jsonl") else {
                continue;
            };
            if validate_conversation_id(stem).is_err() {
                continue;
            }
            let Ok(meta) = file.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            found.push(AgySessionSummary {
                provider: "claude".to_string(),
                conversation_id: stem.to_string(),
                workspace: None,
                source_hint: Some(dir_name.clone()),
                last_prompt: format!("Claude {}", truncate_chars(stem, 12)),
                updated_at_ms: mtime_ms,
            });
        }
    }
    found.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    found.truncate(MAX_SESSIONS);
    found
}

fn scan_claude_projects_sftp(sftp: &ssh2::Sftp, projects_root: &str) -> Vec<AgySessionSummary> {
    let Ok(dirs) = sftp.readdir(Path::new(projects_root)) else {
        return Vec::new();
    };
    let started = Instant::now();
    let budget = Duration::from_millis(SFTP_SCAN_BUDGET_MS);
    let mut found = Vec::new();
    for (dir_path, stat) in dirs {
        if started.elapsed() >= budget {
            break;
        }
        if !stat.is_dir() {
            continue;
        }
        let Some(dir_name) = dir_path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(files) = sftp.readdir(&dir_path) else {
            continue;
        };
        for (fpath, fstat) in files {
            if !fstat.is_file() {
                continue;
            }
            let Some(fname) = fpath.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(stem) = fname.strip_suffix(".jsonl") else {
                continue;
            };
            if validate_conversation_id(stem).is_err() {
                continue;
            }
            let mtime_ms = fstat.mtime.unwrap_or(0).saturating_mul(1000);
            found.push(AgySessionSummary {
                provider: "claude".to_string(),
                conversation_id: stem.to_string(),
                workspace: None,
                source_hint: Some(dir_name.to_string()),
                last_prompt: format!("Claude {}", truncate_chars(stem, 12)),
                updated_at_ms: mtime_ms,
            });
        }
    }
    found.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    found.truncate(MAX_SESSIONS);
    found
}

pub(super) fn resolve_claude_transcript_local(
    home: &Path,
    conversation_id: &str,
    source_hint: Option<&str>,
) -> Result<PathBuf, String> {
    let id = validate_conversation_id(conversation_id)?;
    let projects_root = home.join(".claude").join("projects");
    if let Some(hint) = source_hint.and_then(|h| validate_single_segment(h).ok()) {
        let candidate = projects_root.join(hint).join(format!("{id}.jsonl"));
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    if let Ok(dirs) = std::fs::read_dir(&projects_root) {
        for dir in dirs.flatten() {
            if !dir.path().is_dir() {
                continue;
            }
            let candidate = dir.path().join(format!("{id}.jsonl"));
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(format!("未找到本机 Claude 会话日志（{id}）"))
}

pub(super) fn resolve_claude_transcript_sftp(
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
    conversation_id: &str,
    source_hint: Option<&str>,
) -> Result<(String, u64), String> {
    let id = validate_conversation_id(conversation_id)?;
    let projects_root = if home_trimmed.is_empty() {
        "/.claude/projects".to_string()
    } else {
        format!("{home_trimmed}/.claude/projects")
    };
    if let Some(hint) = source_hint.and_then(|h| validate_single_segment(h).ok()) {
        let candidate = format!("{projects_root}/{hint}/{id}.jsonl");
        if let Ok(stat) = sftp.stat(Path::new(&candidate)) {
            return Ok((candidate, stat.size.unwrap_or(0)));
        }
    }
    let started = Instant::now();
    let budget = Duration::from_millis(SFTP_SCAN_BUDGET_MS);
    if let Ok(dirs) = sftp.readdir(Path::new(&projects_root)) {
        for (dir_path, stat) in dirs {
            if started.elapsed() >= budget {
                break;
            }
            if !stat.is_dir() {
                continue;
            }
            let Some(dir_name) = dir_path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let candidate = format!("{projects_root}/{dir_name}/{id}.jsonl");
            if let Ok(fstat) = sftp.stat(Path::new(&candidate)) {
                return Ok((candidate, fstat.size.unwrap_or(0)));
            }
        }
    }
    Err(format!("未找到远端 Claude 会话日志（{id}）"))
}

pub(super) fn parse_claude_bytes(bytes: &[u8], base_offset: u64) -> Vec<AgyTranscriptEvent> {
    let mut events = Vec::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let rel_end = bytes[cursor..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| cursor + p)
            .unwrap_or(bytes.len());
        let line_offset = base_offset + cursor as u64;
        let line = String::from_utf8_lossy(&bytes[cursor..rel_end]);
        cursor = (rel_end + 1).min(bytes.len());

        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let created_at = val
            .get("timestamp")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        match ev_type {
            "user" => {
                if val.get("isMeta").and_then(|v| v.as_bool()).unwrap_or(false) {
                    continue;
                }
                let Some(msg) = val.get("message") else {
                    continue;
                };
                let Some(content) = msg.get("content") else {
                    continue;
                };
                if let Some(s) = content.as_str() {
                    let clean = s.trim();
                    if clean.is_empty()
                        || clean.starts_with("<local-command-caveat>")
                        || clean.starts_with("<command-name>")
                    {
                        continue;
                    }
                    events.push(AgyTranscriptEvent {
                        step_index: line_offset,
                        kind: "user".to_string(),
                        status: "DONE".to_string(),
                        created_at,
                        model: None,
                        content: truncate_chars(clean, MAX_USER_CONTENT_CHARS),
                        thinking: None,
                        tool_calls: Vec::new(),
                        error: None,
                        input_tokens: None,
                        output_tokens: None,
                    });
                } else if let Some(blocks) = content.as_array() {
                    let mut user_texts = Vec::new();
                    let mut tool_outputs = Vec::new();
                    let mut tool_error: Option<String> = None;
                    for block in blocks {
                        let btype = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        match btype {
                            "text" => {
                                if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                                    let ct = t.trim();
                                    if !ct.is_empty() && !ct.starts_with("<system-reminder>") {
                                        user_texts.push(ct.to_string());
                                    }
                                }
                            }
                            "tool_result" => {
                                let is_err = block
                                    .get("is_error")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                let text = extract_text_from_value(block.get("content"));
                                if !text.is_empty() {
                                    if is_err && tool_error.is_none() {
                                        tool_error = Some(truncate_chars(&text, 1200));
                                    } else {
                                        tool_outputs.push(text);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if !user_texts.is_empty() {
                        events.push(AgyTranscriptEvent {
                            step_index: line_offset,
                            kind: "user".to_string(),
                            status: "DONE".to_string(),
                            created_at: created_at.clone(),
                            model: None,
                            content: truncate_chars(&user_texts.join("\n"), MAX_USER_CONTENT_CHARS),
                            thinking: None,
                            tool_calls: Vec::new(),
                            error: None,
                            input_tokens: None,
                            output_tokens: None,
                        });
                    }
                    if !tool_outputs.is_empty() || tool_error.is_some() {
                        events.push(AgyTranscriptEvent {
                            step_index: line_offset.saturating_add(1),
                            kind: "tool_result".to_string(),
                            status: if tool_error.is_some() {
                                "ERROR".to_string()
                            } else {
                                "DONE".to_string()
                            },
                            created_at,
                            model: None,
                            content: truncate_chars(
                                &tool_outputs.join("\n\n"),
                                MAX_TOOL_OUTPUT_CHARS,
                            ),
                            thinking: None,
                            tool_calls: Vec::new(),
                            error: tool_error,
                            input_tokens: None,
                            output_tokens: None,
                        });
                    }
                }
            }
            "assistant" => {
                let Some(msg) = val.get("message") else {
                    continue;
                };
                let model = msg
                    .get("model")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let mut texts = Vec::new();
                let mut thinkings = Vec::new();
                let mut tool_calls = Vec::new();
                if let Some(blocks) = msg.get("content").and_then(|v| v.as_array()) {
                    for block in blocks {
                        let btype = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        match btype {
                            "text" => {
                                if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                                    if !t.trim().is_empty() {
                                        texts.push(t.trim().to_string());
                                    }
                                }
                            }
                            "thinking" => {
                                if let Some(t) = block.get("thinking").and_then(|v| v.as_str()) {
                                    if !t.trim().is_empty() {
                                        thinkings.push(t.trim().to_string());
                                    }
                                }
                            }
                            "tool_use" => {
                                if let Some(name) = block.get("name").and_then(|v| v.as_str()) {
                                    let summary = summarize_generic_tool_args(block.get("input"));
                                    tool_calls.push(AgyToolCall {
                                        name: name.to_string(),
                                        summary,
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
                let content = truncate_chars(&texts.join("\n\n"), MAX_ASSISTANT_CONTENT_CHARS);
                let thinking = if thinkings.is_empty() {
                    None
                } else {
                    Some(truncate_chars(&thinkings.join("\n"), MAX_THINKING_CHARS))
                };
                if content.is_empty() && thinking.is_none() && tool_calls.is_empty() {
                    continue;
                }
                events.push(AgyTranscriptEvent {
                    step_index: line_offset,
                    kind: "assistant".to_string(),
                    status: "DONE".to_string(),
                    created_at,
                    model,
                    content,
                    thinking,
                    tool_calls,
                    error: None,
                    input_tokens: None,
                    output_tokens: None,
                });
            }
            "system" => {
                let subtype = val.get("subtype").and_then(|v| v.as_str()).unwrap_or("");
                if subtype == "compact_boundary" {
                    events.push(AgyTranscriptEvent {
                        step_index: line_offset,
                        kind: "checkpoint".to_string(),
                        status: "DONE".to_string(),
                        created_at,
                        model: None,
                        content: "Claude 上下文已压缩".to_string(),
                        thinking: None,
                        tool_calls: Vec::new(),
                        error: None,
                        input_tokens: None,
                        output_tokens: None,
                    });
                }
            }
            _ => {}
        }
    }
    events
}

// ===========================================================================
// 2. Codex CLI (~/.codex/history.jsonl + ~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl)
// ===========================================================================

#[derive(Deserialize)]
struct RawCodexHistoryLine {
    session_id: Option<String>,
    ts: Option<u64>,
    text: Option<String>,
}

fn parse_codex_history_map(bytes: &[u8]) -> HashMap<String, (String, u64)> {
    let text = String::from_utf8_lossy(bytes);
    let mut map = HashMap::new();
    for line in text.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<RawCodexHistoryLine>(trimmed) else {
            continue;
        };
        let Some(id) = parsed.session_id else {
            continue;
        };
        if map.contains_key(&id) {
            continue;
        }
        let prompt = parsed.text.unwrap_or_default().replace(['\r', '\n'], " ");
        let prompt = truncate_chars(prompt.trim(), 96);
        let ts_ms = parsed.ts.unwrap_or(0).saturating_mul(1000);
        map.insert(id, (prompt, ts_ms));
        if map.len() >= 200 {
            break;
        }
    }
    map
}

pub(super) fn extract_codex_uuid_from_filename(fname: &str) -> Option<String> {
    let stem = fname.strip_suffix(".jsonl")?;
    // rollout-2026-12-16T13-42-25-<uuid(36 chars)>
    if stem.len() >= 36 {
        let start = stem.len() - 36;
        if !stem.is_char_boundary(start) {
            return None;
        }
        let candidate = &stem[start..];
        if candidate.bytes().filter(|&b| b == b'-').count() == 4
            && validate_conversation_id(candidate).is_ok()
        {
            return Some(candidate.to_string());
        }
    }
    None
}

fn extract_codex_cwd_from_head(bytes: &[u8]) -> Option<String> {
    let first_line = String::from_utf8_lossy(bytes);
    let line = first_line.lines().next()?.trim();
    let val: serde_json::Value = serde_json::from_str(line).ok()?;
    val.get("payload")?
        .get("cwd")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(super) fn list_codex_sessions_local(home: &Path) -> Vec<AgySessionSummary> {
    let codex_root = home.join(".codex");
    let history_map = read_local_tail(&codex_root.join("history.jsonl"), HISTORY_TAIL_BYTES)
        .ok()
        .map(|b| parse_codex_history_map(&b))
        .unwrap_or_default();

    let sessions_root = codex_root.join("sessions");
    let mut found = Vec::new();
    let mut years: Vec<String> = std::fs::read_dir(&sessions_root)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    years.sort_by(|a, b| b.cmp(a));

    'outer: for year in years {
        let y_path = sessions_root.join(&year);
        let mut months: Vec<String> = std::fs::read_dir(&y_path)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        months.sort_by(|a, b| b.cmp(a));
        for month in months {
            let m_path = y_path.join(&month);
            let mut days: Vec<String> = std::fs::read_dir(&m_path)
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect();
            days.sort_by(|a, b| b.cmp(a));
            for day in days {
                let d_path = m_path.join(&day);
                let mut files: Vec<(String, PathBuf, u64)> = std::fs::read_dir(&d_path)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        if !p.is_file() {
                            return None;
                        }
                        let fname = e.file_name().to_string_lossy().to_string();
                        if !fname.ends_with(".jsonl") {
                            return None;
                        }
                        let mtime = e
                            .metadata()
                            .ok()
                            .and_then(|m| m.modified().ok())
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        Some((fname, p, mtime))
                    })
                    .collect();
                files.sort_by(|a, b| b.2.cmp(&a.2));
                for (fname, fpath, mtime_ms) in files {
                    let Some(id) = extract_codex_uuid_from_filename(&fname) else {
                        continue;
                    };
                    let source_hint = format!("{year}/{month}/{day}/{fname}");
                    if validate_codex_source_hint(&source_hint).is_err() {
                        continue;
                    }
                    let workspace = read_local_range(&fpath, 0, 2048)
                        .ok()
                        .and_then(|b| extract_codex_cwd_from_head(&b));
                    let (prompt, hist_ts) = history_map
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| (format!("Codex {}", truncate_chars(&id, 12)), 0));
                    found.push(AgySessionSummary {
                        provider: "codex".to_string(),
                        conversation_id: id,
                        workspace,
                        source_hint: Some(source_hint),
                        last_prompt: if prompt.is_empty() {
                            "（Codex 会话）".to_string()
                        } else {
                            prompt
                        },
                        updated_at_ms: mtime_ms.max(hist_ts),
                    });
                    if found.len() >= MAX_SESSIONS {
                        break 'outer;
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    found.truncate(MAX_SESSIONS);
    found
}

pub(super) fn list_codex_sessions_sftp(
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
) -> Vec<AgySessionSummary> {
    let codex_root = if home_trimmed.is_empty() {
        "/.codex".to_string()
    } else {
        format!("{home_trimmed}/.codex")
    };
    let history_map = read_sftp_tail(
        sftp,
        Path::new(&format!("{codex_root}/history.jsonl")),
        HISTORY_TAIL_BYTES,
    )
    .ok()
    .map(|b| parse_codex_history_map(&b))
    .unwrap_or_default();

    let sessions_root = format!("{codex_root}/sessions");
    let started = Instant::now();
    let budget = Duration::from_millis(SFTP_SCAN_BUDGET_MS);
    let mut found = Vec::new();

    let mut years: Vec<String> = sftp
        .readdir(Path::new(&sessions_root))
        .ok()
        .into_iter()
        .flatten()
        .filter(|(_, s)| s.is_dir())
        .filter_map(|(p, _)| p.file_name()?.to_str().map(str::to_string))
        .collect();
    years.sort_by(|a, b| b.cmp(a));

    'outer: for year in years {
        if started.elapsed() >= budget {
            break;
        }
        let y_str = format!("{sessions_root}/{year}");
        let mut months: Vec<String> = sftp
            .readdir(Path::new(&y_str))
            .ok()
            .into_iter()
            .flatten()
            .filter(|(_, s)| s.is_dir())
            .filter_map(|(p, _)| p.file_name()?.to_str().map(str::to_string))
            .collect();
        months.sort_by(|a, b| b.cmp(a));
        for month in months {
            if started.elapsed() >= budget {
                break 'outer;
            }
            let m_str = format!("{y_str}/{month}");
            let mut days: Vec<String> = sftp
                .readdir(Path::new(&m_str))
                .ok()
                .into_iter()
                .flatten()
                .filter(|(_, s)| s.is_dir())
                .filter_map(|(p, _)| p.file_name()?.to_str().map(str::to_string))
                .collect();
            days.sort_by(|a, b| b.cmp(a));
            for day in days {
                if started.elapsed() >= budget {
                    break 'outer;
                }
                let d_str = format!("{m_str}/{day}");
                let mut files: Vec<(String, PathBuf, u64)> = sftp
                    .readdir(Path::new(&d_str))
                    .ok()
                    .into_iter()
                    .flatten()
                    .filter(|(_, s)| s.is_file())
                    .filter_map(|(p, s)| {
                        let fname = p.file_name()?.to_str()?.to_string();
                        if !fname.ends_with(".jsonl") {
                            return None;
                        }
                        let mtime = s.mtime.unwrap_or(0).saturating_mul(1000);
                        Some((fname, p, mtime))
                    })
                    .collect();
                files.sort_by(|a, b| b.2.cmp(&a.2));
                for (fname, fpath, mtime_ms) in files {
                    let Some(id) = extract_codex_uuid_from_filename(&fname) else {
                        continue;
                    };
                    let source_hint = format!("{year}/{month}/{day}/{fname}");
                    if validate_codex_source_hint(&source_hint).is_err() {
                        continue;
                    }
                    let workspace = if started.elapsed() < budget {
                        read_sftp_range(sftp, &fpath, 0, 2048)
                            .ok()
                            .and_then(|b| extract_codex_cwd_from_head(&b))
                    } else {
                        None
                    };
                    let (prompt, hist_ts) = history_map
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| (format!("Codex {}", truncate_chars(&id, 12)), 0));
                    found.push(AgySessionSummary {
                        provider: "codex".to_string(),
                        conversation_id: id,
                        workspace,
                        source_hint: Some(source_hint),
                        last_prompt: if prompt.is_empty() {
                            "（Codex 会话）".to_string()
                        } else {
                            prompt
                        },
                        updated_at_ms: mtime_ms.max(hist_ts),
                    });
                    if found.len() >= MAX_SESSIONS {
                        break 'outer;
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    found.truncate(MAX_SESSIONS);
    found
}

pub(super) fn resolve_codex_transcript_local(
    home: &Path,
    conversation_id: &str,
    source_hint: Option<&str>,
) -> Result<PathBuf, String> {
    let id = validate_conversation_id(conversation_id)?;
    let sessions_root = home.join(".codex").join("sessions");
    if let Some(hint) = source_hint.and_then(|h| validate_codex_source_hint(h).ok()) {
        let fname = hint.rsplit('/').next().unwrap_or("");
        if extract_codex_uuid_from_filename(fname).as_deref() == Some(id) {
            let candidate = sessions_root.join(hint);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    let sessions = list_codex_sessions_local(home);
    if let Some(found) = sessions.into_iter().find(|s| s.conversation_id == id) {
        if let Some(hint) = found.source_hint {
            let candidate = sessions_root.join(hint);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(format!("未找到本机 Codex 会话日志（{id}）"))
}

pub(super) fn resolve_codex_transcript_sftp(
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
    conversation_id: &str,
    source_hint: Option<&str>,
) -> Result<(String, u64), String> {
    let id = validate_conversation_id(conversation_id)?;
    let sessions_root = if home_trimmed.is_empty() {
        "/.codex/sessions".to_string()
    } else {
        format!("{home_trimmed}/.codex/sessions")
    };
    if let Some(hint) = source_hint.and_then(|h| validate_codex_source_hint(h).ok()) {
        let fname = hint.rsplit('/').next().unwrap_or("");
        if extract_codex_uuid_from_filename(fname).as_deref() == Some(id) {
            let candidate = format!("{sessions_root}/{hint}");
            if let Ok(stat) = sftp.stat(Path::new(&candidate)) {
                return Ok((candidate, stat.size.unwrap_or(0)));
            }
        }
    }
    let sessions = list_codex_sessions_sftp(sftp, home_trimmed);
    if let Some(found) = sessions.into_iter().find(|s| s.conversation_id == id) {
        if let Some(hint) = found.source_hint {
            let candidate = format!("{sessions_root}/{hint}");
            if let Ok(stat) = sftp.stat(Path::new(&candidate)) {
                return Ok((candidate, stat.size.unwrap_or(0)));
            }
        }
    }
    Err(format!("未找到远端 Codex 会话日志（{id}）"))
}

pub(super) fn parse_codex_bytes(bytes: &[u8], base_offset: u64) -> Vec<AgyTranscriptEvent> {
    let mut events = Vec::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let rel_end = bytes[cursor..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| cursor + p)
            .unwrap_or(bytes.len());
        let line_offset = base_offset + cursor as u64;
        let line = String::from_utf8_lossy(&bytes[cursor..rel_end]);
        cursor = (rel_end + 1).min(bytes.len());

        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let step_index = line_offset;
        let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let created_at = val
            .get("timestamp")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        match ev_type {
            "response_item" => {
                let Some(payload) = val.get("payload") else {
                    continue;
                };
                let ptype = payload.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match ptype {
                    "message" => {
                        let role = payload.get("role").and_then(|v| v.as_str()).unwrap_or("");
                        if role != "user" && role != "assistant" {
                            continue;
                        }
                        let text = extract_text_from_value(payload.get("content"));
                        let clean = text.trim();
                        if clean.is_empty() {
                            continue;
                        }
                        if role == "user"
                            && (clean.starts_with("# AGENTS.md instructions")
                                || clean.starts_with("<environment_context>")
                                || clean.starts_with("<permissions instructions>")
                                || clean.starts_with("<skills_instructions>"))
                        {
                            continue;
                        }
                        events.push(AgyTranscriptEvent {
                            step_index,
                            kind: role.to_string(),
                            status: "DONE".to_string(),
                            created_at,
                            model: None,
                            content: truncate_chars(
                                clean,
                                if role == "user" {
                                    MAX_USER_CONTENT_CHARS
                                } else {
                                    MAX_ASSISTANT_CONTENT_CHARS
                                },
                            ),
                            thinking: None,
                            tool_calls: Vec::new(),
                            error: None,
                            input_tokens: None,
                            output_tokens: None,
                        });
                    }
                    "function_call" | "custom_tool_call" => {
                        let name = payload
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("tool")
                            .to_string();
                        let summary = payload
                            .get("arguments")
                            .or_else(|| payload.get("input"))
                            .map(|v| match v {
                                serde_json::Value::String(s) => {
                                    serde_json::from_str::<serde_json::Value>(s)
                                        .ok()
                                        .map(|parsed| summarize_generic_tool_args(Some(&parsed)))
                                        .filter(|sum| !sum.is_empty())
                                        .unwrap_or_else(|| truncate_chars(s.trim(), 96))
                                }
                                other => summarize_generic_tool_args(Some(other)),
                            })
                            .unwrap_or_default();
                        events.push(AgyTranscriptEvent {
                            step_index,
                            kind: "assistant".to_string(),
                            status: "DONE".to_string(),
                            created_at,
                            model: None,
                            content: String::new(),
                            thinking: None,
                            tool_calls: vec![AgyToolCall { name, summary }],
                            error: None,
                            input_tokens: None,
                            output_tokens: None,
                        });
                    }
                    "function_call_output" | "custom_tool_call_output" => {
                        let output = extract_text_from_value(payload.get("output"));
                        let clean = output.trim();
                        if clean.is_empty() {
                            continue;
                        }
                        events.push(AgyTranscriptEvent {
                            step_index,
                            kind: "tool_result".to_string(),
                            status: "DONE".to_string(),
                            created_at,
                            model: None,
                            content: truncate_chars(clean, MAX_TOOL_OUTPUT_CHARS),
                            thinking: None,
                            tool_calls: Vec::new(),
                            error: None,
                            input_tokens: None,
                            output_tokens: None,
                        });
                    }
                    "reasoning" => {
                        let summary = extract_text_from_value(payload.get("summary"));
                        let clean = summary.trim();
                        if clean.is_empty() {
                            continue;
                        }
                        events.push(AgyTranscriptEvent {
                            step_index,
                            kind: "assistant".to_string(),
                            status: "DONE".to_string(),
                            created_at,
                            model: None,
                            content: String::new(),
                            thinking: Some(truncate_chars(clean, MAX_THINKING_CHARS)),
                            tool_calls: Vec::new(),
                            error: None,
                            input_tokens: None,
                            output_tokens: None,
                        });
                    }
                    _ => {}
                }
            }
            "compacted" => {
                events.push(AgyTranscriptEvent {
                    step_index,
                    kind: "checkpoint".to_string(),
                    status: "DONE".to_string(),
                    created_at,
                    model: None,
                    content: "Codex 上下文已压缩".to_string(),
                    thinking: None,
                    tool_calls: Vec::new(),
                    error: None,
                    input_tokens: None,
                    output_tokens: None,
                });
            }
            _ => {}
        }
    }
    events
}

// ===========================================================================
// 3. Grok CLI (~/.grok/sessions/<encoded-cwd>/<id>/chat_history.jsonl)
// ===========================================================================

#[derive(Deserialize)]
struct RawGrokSummary {
    info: Option<RawGrokInfo>,
    session_summary: Option<String>,
}

#[derive(Deserialize)]
struct RawGrokInfo {
    cwd: Option<String>,
}

fn percent_decode_simple(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn list_grok_sessions_local(home: &Path) -> Vec<AgySessionSummary> {
    let sessions_root = home.join(".grok").join("sessions");
    let Ok(ws_dirs) = std::fs::read_dir(&sessions_root) else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    for ws_dir in ws_dirs.flatten() {
        if !ws_dir.path().is_dir() {
            continue;
        }
        let encoded_ws = ws_dir.file_name().to_string_lossy().to_string();
        if validate_single_segment(&encoded_ws).is_err() {
            continue;
        }
        let Ok(sess_dirs) = std::fs::read_dir(ws_dir.path()) else {
            continue;
        };
        for sess_dir in sess_dirs.flatten() {
            if !sess_dir.path().is_dir() {
                continue;
            }
            let id = sess_dir.file_name().to_string_lossy().to_string();
            if validate_conversation_id(&id).is_err() {
                continue;
            }
            let chat_path = sess_dir.path().join("chat_history.jsonl");
            let Ok(meta) = std::fs::metadata(&chat_path) else {
                continue;
            };
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            candidates.push((mtime_ms, encoded_ws.clone(), id, sess_dir.path()));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.truncate(MAX_SESSIONS);

    candidates
        .into_iter()
        .map(|(mtime_ms, encoded_ws, id, sess_path)| {
            let summary = read_local_range(&sess_path.join("summary.json"), 0, 4096)
                .ok()
                .and_then(|b| serde_json::from_slice::<RawGrokSummary>(&b).ok());
            let workspace = summary
                .as_ref()
                .and_then(|s| s.info.as_ref()?.cwd.clone())
                .filter(|w| !w.trim().is_empty())
                .or_else(|| Some(percent_decode_simple(&encoded_ws)));
            let prompt = summary
                .and_then(|s| s.session_summary)
                .map(|s| truncate_chars(s.replace(['\r', '\n'], " ").trim(), 96))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Grok {}", truncate_chars(&id, 12)));
            AgySessionSummary {
                provider: "grok".to_string(),
                conversation_id: id,
                workspace,
                source_hint: Some(encoded_ws),
                last_prompt: prompt,
                updated_at_ms: mtime_ms,
            }
        })
        .collect()
}

pub(super) fn list_grok_sessions_sftp(
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
) -> Vec<AgySessionSummary> {
    let sessions_root = if home_trimmed.is_empty() {
        "/.grok/sessions".to_string()
    } else {
        format!("{home_trimmed}/.grok/sessions")
    };
    let Ok(ws_dirs) = sftp.readdir(Path::new(&sessions_root)) else {
        return Vec::new();
    };
    let started = Instant::now();
    let budget = Duration::from_millis(SFTP_SCAN_BUDGET_MS);
    let mut candidates = Vec::new();
    for (ws_path, stat) in ws_dirs {
        if started.elapsed() >= budget {
            break;
        }
        if !stat.is_dir() {
            continue;
        }
        let Some(encoded_ws) = ws_path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if validate_single_segment(encoded_ws).is_err() {
            continue;
        }
        let ws_dir_str = format!("{sessions_root}/{encoded_ws}");
        let Ok(sess_dirs) = sftp.readdir(Path::new(&ws_dir_str)) else {
            continue;
        };
        for (sess_path, sstat) in sess_dirs {
            if !sstat.is_dir() {
                continue;
            }
            let Some(id) = sess_path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if validate_conversation_id(id).is_err() {
                continue;
            }
            let sess_dir_str = format!("{ws_dir_str}/{id}");
            let chat_path = format!("{sess_dir_str}/chat_history.jsonl");
            let mtime_ms = if started.elapsed() < budget {
                match sftp.stat(Path::new(&chat_path)) {
                    Ok(cstat) => cstat.mtime.unwrap_or(0).saturating_mul(1000),
                    Err(_) => continue,
                }
            } else {
                sstat.mtime.unwrap_or(0).saturating_mul(1000)
            };
            candidates.push((
                mtime_ms,
                encoded_ws.to_string(),
                id.to_string(),
                sess_dir_str,
            ));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.truncate(MAX_SESSIONS);

    candidates
        .into_iter()
        .map(|(mtime_ms, encoded_ws, id, sess_dir_str)| {
            let summary = if started.elapsed() < budget {
                let sum_path = format!("{sess_dir_str}/summary.json");
                read_sftp_range(sftp, Path::new(&sum_path), 0, 4096)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<RawGrokSummary>(&b).ok())
            } else {
                None
            };
            let workspace = summary
                .as_ref()
                .and_then(|s| s.info.as_ref()?.cwd.clone())
                .filter(|w| !w.trim().is_empty())
                .or_else(|| Some(percent_decode_simple(&encoded_ws)));
            let prompt = summary
                .and_then(|s| s.session_summary)
                .map(|s| truncate_chars(s.replace(['\r', '\n'], " ").trim(), 96))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Grok {}", truncate_chars(&id, 12)));
            AgySessionSummary {
                provider: "grok".to_string(),
                conversation_id: id,
                workspace,
                source_hint: Some(encoded_ws),
                last_prompt: prompt,
                updated_at_ms: mtime_ms,
            }
        })
        .collect()
}

pub(super) fn resolve_grok_transcript_local(
    home: &Path,
    conversation_id: &str,
    source_hint: Option<&str>,
) -> Result<PathBuf, String> {
    let id = validate_conversation_id(conversation_id)?;
    let sessions_root = home.join(".grok").join("sessions");
    if let Some(hint) = source_hint.and_then(|h| validate_single_segment(h).ok()) {
        let candidate = sessions_root.join(hint).join(id).join("chat_history.jsonl");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    if let Ok(ws_dirs) = std::fs::read_dir(&sessions_root) {
        for ws_dir in ws_dirs.flatten() {
            if !ws_dir.path().is_dir() {
                continue;
            }
            let candidate = ws_dir.path().join(id).join("chat_history.jsonl");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(format!("未找到本机 Grok 会话日志（{id}）"))
}

pub(super) fn resolve_grok_transcript_sftp(
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
    conversation_id: &str,
    source_hint: Option<&str>,
) -> Result<(String, u64), String> {
    let id = validate_conversation_id(conversation_id)?;
    let sessions_root = if home_trimmed.is_empty() {
        "/.grok/sessions".to_string()
    } else {
        format!("{home_trimmed}/.grok/sessions")
    };
    if let Some(hint) = source_hint.and_then(|h| validate_single_segment(h).ok()) {
        let candidate = format!("{sessions_root}/{hint}/{id}/chat_history.jsonl");
        if let Ok(stat) = sftp.stat(Path::new(&candidate)) {
            return Ok((candidate, stat.size.unwrap_or(0)));
        }
    }
    let started = Instant::now();
    let budget = Duration::from_millis(SFTP_SCAN_BUDGET_MS);
    if let Ok(ws_dirs) = sftp.readdir(Path::new(&sessions_root)) {
        for (ws_path, stat) in ws_dirs {
            if started.elapsed() >= budget {
                break;
            }
            if !stat.is_dir() {
                continue;
            }
            let Some(ws_name) = ws_path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let candidate = format!("{sessions_root}/{ws_name}/{id}/chat_history.jsonl");
            if let Ok(fstat) = sftp.stat(Path::new(&candidate)) {
                return Ok((candidate, fstat.size.unwrap_or(0)));
            }
        }
    }
    Err(format!("未找到远端 Grok 会话日志（{id}）"))
}

pub(super) fn parse_grok_bytes(bytes: &[u8], base_offset: u64) -> Vec<AgyTranscriptEvent> {
    let mut events = Vec::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        let rel_end = bytes[cursor..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| cursor + p)
            .unwrap_or(bytes.len());
        let line_offset = base_offset + cursor as u64;
        let line = String::from_utf8_lossy(&bytes[cursor..rel_end]);
        cursor = (rel_end + 1).min(bytes.len());

        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let created_at = val
            .get("timestamp")
            .or_else(|| val.get("created_at"))
            .and_then(|v| v.as_str())
            .map(str::to_string);

        match ev_type {
            "user" => {
                let text = extract_text_from_value(val.get("content"));
                let clean = text.trim();
                let has_prompt_idx = val.get("prompt_index").is_some();
                if clean.is_empty()
                    || (!has_prompt_idx
                        && (clean.starts_with("<user_info>")
                            || clean.starts_with("<system-reminder>")
                            || clean.starts_with("<rules>")))
                {
                    continue;
                }
                events.push(AgyTranscriptEvent {
                    step_index: line_offset,
                    kind: "user".to_string(),
                    status: "DONE".to_string(),
                    created_at,
                    model: None,
                    content: truncate_chars(clean, MAX_USER_CONTENT_CHARS),
                    thinking: None,
                    tool_calls: Vec::new(),
                    error: None,
                    input_tokens: None,
                    output_tokens: None,
                });
            }
            "assistant" => {
                let text = extract_text_from_value(val.get("content"));
                let content = truncate_chars(text.trim(), MAX_ASSISTANT_CONTENT_CHARS);
                let mut tool_calls = Vec::new();
                if let Some(calls) = val.get("tool_calls").and_then(|v| v.as_array()) {
                    for call in calls {
                        let func = call.get("function").unwrap_or(call);
                        let Some(name) = func.get("name").and_then(|v| v.as_str()) else {
                            continue;
                        };
                        let args_val = func.get("arguments").or_else(|| func.get("input"));
                        let summary = match args_val {
                            Some(serde_json::Value::String(s)) => {
                                serde_json::from_str::<serde_json::Value>(s)
                                    .ok()
                                    .map(|parsed| summarize_generic_tool_args(Some(&parsed)))
                                    .filter(|sum| !sum.is_empty())
                                    .unwrap_or_else(|| truncate_chars(s.trim(), 96))
                            }
                            other => summarize_generic_tool_args(other),
                        };
                        tool_calls.push(AgyToolCall {
                            name: name.to_string(),
                            summary,
                        });
                    }
                }
                if content.is_empty() && tool_calls.is_empty() {
                    continue;
                }
                events.push(AgyTranscriptEvent {
                    step_index: line_offset,
                    kind: "assistant".to_string(),
                    status: "DONE".to_string(),
                    created_at,
                    model: val
                        .get("model")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    content,
                    thinking: None,
                    tool_calls,
                    error: None,
                    input_tokens: None,
                    output_tokens: None,
                });
            }
            "reasoning" => {
                let summary = extract_text_from_value(val.get("summary"));
                let clean = summary.trim();
                if clean.is_empty() {
                    continue;
                }
                events.push(AgyTranscriptEvent {
                    step_index: line_offset,
                    kind: "assistant".to_string(),
                    status: "DONE".to_string(),
                    created_at,
                    model: None,
                    content: String::new(),
                    thinking: Some(truncate_chars(clean, MAX_THINKING_CHARS)),
                    tool_calls: Vec::new(),
                    error: None,
                    input_tokens: None,
                    output_tokens: None,
                });
            }
            "tool_result" => {
                let text = extract_text_from_value(val.get("content"));
                let clean = text.trim();
                if clean.is_empty() {
                    continue;
                }
                events.push(AgyTranscriptEvent {
                    step_index: line_offset,
                    kind: "tool_result".to_string(),
                    status: "DONE".to_string(),
                    created_at,
                    model: None,
                    content: truncate_chars(clean, MAX_TOOL_OUTPUT_CHARS),
                    thinking: None,
                    tool_calls: Vec::new(),
                    error: None,
                    input_tokens: None,
                    output_tokens: None,
                });
            }
            _ => {}
        }
    }
    events
}

// ===========================================================================
// 共享文本提取与工具参数摘要辅助函数
// ===========================================================================

fn extract_text_from_value(value: Option<&serde_json::Value>) -> String {
    let Some(val) = value else {
        return String::new();
    };
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(arr) => {
            let mut parts = Vec::new();
            for item in arr {
                match item {
                    serde_json::Value::String(s) => {
                        if !s.trim().is_empty() {
                            parts.push(s.clone());
                        }
                    }
                    serde_json::Value::Object(map) => {
                        if let Some(t) = map
                            .get("text")
                            .or_else(|| map.get("output_text"))
                            .or_else(|| map.get("content"))
                            .and_then(|v| v.as_str())
                        {
                            if !t.trim().is_empty() {
                                parts.push(t.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
            parts.join("\n")
        }
        serde_json::Value::Object(map) => map
            .get("text")
            .or_else(|| map.get("content"))
            .or_else(|| map.get("output"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
}

fn summarize_generic_tool_args(args: Option<&serde_json::Value>) -> String {
    let Some(obj) = args.and_then(|v| v.as_object()) else {
        return String::new();
    };
    let keys = [
        "description",
        "command",
        "cmd",
        "file_path",
        "path",
        "pattern",
        "query",
        "url",
        "prompt",
    ];
    for key in keys {
        if let Some(val) = obj.get(key) {
            let raw = match val {
                serde_json::Value::String(s) => s.trim().to_string(),
                serde_json::Value::Array(arr) => arr
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => continue,
            };
            if raw.is_empty() {
                continue;
            }
            if key == "file_path" || key == "path" {
                let short = Path::new(&raw)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&raw);
                return truncate_chars(short, 64);
            }
            return truncate_chars(&raw.replace(['\r', '\n'], " "), 96);
        }
    }
    String::new()
}
