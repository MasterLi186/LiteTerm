use std::fmt;

use sysinfo::{
    Disks, Networks, Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, Signal, System,
    UpdateKind,
};

const LOCAL_DETAIL_FIELD_BYTES: usize = 8 * 1024;
const LOCAL_ENVIRONMENT_BYTES: usize = 64 * 1024;
const LOCAL_ENVIRONMENT_ENTRIES: usize = 50;
const LOCAL_ANCESTOR_COMMAND_BYTES: usize = 4 * 1024;
const LOCAL_ANCESTORS: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MonitorKey {
    Local,
    Remote {
        user: String,
        host: String,
        port: u16,
    },
}

impl MonitorKey {
    pub fn remote(user: impl Into<String>, host: impl Into<String>, port: u16) -> Self {
        Self::Remote {
            user: user.into(),
            host: host.into(),
            port,
        }
    }

    pub fn from_ssh(params: &crate::ssh::ConnectionParams) -> Self {
        Self::remote(&params.user, &params.host, params.port)
    }

    pub fn status_text(&self) -> String {
        match self {
            Self::Local => crate::i18n::tr("本机").into_owned(),
            Self::Remote { user, host, port } => {
                let host = if host.contains(':') && !(host.starts_with('[') && host.ends_with(']'))
                {
                    format!("[{host}]")
                } else {
                    host.clone()
                };
                format!("{user}@{host}:{port}")
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiskItem {
    pub mount: String,
    pub avail: String,
    pub size: String,
    pub percent: u8,
}

#[derive(Clone)]
pub struct ProcessInfo {
    pub pid: u32,
    pub user: String,
    pub state: String,
    /// Application-owned memory used for the compact monitor view. On Linux this is RssAnon,
    /// which excludes reclaimable file-backed mappings. A dash is shown when unavailable.
    pub mem_mb: String,
    pub mem_bytes: u64,
    /// Resident-memory value used by the process manager. On Windows this is the private
    /// working set used by Task Manager; on other platforms it is the full resident set.
    pub resident_mem_mb: String,
    pub resident_mem_bytes: u64,
    pub cpu: f32,
    pub name: String,
    pub command: String,
    pub start_time: String,
}

pub(crate) fn normalize_process_start_time(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_process_start_time(epoch_seconds: u64) -> String {
    i64::try_from(epoch_seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|timestamp| {
            timestamp
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| epoch_seconds.to_string())
}

impl fmt::Debug for ProcessInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessInfo")
            .field("pid", &self.pid)
            .field("user", &self.user)
            .field("state", &self.state)
            .field("mem_bytes", &self.mem_bytes)
            .field("resident_mem_bytes", &self.resident_mem_bytes)
            .field("cpu", &self.cpu)
            .field("name", &self.name)
            .field("command", &"<redacted>")
            .field("start_time", &self.start_time)
            .finish()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessStats {
    pub total: u32,
    pub running: u32,
    pub sleeping: u32,
    pub zombie: u32,
    pub stopped: u32,
}

impl ProcessStats {
    pub(crate) fn record_state(&mut self, state: &str) {
        let Some(state) = state.chars().next() else {
            return;
        };
        self.total = self.total.saturating_add(1);
        match state {
            'R' => self.running = self.running.saturating_add(1),
            'S' | 'D' | 'I' => self.sleeping = self.sleeping.saturating_add(1),
            'Z' => self.zombie = self.zombie.saturating_add(1),
            'T' | 't' => self.stopped = self.stopped.saturating_add(1),
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_ticks: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProcessEnvironment {
    pub key: String,
    pub value: String,
}

impl fmt::Debug for ProcessEnvironment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessEnvironment")
            .field("key", &"<redacted>")
            .field("value", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProcessAncestor {
    pub pid: u32,
    pub name: String,
    pub command: String,
}

impl fmt::Debug for ProcessAncestor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessAncestor")
            .field("pid", &self.pid)
            .field("name", &self.name)
            .field("command", &"<redacted>")
            .finish()
    }
}

#[derive(Clone)]
pub struct ProcessDetail {
    pub identity: ProcessIdentity,
    pub user: String,
    pub state: String,
    pub mem_mb: String,
    pub mem_bytes: u64,
    pub platform_memory: Option<ProcessMemoryMetric>,
    pub cpu: f32,
    pub name: String,
    pub command: String,
    pub executable: String,
    pub working_dir: String,
    pub start_time: String,
    pub environ: Vec<ProcessEnvironment>,
    pub ancestors: Vec<ProcessAncestor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessMemoryMetric {
    pub label: &'static str,
    pub bytes: u64,
    pub text: String,
}

impl fmt::Debug for ProcessDetail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessDetail")
            .field("identity", &self.identity)
            .field("user", &self.user)
            .field("state", &self.state)
            .field("mem_bytes", &self.mem_bytes)
            .field("platform_memory", &self.platform_memory)
            .field("cpu", &self.cpu)
            .field("name", &self.name)
            .field("command", &"<redacted>")
            .field("executable", &"<redacted>")
            .field("working_dir", &"<redacted>")
            .field("start_time", &self.start_time)
            .field("environment_entries", &self.environ.len())
            .field("ancestor_count", &self.ancestors.len())
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct NetIfaceInfo {
    pub name: String,
    pub rx_rate: u64,
    pub tx_rate: u64,
}

#[derive(Clone, Debug)]
pub struct MonitorData {
    pub cpu_percent: f32,
    pub cpu_name: String,
    pub memory_used: u64,
    pub memory_total: u64,
    pub memory_text: String,
    pub memory_percent: f32,
    pub swap_used: u64,
    pub swap_total: u64,
    pub swap_text: String,
    pub swap_percent: f32,
    pub uptime_text: String,
    pub load_text: String,
    pub disk_items: Vec<DiskItem>,
    pub processes: Vec<ProcessInfo>,
    /// Bounded zombie list retained independently from the CPU-sorted process table.
    pub zombie_processes: Vec<ProcessInfo>,
    pub process_stats: ProcessStats,
    pub net_interfaces: Vec<NetIfaceInfo>,
    /// Interface carrying the default route, or the best active physical fallback.
    pub preferred_net_interface: Option<String>,
}

pub(crate) struct MonitorEvent {
    pub(crate) key: MonitorKey,
    pub(crate) generation: u64,
    pub(crate) result: Result<Box<MonitorData>, String>,
}

impl fmt::Debug for MonitorEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = if self.result.is_ok() { "Ok" } else { "Err" };
        f.debug_struct("MonitorEvent")
            .field("key", &self.key)
            .field("generation", &self.generation)
            .field("result", &status)
            .finish()
    }
}

#[derive(Default)]
pub(crate) struct MonitorSlot {
    pub(crate) data: Option<MonitorData>,
    pub(crate) error: Option<String>,
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1_024;
    const MIB: u64 = 1_048_576;
    const GIB: u64 = 1_073_741_824;
    const TIB: u64 = 1_099_511_627_776;

    if bytes >= TIB {
        format!("{:.1}T", bytes as f64 / TIB as f64)
    } else if bytes >= GIB {
        format!("{:.1}G", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.0}M", bytes as f64 / MIB as f64)
    } else {
        format!("{}K", bytes / KIB)
    }
}

pub(crate) fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if crate::i18n::is_english() {
        if days > 0 {
            format!("{days}d {hours}h {mins}m")
        } else if hours > 0 {
            format!("{hours}h {mins}m")
        } else {
            format!("{mins}m")
        }
    } else if days > 0 {
        format!("{}天{}小时{}分钟", days, hours, mins)
    } else if hours > 0 {
        format!("{}小时{}分钟", hours, mins)
    } else {
        format!("{}分钟", mins)
    }
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn process_refresh_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing()
        .with_cpu()
        .with_memory()
        .without_tasks()
}

fn local_process_detail_refresh_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing()
        .with_cpu()
        .with_memory()
        .with_user(UpdateKind::OnlyIfNotSet)
        .with_cwd(UpdateKind::OnlyIfNotSet)
        .with_environ(UpdateKind::OnlyIfNotSet)
        .with_cmd(UpdateKind::OnlyIfNotSet)
        .with_exe(UpdateKind::OnlyIfNotSet)
        .without_tasks()
}

/// 向本地进程发送终止信号（SIGTERM；Windows 上回退为强制终止）。
///
/// 拒绝终止 PID 1 和当前应用自身，并在发送前核对启动时间，避免 PID 复用误杀。
pub fn kill_local_process(pid: u32, expected_start_time: &str) -> Result<(), String> {
    if pid <= 1 {
        return Err(crate::i18n::tr("不允许终止系统进程").into_owned());
    }
    if pid == std::process::id() {
        return Err(crate::i18n::tr("不能终止当前应用自身").into_owned());
    }
    let target = Pid::from_u32(pid);
    let mut system = System::new();
    let targets = [target];
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&targets),
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    let process = system
        .process(target)
        .ok_or_else(|| crate::i18n::tr("本机进程不存在或无权读取").into_owned())?;
    let expected = normalize_process_start_time(expected_start_time);
    if format_process_start_time(process.start_time()) != expected {
        return Err(crate::i18n::tr("进程已退出或 PID 已被复用，已取消终止").into_owned());
    }
    let sent = process
        .kill_with(Signal::Term)
        .unwrap_or_else(|| process.kill());
    if sent {
        Ok(())
    } else {
        Err(crate::i18n::tr("发送终止信号失败（权限不足或进程已退出）").into_owned())
    }
}

/// Collect bounded details for one local process.
///
/// The target is refreshed again after reading optional fields and its ancestor chain. This
/// catches a process that exits or a PID that is reused while the snapshot is being assembled.
pub fn collect_local_process_detail(pid: u32) -> Result<ProcessDetail, String> {
    let target = Pid::from_u32(pid);
    let mut system = System::new();
    let targets = [target];
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&targets),
        true,
        local_process_detail_refresh_kind(),
    );
    let process = system
        .process(target)
        .ok_or_else(|| "本机进程不存在或无权读取".to_string())?;
    let start_ticks = process.start_time();
    let parent = process.parent();
    let mem_bytes = process_resident_memory(pid, process);
    let platform_memory = collect_platform_memory(pid, process);
    let name = bounded_process_text(&process.name().to_string_lossy(), 1024);
    let command = bounded_process_text(
        &process
            .cmd()
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" "),
        LOCAL_DETAIL_FIELD_BYTES,
    );
    let user = bounded_process_text(
        &process
            .user_id()
            .map(|user| format!("{user:?}"))
            .unwrap_or_default(),
        256,
    );
    let state = local_process_state(process.status()).to_string();
    let cpu = process.cpu_usage();
    let cpu = if cpu.is_finite() && cpu >= 0.0 {
        cpu
    } else {
        0.0
    };
    let executable = bounded_process_text(
        &process
            .exe()
            .map(|path| path.to_string_lossy())
            .unwrap_or_default(),
        LOCAL_DETAIL_FIELD_BYTES,
    );
    let working_dir = bounded_process_text(
        &process
            .cwd()
            .map(|path| path.to_string_lossy())
            .unwrap_or_default(),
        LOCAL_DETAIL_FIELD_BYTES,
    );
    let environ = bounded_local_environment(process.environ());
    let mut ancestors = Vec::with_capacity(LOCAL_ANCESTORS.min(8));
    ancestors.push(ProcessAncestor {
        pid,
        name: name.clone(),
        command: bounded_process_text(&command, LOCAL_ANCESTOR_COMMAND_BYTES),
    });

    let mut current = parent;
    while let Some(ancestor_pid) = current {
        if ancestors.len() >= LOCAL_ANCESTORS
            || ancestors
                .iter()
                .any(|ancestor| ancestor.pid == ancestor_pid.as_u32())
        {
            break;
        }
        let ancestor_targets = [ancestor_pid];
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&ancestor_targets),
            true,
            ProcessRefreshKind::nothing()
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .without_tasks(),
        );
        let Some(ancestor) = system.process(ancestor_pid) else {
            break;
        };
        let ancestor_name = bounded_process_text(&ancestor.name().to_string_lossy(), 1024);
        let ancestor_command = bounded_process_text(
            &ancestor
                .cmd()
                .iter()
                .map(|part| part.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" "),
            LOCAL_ANCESTOR_COMMAND_BYTES,
        );
        current = ancestor.parent();
        ancestors.push(ProcessAncestor {
            pid: ancestor_pid.as_u32(),
            name: ancestor_name,
            command: ancestor_command,
        });
    }

    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&targets),
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    if system
        .process(target)
        .map_or(true, |process| process.start_time() != start_ticks)
    {
        return Err("本机进程已退出或 PID 已被复用".to_string());
    }

    Ok(ProcessDetail {
        identity: ProcessIdentity { pid, start_ticks },
        user,
        state,
        mem_mb: format_bytes(mem_bytes),
        mem_bytes,
        platform_memory,
        cpu,
        name,
        command,
        executable,
        working_dir,
        start_time: format_process_start_time(start_ticks),
        environ,
        ancestors,
    })
}

fn memory_metric(label: &'static str, bytes: u64) -> Option<ProcessMemoryMetric> {
    (bytes > 0).then(|| ProcessMemoryMetric {
        label,
        bytes,
        text: format_bytes(bytes),
    })
}

#[cfg(target_os = "linux")]
fn collect_platform_memory(pid: u32, _process: &sysinfo::Process) -> Option<ProcessMemoryMetric> {
    let contents = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    let bytes = parse_linux_pss_bytes(&contents)?;
    memory_metric("平台占用（PSS）", bytes)
}

#[cfg(target_os = "linux")]
fn parse_linux_pss_bytes(contents: &str) -> Option<u64> {
    contents.lines().find_map(|line| {
        let value = line.strip_prefix("Pss:")?.split_whitespace().next()?;
        value.parse::<u64>().ok()?.checked_mul(1024)
    })
}

#[cfg(target_os = "windows")]
fn collect_platform_memory(_pid: u32, process: &sysinfo::Process) -> Option<ProcessMemoryMetric> {
    // sysinfo 0.34 maps this value to PROCESS_MEMORY_COUNTERS_EX::PrivateUsage on Windows.
    memory_metric("平台占用（私有提交）", process.virtual_memory())
}

/// Return the resident-memory value shown by the Windows 11 Task Manager process list.
///
/// `sysinfo::Process::memory()` maps to `PROCESS_MEMORY_COUNTERS_EX::WorkingSetSize`, which
/// includes shared pages. Task Manager's default process memory column uses the private working
/// set, exposed by `PROCESS_MEMORY_COUNTERS_EX2::PrivateWorkingSetSize`. The EX2 structure is
/// available on current Windows 10/11; older systems fall back to the full working set.
#[cfg(target_os = "windows")]
fn process_resident_memory(pid: u32, process: &sysinfo::Process) -> u64 {
    private_working_set_bytes(pid).unwrap_or_else(|| process.memory())
}

#[cfg(target_os = "windows")]
struct OwnedWinHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(target_os = "windows")]
impl OwnedWinHandle {
    fn open_process_query(pid: u32) -> Option<Self> {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };

        // SAFETY: `pid` 来自本机进程枚举，仅申请最小只读查询权限；空指针和无效句柄立即拦截。
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then_some(Self(handle))
    }

    fn raw(&self) -> windows_sys::Win32::Foundation::HANDLE {
        self.0
    }
}

#[cfg(target_os = "windows")]
impl Drop for OwnedWinHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` 来自成功的 OpenProcess 调用，且仅在 Drop 时释放一次，避免内核句柄泄漏。
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(target_os = "windows")]
#[inline]
const fn windows_filetime_to_u64(ft: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

#[cfg(target_os = "windows")]
fn windows_query_process_memory(
    handle: windows_sys::Win32::Foundation::HANDLE,
) -> Option<(u64, u64)> {
    use std::mem::size_of;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        PROCESS_MEMORY_COUNTERS_EX2,
    };

    let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: `counters` 已完整初始化且 `cb` 为 EX2 精确字节大小，句柄在调用期间有效。
    let ex2_ok = unsafe {
        GetProcessMemoryInfo(
            handle,
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX2).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    } != 0;
    if ex2_ok {
        return Some((
            counters.PrivateWorkingSetSize as u64,
            counters.PrivateUsage as u64,
        ));
    }

    // 较旧 Windows 不支持 EX2 时回退到 EX，保持任务管理器指标可用。
    let mut legacy = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: `legacy` 已完整初始化且 `cb` 为 EX 精确字节大小。
    let legacy_ok = unsafe {
        GetProcessMemoryInfo(
            handle,
            (&mut legacy as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            legacy.cb,
        )
    } != 0;
    legacy_ok.then_some((legacy.WorkingSetSize as u64, legacy.PrivateUsage as u64))
}

#[cfg(target_os = "windows")]
fn windows_query_process_image_basename(
    handle: windows_sys::Win32::Foundation::HANDLE,
    buf: &mut Vec<u16>,
) -> Option<String> {
    use windows_sys::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};

    if buf.len() < 1024 {
        buf.resize(1024, 0);
    }
    let mut len = buf.len() as u32;
    // SAFETY: `buf` 指向有效可写 UTF-16 缓冲区，长度由 `len` 传入并在成功后返回写入字符数。
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
    } != 0;
    if !ok || len == 0 {
        return None;
    }
    let written = (len as usize).min(buf.len());
    let full = String::from_utf16_lossy(&buf[..written]);
    let base = full.rsplit(['\\', '/']).next().unwrap_or(full.as_str());
    (!base.is_empty()).then(|| truncate_process_text(base, 1024))
}

/// Windows 轻量按 PID 查询进程名：直接通过 `OpenProcess` + `QueryFullProcessImageNameW`
/// 并由 `OwnedWinHandle` 自动关闭句柄，完全绕过 `sysinfo` 的 `CreateToolhelp32Snapshot` 句柄泄漏。
#[cfg(target_os = "windows")]
pub(crate) fn windows_query_process_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return Some("System Idle Process".to_string());
    }
    if pid == 4 {
        return Some("System".to_string());
    }
    let handle = OwnedWinHandle::open_process_query(pid)?;
    let mut buf = vec![0u16; 1024];
    windows_query_process_image_basename(handle.raw(), &mut buf)
}

#[cfg(target_os = "windows")]
fn private_working_set_bytes(pid: u32) -> Option<u64> {
    let handle = OwnedWinHandle::open_process_query(pid)?;
    windows_query_process_memory(handle.raw()).map(|(resident, _)| resident)
}

#[cfg(target_os = "windows")]
struct WindowsProcCacheEntry {
    creation_raw: u64,
    proc_time: u64,
    name: String,
}

/// Windows 原生进程采样器：使用 `EnumProcesses` + RAII `OpenProcess`/`CloseHandle`，
/// 避免 `sysinfo` 0.34~0.40 在 Windows 上每次 `refresh_processes` 泄漏一个
/// `CreateToolhelp32Snapshot` 内核快照句柄及对应内存映射段。
#[cfg(target_os = "windows")]
struct WindowsProcessSampler {
    prev_system_total: u64,
    prev_procs: std::collections::HashMap<u32, WindowsProcCacheEntry>,
    pid_buf: Vec<u32>,
    name_buf: Vec<u16>,
}

#[cfg(target_os = "windows")]
impl WindowsProcessSampler {
    fn new() -> Self {
        Self {
            prev_system_total: 0,
            prev_procs: std::collections::HashMap::new(),
            pid_buf: vec![0u32; 2048],
            name_buf: vec![0u16; 1024],
        }
    }

    fn enum_pids(&mut self) -> usize {
        use std::mem::size_of;
        use windows_sys::Win32::System::ProcessStatus::EnumProcesses;

        const MAX_PIDS: usize = 65_536;
        if self.pid_buf.len() < 2048 {
            self.pid_buf.resize(2048, 0);
        }
        for _ in 0..6 {
            let mut bytes_needed = 0u32;
            let cb = (self.pid_buf.len() * size_of::<u32>()) as u32;
            // SAFETY: `pid_buf` 指向有效可写数组，`cb` 为其精确字节容量。
            let ok =
                unsafe { EnumProcesses(self.pid_buf.as_mut_ptr(), cb, &mut bytes_needed) } != 0;
            if !ok {
                return 0;
            }
            let count = (bytes_needed as usize) / size_of::<u32>();
            if count < self.pid_buf.len() || self.pid_buf.len() >= MAX_PIDS {
                return count.min(self.pid_buf.len());
            }
            let next_len = (self.pid_buf.len() * 2).min(MAX_PIDS);
            self.pid_buf.resize(next_len, 0);
        }
        self.pid_buf.len()
    }

    fn collect(&mut self, num_cpus: usize) -> (Vec<ProcessInfo>, Vec<ProcessInfo>, ProcessStats) {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetProcessTimes, GetSystemTimes};

        // Windows 1601-01-01 到 Unix 1970-01-01 的秒数差。
        const WINDOWS_TO_UNIX_EPOCH_SECS: u64 = 11_644_473_600;

        let mut idle_ft = FILETIME::default();
        let mut sys_kernel_ft = FILETIME::default();
        let mut sys_user_ft = FILETIME::default();
        // SAFETY: 三个栈上 FILETIME 结构体均为有效可写指针。
        let sys_times_ok =
            unsafe { GetSystemTimes(&mut idle_ft, &mut sys_kernel_ft, &mut sys_user_ft) } != 0;
        let sys_total = if sys_times_ok {
            windows_filetime_to_u64(sys_kernel_ft)
                .saturating_add(windows_filetime_to_u64(sys_user_ft))
        } else {
            0
        };
        let delta_sys = if self.prev_system_total > 0 && sys_total > self.prev_system_total {
            sys_total - self.prev_system_total
        } else {
            0
        };
        if sys_times_ok {
            self.prev_system_total = sys_total;
        }

        let pid_count = self.enum_pids();
        let cpu_scale = num_cpus.max(1) as f32;
        let mut process_stats = ProcessStats::default();
        let mut next_procs = std::collections::HashMap::with_capacity(pid_count.min(4096));
        let mut processes = Vec::with_capacity(pid_count.min(1024));

        for idx in 0..pid_count {
            let pid = self.pid_buf[idx];
            if pid == 0 {
                continue;
            }
            process_stats.record_state("R");

            let Some(handle) = OwnedWinHandle::open_process_query(pid) else {
                continue;
            };

            let mut create_ft = FILETIME::default();
            let mut exit_ft = FILETIME::default();
            let mut kernel_ft = FILETIME::default();
            let mut user_ft = FILETIME::default();
            // SAFETY: 句柄由 OwnedWinHandle 持有且四个 FILETIME 均位于当前栈帧。
            let times_ok = unsafe {
                GetProcessTimes(
                    handle.raw(),
                    &mut create_ft,
                    &mut exit_ft,
                    &mut kernel_ft,
                    &mut user_ft,
                )
            } != 0;
            let creation_raw = if times_ok {
                windows_filetime_to_u64(create_ft)
            } else {
                0
            };
            let proc_time = if times_ok {
                windows_filetime_to_u64(kernel_ft).saturating_add(windows_filetime_to_u64(user_ft))
            } else {
                0
            };

            let prev_match = self
                .prev_procs
                .get(&pid)
                .filter(|entry| entry.creation_raw == creation_raw && creation_raw != 0);

            let cpu = match (prev_match, delta_sys > 0 && times_ok) {
                (Some(prev), true) => {
                    let delta_proc = proc_time.saturating_sub(prev.proc_time);
                    let raw = 100.0 * (delta_proc as f32 / delta_sys as f32) * cpu_scale;
                    if raw.is_finite() && raw >= 0.0 {
                        raw
                    } else {
                        0.0
                    }
                }
                _ => 0.0,
            };

            let name = if let Some(prev) = prev_match.filter(|entry| !entry.name.is_empty()) {
                prev.name.clone()
            } else if pid == 4 {
                "System".to_string()
            } else {
                windows_query_process_image_basename(handle.raw(), &mut self.name_buf)
                    .unwrap_or_else(|| format!("PID {pid}"))
            };

            let (resident_mem, private_commit) =
                windows_query_process_memory(handle.raw()).unwrap_or((0, 0));
            let start_secs = (creation_raw / 10_000_000).saturating_sub(WINDOWS_TO_UNIX_EPOCH_SECS);
            let start_time = if creation_raw > 0 {
                format_process_start_time(start_secs)
            } else {
                String::new()
            };

            next_procs.insert(
                pid,
                WindowsProcCacheEntry {
                    creation_raw,
                    proc_time,
                    name: name.clone(),
                },
            );

            processes.push(ProcessInfo {
                pid,
                user: String::new(),
                state: "R".to_string(),
                mem_mb: if private_commit > 0 {
                    format_bytes(private_commit)
                } else {
                    "—".to_string()
                },
                mem_bytes: private_commit,
                resident_mem_mb: format_bytes(resident_mem),
                resident_mem_bytes: resident_mem,
                cpu,
                name: name.clone(),
                command: name,
                start_time,
            });
        }

        // 每轮用活跃 PID 表替换旧缓存，确保已退出进程条目立即释放。
        self.prev_procs = next_procs;

        processes.sort_by(|a, b| {
            b.cpu
                .partial_cmp(&a.cpu)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.resident_mem_bytes.cmp(&a.resident_mem_bytes))
        });
        processes.truncate(100);

        (processes, Vec::new(), process_stats)
    }
}

#[cfg(not(target_os = "windows"))]
fn process_resident_memory(_pid: u32, process: &sysinfo::Process) -> u64 {
    process.memory()
}

#[cfg(target_os = "macos")]
fn collect_platform_memory(pid: u32, _process: &sysinfo::Process) -> Option<ProcessMemoryMetric> {
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: `info` is initialized storage of the exact version requested from libproc. The
    // pointer is valid for the duration of the call and the return code is checked before use.
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V2,
            &mut info as *mut libc::rusage_info_v2 as *mut libc::rusage_info_t,
        )
    };
    (result == 0)
        .then_some(info.ri_phys_footprint)
        .and_then(|bytes| memory_metric("平台占用（物理足迹）", bytes))
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn collect_platform_memory(_pid: u32, _process: &sysinfo::Process) -> Option<ProcessMemoryMetric> {
    None
}

#[cfg(target_os = "linux")]
fn collect_process_application_memory(pid: u32, _process: &sysinfo::Process) -> Option<u64> {
    let contents = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    parse_linux_rss_anon_bytes(&contents)
}

#[cfg(target_os = "linux")]
fn parse_linux_rss_anon_bytes(contents: &str) -> Option<u64> {
    contents.lines().find_map(|line| {
        let value = line.strip_prefix("RssAnon:")?.split_whitespace().next()?;
        value.parse::<u64>().ok()?.checked_mul(1024)
    })
}

#[cfg(target_os = "macos")]
fn collect_process_application_memory(pid: u32, _process: &sysinfo::Process) -> Option<u64> {
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: `info` has the exact layout requested from libproc and remains valid for the call.
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V2,
            &mut info as *mut libc::rusage_info_v2 as *mut libc::rusage_info_t,
        )
    };
    (result == 0).then_some(info.ri_phys_footprint)
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn collect_process_application_memory(_pid: u32, _process: &sysinfo::Process) -> Option<u64> {
    None
}

fn bounded_local_environment(environment: &[std::ffi::OsString]) -> Vec<ProcessEnvironment> {
    let mut remaining_bytes = LOCAL_ENVIRONMENT_BYTES;
    environment
        .iter()
        .filter_map(|entry| {
            if remaining_bytes == 0 {
                return None;
            }
            let entry = entry.to_string_lossy();
            let (key, value) = entry.split_once('=')?;
            if key.is_empty() {
                return None;
            }
            let key = bounded_process_text(key, 1024.min(remaining_bytes));
            remaining_bytes = remaining_bytes.saturating_sub(key.len());
            let value = bounded_process_text(value, (8 * 1024).min(remaining_bytes));
            remaining_bytes = remaining_bytes.saturating_sub(value.len());
            Some(ProcessEnvironment { key, value })
        })
        .take(LOCAL_ENVIRONMENT_ENTRIES)
        .collect()
}

/// 本机 CPU 名称兜底：ARM 开发板/嵌入式设备的内核没有 `model name`，
/// 用设备树型号（`/sys/firmware/devicetree/base/model`）作为可读名称。
/// 设备树内容在运行期不变，缓存一次即可，避免每个采集周期都读 sysfs。
fn local_cpu_name_fallback() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            if let Ok(raw) = std::fs::read("/sys/firmware/devicetree/base/model") {
                let name = String::from_utf8_lossy(&raw)
                    .trim_end_matches(['\0', '\n', '\r', ' '])
                    .to_string();
                if !name.is_empty() {
                    return name;
                }
            }
        }
        "Unknown CPU".to_string()
    })
}

pub struct MonitorCollector {
    sys: System,
    networks: Networks,
    disks: Disks,
    prev_rx: std::collections::HashMap<String, u64>,
    prev_tx: std::collections::HashMap<String, u64>,
    last_collect_at: Option<std::time::Instant>,
    #[cfg(target_os = "windows")]
    windows_procs: WindowsProcessSampler,
}

impl MonitorCollector {
    pub fn new() -> Self {
        // sysinfo caches one /proc/*/stat descriptor per process/task by default.
        // This monitor refreshes every two seconds, so reopening those files is
        // preferable to retaining thousands of descriptors on large systems.
        sysinfo::set_open_files_limit(0);

        let mut sys = System::new();
        sys.refresh_cpu_all();
        sys.refresh_memory();
        let networks = Networks::new_with_refreshed_list();
        let disks = Disks::new_with_refreshed_list();
        Self {
            sys,
            networks,
            disks,
            prev_rx: std::collections::HashMap::new(),
            prev_tx: std::collections::HashMap::new(),
            last_collect_at: None,
            #[cfg(target_os = "windows")]
            windows_procs: WindowsProcessSampler::new(),
        }
    }

    pub fn collect(&mut self) -> MonitorData {
        self.sys.refresh_cpu_all();
        self.sys.refresh_memory();
        #[cfg(not(target_os = "windows"))]
        self.sys
            .refresh_processes_specifics(ProcessesToUpdate::All, true, process_refresh_kind());
        self.networks.refresh(true);
        self.disks.refresh(true);

        // CPU
        let cpu_percent = self.sys.global_cpu_usage();
        // ARM 板卡（如 RK3588S BMC）的内核 /proc/cpuinfo 没有 `model name`，
        // sysinfo 的 brand 会是空串或 unknown；此时退回设备树型号。
        let cpu_name = self
            .sys
            .cpus()
            .first()
            .map(|cpu| cpu.brand().trim().to_string())
            .filter(|brand| !brand.is_empty() && !brand.eq_ignore_ascii_case("unknown"))
            .unwrap_or_else(|| local_cpu_name_fallback().to_string());

        // Memory
        let memory_used = self.sys.used_memory();
        let memory_total = self.sys.total_memory();
        let memory_percent = if memory_total > 0 {
            (memory_used as f32 / memory_total as f32) * 100.0
        } else {
            0.0
        };
        let memory_text = format!(
            "{} / {}",
            format_bytes(memory_used),
            format_bytes(memory_total)
        );

        // Swap
        let swap_used = self.sys.used_swap();
        let swap_total = self.sys.total_swap();
        let swap_percent = if swap_total > 0 {
            (swap_used as f32 / swap_total as f32) * 100.0
        } else {
            0.0
        };
        let swap_text = format!("{} / {}", format_bytes(swap_used), format_bytes(swap_total));

        // Uptime
        let uptime_text = format_uptime(System::uptime());

        // Load
        let load = System::load_average();
        let load_text = format!("{:.2}, {:.2}, {:.2}", load.one, load.five, load.fifteen);

        // Disks
        let mut disk_items = Vec::new();
        for disk in self.disks.list() {
            let mount = disk.mount_point().to_string_lossy().to_string();
            let total = disk.total_space();
            let avail = disk.available_space();
            if total == 0 {
                continue;
            }
            let used = total - avail;
            let percent = ((used as f64 / total as f64) * 100.0) as u8;
            disk_items.push(DiskItem {
                mount,
                avail: format_bytes(avail),
                size: format_bytes(total),
                percent,
            });
        }
        // Filter out tiny/virtual filesystems
        disk_items.retain(|d| {
            !d.mount.starts_with("/snap")
                && !d.mount.starts_with("/sys")
                && !d.mount.starts_with("/run")
                && d.size != "0K"
        });

        // Processes (keep a bounded list; the process page re-sorts locally).
        #[cfg(target_os = "windows")]
        let (processes, zombie_processes, process_stats) =
            self.windows_procs.collect(self.sys.cpus().len());

        #[cfg(not(target_os = "windows"))]
        let (processes, zombie_processes, process_stats) = {
            let mut process_stats = ProcessStats::default();
            for process in self.sys.processes().values() {
                process_stats.record_state(local_process_state(process.status()));
            }
            let mut processes: Vec<ProcessInfo> = self
                .sys
                .processes()
                .values()
                .map(|p| {
                    let resident_mem = process_resident_memory(p.pid().as_u32(), p);
                    let name = truncate_process_text(&p.name().to_string_lossy(), 1024);
                    ProcessInfo {
                        pid: p.pid().as_u32(),
                        user: truncate_process_text(
                            &p.user_id()
                                .map(|user| format!("{user:?}"))
                                .unwrap_or_default(),
                            256,
                        ),
                        state: local_process_state(p.status()).to_string(),
                        mem_mb: "—".to_string(),
                        mem_bytes: 0,
                        resident_mem_mb: format_bytes(resident_mem),
                        resident_mem_bytes: resident_mem,
                        cpu: p.cpu_usage(),
                        name: name.clone(),
                        command: {
                            let command = p
                                .cmd()
                                .iter()
                                .map(|part| part.to_string_lossy())
                                .collect::<Vec<_>>()
                                .join(" ");
                            if command.is_empty() {
                                name
                            } else {
                                truncate_process_text(&command, 8 * 1024)
                            }
                        },
                        start_time: format_process_start_time(p.start_time()),
                    }
                })
                .collect();
            let zombie_processes = processes
                .iter()
                .filter(|process| process.state.starts_with('Z'))
                .take(200)
                .cloned()
                .collect();
            processes.sort_by(|a, b| {
                b.cpu
                    .partial_cmp(&a.cpu)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            processes.truncate(100);
            // Only enrich the bounded list. Reading one small status record per displayed process
            // avoids scanning smaps and keeps the two-second monitor refresh inexpensive.
            for info in &mut processes {
                let Some(process) = self.sys.process(Pid::from_u32(info.pid)) else {
                    continue;
                };
                if let Some(bytes) = collect_process_application_memory(info.pid, process) {
                    info.mem_mb = format_bytes(bytes);
                    info.mem_bytes = bytes;
                }
            }
            (processes, zombie_processes, process_stats)
        };

        // Network
        let now = std::time::Instant::now();
        // 按需休眠恢复后的首轮采样间隔可能远超 2 秒，若直接按固定 /2 计算会制造假流量尖峰；
        // 仅在连续采样窗口（0.25s~10s）内按真实时间间隔换算速率，否则刷新基线并归零。
        let net_elapsed_secs = self
            .last_collect_at
            .map(|prev| now.saturating_duration_since(prev).as_secs_f64())
            .filter(|secs| (0.25..=10.0).contains(secs));
        self.last_collect_at = Some(now);
        let mut net_interfaces = Vec::new();
        let mut next_rx = std::collections::HashMap::with_capacity(self.networks.list().len());
        let mut next_tx = std::collections::HashMap::with_capacity(self.networks.list().len());
        for (name, data) in self.networks.list() {
            let rx = data.total_received();
            let tx = data.total_transmitted();
            let prev_r = self.prev_rx.get(name).copied().unwrap_or(rx);
            let prev_t = self.prev_tx.get(name).copied().unwrap_or(tx);
            let (rx_rate, tx_rate) = match net_elapsed_secs {
                Some(secs) => (
                    (rx.saturating_sub(prev_r) as f64 / secs) as u64,
                    (tx.saturating_sub(prev_t) as f64 / secs) as u64,
                ),
                None => (0, 0),
            };
            next_rx.insert(name.clone(), rx);
            next_tx.insert(name.clone(), tx);
            net_interfaces.push(NetIfaceInfo {
                name: name.clone(),
                rx_rate,
                tx_rate,
            });
        }
        self.prev_rx = next_rx;
        self.prev_tx = next_tx;
        // Sort by name, filter out lo
        net_interfaces.retain(|n| n.name != "lo");
        net_interfaces.sort_by(|a, b| a.name.cmp(&b.name));
        let preferred_net_interface = detect_preferred_network_interface(&net_interfaces);

        MonitorData {
            cpu_percent,
            cpu_name,
            memory_used,
            memory_total,
            memory_text,
            memory_percent,
            swap_used,
            swap_total,
            swap_text,
            swap_percent,
            uptime_text,
            load_text,
            disk_items,
            processes,
            zombie_processes,
            process_stats,
            net_interfaces,
            preferred_net_interface,
        }
    }
}

fn is_virtual_network_interface(name: &str) -> bool {
    name == "lo"
        || name.starts_with("br-")
        || name.starts_with("docker")
        || name.starts_with("veth")
        || name.starts_with("virbr")
        || name.starts_with("tun")
        || name.starts_with("tap")
}

fn detect_preferred_network_interface(interfaces: &[NetIfaceInfo]) -> Option<String> {
    let contains = |name: &str| interfaces.iter().any(|interface| interface.name == name);
    let routed = platform_default_interface().filter(|name| contains(name));
    if routed.is_some() {
        return routed;
    }

    #[cfg(target_os = "linux")]
    if let Some(interface) = interfaces.iter().find(|interface| {
        !is_virtual_network_interface(&interface.name) && linux_interface_link_up(&interface.name)
    }) {
        return Some(interface.name.clone());
    }

    interfaces
        .iter()
        .find(|interface| !is_virtual_network_interface(&interface.name))
        .or_else(|| interfaces.first())
        .map(|interface| interface.name.clone())
}

#[cfg(target_os = "linux")]
fn platform_default_interface() -> Option<String> {
    let routes = std::fs::read_to_string("/proc/net/route").ok()?;
    routes.lines().skip(1).find_map(|line| {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        (fields.len() >= 4 && fields[1] == "00000000").then(|| fields[0].to_string())
    })
}

#[cfg(target_os = "linux")]
fn linux_interface_link_up(name: &str) -> bool {
    let root = std::path::Path::new("/sys/class/net").join(name);
    std::fs::read_to_string(root.join("carrier")).is_ok_and(|value| value.trim() == "1")
        || std::fs::read_to_string(root.join("operstate"))
            .is_ok_and(|value| matches!(value.trim(), "up" | "unknown"))
}

#[cfg(target_os = "macos")]
fn platform_default_interface() -> Option<String> {
    let output = std::process::Command::new("route")
        .args(["-n", "get", "default"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.trim().strip_prefix("interface:").map(str::trim))
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

#[cfg(target_os = "windows")]
fn platform_default_interface() -> Option<String> {
    // Query the active route through IP Helper instead of launching PowerShell on
    // every monitor refresh.  Spawning a shell here creates a visible console
    // window on some Windows configurations and needlessly churns short-lived
    // powershell.exe processes.
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetBestInterface, GetIfEntry2, MIB_IF_ROW2,
    };

    let mut interface_index = 0u32;
    // 8.8.8.8 follows the default route while avoiding the loopback route that
    // an unspecified destination (0.0.0.0) can select on some systems.
    let route_status = unsafe { GetBestInterface(0x0808_0808, &mut interface_index) };
    if route_status != 0 || interface_index == 0 {
        return None;
    }

    let mut row = MIB_IF_ROW2::default();
    row.InterfaceIndex = interface_index;
    let entry_status = unsafe { GetIfEntry2(&mut row) };
    if entry_status != 0 {
        return None;
    }

    let length = row
        .Alias
        .iter()
        .position(|character| *character == 0)
        .unwrap_or(row.Alias.len());
    String::from_utf16(&row.Alias[..length])
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn platform_default_interface() -> Option<String> {
    None
}

fn local_process_state(status: ProcessStatus) -> &'static str {
    match status {
        ProcessStatus::Run => "R",
        ProcessStatus::Sleep | ProcessStatus::Idle => "S",
        ProcessStatus::Zombie => "Z",
        ProcessStatus::Stop | ProcessStatus::Tracing => "T",
        ProcessStatus::UninterruptibleDiskSleep => "D",
        ProcessStatus::Dead => "X",
        ProcessStatus::Wakekill | ProcessStatus::Waking => "W",
        ProcessStatus::Parked => "P",
        ProcessStatus::LockBlocked => "L",
        ProcessStatus::Unknown(_) => "?",
    }
}

fn truncate_process_text(value: &str, max: usize) -> String {
    if value.len() <= max {
        return value.to_string();
    }
    let mut boundary = max;
    while boundary > 0 && !value.is_char_boundary(boundary) {
        boundary -= 1;
    }
    value[..boundary].to_string()
}

fn bounded_process_text(value: &str, max_bytes: usize) -> String {
    let sanitized = value
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>();
    truncate_process_text(&sanitized, max_bytes)
}

#[cfg(test)]
#[path = "monitor/tests.rs"]
mod tests;
