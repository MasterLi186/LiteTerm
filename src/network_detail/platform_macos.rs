use std::collections::BTreeMap;
use std::process::Command;

use super::{NetworkDetailSnapshot, ProcessTraffic};

/// macOS 本机采集：连接列表暂不提供，进程流量使用系统自带的 `nettop`。
/// `nettop -P` 输出的是"进程启动以来的累计收发字节"，上层用两次采样差
/// 计算速率；普通用户权限即可运行。
pub(crate) fn collect_local() -> Result<NetworkDetailSnapshot, String> {
    let (process_traffic, process_traffic_error) = match collect_process_traffic() {
        Ok(traffic) => (traffic, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    Ok(NetworkDetailSnapshot {
        interface_addresses: BTreeMap::new(),
        connections: Vec::new(),
        process_traffic,
        process_traffic_error,
        connections_supported: false,
    })
}

fn collect_process_traffic() -> Result<Vec<ProcessTraffic>, String> {
    let output = Command::new("/usr/bin/nettop")
        .args(["-P", "-x", "-L", "1", "-J", "bytes_in,bytes_out"])
        .output()
        .map_err(|error| format!("启动 nettop 失败: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("nettop 采集失败（退出状态：{}）", output.status)
        } else {
            format!("nettop 采集失败：{detail}")
        });
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_nettop(&text))
}

/// 解析 `nettop -P -x -L 1 -J bytes_in,bytes_out` 的 CSV 输出：
/// 每行最后两个数字是累计接收/发送字节，之前的字段是 `进程名.PID`
/// （进程名可能带点，按最后一个 `.数字` 拆分；可能带空格或时间列）。
fn parse_nettop(text: &str) -> Vec<ProcessTraffic> {
    let mut totals: BTreeMap<(u32, String), (u64, u64)> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let fields = line.split(',').map(str::trim).collect::<Vec<_>>();
        if fields.len() < 3 {
            continue;
        }
        let (Some(bytes_in), Some(bytes_out)) = (
            fields[fields.len() - 2].parse::<u64>().ok(),
            fields[fields.len() - 1].parse::<u64>().ok(),
        ) else {
            continue;
        };
        let Some(name_pid) = fields[..fields.len() - 2]
            .iter()
            .rev()
            .find(|field| !field.is_empty())
            .copied()
        else {
            continue;
        };
        let Some((process, pid)) = split_name_pid(name_pid) else {
            continue;
        };
        let entry = totals.entry((pid, process)).or_default();
        entry.0 = entry.0.saturating_add(bytes_out);
        entry.1 = entry.1.saturating_add(bytes_in);
    }
    totals
        .into_iter()
        .filter(|(_, (sent, received))| *sent > 0 || *received > 0)
        .map(
            |((pid, process), (bytes_sent, bytes_received))| ProcessTraffic {
                pid,
                process,
                bytes_sent,
                bytes_received,
            },
        )
        .collect()
}

fn split_name_pid(value: &str) -> Option<(String, u32)> {
    let (name, pid) = value.rsplit_once('.')?;
    if name.is_empty() || pid.is_empty() || !pid.chars().all(|character| character.is_ascii_digit())
    {
        return None;
    }
    Some((name.to_string(), pid.parse().ok()?))
}
