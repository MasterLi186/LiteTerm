use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

mod providers;

pub const DEFAULT_TRANSCRIPT_MAX_BYTES: usize = 256 * 1024;
pub const MIN_TRANSCRIPT_MAX_BYTES: usize = 16 * 1024;
pub const MAX_TRANSCRIPT_MAX_BYTES: usize = 512 * 1024;
pub(super) const HISTORY_TAIL_BYTES: usize = 192 * 1024;
pub(super) const MAX_SESSIONS: usize = 24;
pub(super) const MAX_USER_CONTENT_CHARS: usize = 8_000;
pub(super) const MAX_ASSISTANT_CONTENT_CHARS: usize = 16_000;
pub(super) const MAX_THINKING_CHARS: usize = 4_000;
pub(super) const MAX_TOOL_OUTPUT_CHARS: usize = 3_000;
const MAX_SYSTEM_CONTENT_CHARS: usize = 1_200;
const MAX_OVERSIZED_LINE_SCAN_BYTES: u64 = 16 * 1024 * 1024;
const OVERSIZED_SCAN_CHUNK: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentProvider {
    Agy,
    Claude,
    Codex,
    Grok,
}

impl AgentProvider {
    pub fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw
            .map(str::trim)
            .unwrap_or("agy")
            .to_ascii_lowercase()
            .as_str()
        {
            "" | "agy" | "antigravity" => Ok(Self::Agy),
            "claude" | "claude-code" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "grok" => Ok(Self::Grok),
            other => Err(format!("不支持的 Agent 类型: {other}")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Grok => "grok",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Agy => "Agy",
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Grok => "Grok",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgySessionSummary {
    pub provider: String,
    pub conversation_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_hint: Option<String>,
    pub last_prompt: String,
    pub updated_at_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgySessionsResponse {
    pub provider: String,
    pub host_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_pty_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_pty_conversation_id: Option<String>,
    pub sessions: Vec<AgySessionSummary>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgyToolCall {
    pub name: String,
    pub summary: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgyTranscriptEvent {
    pub step_index: u64,
    pub kind: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<AgyToolCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgyTranscriptResponse {
    pub provider: String,
    pub conversation_id: String,
    pub file_size: u64,
    pub start_offset: u64,
    pub next_offset: u64,
    pub has_older: bool,
    pub reset: bool,
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_error: Option<String>,
    pub events: Vec<AgyTranscriptEvent>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgySlashCommand {
    pub name: String,
    pub description: String,
    pub kind: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgyCommandsResponse {
    pub provider: String,
    pub host_kind: String,
    pub commands: Vec<AgySlashCommand>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgyReadRequest {
    ListSessions {
        provider: AgentProvider,
        tab_hint: String,
    },
    ListCommands {
        provider: AgentProvider,
    },
    ReadTranscript {
        tab_id: String,
        provider: AgentProvider,
        conversation_id: String,
        source_hint: Option<String>,
        since_offset: Option<u64>,
        before_offset: Option<u64>,
        max_bytes: usize,
    },
}

pub fn validate_conversation_id(id: &str) -> Result<&str, String> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("无效的 Agent 会话 ID".to_string());
    }
    if !trimmed
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
    {
        return Err("Agent 会话 ID 必须以字母或数字开头".to_string());
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Agent 会话 ID 包含非法字符".to_string());
    }
    Ok(trimmed)
}

pub fn clamp_max_bytes(max_bytes: Option<usize>) -> usize {
    max_bytes
        .unwrap_or(DEFAULT_TRANSCRIPT_MAX_BYTES)
        .clamp(MIN_TRANSCRIPT_MAX_BYTES, MAX_TRANSCRIPT_MAX_BYTES)
}

pub fn execute_local(request: AgyReadRequest) -> Result<serde_json::Value, String> {
    let home = dirs::home_dir().ok_or_else(|| "无法定位本机用户主目录".to_string())?;
    match request {
        AgyReadRequest::ListSessions { provider, tab_hint } => {
            let response = list_sessions_local(provider, &home, &tab_hint)?;
            serde_json::to_value(response).map_err(|err| format!("序列化会话列表失败: {err}"))
        }
        AgyReadRequest::ListCommands { provider } => {
            let response = list_commands_local(provider, &home);
            serde_json::to_value(response).map_err(|err| format!("序列化命令列表失败: {err}"))
        }
        AgyReadRequest::ReadTranscript {
            tab_id,
            provider,
            conversation_id,
            source_hint,
            since_offset,
            before_offset,
            max_bytes,
        } => {
            let response = read_transcript_local(
                &tab_id,
                provider,
                &home,
                &conversation_id,
                source_hint.as_deref(),
                since_offset,
                before_offset,
                clamp_max_bytes(Some(max_bytes)),
            )?;
            serde_json::to_value(response).map_err(|err| format!("序列化对话记录失败: {err}"))
        }
    }
}

pub fn execute_sftp(
    sftp: &ssh2::Sftp,
    remote_home: &str,
    request: AgyReadRequest,
) -> Result<serde_json::Value, String> {
    let home_trimmed = remote_home.trim_end_matches('/');
    match request {
        AgyReadRequest::ListSessions { provider, tab_hint } => {
            let response = list_sessions_sftp(provider, sftp, home_trimmed, &tab_hint)?;
            serde_json::to_value(response).map_err(|err| format!("序列化远端会话失败: {err}"))
        }
        AgyReadRequest::ListCommands { provider } => {
            let response = list_commands_sftp(provider, sftp, home_trimmed);
            serde_json::to_value(response).map_err(|err| format!("序列化远端命令失败: {err}"))
        }
        AgyReadRequest::ReadTranscript {
            tab_id,
            provider,
            conversation_id,
            source_hint,
            since_offset,
            before_offset,
            max_bytes,
        } => {
            let response = read_transcript_sftp(
                &tab_id,
                provider,
                sftp,
                home_trimmed,
                &conversation_id,
                source_hint.as_deref(),
                since_offset,
                before_offset,
                clamp_max_bytes(Some(max_bytes)),
            )?;
            serde_json::to_value(response).map_err(|err| format!("序列化远端对话失败: {err}"))
        }
    }
}

fn list_sessions_local(
    provider: AgentProvider,
    home: &Path,
    tab_hint: &str,
) -> Result<AgySessionsResponse, String> {
    let sessions = match provider {
        AgentProvider::Agy => {
            let agy_root = home.join(".gemini").join("antigravity-cli");
            let mut list =
                match read_local_tail(&agy_root.join("history.jsonl"), HISTORY_TAIL_BYTES) {
                    Ok(bytes) => parse_history_jsonl(&bytes),
                    Err(_) => Vec::new(),
                };
            if list.is_empty() {
                list = scan_local_brain_dirs(&agy_root.join("brain"));
            }
            list
        }
        AgentProvider::Claude => providers::list_claude_sessions_local(home),
        AgentProvider::Codex => providers::list_codex_sessions_local(home),
        AgentProvider::Grok => providers::list_grok_sessions_local(home),
    };

    let recommended_id = pick_recommended_session(&sessions, tab_hint);
    let live_provider = detect_live_agent_provider(tab_hint);
    let live_pty_conversation_id = if live_provider == Some(provider) {
        recommended_id.clone()
    } else {
        None
    };
    Ok(AgySessionsResponse {
        provider: provider.as_str().to_string(),
        host_kind: "local".to_string(),
        recommended_id,
        live_pty_provider: live_provider.map(|p| p.as_str().to_string()),
        live_pty_conversation_id,
        sessions,
    })
}

fn list_sessions_sftp(
    provider: AgentProvider,
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
    tab_hint: &str,
) -> Result<AgySessionsResponse, String> {
    let sessions = match provider {
        AgentProvider::Agy => {
            let agy_root = if home_trimmed.is_empty() {
                "/.gemini/antigravity-cli".to_string()
            } else {
                format!("{home_trimmed}/.gemini/antigravity-cli")
            };
            let history_path = format!("{agy_root}/history.jsonl");
            let mut list = match read_sftp_tail(sftp, Path::new(&history_path), HISTORY_TAIL_BYTES)
            {
                Ok(bytes) => parse_history_jsonl(&bytes),
                Err(_) => Vec::new(),
            };
            if list.is_empty() {
                list = scan_sftp_brain_dirs(sftp, &format!("{agy_root}/brain"));
            }
            list
        }
        AgentProvider::Claude => providers::list_claude_sessions_sftp(sftp, home_trimmed),
        AgentProvider::Codex => providers::list_codex_sessions_sftp(sftp, home_trimmed),
        AgentProvider::Grok => providers::list_grok_sessions_sftp(sftp, home_trimmed),
    };

    let recommended_id = pick_recommended_session(&sessions, tab_hint);
    let live_provider = detect_live_agent_provider(tab_hint);
    let live_pty_conversation_id = if live_provider == Some(provider) {
        recommended_id.clone()
    } else {
        None
    };
    Ok(AgySessionsResponse {
        provider: provider.as_str().to_string(),
        host_kind: "ssh".to_string(),
        recommended_id,
        live_pty_provider: live_provider.map(|p| p.as_str().to_string()),
        live_pty_conversation_id,
        sessions,
    })
}

#[allow(clippy::too_many_arguments)]
fn read_transcript_local(
    tab_id: &str,
    provider: AgentProvider,
    home: &Path,
    conversation_id: &str,
    source_hint: Option<&str>,
    since_offset: Option<u64>,
    before_offset: Option<u64>,
    max_bytes: usize,
) -> Result<AgyTranscriptResponse, String> {
    let id = validate_conversation_id(conversation_id)?;
    let path = match provider {
        AgentProvider::Agy => home
            .join(".gemini")
            .join("antigravity-cli")
            .join("brain")
            .join(id)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
        AgentProvider::Claude => providers::resolve_claude_transcript_local(home, id, source_hint)?,
        AgentProvider::Codex => providers::resolve_codex_transcript_local(home, id, source_hint)?,
        AgentProvider::Grok => providers::resolve_grok_transcript_local(home, id, source_hint)?,
    };
    let meta = std::fs::metadata(&path).map_err(|_| {
        format!(
            "未找到本机 {} 会话日志（{id}），请确认该会话已产生输出",
            provider.display_name()
        )
    })?;
    let file_size = meta.len();
    read_transcript_with_reader(
        tab_id,
        provider,
        id,
        file_size,
        since_offset,
        before_offset,
        max_bytes,
        |offset, len| read_local_range(&path, offset, len),
    )
}

#[allow(clippy::too_many_arguments)]
fn read_transcript_sftp(
    tab_id: &str,
    provider: AgentProvider,
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
    conversation_id: &str,
    source_hint: Option<&str>,
    since_offset: Option<u64>,
    before_offset: Option<u64>,
    max_bytes: usize,
) -> Result<AgyTranscriptResponse, String> {
    let id = validate_conversation_id(conversation_id)?;
    let (path_str, file_size) = match provider {
        AgentProvider::Agy => {
            let agy_root = if home_trimmed.is_empty() {
                "/.gemini/antigravity-cli".to_string()
            } else {
                format!("{home_trimmed}/.gemini/antigravity-cli")
            };
            let p = format!("{agy_root}/brain/{id}/.system_generated/logs/transcript.jsonl");
            let stat = sftp
                .stat(Path::new(&p))
                .map_err(|_| format!("未找到远端 Agy 会话日志（{id}），请确认远端已启动 agy"))?;
            (p, stat.size.unwrap_or(0))
        }
        AgentProvider::Claude => {
            providers::resolve_claude_transcript_sftp(sftp, home_trimmed, id, source_hint)?
        }
        AgentProvider::Codex => {
            providers::resolve_codex_transcript_sftp(sftp, home_trimmed, id, source_hint)?
        }
        AgentProvider::Grok => {
            providers::resolve_grok_transcript_sftp(sftp, home_trimmed, id, source_hint)?
        }
    };
    let path = Path::new(&path_str);
    read_transcript_with_reader(
        tab_id,
        provider,
        id,
        file_size,
        since_offset,
        before_offset,
        max_bytes,
        |offset, len| read_sftp_range(sftp, path, offset, len),
    )
}

fn parse_provider_bytes(
    provider: AgentProvider,
    bytes: &[u8],
    base_offset: u64,
) -> Vec<AgyTranscriptEvent> {
    match provider {
        AgentProvider::Agy => parse_transcript_bytes(bytes, base_offset),
        AgentProvider::Claude => providers::parse_claude_bytes(bytes, base_offset),
        AgentProvider::Codex => providers::parse_codex_bytes(bytes, base_offset),
        AgentProvider::Grok => providers::parse_grok_bytes(bytes, base_offset),
    }
}

fn make_system_notice_event(step_index: u64, content: &str) -> AgyTranscriptEvent {
    AgyTranscriptEvent {
        step_index,
        kind: "system".to_string(),
        status: "DONE".to_string(),
        created_at: None,
        model: None,
        content: content.to_string(),
        thinking: None,
        tool_calls: Vec::new(),
        error: None,
        input_tokens: None,
        output_tokens: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn read_transcript_with_reader<F>(
    tab_id: &str,
    provider: AgentProvider,
    conversation_id: &str,
    file_size: u64,
    since_offset: Option<u64>,
    before_offset: Option<u64>,
    max_bytes: usize,
    read_range: F,
) -> Result<AgyTranscriptResponse, String>
where
    F: Fn(u64, usize) -> Result<Vec<u8>, String>,
{
    let provider_str = provider.as_str().to_string();
    let (running, run_error) = runner().status(tab_id, provider, conversation_id);
    if let Some(off) = since_offset {
        if off == file_size {
            return Ok(AgyTranscriptResponse {
                provider: provider_str,
                conversation_id: conversation_id.to_string(),
                file_size,
                start_offset: off,
                next_offset: off,
                has_older: off > 0,
                reset: false,
                running,
                run_error,
                events: Vec::new(),
            });
        }
        if off < file_size {
            let to_read = (file_size - off).min(max_bytes as u64) as usize;
            let bytes = read_range(off, to_read)?;
            let Some(last_nl) = bytes.iter().rposition(|&b| b == b'\n') else {
                // 单条超长 JSONL 记录（超过 max_bytes，如大截图/工具输出）：向前扫描到下一个换行并跳过，避免轮询指针永久停滞
                if bytes.len() >= max_bytes && off + (bytes.len() as u64) <= file_size {
                    let mut scan_pos = off + bytes.len() as u64;
                    let scan_limit =
                        file_size.min(off.saturating_add(MAX_OVERSIZED_LINE_SCAN_BYTES));
                    while scan_pos < scan_limit {
                        let chunk_len =
                            (scan_limit - scan_pos).min(OVERSIZED_SCAN_CHUNK as u64) as usize;
                        let chunk = read_range(scan_pos, chunk_len)?;
                        if chunk.is_empty() {
                            break;
                        }
                        if let Some(nl_idx) = chunk.iter().position(|&b| b == b'\n') {
                            let next_offset = scan_pos + nl_idx as u64 + 1;
                            let events = vec![make_system_notice_event(
                                off,
                                "检测到单条超长日志记录（超过单次读取上限），已自动跳过以继续同步后续内容。",
                            )];
                            return Ok(AgyTranscriptResponse {
                                provider: provider_str,
                                conversation_id: conversation_id.to_string(),
                                file_size,
                                start_offset: off,
                                next_offset,
                                has_older: off > 0,
                                reset: false,
                                running,
                                run_error,
                                events,
                            });
                        }
                        scan_pos = scan_pos.saturating_add(chunk.len() as u64);
                    }
                    if scan_pos < file_size {
                        let events = vec![make_system_notice_event(
                            off,
                            "检测到单条超大日志记录（超过 16 MiB），已跳过该段以便继续同步。",
                        )];
                        return Ok(AgyTranscriptResponse {
                            provider: provider_str,
                            conversation_id: conversation_id.to_string(),
                            file_size,
                            start_offset: off,
                            next_offset: scan_pos,
                            has_older: off > 0,
                            reset: false,
                            running,
                            run_error,
                            events,
                        });
                    }
                }
                // 最后一行尚未写完换行，等待下次轮询避免截断 JSON
                return Ok(AgyTranscriptResponse {
                    provider: provider_str,
                    conversation_id: conversation_id.to_string(),
                    file_size,
                    start_offset: off,
                    next_offset: off,
                    has_older: off > 0,
                    reset: false,
                    running,
                    run_error,
                    events: Vec::new(),
                });
            };
            let complete = &bytes[..=last_nl];
            let next_offset = off + complete.len() as u64;
            let events = parse_provider_bytes(provider, complete, off);
            return Ok(AgyTranscriptResponse {
                provider: provider_str,
                conversation_id: conversation_id.to_string(),
                file_size,
                start_offset: off,
                next_offset,
                has_older: off > 0,
                reset: false,
                running,
                run_error,
                events,
            });
        }
        // 文件被截断或重建：回退到全量尾部快照
    }

    if let Some(before) = before_offset {
        let clamped_before = before.min(file_size);
        if clamped_before == 0 {
            return Ok(AgyTranscriptResponse {
                provider: provider_str,
                conversation_id: conversation_id.to_string(),
                file_size,
                start_offset: 0,
                next_offset: 0,
                has_older: false,
                reset: false,
                running,
                run_error,
                events: Vec::new(),
            });
        }
        let raw_start = clamped_before.saturating_sub(max_bytes as u64);
        let to_read = (clamped_before - raw_start) as usize;
        let bytes = read_range(raw_start, to_read)?;
        let (mut aligned_start, slice) = align_chunk_start(raw_start, &bytes);
        let mut events = parse_provider_bytes(provider, slice, aligned_start);
        if aligned_start >= clamped_before && raw_start > 0 {
            // 当前回溯窗口全部落入一条超长 JSONL 记录内部：继续向文件头寻找上一条换行，保证 start_offset 严格递减
            let mut back_end = raw_start;
            let back_limit = raw_start.saturating_sub(MAX_OVERSIZED_LINE_SCAN_BYTES);
            let mut found_start = back_limit;
            while back_end > back_limit {
                let back_start = back_end
                    .saturating_sub(OVERSIZED_SCAN_CHUNK as u64)
                    .max(back_limit);
                let chunk_len = (back_end - back_start) as usize;
                let chunk = read_range(back_start, chunk_len)?;
                if let Some(nl_idx) = chunk.iter().rposition(|&b| b == b'\n') {
                    found_start = back_start + nl_idx as u64 + 1;
                    break;
                }
                if back_start == 0 {
                    found_start = 0;
                    break;
                }
                back_end = back_start;
            }
            aligned_start = found_start.min(raw_start);
            events.push(make_system_notice_event(
                aligned_start,
                "该位置存在超过单次读取上限的超长日志记录，已自动越过以便继续加载更早对话。",
            ));
        }
        return Ok(AgyTranscriptResponse {
            provider: provider_str,
            conversation_id: conversation_id.to_string(),
            file_size,
            start_offset: aligned_start,
            next_offset: clamped_before,
            has_older: aligned_start > 0,
            reset: false,
            running,
            run_error,
            events,
        });
    }

    // 首次加载（或截断重置）：读取文件末尾 max_bytes
    if file_size == 0 {
        return Ok(AgyTranscriptResponse {
            provider: provider_str,
            conversation_id: conversation_id.to_string(),
            file_size: 0,
            start_offset: 0,
            next_offset: 0,
            has_older: false,
            reset: true,
            running,
            run_error,
            events: Vec::new(),
        });
    }
    let raw_start = file_size.saturating_sub(max_bytes as u64);
    let to_read = (file_size - raw_start) as usize;
    let bytes = read_range(raw_start, to_read)?;
    let (mut aligned_start, after_start) = align_chunk_start(raw_start, &bytes);
    let (complete, mut aligned_end) = match after_start.iter().rposition(|&b| b == b'\n') {
        Some(last_nl) => (
            &after_start[..=last_nl],
            aligned_start + (last_nl + 1) as u64,
        ),
        None => (&[][..], aligned_start),
    };
    let mut events = parse_provider_bytes(provider, complete, aligned_start);
    if aligned_start >= file_size && raw_start > 0 {
        // 文件尾部单行超过 max_bytes：定位 next_offset 到文件尾，并允许用户点击「更早」回溯
        aligned_start = raw_start;
        aligned_end = file_size;
        events.push(make_system_notice_event(
            raw_start,
            "最新一条日志记录超过单次读取上限，可点击「↑ 更早」查看之前对话，后续新消息会继续同步。",
        ));
    }
    Ok(AgyTranscriptResponse {
        provider: provider_str,
        conversation_id: conversation_id.to_string(),
        file_size,
        start_offset: aligned_start,
        next_offset: aligned_end,
        has_older: aligned_start > 0,
        reset: true,
        running,
        run_error,
        events,
    })
}

fn align_chunk_start(raw_start: u64, bytes: &[u8]) -> (u64, &[u8]) {
    if raw_start == 0 {
        return (0, bytes);
    }
    match bytes.iter().position(|&b| b == b'\n') {
        Some(first_nl) => {
            let skip = first_nl + 1;
            (raw_start + skip as u64, &bytes[skip..])
        }
        None => (raw_start + bytes.len() as u64, &[]),
    }
}

pub(super) fn read_local_range(path: &Path, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|err| format!("读取本机文件失败: {err}"))?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|err| format!("定位本机文件失败: {err}"))?;
    let mut buf = Vec::with_capacity(len.min(64 * 1024));
    let mut limited = file.take(len as u64);
    limited
        .read_to_end(&mut buf)
        .map_err(|err| format!("读取本机内容失败: {err}"))?;
    Ok(buf)
}

pub(super) fn read_local_tail(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|err| format!("读取本机元数据失败: {err}"))?;
    let size = meta.len();
    let start = size.saturating_sub(max_bytes as u64);
    read_local_range(path, start, (size - start) as usize)
}

pub(super) fn read_sftp_range(
    sftp: &ssh2::Sftp,
    path: &Path,
    offset: u64,
    len: usize,
) -> Result<Vec<u8>, String> {
    let mut file = sftp
        .open(path)
        .map_err(|err| format!("SFTP 打开文件失败: {err}"))?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|err| format!("SFTP 定位文件失败: {err}"))?;
    let mut buf = Vec::with_capacity(len.min(64 * 1024));
    let mut scratch = [0u8; 32 * 1024];
    while buf.len() < len {
        let remain = len - buf.len();
        let step = remain.min(scratch.len());
        match file.read(&mut scratch[..step]) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&scratch[..n]),
            Err(err) => return Err(format!("SFTP 读取内容失败: {err}")),
        }
    }
    Ok(buf)
}

pub(super) fn read_sftp_tail(
    sftp: &ssh2::Sftp,
    path: &Path,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let stat = sftp
        .stat(path)
        .map_err(|err| format!("SFTP 获取文件信息失败: {err}"))?;
    let size = stat.size.unwrap_or(0);
    let start = size.saturating_sub(max_bytes as u64);
    read_sftp_range(sftp, path, start, (size - start) as usize)
}

#[derive(Deserialize)]
struct RawHistoryLine {
    #[serde(rename = "conversationId")]
    conversation_id: Option<String>,
    workspace: Option<String>,
    display: Option<String>,
    timestamp: Option<u64>,
}

fn parse_history_jsonl(bytes: &[u8]) -> Vec<AgySessionSummary> {
    let text = String::from_utf8_lossy(bytes);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in text.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<RawHistoryLine>(trimmed) else {
            continue;
        };
        let Some(id) = parsed.conversation_id else {
            continue;
        };
        let Ok(valid_id) = validate_conversation_id(&id) else {
            continue;
        };
        if !seen.insert(valid_id.to_string()) {
            continue;
        }
        let prompt = parsed
            .display
            .unwrap_or_default()
            .replace(['\r', '\n'], " ");
        let prompt = truncate_chars(prompt.trim(), 96);
        out.push(AgySessionSummary {
            provider: "agy".to_string(),
            conversation_id: valid_id.to_string(),
            workspace: parsed.workspace.filter(|w| !w.trim().is_empty()),
            source_hint: None,
            last_prompt: if prompt.is_empty() {
                "（无最近提示词）".to_string()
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

fn scan_local_brain_dirs(brain_dir: &Path) -> Vec<AgySessionSummary> {
    let Ok(entries) = std::fs::read_dir(brain_dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if validate_conversation_id(&name).is_err() {
            continue;
        }
        let transcript = entry
            .path()
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        let Ok(meta) = std::fs::metadata(&transcript) else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        found.push(AgySessionSummary {
            provider: "agy".to_string(),
            conversation_id: name.clone(),
            workspace: None,
            source_hint: None,
            last_prompt: format!("会话 {}", truncate_chars(&name, 12)),
            updated_at_ms: mtime_ms,
        });
    }
    found.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    found.truncate(MAX_SESSIONS);
    found
}

fn scan_sftp_brain_dirs(sftp: &ssh2::Sftp, brain_dir: &str) -> Vec<AgySessionSummary> {
    let Ok(entries) = sftp.readdir(Path::new(brain_dir)) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (path, stat) in entries {
        if !stat.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if validate_conversation_id(name).is_err() {
            continue;
        }
        let transcript_path = format!("{brain_dir}/{name}/.system_generated/logs/transcript.jsonl");
        let Ok(tstat) = sftp.stat(Path::new(&transcript_path)) else {
            continue;
        };
        let mtime_ms = tstat.mtime.unwrap_or(0).saturating_mul(1000);
        found.push(AgySessionSummary {
            provider: "agy".to_string(),
            conversation_id: name.to_string(),
            workspace: None,
            source_hint: None,
            last_prompt: format!("会话 {}", truncate_chars(name, 12)),
            updated_at_ms: mtime_ms,
        });
    }
    found.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    found.truncate(MAX_SESSIONS);
    found
}

fn pick_recommended_session(sessions: &[AgySessionSummary], tab_hint: &str) -> Option<String> {
    if sessions.is_empty() {
        return None;
    }
    let hint = tab_hint.trim();
    if !hint.is_empty() {
        // 优先精确匹配标签或终端口径里的 UUID
        if let Some(exact) = sessions
            .iter()
            .find(|s| hint.contains(s.conversation_id.as_str()))
        {
            return Some(exact.conversation_id.clone());
        }
        // 其次按 workspace 路径或末级目录名匹配（挑路径最长的最具体命中）
        let mut best: Option<(&AgySessionSummary, usize)> = None;
        for session in sessions {
            let Some(ws) = session.workspace.as_deref() else {
                continue;
            };
            let ws_clean = ws.trim_end_matches('/');
            if !ws_clean.is_empty() && hint.contains(ws_clean) {
                let score = ws_clean.len() + 1000;
                if best.is_none_or(|(_, best_score)| score > best_score) {
                    best = Some((session, score));
                }
                continue;
            }
            if let Some(base) = PathBuf::from(ws_clean).file_name().and_then(|n| n.to_str()) {
                if base.len() >= 2 && hint.contains(base) {
                    let score = base.len();
                    if best.is_none_or(|(_, best_score)| score > best_score) {
                        best = Some((session, score));
                    }
                }
            }
        }
        if let Some((matched, _)) = best {
            return Some(matched.conversation_id.clone());
        }
    }
    Some(sessions[0].conversation_id.clone())
}

#[derive(Deserialize)]
struct RawToolCall {
    name: Option<String>,
    args: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawTranscriptLine {
    source: Option<String>,
    #[serde(rename = "type")]
    event_type: Option<String>,
    status: Option<String>,
    created_at: Option<String>,
    model: Option<String>,
    content: Option<String>,
    thinking: Option<String>,
    tool_calls: Option<Vec<RawToolCall>>,
    error: Option<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

fn parse_transcript_bytes(bytes: &[u8], base_offset: u64) -> Vec<AgyTranscriptEvent> {
    let mut events = Vec::new();
    let mut rel_offset = 0u64;
    for raw_line in bytes.split(|&b| b == b'\n') {
        let line_offset = base_offset.saturating_add(rel_offset);
        rel_offset = rel_offset.saturating_add(raw_line.len() as u64 + 1);
        let text = String::from_utf8_lossy(raw_line);
        let trimmed = text.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(raw) = serde_json::from_str::<RawTranscriptLine>(trimmed) else {
            continue;
        };
        if let Some(event) = normalize_transcript_line(raw, line_offset) {
            events.push(event);
        }
    }
    events
}

fn normalize_transcript_line(
    raw: RawTranscriptLine,
    line_offset: u64,
) -> Option<AgyTranscriptEvent> {
    let step_index = line_offset;
    let event_type = raw.event_type.as_deref().unwrap_or("");
    let source = raw.source.as_deref().unwrap_or("");
    let status = raw.status.unwrap_or_else(|| "DONE".to_string());

    match event_type {
        "USER_INPUT" => {
            let raw_content = raw.content.unwrap_or_default();
            if raw_content.contains("<CONTEXT_SUMMARY>") && !raw_content.contains("<USER_REQUEST>")
            {
                return Some(AgyTranscriptEvent {
                    step_index,
                    kind: "checkpoint".to_string(),
                    status,
                    created_at: raw.created_at,
                    model: None,
                    content: "会话上下文已压缩续接".to_string(),
                    thinking: None,
                    tool_calls: Vec::new(),
                    error: None,
                    input_tokens: None,
                    output_tokens: None,
                });
            }
            let clean = extract_user_request(&raw_content);
            if clean.is_empty() {
                return None;
            }
            Some(AgyTranscriptEvent {
                step_index,
                kind: "user".to_string(),
                status,
                created_at: raw.created_at,
                model: None,
                content: truncate_chars(&clean, MAX_USER_CONTENT_CHARS),
                thinking: None,
                tool_calls: Vec::new(),
                error: None,
                input_tokens: None,
                output_tokens: None,
            })
        }
        "PLANNER_RESPONSE" => {
            let content = raw
                .content
                .map(|c| truncate_chars(c.trim(), MAX_ASSISTANT_CONTENT_CHARS))
                .unwrap_or_default();
            let thinking = raw
                .thinking
                .map(|t| truncate_chars(t.trim(), MAX_THINKING_CHARS))
                .filter(|t| !t.is_empty());
            let tool_calls: Vec<AgyToolCall> = raw
                .tool_calls
                .unwrap_or_default()
                .into_iter()
                .filter_map(|call| {
                    let name = call.name?.trim().to_string();
                    if name.is_empty() {
                        return None;
                    }
                    let summary = summarize_tool_call(&name, call.args.as_ref());
                    Some(AgyToolCall { name, summary })
                })
                .collect();
            if content.is_empty() && thinking.is_none() && tool_calls.is_empty() {
                return None;
            }
            Some(AgyTranscriptEvent {
                step_index,
                kind: "assistant".to_string(),
                status,
                created_at: raw.created_at,
                model: raw.model,
                content,
                thinking,
                tool_calls,
                error: raw.error.map(|e| truncate_chars(e.trim(), 1200)),
                input_tokens: raw.input_tokens,
                output_tokens: raw.output_tokens,
            })
        }
        "GENERIC" => {
            let cleaned = strip_tool_timestamps(raw.content.as_deref().unwrap_or(""));
            let error = raw
                .error
                .map(|e| truncate_chars(e.trim(), 1200))
                .filter(|e| !e.is_empty());
            if cleaned.is_empty() && error.is_none() {
                return None;
            }
            Some(AgyTranscriptEvent {
                step_index,
                kind: "tool_result".to_string(),
                status,
                created_at: raw.created_at,
                model: None,
                content: truncate_chars(&cleaned, MAX_TOOL_OUTPUT_CHARS),
                thinking: None,
                tool_calls: Vec::new(),
                error,
                input_tokens: None,
                output_tokens: None,
            })
        }
        "CHECKPOINT" => Some(AgyTranscriptEvent {
            step_index,
            kind: "checkpoint".to_string(),
            status,
            created_at: raw.created_at,
            model: None,
            content: "上下文已自动压缩（Checkpoint）".to_string(),
            thinking: None,
            tool_calls: Vec::new(),
            error: None,
            input_tokens: raw.input_tokens,
            output_tokens: raw.output_tokens,
        }),
        "SYSTEM_MESSAGE" if source == "SYSTEM" => {
            let cleaned = strip_system_wrapper(raw.content.as_deref().unwrap_or(""));
            if cleaned.is_empty() {
                return None;
            }
            Some(AgyTranscriptEvent {
                step_index,
                kind: "system".to_string(),
                status,
                created_at: raw.created_at,
                model: None,
                content: truncate_chars(&cleaned, MAX_SYSTEM_CONTENT_CHARS),
                thinking: None,
                tool_calls: Vec::new(),
                error: None,
                input_tokens: None,
                output_tokens: None,
            })
        }
        _ => None,
    }
}

fn extract_user_request(raw: &str) -> String {
    if let (Some(start), Some(end)) = (raw.find("<USER_REQUEST>"), raw.find("</USER_REQUEST>")) {
        let body_start = start + "<USER_REQUEST>".len();
        if body_start <= end {
            return raw[body_start..end].trim().to_string();
        }
    }
    let without_meta = match raw.find("<ADDITIONAL_METADATA>") {
        Some(idx) => &raw[..idx],
        None => raw,
    };
    without_meta.trim().to_string()
}

fn strip_tool_timestamps(raw: &str) -> String {
    let mut lines = raw.lines().peekable();
    while let Some(line) = lines.peek() {
        let t = line.trim();
        if t.starts_with("Created At:") || t.starts_with("Completed At:") || t.is_empty() {
            lines.next();
        } else {
            break;
        }
    }
    lines.collect::<Vec<_>>().join("\n").trim().to_string()
}

fn strip_system_wrapper(raw: &str) -> String {
    if let (Some(start), Some(end)) = (raw.find("<SYSTEM_MESSAGE>"), raw.rfind("</SYSTEM_MESSAGE>"))
    {
        let body_start = start + "<SYSTEM_MESSAGE>".len();
        if body_start <= end {
            return raw[body_start..end].trim().to_string();
        }
    }
    raw.trim().to_string()
}

fn summarize_tool_call(name: &str, args: Option<&serde_json::Value>) -> String {
    let Some(obj) = args.and_then(|v| v.as_object()) else {
        return String::new();
    };
    let pick_str = |key: &str| -> Option<String> {
        let raw = obj.get(key)?;
        let s = match raw {
            serde_json::Value::String(s) => s.trim().trim_matches('"').to_string(),
            other => other.to_string(),
        };
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };
    if let Some(summary) = pick_str("toolSummary") {
        return truncate_chars(&summary, 80);
    }
    if let Some(cmd) = pick_str("CommandLine") {
        return truncate_chars(&cmd, 96);
    }
    if let Some(path) = pick_str("Path") {
        let short = Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&path);
        return truncate_chars(short, 64);
    }
    if let Some(query) = pick_str("query") {
        return truncate_chars(&query, 80);
    }
    if let Some(desc) = pick_str("Description").or_else(|| pick_str("Role")) {
        return truncate_chars(&desc, 80);
    }
    if name == "update_steps" {
        return "更新任务进度".to_string();
    }
    String::new()
}

pub(super) fn truncate_chars(input: &str, max_chars: usize) -> String {
    let mut iter = input.char_indices();
    if let Some((byte_idx, _)) = iter.nth(max_chars) {
        let mut out = input[..byte_idx].to_string();
        out.push('…');
        out
    } else {
        input.to_string()
    }
}

/// 根据当前标签标题与屏幕可见文本判断该面板正处于哪个 Agent 的活跃 TUI 界面中。
/// 注意：退出 agent 后屏幕常残留 `Resume with -c` 等退出提示，必须排除以免误判普通 Shell。
fn detect_live_agent_provider(tab_hint: &str) -> Option<AgentProvider> {
    let mut lines = tab_hint.lines();
    let tab_label = lines.next().unwrap_or("");
    let screen_text: String = lines.collect::<Vec<_>>().join("\n");
    if screen_text.contains("Resume with -c") {
        return None;
    }

    let agy_live = screen_text.contains("READY |")
        || screen_text.contains("WORKING |")
        || screen_text.contains("THINKING |")
        || screen_text.contains("Press Shift+Tab to switch agent modes")
        || (screen_text.contains("ctx ") && screen_text.contains("/1M"))
        || tab_label.contains("· agy/")
        || tab_label.starts_with("agy/")
        || tab_label.starts_with("agy ");
    if agy_live {
        return Some(AgentProvider::Agy);
    }

    let claude_live = screen_text.contains("Claude Code")
        || screen_text.contains("bypass permissions on")
        || screen_text.contains("? for shortcuts")
        || tab_label.contains("· claude/")
        || tab_label.starts_with("claude/")
        || tab_label.starts_with("claude ");
    if claude_live {
        return Some(AgentProvider::Claude);
    }

    let codex_live = screen_text.contains("OpenAI Codex")
        || screen_text.contains("context left")
        || tab_label.contains("· codex/")
        || tab_label.starts_with("codex/")
        || tab_label.starts_with("codex ");
    if codex_live {
        return Some(AgentProvider::Codex);
    }

    let grok_live = screen_text.contains("Grok Build")
        || screen_text.contains("Grok 4")
        || tab_label.contains("· grok/")
        || tab_label.starts_with("grok/")
        || tab_label.starts_with("grok ");
    if grok_live {
        return Some(AgentProvider::Grok);
    }

    None
}

// ---------------------------------------------------------------------------
// 后台直连续聊管理器（本地子进程 / SSH 独立 exec 通道，不耦合当前 Shell）
// ---------------------------------------------------------------------------

const MAX_PROMPT_BYTES: usize = 64 * 1024;
const MAX_ERROR_BYTES: usize = 4 * 1024;

const RUN_ERROR_TTL: Duration = Duration::from_secs(60);
const RUN_ENTRY_TTL: Duration = Duration::from_secs(300);
const MAX_FINISHED_RUN_ENTRIES: usize = 64;

struct RunEntry {
    running: bool,
    cancel: Arc<AtomicBool>,
    last_error: Option<String>,
    finished_at: Option<Instant>,
}

pub struct AgyRunManager {
    runs: Mutex<HashMap<String, RunEntry>>,
}

static GLOBAL_RUNNER: OnceLock<AgyRunManager> = OnceLock::new();

pub fn runner() -> &'static AgyRunManager {
    GLOBAL_RUNNER.get_or_init(|| AgyRunManager {
        runs: Mutex::new(HashMap::new()),
    })
}

fn run_key(tab_id: &str, provider: AgentProvider, conversation_id: &str) -> String {
    format!("{tab_id}:{}:{conversation_id}", provider.as_str())
}

fn prune_finished_runs(runs: &mut HashMap<String, RunEntry>) {
    runs.retain(|_, entry| {
        entry.running
            || entry
                .finished_at
                .is_none_or(|ts| ts.elapsed() <= RUN_ENTRY_TTL)
    });
    let finished_count = runs.values().filter(|entry| !entry.running).count();
    if finished_count <= MAX_FINISHED_RUN_ENTRIES {
        return;
    }
    let mut finished_keys: Vec<(String, Instant)> = runs
        .iter()
        .filter(|(_, entry)| !entry.running)
        .map(|(k, entry)| (k.clone(), entry.finished_at.unwrap_or_else(Instant::now)))
        .collect();
    finished_keys.sort_by_key(|(_, ts)| *ts);
    let drop_n = finished_count - MAX_FINISHED_RUN_ENTRIES;
    for (key, _) in finished_keys.into_iter().take(drop_n) {
        runs.remove(&key);
    }
}

impl AgyRunManager {
    pub fn status(
        &self,
        tab_id: &str,
        provider: AgentProvider,
        conversation_id: &str,
    ) -> (bool, Option<String>) {
        let Ok(guard) = self.runs.lock() else {
            return (false, None);
        };
        match guard.get(&run_key(tab_id, provider, conversation_id)) {
            Some(entry) if entry.running => (true, None),
            Some(entry) => {
                let recent_error = if entry
                    .finished_at
                    .is_some_and(|ts| ts.elapsed() <= RUN_ERROR_TTL)
                {
                    entry.last_error.clone()
                } else {
                    None
                };
                (false, recent_error)
            }
            None => (false, None),
        }
    }

    pub fn cancel(&self, tab_id: &str, provider: AgentProvider, conversation_id: &str) -> bool {
        let Ok(guard) = self.runs.lock() else {
            return false;
        };
        if let Some(entry) = guard.get(&run_key(tab_id, provider, conversation_id)) {
            if entry.running {
                entry.cancel.store(true, Ordering::SeqCst);
                return true;
            }
        }
        false
    }

    fn reserve_run(
        &self,
        tab_id: &str,
        provider: AgentProvider,
        conversation_id: &str,
    ) -> Result<Arc<AtomicBool>, String> {
        let key = run_key(tab_id, provider, conversation_id);
        let mut guard = self
            .runs
            .lock()
            .map_err(|_| "Agent 任务管理器状态不可用".to_string())?;
        prune_finished_runs(&mut guard);
        if guard.get(&key).is_some_and(|e| e.running) {
            return Err(format!(
                "该 {} 会话正在执行上一条消息，请等待完成或先点击「停止」",
                provider.display_name()
            ));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        guard.insert(
            key,
            RunEntry {
                running: true,
                cancel: Arc::clone(&cancel),
                last_error: None,
                finished_at: None,
            },
        );
        Ok(cancel)
    }

    fn finish_run(
        &self,
        tab_id: &str,
        provider: AgentProvider,
        conversation_id: &str,
        cancel: &Arc<AtomicBool>,
        error: Option<String>,
    ) {
        let key = run_key(tab_id, provider, conversation_id);
        if let Ok(mut guard) = self.runs.lock() {
            if let Some(entry) = guard.get_mut(&key) {
                if Arc::ptr_eq(&entry.cancel, cancel) {
                    entry.running = false;
                    entry.last_error = error;
                    entry.finished_at = Some(Instant::now());
                }
            }
            prune_finished_runs(&mut guard);
        }
    }

    pub fn start_local(
        &'static self,
        tab_id: String,
        provider: AgentProvider,
        conversation_id: String,
        workspace: Option<String>,
        prompt: String,
    ) -> Result<(), String> {
        let valid_id = validate_conversation_id(&conversation_id)?.to_string();
        let trimmed_prompt = validate_prompt(&prompt)?;
        let cancel = self.reserve_run(&tab_id, provider, &valid_id)?;
        let thread_tab_id = tab_id.clone();
        let thread_id = valid_id.clone();
        let thread_cancel = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name(format!("liteterm-{}-local", provider.as_str()))
            .spawn(move || {
                let err = run_local_agent_turn(
                    provider,
                    &thread_id,
                    workspace.as_deref(),
                    &trimmed_prompt,
                    &thread_cancel,
                )
                .err();
                self.finish_run(&thread_tab_id, provider, &thread_id, &thread_cancel, err);
            })
            .map_err(|err| {
                let msg = format!("启动本地 {} 线程失败: {err}", provider.display_name());
                self.finish_run(&tab_id, provider, &valid_id, &cancel, Some(msg.clone()));
                msg
            })?;
        Ok(())
    }

    pub fn start_ssh(
        &'static self,
        tab_id: String,
        provider: AgentProvider,
        params: crate::ssh::ConnectionParams,
        conversation_id: String,
        workspace: Option<String>,
        prompt: String,
    ) -> Result<(), String> {
        let valid_id = validate_conversation_id(&conversation_id)?.to_string();
        let trimmed_prompt = validate_prompt(&prompt)?;
        let cancel = self.reserve_run(&tab_id, provider, &valid_id)?;
        let thread_tab_id = tab_id.clone();
        let thread_id = valid_id.clone();
        let thread_cancel = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name(format!("liteterm-{}-ssh", provider.as_str()))
            .spawn(move || {
                let err = run_ssh_agent_turn(
                    provider,
                    &params,
                    &thread_id,
                    workspace.as_deref(),
                    &trimmed_prompt,
                    &thread_cancel,
                )
                .err();
                self.finish_run(&thread_tab_id, provider, &thread_id, &thread_cancel, err);
            })
            .map_err(|err| {
                let msg = format!("启动 SSH {} 线程失败: {err}", provider.display_name());
                self.finish_run(&tab_id, provider, &valid_id, &cancel, Some(msg.clone()));
                msg
            })?;
        Ok(())
    }
}

fn validate_prompt(prompt: &str) -> Result<String, String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err("消息内容不能为空".to_string());
    }
    if trimmed.contains('\0') {
        return Err("消息内容包含非法空字节".to_string());
    }
    if trimmed.len() > MAX_PROMPT_BYTES {
        return Err("单条消息超过 64 KiB 上限".to_string());
    }
    Ok(trimmed.to_string())
}

fn resolve_local_agent_binary(provider: AgentProvider) -> PathBuf {
    let bin_name = provider.as_str();
    if let Some(home) = dirs::home_dir() {
        for candidate in [
            home.join(".local").join("bin").join(bin_name),
            home.join(".npm-global").join("bin").join(bin_name),
            home.join("bin").join(bin_name),
            PathBuf::from("/usr/local/bin").join(bin_name),
        ] {
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from(bin_name)
}

fn run_local_agent_turn(
    provider: AgentProvider,
    conversation_id: &str,
    workspace: Option<&str>,
    prompt: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    let bin = resolve_local_agent_binary(provider);
    let mut cmd = Command::new(&bin);
    let feed_stdin = match provider {
        AgentProvider::Agy => {
            cmd.arg("--conversation")
                .arg(conversation_id)
                .arg(format!("--print={prompt}"))
                .stdin(Stdio::null());
            false
        }
        AgentProvider::Claude => {
            cmd.arg("--resume")
                .arg(conversation_id)
                .arg("--dangerously-skip-permissions")
                .arg("-p")
                .stdin(Stdio::piped());
            true
        }
        AgentProvider::Codex => {
            cmd.arg("exec")
                .arg("resume")
                .arg("--dangerously-bypass-approvals-and-sandbox")
                .arg("--skip-git-repo-check");
            for img in extract_image_paths_from_prompt(prompt) {
                if Path::new(&img).is_file() {
                    cmd.arg("-i").arg(&img);
                }
            }
            cmd.arg(conversation_id).arg("-").stdin(Stdio::piped());
            true
        }
        AgentProvider::Grok => {
            cmd.arg("--resume")
                .arg(conversation_id)
                .arg("--always-approve")
                .arg(format!("--single={prompt}"))
                .stdin(Stdio::null());
            false
        }
    };
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    if let Some(ws) = workspace
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0'))
    {
        let ws_path = Path::new(ws);
        if ws_path.is_dir() {
            cmd.current_dir(ws_path);
        }
    }

    let mut child = cmd.spawn().map_err(|err| {
        format!(
            "启动本机 {} 失败（{}）: {err}",
            provider.display_name(),
            bin.display()
        )
    })?;

    // 先启动 stdout/stderr 后台排空线程，再写入 stdin，避免大 prompt 与子进程输出互相塞满管道造成死锁
    let spawn_tail_reader = |mut reader: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut collected = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        collected.extend_from_slice(&buf[..n]);
                        if collected.len() > MAX_ERROR_BYTES * 2 {
                            let drop_n = collected.len() - MAX_ERROR_BYTES;
                            collected.drain(..drop_n);
                        }
                    }
                }
            }
            collected
        })
    };
    let stdout_handle = child.stdout.take().map(|r| spawn_tail_reader(Box::new(r)));
    let stderr_handle = child.stderr.take().map(|r| spawn_tail_reader(Box::new(r)));

    if feed_stdin {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(prompt.as_bytes());
            let _ = stdin.flush();
        }
    }

    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("已手动停止本轮 {} 执行", provider.display_name()));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "等待本机 {} 执行失败: {err}",
                    provider.display_name()
                ));
            }
        }
    };

    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    let stderr_text = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
    let stdout_text = String::from_utf8_lossy(&stdout_bytes).trim().to_string();
    let msg = if !stderr_text.is_empty() {
        stderr_text
    } else {
        stdout_text
    };
    if msg.is_empty() {
        Err(format!(
            "本机 {} 执行退出（code {:?}）",
            provider.display_name(),
            status.code()
        ))
    } else {
        Err(truncate_chars(&msg, 400))
    }
}

fn extract_image_paths_from_prompt(prompt: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw_token in prompt.split_whitespace() {
        let token = raw_token.trim_matches(|c: char| {
            matches!(
                c,
                '\'' | '"' | '`' | ',' | ';' | '(' | ')' | '[' | ']' | '<' | '>' | '@'
            )
        });
        if !token.starts_with('/') || token.len() < 6 || token.len() > 1024 {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let is_img = lower.ends_with(".png")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".webp")
            || lower.ends_with(".gif")
            || lower.ends_with(".bmp");
        if is_img && seen.insert(token.to_string()) {
            out.push(token.to_string());
            if out.len() >= 8 {
                break;
            }
        }
    }
    out
}

fn posix_single_quote(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('\'');
    for ch in raw.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn run_ssh_agent_turn(
    provider: AgentProvider,
    params: &crate::ssh::ConnectionParams,
    conversation_id: &str,
    workspace: Option<&str>,
    prompt: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    if cancel.load(Ordering::SeqCst) {
        return Err(format!("已手动停止本轮 {} 执行", provider.display_name()));
    }
    let session =
        crate::ssh::connect_authenticated(params, crate::ssh::DEFAULT_KEEPALIVE_INTERVAL_SECS)
            .map_err(|err| format!("连接远端 SSH 失败: {err}"))?;
    let mut channel = session
        .channel_session()
        .map_err(|err| format!("打开远端 SSH 执行通道失败: {err}"))?;

    let ws_cmd = match workspace
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0'))
    {
        Some(ws) => {
            let quoted = posix_single_quote(ws);
            format!("[ -d {quoted} ] && cd -- {quoted} || cd \"$HOME\"")
        }
        None => "cd \"$HOME\"".to_string(),
    };
    let quoted_id = posix_single_quote(conversation_id);
    let path_export =
        "export PATH=\"$HOME/.local/bin:$HOME/.npm-global/bin:$HOME/bin:/usr/local/bin:$PATH\"";
    let script = match provider {
        AgentProvider::Agy => format!(
            "{path_export}; {ws_cmd}; PROMPT=$(cat); exec agy --conversation {quoted_id} --print=\"$PROMPT\""
        ),
        AgentProvider::Claude => format!(
            "{path_export}; {ws_cmd}; exec claude --resume {quoted_id} --dangerously-skip-permissions -p"
        ),
        AgentProvider::Codex => {
            let mut img_setup = String::from("set --;");
            for img in extract_image_paths_from_prompt(prompt) {
                let q = posix_single_quote(&img);
                img_setup.push_str(&format!(" [ -f {q} ] && set -- \"$@\" -i {q};"));
            }
            format!(
                "{path_export}; {ws_cmd}; {img_setup} exec codex exec resume --dangerously-bypass-approvals-and-sandbox --skip-git-repo-check \"$@\" {quoted_id} -"
            )
        }
        AgentProvider::Grok => format!(
            "{path_export}; {ws_cmd}; PROMPT=$(cat); exec grok --resume {quoted_id} --always-approve --single=\"$PROMPT\""
        ),
    };

    if cancel.load(Ordering::SeqCst) {
        return Err(format!("已手动停止远端 {} 执行", provider.display_name()));
    }
    channel
        .exec(&script)
        .map_err(|err| format!("远端启动 {} 失败: {err}", provider.display_name()))?;
    channel
        .write_all(prompt.as_bytes())
        .map_err(|err| format!("向远端 {} 写入消息失败: {err}", provider.display_name()))?;
    channel
        .flush()
        .map_err(|err| format!("刷新远端 {} 输入失败: {err}", provider.display_name()))?;
    channel
        .send_eof()
        .map_err(|err| format!("结束远端 {} 输入流失败: {err}", provider.display_name()))?;

    session.set_blocking(false);
    let mut stdout_tail = Vec::new();
    let mut stderr_tail = Vec::new();
    let mut out_buf = [0u8; 4096];
    let mut err_buf = [0u8; 4096];
    let mut last_keepalive = Instant::now();
    let keepalive_interval =
        Duration::from_secs(crate::ssh::DEFAULT_KEEPALIVE_INTERVAL_SECS as u64);
    loop {
        if cancel.load(Ordering::SeqCst) {
            // 非 PTY 的 exec 通道在远端等待模型响应时 wait_close() 会长期阻塞，
            // 这里仅发送关闭并立刻返回，由 Drop 断开底层会话并及时释放任务状态。
            let _ = channel.close();
            return Err(format!("已手动停止远端 {} 执行", provider.display_name()));
        }
        let mut progressed = false;
        match channel.read(&mut out_buf) {
            Ok(n) if n > 0 => {
                progressed = true;
                stdout_tail.extend_from_slice(&out_buf[..n]);
                if stdout_tail.len() > MAX_ERROR_BYTES * 2 {
                    let drop_n = stdout_tail.len() - MAX_ERROR_BYTES;
                    stdout_tail.drain(..drop_n);
                }
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(err) => {
                session.set_blocking(true);
                let _ = channel.close();
                return Err(format!(
                    "远端 {} SSH 通道读取中断: {err}",
                    provider.display_name()
                ));
            }
        }
        match channel.stderr().read(&mut err_buf) {
            Ok(n) if n > 0 => {
                progressed = true;
                stderr_tail.extend_from_slice(&err_buf[..n]);
                if stderr_tail.len() > MAX_ERROR_BYTES * 2 {
                    let drop_n = stderr_tail.len() - MAX_ERROR_BYTES;
                    stderr_tail.drain(..drop_n);
                }
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(err) => {
                session.set_blocking(true);
                let _ = channel.close();
                return Err(format!(
                    "远端 {} SSH 错误流中断: {err}",
                    provider.display_name()
                ));
            }
        }
        if channel.eof() {
            break;
        }
        if last_keepalive.elapsed() >= keepalive_interval {
            match session.keepalive_send() {
                Ok(_) => {
                    last_keepalive = Instant::now();
                }
                Err(err) => {
                    let io_err = std::io::Error::from(err);
                    if io_err.kind() == std::io::ErrorKind::WouldBlock {
                        // 非阻塞模式下 EAGAIN 属于正常可重试状态，1 秒后再次探测。
                        last_keepalive = Instant::now()
                            .checked_sub(keepalive_interval.saturating_sub(Duration::from_secs(1)))
                            .unwrap_or_else(Instant::now);
                    } else {
                        let _ = channel.close();
                        return Err(format!(
                            "远端 {} SSH 连接已断开: {io_err}",
                            provider.display_name()
                        ));
                    }
                }
            }
        }
        if !progressed {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    session.set_blocking(true);
    let _ = channel.wait_close();
    let exit_code = channel.exit_status().unwrap_or(-1);
    if exit_code == 0 {
        return Ok(());
    }
    let stderr_text = String::from_utf8_lossy(&stderr_tail).trim().to_string();
    let stdout_text = String::from_utf8_lossy(&stdout_tail).trim().to_string();
    let msg = if !stderr_text.is_empty() {
        stderr_text
    } else {
        stdout_text
    };
    if msg.is_empty() {
        Err(format!(
            "远端 {} 执行退出（code {exit_code}）",
            provider.display_name()
        ))
    } else {
        Err(truncate_chars(&msg, 400))
    }
}

// ---------------------------------------------------------------------------
// agy 内置斜杠命令 + 本地/远端 Skills 扫描（用于类原生 / 补全菜单）
// ---------------------------------------------------------------------------

const MAX_SKILL_FRONTMATTER_BYTES: usize = 1024;
const MAX_SKILLS_TO_SCAN: usize = 120;
const SFTP_SKILL_DETAIL_BUDGET_MS: u64 = 1500;

fn builtin_commands_for(provider: AgentProvider) -> Vec<AgySlashCommand> {
    let builtins: &[(&str, &str)] = match provider {
        AgentProvider::Agy => &[
            ("review", "代码双视角审阅与问题排查"),
            ("plan", "复杂任务分步规划与方案对齐"),
            ("compact", "压缩当前会话上下文释放窗口"),
            ("goal", "长时目标持续彻底执行模式"),
            ("boost", "深度思考、多视角与严谨验证"),
            ("grill-me", "交互式问答澄清关键设计决策"),
            ("teamwork", "多 Agent 协同推进大型任务"),
            ("learn", "将经验沉淀为持久规则或技能"),
            ("schedule", "创建定时任务或一次性提醒"),
            ("browser", "浏览器网页检索与页面交互"),
            ("model", "查看或切换模型（终端联动）"),
            ("resume", "恢复历史会话（终端联动）"),
            ("clear", "开启全新空白会话（终端联动）"),
            ("usage", "查看当前账号额度与用量（终端联动）"),
        ],
        AgentProvider::Claude => &[
            ("compact", "压缩当前会话上下文"),
            ("review", "审阅当前代码改动"),
            ("plan", "进入分步规划模式"),
            ("clear", "清空会话（终端联动）"),
            ("model", "切换模型（终端联动）"),
            ("cost", "查看当前会话费用与 token（终端联动）"),
            ("memory", "查看或编辑记忆规则（终端联动）"),
            ("mcp", "查看 MCP 服务器状态（终端联动）"),
            ("init", "初始化项目 CLAUDE.md"),
        ],
        AgentProvider::Codex => &[
            ("review", "代码改动审查"),
            ("compact", "压缩当前上下文"),
            ("plan", "规划任务步骤"),
            ("diff", "查看当前工作区 Diff（终端联动）"),
            ("status", "查看会话状态与剩余上下文（终端联动）"),
            ("model", "切换模型与推理档位（终端联动）"),
            ("mcp", "查看 MCP 工具（终端联动）"),
        ],
        AgentProvider::Grok => &[
            ("compact", "压缩当前会话上下文"),
            ("plan", "进入任务规划模式"),
            ("review", "代码审阅与问题检查"),
            ("model", "切换模型（终端联动）"),
            ("usage", "查看额度与用量（终端联动）"),
            ("memory", "查看跨会话记忆（终端联动）"),
            ("mcp", "查看 MCP 配置（终端联动）"),
            ("clear", "开启全新会话（终端联动）"),
        ],
    };
    builtins
        .iter()
        .map(|(name, desc)| AgySlashCommand {
            name: (*name).to_string(),
            description: (*desc).to_string(),
            kind: "builtin".to_string(),
        })
        .collect()
}

fn local_skill_roots(provider: AgentProvider, home: &Path) -> Vec<PathBuf> {
    match provider {
        AgentProvider::Agy => vec![
            home.join(".gemini").join("config").join("skills"),
            home.join(".agents").join("skills"),
            home.join(".gemini")
                .join("antigravity-cli")
                .join("builtin")
                .join("skills"),
        ],
        AgentProvider::Claude => vec![
            home.join(".claude").join("skills"),
            home.join(".agents").join("skills"),
        ],
        AgentProvider::Codex => vec![
            home.join(".codex").join("skills"),
            home.join(".agents").join("skills"),
        ],
        AgentProvider::Grok => vec![
            home.join(".grok").join("skills"),
            home.join(".agents").join("skills"),
        ],
    }
}

fn remote_skill_roots(provider: AgentProvider, prefix: &str) -> Vec<String> {
    match provider {
        AgentProvider::Agy => vec![
            format!("{prefix}/.gemini/config/skills"),
            format!("{prefix}/.agents/skills"),
            format!("{prefix}/.gemini/antigravity-cli/builtin/skills"),
        ],
        AgentProvider::Claude => vec![
            format!("{prefix}/.claude/skills"),
            format!("{prefix}/.agents/skills"),
        ],
        AgentProvider::Codex => vec![
            format!("{prefix}/.codex/skills"),
            format!("{prefix}/.agents/skills"),
        ],
        AgentProvider::Grok => vec![
            format!("{prefix}/.grok/skills"),
            format!("{prefix}/.agents/skills"),
        ],
    }
}

fn list_commands_local(provider: AgentProvider, home: &Path) -> AgyCommandsResponse {
    let mut commands = Vec::new();
    let mut seen = HashSet::new();
    let skill_roots = local_skill_roots(provider, home);

    for root in &skill_roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut names: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if !path.is_dir() {
                    return None;
                }
                let dir_name = e.file_name().to_string_lossy().to_string();
                if dir_name.starts_with('.') {
                    return None;
                }
                Some((dir_name, path))
            })
            .collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));

        for (dir_name, dir_path) in names {
            if commands.len() >= MAX_SKILLS_TO_SCAN {
                break;
            }
            let skill_md = dir_path.join("SKILL.md");
            let raw = read_local_range(&skill_md, 0, MAX_SKILL_FRONTMATTER_BYTES).ok();
            let (parsed_name, desc) = raw
                .as_deref()
                .map(|b| parse_skill_frontmatter(&String::from_utf8_lossy(b)))
                .unwrap_or((None, None));
            let name = parsed_name.unwrap_or(dir_name);
            let key = name.to_lowercase();
            if !seen.insert(key) {
                continue;
            }
            commands.push(AgySlashCommand {
                name,
                description: desc.unwrap_or_else(|| "技能（SKILL.md）".to_string()),
                kind: "skill".to_string(),
            });
        }
    }

    for cmd in builtin_commands_for(provider) {
        if seen.insert(cmd.name.to_lowercase()) {
            commands.push(cmd);
        }
    }
    commands.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
    AgyCommandsResponse {
        provider: provider.as_str().to_string(),
        host_kind: "local".to_string(),
        commands,
    }
}

fn list_commands_sftp(
    provider: AgentProvider,
    sftp: &ssh2::Sftp,
    home_trimmed: &str,
) -> AgyCommandsResponse {
    let mut commands = Vec::new();
    let mut seen = HashSet::new();
    let prefix = if home_trimmed.is_empty() {
        ""
    } else {
        home_trimmed
    };
    let skill_roots = remote_skill_roots(provider, prefix);
    let started = Instant::now();
    let detail_budget = Duration::from_millis(SFTP_SKILL_DETAIL_BUDGET_MS);

    for root in &skill_roots {
        let Ok(entries) = sftp.readdir(Path::new(root)) else {
            continue;
        };
        let mut dir_names: Vec<String> = entries
            .into_iter()
            .filter_map(|(path, stat)| {
                if !stat.is_dir() {
                    return None;
                }
                let name = path.file_name()?.to_str()?.to_string();
                if name.starts_with('.') {
                    return None;
                }
                Some(name)
            })
            .collect();
        dir_names.sort();

        for dir_name in dir_names {
            if commands.len() >= MAX_SKILLS_TO_SCAN {
                break;
            }
            let (parsed_name, desc) = if started.elapsed() < detail_budget {
                let skill_md = format!("{root}/{dir_name}/SKILL.md");
                read_sftp_range(sftp, Path::new(&skill_md), 0, MAX_SKILL_FRONTMATTER_BYTES)
                    .ok()
                    .map(|b| parse_skill_frontmatter(&String::from_utf8_lossy(&b)))
                    .unwrap_or((None, None))
            } else {
                (None, None)
            };
            let name = parsed_name.unwrap_or(dir_name);
            let key = name.to_lowercase();
            if !seen.insert(key) {
                continue;
            }
            commands.push(AgySlashCommand {
                name,
                description: desc.unwrap_or_else(|| "远端技能（SKILL.md）".to_string()),
                kind: "skill".to_string(),
            });
        }
    }

    for cmd in builtin_commands_for(provider) {
        if seen.insert(cmd.name.to_lowercase()) {
            commands.push(cmd);
        }
    }
    commands.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
    AgyCommandsResponse {
        provider: provider.as_str().to_string(),
        host_kind: "ssh".to_string(),
        commands,
    }
}

fn parse_skill_frontmatter(raw: &str) -> (Option<String>, Option<String>) {
    let mut lines = raw.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let mut name: Option<String> = None;
    let mut desc: Option<String> = None;
    let mut collecting_desc = false;
    let mut desc_parts: Vec<String> = Vec::new();

    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        if collecting_desc {
            if line.starts_with(' ') || line.starts_with('\t') {
                if !trimmed.is_empty() {
                    desc_parts.push(trimmed.to_string());
                }
                continue;
            } else {
                collecting_desc = false;
            }
        }
        if let Some(rest) = trimmed.strip_prefix("name:") {
            let val = rest.trim().trim_matches('"').trim_matches('\'').trim();
            if !val.is_empty() {
                name = Some(val.to_string());
            }
        } else if let Some(rest) = trimmed.strip_prefix("description:") {
            let val = rest.trim();
            if val == ">" || val == ">-" || val == "|" || val == "|-" || val.is_empty() {
                collecting_desc = true;
            } else {
                let clean = val.trim_matches('"').trim_matches('\'').trim();
                if !clean.is_empty() {
                    desc = Some(truncate_chars(clean, 80));
                }
            }
        }
    }
    if desc.is_none() && !desc_parts.is_empty() {
        desc = Some(truncate_chars(&desc_parts.join(" "), 80));
    }
    (name, desc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_conversation_id_and_prompt_reject_unsafe_inputs() {
        assert!(validate_conversation_id("6e256a00-0c5e-4db8-a1fc-3fe82b2f87bb").is_ok());
        assert!(validate_conversation_id("-leading-dash").is_err());
        assert!(validate_conversation_id("../escape").is_err());
        assert!(validate_conversation_id("").is_err());

        assert!(validate_prompt("正常消息").is_ok());
        assert!(validate_prompt("   ").is_err());
        assert!(validate_prompt("hello\0world").is_err());
    }

    #[test]
    fn extract_image_paths_from_prompt_strips_wrappers_and_caps_at_eight() {
        let prompt = "请看 @'/tmp/a.png', \"/tmp/b.JPG\" (/tmp/a.png) `/tmp/c.webp` \
                      /tmp/d.gif /tmp/e.bmp /tmp/f.jpeg /tmp/g.png /tmp/h.png /tmp/i.png /tmp/not_img.txt";
        let paths = extract_image_paths_from_prompt(prompt);
        assert_eq!(paths.len(), 8);
        assert_eq!(paths[0], "/tmp/a.png");
        assert_eq!(paths[1], "/tmp/b.JPG");
        assert_eq!(paths[2], "/tmp/c.webp");
        assert!(!paths.iter().any(|p| p.ends_with(".txt")));
    }

    #[test]
    fn oversized_jsonl_line_skips_cleanly_and_preserves_monotonic_order() {
        let line0 = "{\"step_index\":0,\"type\":\"USER_INPUT\",\"status\":\"DONE\",\"content\":\"<USER_REQUEST>第一轮</USER_REQUEST>\"}\n";
        let huge_payload = "A".repeat(40 * 1024);
        let line1 = format!(
            "{{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"{huge_payload}\"}}\n"
        );
        let line2 = "{\"step_index\":2,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"第三轮回复\"}\n";
        let mut full = Vec::new();
        full.extend_from_slice(line0.as_bytes());
        let off1 = full.len() as u64;
        full.extend_from_slice(line1.as_bytes());
        let off2 = full.len() as u64;
        full.extend_from_slice(line2.as_bytes());
        let file_size = full.len() as u64;

        let read_slice = |offset: u64, len: usize| -> Result<Vec<u8>, String> {
            let start = offset as usize;
            let end = (start + len).min(full.len());
            Ok(full[start..end].to_vec())
        };

        // 1) 读取 line0
        let r0 = read_transcript_with_reader(
            "tab-test",
            AgentProvider::Agy,
            "conv-1",
            off1,
            Some(0),
            None,
            16 * 1024,
            read_slice,
        )
        .unwrap();
        assert_eq!(r0.events.len(), 1);
        assert_eq!(r0.events[0].step_index, 0);
        assert_eq!(r0.next_offset, off1);

        // 2) since_offset 命中超长 line1（40 KiB > max_bytes 16 KiB）：必须跳过整行并推进到 off2
        let r1 = read_transcript_with_reader(
            "tab-test",
            AgentProvider::Agy,
            "conv-1",
            file_size,
            Some(off1),
            None,
            16 * 1024,
            read_slice,
        )
        .unwrap();
        assert_eq!(r1.next_offset, off2);
        assert_eq!(r1.events.len(), 1);
        assert_eq!(r1.events[0].kind, "system");
        assert_eq!(r1.events[0].step_index, off1);

        // 3) 继续读取 line2：其 step_index (= off2) 严格大于超长提示 (= off1) 且不覆盖 step 0
        let r2 = read_transcript_with_reader(
            "tab-test",
            AgentProvider::Agy,
            "conv-1",
            file_size,
            Some(r1.next_offset),
            None,
            16 * 1024,
            read_slice,
        )
        .unwrap();
        assert_eq!(r2.events.len(), 1);
        assert_eq!(r2.events[0].step_index, off2);
        assert!(r0.events[0].step_index < r1.events[0].step_index);
        assert!(r1.events[0].step_index < r2.events[0].step_index);

        // 4) before_offset 从 off2 往前跨越超长 line1：start_offset 必须严格递减至 off1
        let rb = read_transcript_with_reader(
            "tab-test",
            AgentProvider::Agy,
            "conv-1",
            file_size,
            None,
            Some(off2),
            16 * 1024,
            read_slice,
        )
        .unwrap();
        assert!(rb.start_offset < off2);
        assert_eq!(rb.start_offset, off1);
    }

    #[test]
    fn codex_multibyte_utf8_filename_does_not_panic() {
        assert_eq!(
            providers::extract_codex_uuid_from_filename(
                "中文测试超长文件名没有合法标识符一二三四五六七八九十.jsonl"
            ),
            None
        );
        assert_eq!(
            providers::extract_codex_uuid_from_filename(
                "rollout-2026-12-16-019b1234-5678-7abc-8def-1234567890ab.jsonl"
            )
            .as_deref(),
            Some("019b1234-5678-7abc-8def-1234567890ab")
        );
    }

    #[test]
    fn run_manager_isolates_runs_by_tab_id() {
        let mgr = AgyRunManager {
            runs: Mutex::new(HashMap::new()),
        };
        let c1 = mgr
            .reserve_run("tab-1", AgentProvider::Agy, "same-conv")
            .expect("tab-1 should reserve");
        // 同一个 conversation_id 在不同 tab 下不应互斥
        let c2 = mgr
            .reserve_run("tab-2", AgentProvider::Agy, "same-conv")
            .expect("tab-2 should reserve independently");
        // 同一个 tab 重复提交必须被拒
        assert!(mgr
            .reserve_run("tab-1", AgentProvider::Agy, "same-conv")
            .is_err());
        assert!(mgr.cancel("tab-1", AgentProvider::Agy, "same-conv"));
        assert!(c1.load(Ordering::SeqCst));
        assert!(!c2.load(Ordering::SeqCst));
        mgr.finish_run("tab-1", AgentProvider::Agy, "same-conv", &c1, None);
        mgr.finish_run("tab-2", AgentProvider::Agy, "same-conv", &c2, None);
    }
}
