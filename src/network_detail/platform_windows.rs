use std::collections::{BTreeMap, HashMap};
use std::mem::{offset_of, size_of};
use std::net::Ipv4Addr;
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetPerTcpConnectionEStats, SetPerTcpConnectionEStats,
    TCP_ESTATS_DATA_ROD_v0, TCP_ESTATS_DATA_RW_v0, TcpConnectionEstatsData, MIB_TCPROW_LH,
    MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_LISTEN, TCP_TABLE_OWNER_PID_ALL,
};

use super::{NetConnection, NetworkDetailSnapshot, ProcessTraffic};

/// AF_INET 的值；这里不引入 WinSock feature，直接使用常量。
const AF_INET: u32 = 2;

/// Windows 本机采集：GetExtendedTcpTable 枚举 IPv4 TCP 连接（含 owning pid），
/// 再用 GetPerTcpConnectionEStats 读取每条连接的累计收发字节，按 PID 聚合。
///
/// 启用 EStats 需要管理员权限；普通权限下仍返回连接列表，并在
/// `process_traffic_error` 中给出提示，界面显示为“需要以管理员身份运行”。
pub(crate) fn collect_local() -> Result<NetworkDetailSnapshot, String> {
    let rows = enumerate_ipv4_connections()?;
    // 按 PID 缓存进程名，直接走 Win32 QueryFullProcessImageNameW（自动 CloseHandle），
    // 避免 sysinfo 在 Windows 上通过 CreateToolhelp32Snapshot 泄漏快照句柄。
    let mut name_cache: HashMap<u32, String> = HashMap::new();

    let mut connections = Vec::with_capacity(rows.len());
    let mut totals: BTreeMap<u32, (String, u64, u64)> = BTreeMap::new();
    let mut access_denied = false;

    for row in &rows {
        let process = process_name(&mut name_cache, row.dwOwningPid);
        connections.push(NetConnection {
            state: tcp_state_name(row.dwState),
            local_address: ipv4_endpoint(row.dwLocalAddr, row.dwLocalPort),
            remote_address: ipv4_endpoint(row.dwRemoteAddr, row.dwRemotePort),
            pid: Some(row.dwOwningPid),
            process: process.clone(),
        });
        if row.dwOwningPid == 0 || row.dwState == MIB_TCP_STATE_LISTEN as u32 || access_denied {
            continue;
        }
        match read_connection_bytes(row) {
            Ok(Some((sent, received))) => {
                let entry = totals
                    .entry(row.dwOwningPid)
                    .or_insert_with(|| (process, 0, 0));
                entry.1 = entry.1.saturating_add(sent);
                entry.2 = entry.2.saturating_add(received);
            }
            Ok(None) => {}
            Err(StatsError::AccessDenied) => access_denied = true,
            Err(StatsError::Other) => {}
        }
    }

    let process_traffic = if access_denied {
        Vec::new()
    } else {
        totals
            .into_iter()
            .filter(|(_, (_, sent, received))| *sent > 0 || *received > 0)
            .map(
                |(pid, (process, bytes_sent, bytes_received))| ProcessTraffic {
                    pid,
                    process,
                    bytes_sent,
                    bytes_received,
                },
            )
            .collect()
    };
    let process_traffic_error =
        access_denied.then(|| "需要以管理员身份运行才能读取进程流量".to_string());

    Ok(NetworkDetailSnapshot {
        interface_addresses: BTreeMap::new(),
        connections,
        process_traffic,
        process_traffic_error,
        connections_supported: true,
    })
}

fn enumerate_ipv4_connections() -> Result<Vec<MIB_TCPROW_OWNER_PID>, String> {
    let mut size = 0_u32;
    let first = unsafe {
        GetExtendedTcpTable(
            ptr::null_mut(),
            &mut size,
            0,
            AF_INET,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    };
    if first == NO_ERROR && size == 0 {
        return Ok(Vec::new());
    }
    if first != ERROR_INSUFFICIENT_BUFFER && first != NO_ERROR {
        return Err(format!("枚举本机 TCP 连接失败（错误码 {first}）"));
    }
    if size == 0 {
        return Ok(Vec::new());
    }
    let mut buffer = vec![0_u8; size as usize];
    let second = unsafe {
        GetExtendedTcpTable(
            buffer.as_mut_ptr().cast(),
            &mut size,
            1,
            AF_INET,
            TCP_TABLE_OWNER_PID_ALL,
            0,
        )
    };
    if second != NO_ERROR {
        return Err(format!("读取本机 TCP 连接失败（错误码 {second}）"));
    }
    let count = unsafe { ptr::read_unaligned(buffer.as_ptr().cast::<u32>()) };
    let header = offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let row_size = size_of::<MIB_TCPROW_OWNER_PID>();
    let required = header
        .checked_add(count as usize * row_size)
        .ok_or_else(|| "TCP 连接表长度溢出".to_string())?;
    if buffer.len() < required {
        return Err("TCP 连接表长度不匹配".to_string());
    }
    let mut rows = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        let offset = header + index * row_size;
        let row = unsafe {
            ptr::read_unaligned(buffer.as_ptr().add(offset).cast::<MIB_TCPROW_OWNER_PID>())
        };
        rows.push(row);
    }
    Ok(rows)
}

enum StatsError {
    AccessDenied,
    Other,
}

fn read_connection_bytes(row: &MIB_TCPROW_OWNER_PID) -> Result<Option<(u64, u64)>, StatsError> {
    let mut lh = MIB_TCPROW_LH::default();
    lh.Anonymous.dwState = row.dwState;
    lh.dwLocalAddr = row.dwLocalAddr;
    lh.dwLocalPort = row.dwLocalPort;
    lh.dwRemoteAddr = row.dwRemoteAddr;
    lh.dwRemotePort = row.dwRemotePort;

    let rw = TCP_ESTATS_DATA_RW_v0 {
        EnableCollection: true,
    };
    let set_result = unsafe {
        SetPerTcpConnectionEStats(
            &lh,
            TcpConnectionEstatsData,
            (&rw as *const TCP_ESTATS_DATA_RW_v0).cast::<u8>(),
            0,
            size_of::<TCP_ESTATS_DATA_RW_v0>() as u32,
            0,
        )
    };
    if set_result == ERROR_ACCESS_DENIED {
        return Err(StatsError::AccessDenied);
    }
    if set_result != NO_ERROR {
        return Err(StatsError::Other);
    }

    let mut rw_out = TCP_ESTATS_DATA_RW_v0::default();
    let mut rod = TCP_ESTATS_DATA_ROD_v0::default();
    let get_result = unsafe {
        GetPerTcpConnectionEStats(
            &lh,
            TcpConnectionEstatsData,
            (&mut rw_out as *mut TCP_ESTATS_DATA_RW_v0).cast::<u8>(),
            0,
            size_of::<TCP_ESTATS_DATA_RW_v0>() as u32,
            ptr::null_mut(),
            0,
            0,
            (&mut rod as *mut TCP_ESTATS_DATA_ROD_v0).cast::<u8>(),
            0,
            size_of::<TCP_ESTATS_DATA_ROD_v0>() as u32,
        )
    };
    if get_result == ERROR_ACCESS_DENIED {
        return Err(StatsError::AccessDenied);
    }
    if get_result != NO_ERROR || !rw_out.EnableCollection {
        return Ok(None);
    }
    Ok(Some((rod.DataBytesOut, rod.DataBytesIn)))
}

fn process_name(cache: &mut HashMap<u32, String>, pid: u32) -> String {
    cache
        .entry(pid)
        .or_insert_with(|| crate::monitor::windows_query_process_name(pid).unwrap_or_default())
        .clone()
}

fn ipv4_endpoint(address: u32, port: u32) -> String {
    let ip = Ipv4Addr::from(address.to_ne_bytes());
    let port = u16::from_be(port as u16);
    format!("{ip}:{port}")
}

fn tcp_state_name(state: u32) -> String {
    match state as i32 {
        1 => "CLOSED",
        2 => "LISTEN",
        3 => "SYN-SENT",
        4 => "SYN-RCVD",
        5 => "ESTAB",
        6 => "FIN-WAIT1",
        7 => "FIN-WAIT2",
        8 => "CLOSE-WAIT",
        9 => "CLOSING",
        10 => "LAST-ACK",
        11 => "TIME-WAIT",
        12 => "DELETE-TCB",
        _ => "UNKNOWN",
    }
    .to_string()
}
