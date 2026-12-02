use std::borrow::Cow;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Locale {
    Chinese,
    English,
}

static LOCALE: OnceLock<Locale> = OnceLock::new();

fn locale() -> Locale {
    *LOCALE.get_or_init(|| {
        let preferred = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|value| !value.trim().is_empty())
            .unwrap_or_default();
        let language = preferred
            .split(['.', '@'])
            .next()
            .unwrap_or_default()
            .replace('_', "-")
            .to_ascii_lowercase();
        if language.starts_with("zh") || (language.is_empty() && system_ui_is_chinese()) {
            Locale::Chinese
        } else {
            Locale::English
        }
    })
}

/// 未设置 LC_ALL/LC_MESSAGES/LANG 时的系统界面语言。Windows 从资源管理器启动时
/// 没有这些环境变量，改读系统显示语言；其他平台保持原行为（英文）。
#[cfg(target_os = "windows")]
fn system_ui_is_chinese() -> bool {
    // LANGID 低 10 位是主语言，0x04 = LANG_CHINESE（简体、繁体都算）
    let lang_id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    lang_id & 0x3ff == 0x04
}

#[cfg(not(target_os = "windows"))]
fn system_ui_is_chinese() -> bool {
    false
}

pub(crate) fn is_english() -> bool {
    locale() == Locale::English
}

pub(crate) fn tr<'a>(chinese: &'a str) -> Cow<'a, str> {
    if !is_english() {
        return Cow::Borrowed(chinese);
    }

    let english = match chinese {
        "连接到" => "Connect to",
        "请输入密码" => "Enter password",
        "取消" => "Cancel",
        "确认关闭" => "Confirm close",
        "仍然关闭" => "Close anyway",
        "最大化面板" => "Maximize pane",
        "还原面板" => "Restore pane",
        "最大化面板 (X)" => "Maximize pane (X)",
        "还原面板 (X)" => "Restore pane (X)",
        "关闭面板 (C)" => "Close pane (C)",
        "已最大化，点击还原" => "Maximized, click to restore",
        "终止进程" => "Terminate process",
        "复制 PID" => "Copy PID",
        "复制名称" => "Copy name",
        "复制命令行" => "Copy command line",
        "复制位置" => "Copy location",
        "确认终止进程" => "Confirm process termination",
        "确定要终止进程 {name}（PID {pid}）吗？" => "Terminate process {name} (PID {pid})?",
        "是" => "Yes",
        "否" => "No",
        "已向 PID {pid} 发送终止信号" => "Termination signal sent to PID {pid}",
        "终止 PID {pid} 失败：{error}" => "Failed to terminate PID {pid}: {error}",
        "无法读取该进程的可执行文件位置" => {
            "Unable to read the process executable location"
        }
        "无法读取进程位置：{error}" => "Unable to read the process location: {error}",
        "该进程不允许终止" => "This process cannot be terminated",
        "不允许终止系统进程" => "Refusing to terminate a system process",
        "不能终止当前应用自身" => "Refusing to terminate the current application",
        "本机进程不存在或无权读取" => "The process does not exist or cannot be read",
        "进程已退出或 PID 已被复用，已取消终止" => {
            "The process exited or its PID was reused; termination cancelled"
        }
        "发送终止信号失败（权限不足或进程已退出）" => {
            "Failed to send the termination signal (permission denied or process exited)"
        }
        "远端监控尚未连接，请稍后重试" => {
            "Remote monitoring is not connected yet; try again later"
        }
        "连接配置已保存，但密码保存失败：{error}" => {
            "Connection saved, but the password could not be stored: {error}"
        }
        "不支持的链接类型" => "Unsupported link type",
        "终止进程失败（退出码 {code}）" => {
            "Failed to terminate the process (exit code {code})"
        }
        "终止进程失败（退出码 {code}）：{message}" => {
            "Failed to terminate the process (exit code {code}): {message}"
        }
        "标签页「{label}」中仍有程序正在运行：{programs}。关闭后会终止这些程序。" => {
            "\"{label}\" still has running programs: {programs}. Closing will terminate them."
        }
        "以下标签页中仍有程序正在运行：{tabs}。关闭后会终止这些程序。" => {
            "These tabs still have running programs: {tabs}. Closing will terminate them."
        }
        "连接" => "Connect",
        "命令输入:" => "Command:",
        "输入命令后回车发送到终端" => "Enter a command and press Enter to send it to the terminal",
        "命令历史" => "Command history",
        "收藏命令" => "Favorite commands",
        "确认清空所有命令历史？" => "Clear all command history?",
        "清空" => "Clear",
        "暂无历史记录" => "No command history yet",
        "点击填入输入框" => "Click to fill the input",
        "执行" => "Run",
        "复制" => "Copy",
        "删除" => "Delete",
        "收藏" => "Add to favorites",
        "连接管理" => "Connections",
        "+ 新建 SSH 连接" => "+ New SSH connection",
        "波特率" => "Baud rate",
        "正在扫描串口…" => "Scanning serial ports…",
        "未发现串口设备" => "No serial devices found",
        "设备" => "Device",
        "型号" => "Model",
        "硬件 SN" => "Hardware SN",
        "无" => "None",
        "命令提示符" => "Command Prompt",
        "▼ 隐藏文件管理器" => "▼ Hide file manager",
        "▲ 显示文件管理器" => "▲ Show file manager",
        "本地" => "Local",
        "远端" => "Remote",
        "＋目录" => "+ Directory",
        "＋文件" => "+ File",
        "上级目录" => "Parent directory",
        "确认删除" => "Confirm deletion",
        "确定删除连接 {label} 吗？" => "Delete connection {label}?",
        "新建文件" => "New file",
        "新建目录" => "New folder",
        "创建" => "Create",
        "加载中…" => "Loading…",
        "搜索配色方案…" => "Search themes…",
        "标签名称" => "Tab name",
        "工具" => "Tools",
        "隐藏侧边栏" => "Hide sidebar",
        "最小化" => "Minimize",
        "最大化 / 还原" => "Maximize / Restore",
        "远端进程" => "Remote processes",
        "串口连接失败" => "Serial connection failed",
        "重新连接串口" => "Reconnect serial port",
        "断开串口" => "Disconnect serial port",
        "输入 SSH 密码" => "Enter SSH password",
        "全选" => "Select all",
        "清空缓存" => "Clear scrollback",
        "终端主题" => "Terminal theme",
        "⏹ 停止录制日志" => "⏹ Stop log recording",
        "⏺ 开始录制日志" => "⏺ Start log recording",
        "⏹ 停止录屏" => "⏹ Stop recording",
        "⏺ 开始录屏" => "⏺ Start recording",
        "▶ 回放录屏" => "▶ Play recording",
        "关闭面板" => "Close pane",
        "知道了" => "Got it",
        "共" => "Total",
        "运行" => "Running",
        "休眠" => "Sleeping",
        "僵尸" => "Zombie",
        "停止" => "Stopped",
        "应用内存" => "App memory",
        "驻留内存" => "Resident memory",
        "状态" => "Status",
        "启动时间" => "Start time",
        "工作目录" => "Working directory",
        "完整命令行" => "Full command line",
        "环境变量不可用或无读取权限" => "Environment variables are unavailable or access is denied",
        "基本信息" => "Basic information",
        "祖先链" => "Ancestor chain",
        "搜索进程、命令、PID 或用户…" => "Search processes, commands, PID, or user…",
        "立即刷新当前目标的进程快照" => "Refresh the current process snapshot now",
        "在独立弹窗中查看僵尸进程" => "View zombie processes in a separate window",
        "检测到 {total} 个僵尸进程" => "Detected {total} zombie processes",
        "僵尸进程已经退出，但仍等待父进程回收。请优先检查其父进程。" => "Zombie processes have exited but are waiting for their parent to reap them. Check the parent process first.",
        "正在加载僵尸进程快照…" => "Loading zombie process snapshot…",
        "当前没有僵尸进程" => "No zombie processes",
        "统计已检测到僵尸进程，详细列表将在下一次监控刷新后显示" => "Zombie processes were detected. Details will appear after the next monitor refresh.",
        "僵尸进程" => "Zombie processes",
        "进程详情" => "Process details",
        "正在加载进程详情…" => "Loading process details…",
        "关闭详情并清理敏感数据" => "Close details and clear sensitive data",
        "复制全部" => "Copy all",
        "复制当前进程展示的全部取证信息" => "Copy all process information shown here",
        "环境变量" => "Environment variables",
        "祖先链:" => "Ancestor chain:",
        "不可读取（权限不足或进程已退出）" => "Unavailable (insufficient permissions or the process has exited)",
        "暂无进程数据" => "No process data",
        "进程采集已成功，但当前列表为空" => "Process collection succeeded, but the list is empty.",
        "没有匹配的进程" => "No matching processes",
        "终端面板" => "Terminal pane",
        "搜索..." => "Search...",
        "搜索历史" => "Search history",
        "选择历史搜索项" => "Select a previous search",
        "区分大小写" => "Match case",
        "上一个 (Shift+Enter)" => "Previous (Shift+Enter)",
        "下一个 (Enter)" => "Next (Enter)",
        "关闭 (Esc)" => "Close (Esc)",
        "设置提示" => "Settings notice",
        "暂无打开的 SSH 连接" => "No open SSH connections",
        "命令会立即写入目标终端当前交互行并执行" => "The command is written to the target terminal’s current prompt and executed immediately",
        "发送" => "Send",
        "尚未创建隧道" => "No tunnels created yet",
        "创建本地端口转发" => "Create local port forwarding",
        "仅监听 127.0.0.1" => "Listen on 127.0.0.1 only",
        "SSH 本地隧道" => "SSH local tunnels",
        "SSH 主机" => "SSH host",
        "本地端口" => "Local port",
        "远端主机" => "Remote host",
        "远端端口" => "Remote port",
        "移除" => "Remove",
        "连接中" => "Connecting",
        "运行中" => "Running",
        "关闭中" => "Closing",
        "已停止" => "Stopped",
        "失败" => "Failed",
        "终端外观" => "Terminal appearance",
        "配色方案" => "Theme",
        "ZMODEM 文件传输" => "ZMODEM file transfer",
        "启用" => "Enabled",
        "超时" => "Timeout",
        "过滤主题名称" => "Filter theme names",
        "字号减小 1px" => "Decrease font size by 1 px",
        "字号增大 1px" => "Increase font size by 1 px",
        "支持 ~；保存时要求展开后为绝对路径" => "Supports ~; the expanded path must be absolute when saved",
        "输入要发送的命令…" => "Enter a command to send…",
        "例如 8080" => "For example, 8080",
        "例如 80" => "For example, 80",
        "录屏文件路径" => "Recording file path",
        "当前没有可录制的终端" => "There is no terminal available to record",
        "录屏回放标签不能再次录制" => "A recording playback tab cannot be recorded again",
        "选择日志保存位置" => "Choose where to save the log",
        "文本日志" => "Text logs",
        "重播" => "Replay",
        "开始录屏" => "Start recording",
        "回放录屏" => "Recording playback",
        "asciicast 录屏" => "asciicast recordings",
        "选择录屏保存位置" => "Choose where to save the recording",
        "选择 asciicast 录屏文件" => "Choose an asciicast recording",
        "请输入录屏文件路径" => "Enter a recording file path",
        "取消全选" => "Deselect all",
        "尚未连接" => "Not connected",
        "无可用主机" => "No available hosts",
        "请选择一个已保存的 SSH 主机" => "Select a saved SSH host",
        "隧道列表 · {}" => "Tunnels · {}",
        "允许发送和接收" => "Allow sending and receiving files",
        "检测远端 sz" => "Detect remote sz",
        "接收" => "Receive",
        "准备中" => "Preparing",
        "传输中" => "Transferring",
        "正在取消" => "Cancelling",
        "已完成" => "Completed",
        "已取消" => "Cancelled",
        "网卡" => "Network interface",
        "全部" => "All",
        "本地地址" => "Local address",
        "远端地址" => "Remote address",
        "正在加载网络连接…" => "Loading network connections…",
        "正在刷新网络连接…" => "Refreshing network connections…",
        "通过当前监控连接立即刷新网络详情" => "Refresh network details now using the current monitoring connection",
        "Shell 环境" => "Shell environment",
        "导入配置" => "Import configuration",
        "导出配置" => "Export configuration",
        "SSH 密钥管理" => "SSH key manager",
        "新建连接" => "New connection",
        "暂无连接" => "No connections yet",
        "新建会话" => "New session",
        "编辑属性" => "Edit properties",
        "关闭" => "Close",
        "新建标签页" => "New tab",
        "下一个标签页" => "Next tab",
        "上一个标签页" => "Previous tab",
        "批量命令" => "Batch commands",
        "SSH 隧道" => "SSH tunnels",
        "设置" => "Settings",
        "调试日志" => "Debug log",
        "重命名" => "Rename",
        "复制标签页" => "Duplicate tab",
        "重新连接" => "Reconnect",
        "关闭其他" => "Close others",
        "关闭标签页" => "Close tab",
        "新建本地终端" => "New local terminal",
        "重命名标签页" => "Rename tab",
        "确定" => "Confirm",
        "暂无终端。点击 + 新建一个。" => "No terminal yet. Click + to create one.",
        "按 Enter 重新连接" => "Press Enter to reconnect",
        "终端进程已退出" => "Terminal process exited",
        "按 Enter 重新打开终端" => "Press Enter to reopen the terminal",
        "SSH 连接已断开" => "SSH connection closed",
        "串口连接已断开" => "Serial connection closed",
        "重新打开" => "Reopen",
        "重新打开终端失败：{error}" => "Failed to reopen the terminal: {error}",
        "取消重连" => "Cancel reconnect",
        "本机" => "This device",
        "暗色默认" => "Dark Default",
        "平台占用（PSS）" => "Platform memory (PSS)",
        "平台占用（私有提交）" => "Platform memory (private commit)",
        "平台占用（物理足迹）" => "Platform memory (physical footprint)",
        "名称" => "Name",
        "主机地址" => "Host address",
        "端口" => "Port",
        "用户名" => "Username",
        "认证方式" => "Authentication",
        "密码" => "Password",
        "密钥文件" => "Key file",
        "分组" => "Group",
        "编辑连接" => "Edit connection",
        "保存并连接" => "Save and connect",
        "串口设备" => "Serial devices",
        "扫描中..." => "Scanning...",
        "用户" => "User",
        "内存" => "Memory",
        "运行时间" => "Uptime",
        "系统负载" => "System load",
        "资源" => "Resources",
        "网络" => "Network",
        "终端" => "Terminal",
        "外观" => "Appearance",
        "快捷键" => "Shortcuts",
        "文件传输" => "File transfer",
        "关于" => "About",
        "关于 LiteTerm" => "About LiteTerm",
        "版本" => "Version",
        "操作系统" => "Operating system",
        "主机名" => "Hostname",
        "显示侧边栏" => "Show sidebar",
        "显示文件管理器" => "Show file manager",
        "默认下载目录" => "Default download directory",
        "连接超时 (秒)" => "Connection timeout (seconds)",
        "默认字符集" => "Default character encoding",
        "启用 ZMODEM" => "Enable ZMODEM",
        "自动检测" => "Detect automatically",
        "下载目录" => "Download directory",
        "超时时间 (秒)" => "Timeout (seconds)",
        "保存" => "Save",
        "加载中..." => "Loading...",
        "本地文件" => "Local files",
        "远程文件" => "Remote files",
        "刷新" => "Refresh",
        "搜索" => "Search",
        "文件名" => "File name",
        "大小" => "Size",
        "类型" => "Type",
        "修改时间" => "Modified",
        "文件夹" => "Folders",
        "已连接" => "Connected",
        "未连接" => "Disconnected",
        "进程" => "Processes",
        "系统日志" => "System log",
        "网络连接" => "Network connections",
        "进程流量" => "Process traffic",
        "每 2 秒自动刷新" => "Auto refresh every 2s",
        "暂无进程流量" => "No process traffic",
        "↑ 速率" => "↑ Rate",
        "↓ 速率" => "↓ Rate",
        "总速率" => "Total rate",
        "当前平台暂不支持连接列表" => "Connection list is not supported on this platform",
        "需要以管理员身份运行才能读取进程流量" => {
            "Run as administrator to read process traffic"
        }
        "暂停" => "Pause",
        "播放" => "Play",
        "完成" => "Done",
        "粘贴" => "Paste",
        "已复制" => "Copied",
        "生成中..." => "Generating...",
        "生成新密钥" => "Generate new key",
        "语言" => "Language",
        "水平分屏" => "Split horizontally",
        "垂直分屏" => "Split vertically",
        "水平分屏 (H)" => "Split horizontally (H)",
        "垂直分屏 (V)" => "Split vertically (V)",
        "水平分屏（串口不支持） (H)" => "Split horizontally (serial unsupported) (H)",
        "垂直分屏（串口不支持） (V)" => "Split vertically (serial unsupported) (V)",
        "清屏" => "Clear terminal",
        "重连失败" => "Reconnect failed",
        "设置已保存并应用" => "Settings saved and applied",
        "未保存的修改已撤销" => "Unsaved changes discarded",
        "字体族不能为空" => "Font family cannot be empty",
        "文件管理器高度必须在 120 到 600 之间" => "File manager height must be between 120 and 600",
        "并发传输数必须在 1 到 8 之间" => "Concurrent transfers must be between 1 and 8",
        "SSH 连接超时必须在 1 到 300 秒之间" => "SSH connection timeout must be between 1 and 300 seconds",
        "SSH Keepalive 间隔不能超过 3600 秒" => "SSH keepalive interval cannot exceed 3600 seconds",
        "SSH 默认字符集无效" => "Invalid default SSH character encoding",
        "字体、配色与行为" => "Fonts, themes, and behavior",
        "界面与布局" => "Interface and layout",
        "键盘操作" => "Keyboard controls",
        "连接与字符集" => "Connections and character encoding",
        "下载与并发" => "Downloads and concurrency",
        "终端文件传输" => "Terminal file transfer",
        "版本与运行环境" => "Version and runtime environment",
        "● 有尚未保存的修改" => "● You have unsaved changes",
        "保存设置" => "Save settings",
        "撤销修改" => "Discard changes",
        "终端体验" => "Terminal experience",
        "管理字体、字号、配色和终端行为。" => "Manage fonts, font size, themes, and terminal behavior.",
        "界面外观" => "Interface appearance",
        "调整侧边栏与文件管理器的布局。" => "Adjust the sidebar and file manager layout.",
        "点击录入新的组合键，冲突会在保存前提示。" => "Press a new key combination. Conflicts are reported before saving.",
        "SSH 连接" => "SSH connections",
        "配置新连接默认使用的超时、保活与字符集。" => "Set default timeouts, keepalive, and character encoding for new connections.",
        "管理默认下载位置、并发任务和失败重试。" => "Manage the default download location, concurrent tasks, and retries.",
        "配置终端内文件传输检测和接收行为。" => "Configure terminal file transfer detection and receiving.",
        "Native 多协议终端与远程管理工具。" => "A native multi-protocol terminal and remote management tool.",
        "字体与字号" => "Font and size",
        "选择适合长时间使用的等宽字体。" => "Choose a monospace font suited to long sessions.",
        "字体族" => "Font family",
        "用于终端网格渲染" => "Used to render the terminal grid",
        "字号" => "Font size",
        "终端配色" => "Terminal theme",
        "搜索并预览 191 套内置终端主题。" => "Search and preview 191 built-in terminal themes.",
        "终端行为" => "Terminal behavior",
        "控制光标状态与本地滚动历史。" => "Control cursor behavior and local scrollback history.",
        "光标闪烁" => "Blinking cursor",
        "让当前输入位置更加醒目" => "Make the current input position easier to see",
        "滚动历史" => "Scrollback history",
        "终端保留的最大历史行数" => "Maximum number of lines retained by the terminal",
        " 行" => " lines",
        "工作区布局" => "Workspace layout",
        "尺寸修改实时预览，保存后持久化。" => "Size changes are previewed immediately and saved when applied.",
        "连接与系统监控区域" => "Connection and system monitoring area",
        "侧边栏宽度" => "Sidebar width",
        "SSH 标签底部的本地/远端双栏" => "Local and remote panes below SSH tabs",
        "文件管理器高度" => "File manager height",
        "展开后的默认高度" => "Default height when expanded",
        "键盘映射" => "Keyboard shortcuts",
        "点击右侧按钮后直接按下新的组合键；Esc 取消录入。" => "Click the button, then press a key combination. Press Esc to cancel.",
        "等待按键…" => "Waiting for keys…",
        "重新录入" => "Record again",
        "固定快捷键" => "Fixed shortcuts",
        "以下快捷键固定，不可在设置中修改。" => {
            "These shortcuts are fixed and cannot be changed here."
        }
        "最大化/还原面板" => "Maximize / restore pane",
        "切换分屏焦点" => "Focus split pane",
        "按方向切换标签页" => "Switch tabs by direction",
        "直达标签页" => "Jump to tab",
        "调整终端字号" => "Adjust terminal font size",
        "Ctrl+滚轮" => "Ctrl+Wheel",
        "全屏" => "Fullscreen",
        "终端右键菜单加速键" => "Terminal context menu keys",
        "连接默认值" => "Connection defaults",
        "仅影响保存后新建立的 SSH 会话。" => "Applies only to new SSH sessions created after saving.",
        "建立 TCP/SSH 会话的最长等待时间" => "Maximum wait time for a TCP/SSH connection",
        " 秒" => " seconds",
        "0 表示禁用应用层保活" => "0 disables application-level keepalive",
        "新建连接使用的字符编码" => "Character encoding for new connections",
        "传输策略" => "Transfer policy",
        "适用于文件管理器与批量传输任务。" => "Applies to file manager and batch transfer tasks.",
        "本地接收文件的默认位置" => "Default location for files received locally",
        "选择默认下载目录" => "Choose the default download directory",
        "断点续传阈值" => "Resume threshold",
        "超过该大小时启用续传检查" => "Check for resumable transfers above this size",
        "单个任务失败后的自动重试" => "Automatic retries after a task fails",
        "同时运行的文件任务" => "File tasks running at the same time",
        "接收与检测" => "Receiving and detection",
        "ZMODEM 在终端输出中识别 sz/rz 协议帧。" => "ZMODEM detects sz/rz protocol frames in terminal output.",
        "允许终端发送和接收文件" => "Allow the terminal to send and receive files",
        "自动接收" => "Receive automatically",
        "检测远端 sz 后打开接收流程" => "Open the receive flow when remote sz is detected",
        "支持使用 ~/Downloads 形式" => "Accepts paths such as ~/Downloads",
        "无数据活动时中止任务" => "Stop the transfer after a period of inactivity",
        "轻量、跨平台的多协议终端工作区。" => "A lightweight, cross-platform workspace for multiple terminal protocols.",
        "配置保存在用户配置目录中，写入采用临时文件与原子替换，避免异常退出造成配置损坏。" => "Settings are saved in your user configuration directory using a temporary file and atomic replacement to prevent corruption.",
        "搜索已安装的等宽字体…" => "Search installed monospace fonts…",
        "没有匹配的系统等宽字体" => "No matching system monospace fonts",
        "自定义字体族（系统列表未收录时使用）" => "Custom font family (used when it is not in the system list)",
        "例如 {}" => "For example, {}",
        "选择一个已存在的目录" => "Choose an existing directory",
        "浏览…" => "Browse…",
        "新建 SSH 连接" => "New SSH connection",
        "标签:" => "Label:",
        "主机:" => "Host:",
        "端口:" => "Port:",
        "用户名:" => "Username:",
        "认证:" => "Authentication:",
        "密钥" => "Key",
        "密钥路径:" => "Key path:",
        "选择 SSH 私钥文件" => "Choose an SSH private key",
        "密码:" => "Password:",
        "X11 转发" => "X11 forwarding",
        "信任此连接（等同 ssh -Y，仅用于可信服务器）" => {
            "Trust this connection (ssh -Y; trusted servers only)"
        }
        "需要本机 X server 与 xauth；远端 sshd 需开启 X11Forwarding。" => {
            "Requires a local X server and xauth; the remote sshd must enable X11Forwarding."
        }
        "受信任的 X11 转发允许远端程序读取本机其他 X 客户端数据并注入输入。" => {
            "Trusted X11 forwarding lets remote programs read other local X clients' data and inject input."
        }
        "当前平台暂不支持 X11 转发" => "X11 forwarding is not supported on this platform yet",
        "X11 转发未启用：" => "X11 forwarding unavailable: ",
        "分组:" => "Group:",
        "+ 新建分组" => "+ New group",
        "新分组名:" => "New group name:",
        "仅保存" => "Save only",
        "主机不能为空" => "Host cannot be empty",
        "端口格式无效" => "Invalid port format",
        "分组名不能为空" => "Group name cannot be empty",
        "已有密钥" => "Existing keys",
        "类型:" => "Type:",
        "ed25519 (推荐)" => "ed25519 (recommended)",
        "备注:" => "Note:",
        "生成密钥" => "Generate key",
        "无法获取用户目录" => "Could not find the user directory",
        "命令输入" => "Command input",
        "命令历史（{}）" => "Command history ({})",
        "清空历史" => "Clear history",
        "历史记录" => "History",
        "收藏命令（{}）" => "Favorite commands ({})",
        "命令收藏" => "Favorite commands",
        "暂无收藏。可在历史或快捷命令右键加入。" => "No favorites yet. Add one from History or the shortcut menu.",
        "取消收藏" => "Remove favorite",
        "移除收藏" => "Remove favorite",
        "立即执行" => "Run now",
        "添加快捷命令" => "Add command shortcut",
        "编辑快捷命令" => "Edit command shortcut",
        "加入收藏" => "Add to favorites",
        "标签" => "Label",
        "显示名称，最多 20 字" => "Display name, up to 20 characters",
        "发送到终端的命令" => "Command to send to the terminal",
        "请输入标签名称" => "Enter a label",
        "请输入命令内容" => "Enter a command",
        "搜索连接…" => "Search connections…",
        "搜索连接" => "Search connections",
        "交换" => "Swap",
        "CPU" => "CPU",
        "使用率" => "Usage",
        "可用/总量" => "Available / total",
        "挂载点" => "Mount point",
        _ => {
            for (prefix, translation) in [
                ("已开始录屏，停止后保存到：", "Recording started. Stop to save to: "),
                ("已开始录制日志：", "Log recording started: "),
                ("日志已保存到：", "Log saved to: "),
                ("录屏已保存到：", "Recording saved to: "),
                ("保存侧边栏宽度失败：", "Failed to save sidebar width: "),
                ("加载进程列表失败：", "Failed to load process list: "),
                ("加载进程详情失败：", "Failed to load process details: "),
                ("⚠ 当前显示的是上次成功快照，数据可能已过期：", "⚠ Showing the last successful snapshot; data may be stale: "),
                ("加载网络连接失败：", "Failed to load network connections: "),
                ("⚠ 当前显示的是上次成功结果，刷新失败：", "⚠ Showing the last successful result; refresh failed: "),
            ] {
                if let Some(rest) = chinese.strip_prefix(prefix) {
                    return Cow::Owned(format!("{translation}{rest}"));
                }
            }
            if let Some(rest) = chinese.strip_prefix("未找到配色方案：") {
                return Cow::Owned(format!("Theme not found: {rest}"));
            }
            if let Some(rest) = chinese.strip_prefix("默认下载目录无效：") {
                return Cow::Owned(format!("Invalid default download directory: {rest}"));
            }
            if let Some(rest) = chinese.strip_prefix("ZMODEM 下载目录无效：") {
                return Cow::Owned(format!("Invalid ZMODEM download directory: {rest}"));
            }
            if let Some(rest) = chinese.strip_prefix("字号必须在 ") {
                if let Some(range) = rest.strip_suffix(" 之间") {
                    return Cow::Owned(format!("Font size must be between {}", range.replace(" 到 ", " and ")));
                }
            }
            if let Some(rest) = chinese.strip_prefix("滚动历史必须在 ") {
                if let Some(range) = rest.strip_suffix(" 行之间") {
                    return Cow::Owned(format!("Scrollback history must be between {} lines", range.replace(" 到 ", " and ")));
                }
            }
            if let Some(rest) = chinese.strip_prefix("侧边栏宽度必须在 ") {
                if let Some(range) = rest.strip_suffix(" 之间") {
                    return Cow::Owned(format!("Sidebar width must be between {}", range.replace(" 到 ", " and ")));
                }
            }
            return Cow::Borrowed(chinese);
        }
    };
    Cow::Borrowed(english)
}
