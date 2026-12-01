use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::Read;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::monitor::{MonitorKey, NetIfaceInfo};

pub(crate) const MAX_NETWORK_DETAIL_BYTES: usize = 512 * 1024;
pub(crate) const NETWORK_DETAIL_COMMAND: &str = "LC_ALL=C; export LC_ALL; printf '%s\\n' '===IP==='; ip -4 -o addr show 2>/dev/null | awk '{print $2, $4}'; printf '%s\\n' '===SS==='; ss -Htnp4i 2>/dev/null";

/// 进程流量表格的自动采样间隔。
const AUTO_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

mod ui;
pub use ui::render;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetConnection {
    pub state: String,
    pub local_address: String,
    pub remote_address: String,
    pub pid: Option<u32>,
    pub process: String,
}

/// 单个进程的累计收发字节数（采样时刻的快照）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessTraffic {
    pub pid: u32,
    pub process: String,
    pub bytes_sent: u64,
    pub bytes_received: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkDetailSnapshot {
    pub interface_addresses: BTreeMap<String, Vec<String>>,
    pub connections: Vec<NetConnection>,
    /// 采样到的进程累计流量；为空时看 `process_traffic_error`。
    pub process_traffic: Vec<ProcessTraffic>,
    /// 进程流量不可用时的提示（如 Windows 未提权）。
    pub process_traffic_error: Option<String>,
    /// 当前平台是否支持连接列表（macOS 暂只提供进程流量）。
    pub connections_supported: bool,
}

impl NetworkDetailSnapshot {
    pub fn interfaces(&self) -> impl Iterator<Item = &str> {
        self.interface_addresses.keys().map(String::as_str)
    }

    pub fn primary_address(&self, interface: &str) -> Option<&str> {
        self.interface_addresses
            .get(interface)
            .and_then(|addresses| addresses.first())
            .map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkSortKey {
    State,
    LocalAddress,
    RemoteAddress,
    Pid,
    Process,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    fn toggle(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}

/// 进程流量表的排序字段。默认按总速率（上行+下行）从高到低，
/// 便于直接看到当前最吃带宽的进程。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrafficSortKey {
    Process,
    Pid,
    TxRate,
    RxRate,
    TotalRate,
}

impl TrafficSortKey {
    fn default_direction(self) -> SortDirection {
        match self {
            Self::Process | Self::Pid => SortDirection::Ascending,
            Self::TxRate | Self::RxRate | Self::TotalRate => SortDirection::Descending,
        }
    }
}

/// 由相邻两次累计快照计算出的进程速率。
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessTrafficRate {
    pub pid: u32,
    pub process: String,
    pub tx_rate: f64,
    pub rx_rate: f64,
    pub tx_total: u64,
    pub rx_total: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetworkDetailAction {
    Refresh { request_id: u64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkInterfaceRate {
    pub rx_rate: u64,
    pub tx_rate: u64,
}

pub struct NetworkDetailState {
    target: MonitorKey,
    selected_interface: Option<String>,
    interface_rates: BTreeMap<String, NetworkInterfaceRate>,
    sort_key: NetworkSortKey,
    sort_direction: SortDirection,
    traffic_sort_key: TrafficSortKey,
    traffic_sort_direction: SortDirection,
    process_traffic: Vec<ProcessTrafficRate>,
    previous_traffic: Vec<ProcessTraffic>,
    previous_traffic_at: Option<Instant>,
    last_request_at: Option<Instant>,
    next_request_id: u64,
    pending_request_id: Option<u64>,
    snapshot: Option<NetworkDetailSnapshot>,
    error: Option<String>,
}

impl fmt::Debug for NetworkDetailState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetworkDetailState")
            .field("target", &self.target)
            .field("selected_interface", &self.selected_interface)
            .field("interface_rate_count", &self.interface_rates.len())
            .field("sort_key", &self.sort_key)
            .field("sort_direction", &self.sort_direction)
            .field("traffic_sort_key", &self.traffic_sort_key)
            .field("traffic_sort_direction", &self.traffic_sort_direction)
            .field("process_traffic_len", &self.process_traffic.len())
            .field("next_request_id", &self.next_request_id)
            .field("pending_request_id", &self.pending_request_id)
            .field(
                "snapshot",
                &self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.connections.len()),
            )
            .field("error", &self.error.as_ref().map(|_| "Present"))
            .finish()
    }
}

impl NetworkDetailState {
    pub fn new(target: MonitorKey, initial_interface: Option<String>) -> Self {
        Self {
            target,
            selected_interface: normalize_selected_interface(initial_interface),
            interface_rates: BTreeMap::new(),
            sort_key: NetworkSortKey::Process,
            sort_direction: SortDirection::Ascending,
            traffic_sort_key: TrafficSortKey::TotalRate,
            traffic_sort_direction: SortDirection::Descending,
            process_traffic: Vec::new(),
            previous_traffic: Vec::new(),
            previous_traffic_at: None,
            last_request_at: None,
            next_request_id: 1,
            pending_request_id: None,
            snapshot: None,
            error: None,
        }
    }

    pub fn target(&self) -> &MonitorKey {
        &self.target
    }

    pub fn selected_interface(&self) -> Option<&str> {
        self.selected_interface.as_deref()
    }

    pub fn select_interface(&mut self, interface: Option<String>) {
        self.selected_interface = normalize_selected_interface(interface);
    }

    pub fn update_rates(&mut self, interfaces: &[NetIfaceInfo]) {
        self.interface_rates.clear();
        self.interface_rates
            .extend(interfaces.iter().map(|interface| {
                (
                    normalize_interface_name(&interface.name).to_string(),
                    NetworkInterfaceRate {
                        rx_rate: interface.rx_rate,
                        tx_rate: interface.tx_rate,
                    },
                )
            }));
    }

    pub fn selected_rates(&self) -> Option<NetworkInterfaceRate> {
        self.selected_interface
            .as_deref()
            .and_then(|interface| self.interface_rates.get(interface))
            .copied()
    }

    pub fn sort_key(&self) -> NetworkSortKey {
        self.sort_key
    }

    pub fn sort_direction(&self) -> SortDirection {
        self.sort_direction
    }

    pub fn select_sort(&mut self, key: NetworkSortKey) {
        if self.sort_key == key {
            self.sort_direction = self.sort_direction.toggle();
        } else {
            self.sort_key = key;
            self.sort_direction = SortDirection::Ascending;
        }
    }

    pub fn traffic_sort_key(&self) -> TrafficSortKey {
        self.traffic_sort_key
    }

    pub fn traffic_sort_direction(&self) -> SortDirection {
        self.traffic_sort_direction
    }

    pub fn select_traffic_sort(&mut self, key: TrafficSortKey) {
        if self.traffic_sort_key == key {
            self.traffic_sort_direction = self.traffic_sort_direction.toggle();
        } else {
            self.traffic_sort_key = key;
            self.traffic_sort_direction = key.default_direction();
        }
    }

    /// 按当前排序设置返回进程流量行（克隆，量级很小）。
    pub fn visible_process_traffic(&self) -> Vec<ProcessTrafficRate> {
        let mut rows = self.process_traffic.clone();
        rows.sort_by(|left, right| {
            let ordering = match self.traffic_sort_key {
                TrafficSortKey::Process => left.process.cmp(&right.process),
                TrafficSortKey::Pid => left.pid.cmp(&right.pid),
                TrafficSortKey::TxRate => left.tx_rate.total_cmp(&right.tx_rate),
                TrafficSortKey::RxRate => left.rx_rate.total_cmp(&right.rx_rate),
                TrafficSortKey::TotalRate => {
                    (left.tx_rate + left.rx_rate).total_cmp(&(right.tx_rate + right.rx_rate))
                }
            };
            match self.traffic_sort_direction {
                SortDirection::Ascending => ordering,
                SortDirection::Descending => ordering.reverse(),
            }
        });
        rows
    }

    /// 页面可见时按固定间隔自动采样；出错或请求挂起时暂停。
    pub fn auto_refresh_due(&self, now: Instant) -> bool {
        self.error.is_none()
            && self.pending_request_id.is_none()
            && self
                .last_request_at
                .is_none_or(|at| now.duration_since(at) >= AUTO_REFRESH_INTERVAL)
    }

    pub fn pending_request_id(&self) -> Option<u64> {
        self.pending_request_id
    }

    pub fn snapshot(&self) -> Option<&NetworkDetailSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn request_refresh(&mut self) -> Option<NetworkDetailAction> {
        if self.pending_request_id.is_some() {
            return None;
        }
        let request_id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        self.pending_request_id = Some(request_id);
        self.last_request_at = Some(Instant::now());
        self.error = None;
        Some(NetworkDetailAction::Refresh { request_id })
    }

    pub fn is_current_request(&self, request_id: u64) -> bool {
        self.pending_request_id == Some(request_id)
    }

    pub fn cancel_pending_refresh(&mut self) -> bool {
        self.pending_request_id.take().is_some()
    }

    pub fn apply_snapshot(
        &mut self,
        request_id: u64,
        result: Result<NetworkDetailSnapshot, String>,
    ) -> bool {
        if !self.is_current_request(request_id) {
            return false;
        }
        self.pending_request_id = None;
        match result {
            Ok(snapshot) => {
                self.update_process_traffic(&snapshot);
                if self.selected_interface.is_none() {
                    self.selected_interface = snapshot.interfaces().next().map(str::to_string);
                }
                self.snapshot = Some(snapshot);
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error);
            }
        }
        true
    }

    fn update_process_traffic(&mut self, snapshot: &NetworkDetailSnapshot) {
        if snapshot.process_traffic_error.is_some() || snapshot.process_traffic.is_empty() {
            self.process_traffic.clear();
            self.previous_traffic.clear();
            self.previous_traffic_at = None;
            return;
        }
        let now = Instant::now();
        let elapsed = self
            .previous_traffic_at
            .map(|at| now.duration_since(at).as_secs_f64())
            .unwrap_or(0.0);
        let previous: HashMap<(u32, &str), &ProcessTraffic> = self
            .previous_traffic
            .iter()
            .map(|traffic| ((traffic.pid, traffic.process.as_str()), traffic))
            .collect();
        let mut rows = Vec::with_capacity(snapshot.process_traffic.len());
        for current in &snapshot.process_traffic {
            let (sent, received) = previous
                .get(&(current.pid, current.process.as_str()))
                .map(|previous| {
                    (
                        current.bytes_sent.saturating_sub(previous.bytes_sent),
                        current
                            .bytes_received
                            .saturating_sub(previous.bytes_received),
                    )
                })
                .unwrap_or((0, 0));
            let (tx_rate, rx_rate) = if elapsed > 0.0 {
                (sent as f64 / elapsed, received as f64 / elapsed)
            } else {
                (0.0, 0.0)
            };
            rows.push(ProcessTrafficRate {
                pid: current.pid,
                process: current.process.clone(),
                tx_rate,
                rx_rate,
                tx_total: current.bytes_sent,
                rx_total: current.bytes_received,
            });
        }
        self.process_traffic = rows;
        self.previous_traffic = snapshot.process_traffic.clone();
        self.previous_traffic_at = Some(now);
    }

    pub fn reset_target(&mut self, target: MonitorKey, initial_interface: Option<String>) {
        if self.target == target {
            return;
        }
        *self = Self::new(target, initial_interface);
    }

    pub fn visible_connections(&self) -> Vec<&NetConnection> {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return Vec::new();
        };
        sorted_connections(
            filtered_connections(snapshot, self.selected_interface.as_deref()),
            self.sort_key,
            self.sort_direction,
        )
    }
}

pub(crate) fn read_network_detail_bounded(
    reader: impl Read,
) -> Result<NetworkDetailSnapshot, String> {
    read_network_detail_bounded_for(reader, "远端")
}

fn read_local_network_detail_bounded(reader: impl Read) -> Result<NetworkDetailSnapshot, String> {
    read_network_detail_bounded_for(reader, "本地")
}

fn read_network_detail_bounded_for(
    mut reader: impl Read,
    source: &str,
) -> Result<NetworkDetailSnapshot, String> {
    let mut bytes = Vec::with_capacity(8 * 1024);
    let mut buffer = [0_u8; 8 * 1024];
    loop {
        let remaining = MAX_NETWORK_DETAIL_BYTES + 1 - bytes.len();
        let read_len = buffer.len().min(remaining);
        let count = reader
            .read(&mut buffer[..read_len])
            .map_err(|error| format!("读取{source}网络详情失败: {error}"))?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
        if bytes.len() > MAX_NETWORK_DETAIL_BYTES {
            return Err(format!("{source}网络详情超过 512KiB 限制"));
        }
    }
    let output = String::from_utf8(bytes).map_err(|_| format!("{source}网络详情不是有效 UTF-8"))?;
    parse_network_detail(&output).map_err(|error| format!("解析{source}网络详情失败: {error}"))
}

#[cfg(target_os = "linux")]
pub(crate) fn collect_local() -> Result<NetworkDetailSnapshot, String> {
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(NETWORK_DETAIL_COMMAND)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("启动本地网络详情命令失败: {error}"))?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("读取本地网络详情失败: 无法获取命令输出".to_string());
    };

    let result = read_local_network_detail_bounded(stdout);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|error| {
        if result.is_ok() {
            format!("等待本地网络详情命令失败: {error}")
        } else {
            result
                .as_ref()
                .err()
                .cloned()
                .unwrap_or_else(|| format!("等待本地网络详情命令失败: {error}"))
        }
    })?;
    match result {
        Err(error) => Err(error),
        Ok(_) if !status.success() => Err(format!(
            "本地网络详情命令执行失败（退出状态：{}）",
            status
                .code()
                .map(|code| code.to_string())
                .unwrap_or_else(|| "被信号终止".to_string())
        )),
        Ok(snapshot) => Ok(snapshot),
    }
}

#[cfg(target_os = "macos")]
#[path = "network_detail/platform_macos.rs"]
mod platform_macos;
#[cfg(target_os = "macos")]
pub(crate) use platform_macos::collect_local;

#[cfg(target_os = "windows")]
#[path = "network_detail/platform_windows.rs"]
mod platform_windows;
#[cfg(target_os = "windows")]
pub(crate) use platform_windows::collect_local;

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) fn collect_local() -> Result<NetworkDetailSnapshot, String> {
    Err("当前平台暂不支持本机网络连接详情；远端 Linux 主机仍可查看".to_string())
}

pub fn parse_network_detail(output: &str) -> Result<NetworkDetailSnapshot, String> {
    let Some((prefix, after_ip)) = output.split_once("===IP===") else {
        return Err("网络详情数据缺少 ===IP=== 标记".to_string());
    };
    if !prefix.trim().is_empty() {
        return Err("网络详情数据在 ===IP=== 前包含意外内容".to_string());
    }
    let Some((ip_section, ss_section)) = after_ip.split_once("===SS===") else {
        return Err("网络详情数据缺少 ===SS=== 标记".to_string());
    };

    let mut interface_addresses = BTreeMap::<String, Vec<String>>::new();
    for line in ip_section
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let mut fields = line.split_whitespace();
        let (Some(interface), Some(cidr)) = (fields.next(), fields.next()) else {
            continue;
        };
        let interface = normalize_interface_name(interface);
        let address = cidr.split('/').next().unwrap_or("").trim();
        if interface.is_empty() || address.parse::<std::net::Ipv4Addr>().is_err() {
            continue;
        }
        let addresses = interface_addresses
            .entry(interface.to_string())
            .or_default();
        if !addresses.iter().any(|existing| existing == address) {
            addresses.push(address.to_string());
        }
    }

    // `ss -i` 会在每条连接后附加一行缩进的 TCP 信息（含累计字节数），
    // 这里按行归组：非缩进行是连接，缩进行补充上一条连接的字节计数。
    let mut parsed = Vec::<ParsedConnection>::new();
    for line in ss_section.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            if let Some(last) = parsed.last_mut() {
                apply_ss_info(line, last);
            }
            continue;
        }
        if let Some(connection) = parse_ss_connection(line) {
            parsed.push(ParsedConnection {
                connection,
                bytes_sent: 0,
                bytes_received: 0,
            });
        }
    }
    let process_traffic = aggregate_process_traffic(&parsed);
    let connections = parsed.into_iter().map(|parsed| parsed.connection).collect();
    Ok(NetworkDetailSnapshot {
        interface_addresses,
        connections,
        process_traffic,
        process_traffic_error: None,
        connections_supported: true,
    })
}

struct ParsedConnection {
    connection: NetConnection,
    bytes_sent: u64,
    bytes_received: u64,
}

fn apply_ss_info(line: &str, parsed: &mut ParsedConnection) {
    for token in line.split_whitespace() {
        if let Some(value) = token.strip_prefix("bytes_sent:") {
            if let Ok(value) = value.parse() {
                parsed.bytes_sent = value;
            }
        } else if let Some(value) = token.strip_prefix("bytes_received:") {
            if let Ok(value) = value.parse() {
                parsed.bytes_received = value;
            }
        }
    }
}

/// 按 PID + 进程名聚合各 TCP socket 的累计字节数。无法读取 pid 的连接
/// （其他用户的 socket）不参与聚合。
fn aggregate_process_traffic(connections: &[ParsedConnection]) -> Vec<ProcessTraffic> {
    let mut totals: BTreeMap<(u32, String), (u64, u64)> = BTreeMap::new();
    for parsed in connections {
        let (Some(pid), false) = (parsed.connection.pid, parsed.connection.process.is_empty())
        else {
            continue;
        };
        let entry = totals
            .entry((pid, parsed.connection.process.clone()))
            .or_default();
        entry.0 = entry.0.saturating_add(parsed.bytes_sent);
        entry.1 = entry.1.saturating_add(parsed.bytes_received);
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

fn normalize_interface_name(interface: &str) -> &str {
    interface
        .split_once('@')
        .map(|(name, _)| name)
        .unwrap_or(interface)
}

fn normalize_selected_interface(interface: Option<String>) -> Option<String> {
    interface
        .filter(|name| !name.is_empty())
        .map(|name| normalize_interface_name(&name).to_string())
}

fn parse_ss_connection(line: &str) -> Option<NetConnection> {
    let fields = line.split_whitespace().collect::<Vec<_>>();
    if fields.len() < 5 {
        return None;
    }
    let process_info = fields
        .get(5..)
        .map(|fields| fields.join(" "))
        .unwrap_or_default();
    let (process, pid) = parse_process_info(&process_info);
    Some(NetConnection {
        state: fields[0].to_string(),
        local_address: fields[3].to_string(),
        remote_address: fields[4].to_string(),
        pid,
        process,
    })
}

fn parse_process_info(value: &str) -> (String, Option<u32>) {
    let Some(users) = value.find("users:((\"") else {
        return (String::new(), None);
    };
    let name_start = users + "users:((\"".len();
    let Some(name_end_offset) = value[name_start..].find('"') else {
        return (String::new(), None);
    };
    let name_end = name_start + name_end_offset;
    let process = value[name_start..name_end].to_string();
    let pid = value[name_end..]
        .find("pid=")
        .and_then(|offset| {
            value[name_end + offset + "pid=".len()..]
                .split(|character: char| !character.is_ascii_digit())
                .next()
        })
        .and_then(|pid| pid.parse::<u32>().ok());
    (process, pid)
}

fn filtered_connections<'a>(
    snapshot: &'a NetworkDetailSnapshot,
    interface: Option<&str>,
) -> Vec<&'a NetConnection> {
    let Some(interface) = interface.filter(|interface| !interface.is_empty()) else {
        return snapshot.connections.iter().collect();
    };
    let Some(addresses) = snapshot.interface_addresses.get(interface) else {
        return Vec::new();
    };
    snapshot
        .connections
        .iter()
        .filter(|connection| {
            endpoint_host(&connection.local_address)
                .map(|host| addresses.iter().any(|address| address == host))
                .unwrap_or(false)
        })
        .collect()
}

fn endpoint_host(endpoint: &str) -> Option<&str> {
    if let Some(rest) = endpoint.strip_prefix('[') {
        return rest.split_once("]:").map(|(host, _)| host);
    }
    endpoint.rsplit_once(':').map(|(host, _)| host)
}

fn sorted_connections(
    mut connections: Vec<&NetConnection>,
    key: NetworkSortKey,
    direction: SortDirection,
) -> Vec<&NetConnection> {
    connections.sort_by(|left, right| {
        let ordering = compare_connections(left, right, key)
            .then_with(|| left.local_address.cmp(&right.local_address))
            .then_with(|| left.remote_address.cmp(&right.remote_address));
        match direction {
            SortDirection::Ascending => ordering,
            SortDirection::Descending => ordering.reverse(),
        }
    });
    connections
}

fn compare_connections(
    left: &NetConnection,
    right: &NetConnection,
    key: NetworkSortKey,
) -> Ordering {
    match key {
        NetworkSortKey::State => left.state.cmp(&right.state),
        NetworkSortKey::LocalAddress => left.local_address.cmp(&right.local_address),
        NetworkSortKey::RemoteAddress => left.remote_address.cmp(&right.remote_address),
        NetworkSortKey::Pid => left.pid.cmp(&right.pid),
        NetworkSortKey::Process => left.process.cmp(&right.process),
    }
}

#[cfg(test)]
#[path = "network_detail/tests.rs"]
mod tests;
