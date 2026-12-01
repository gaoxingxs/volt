use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ListeningPort {
    pub protocol: &'static str,
    pub port: u16,
    pub pid: u32,
}

/// 收集指定根 PID 及其所有子孙进程当前正在监听的端口（TCP LISTEN）。
/// Windows / Linux 直接读取内核 API 或 `/proc`，不拉起外部子进程，耗时 < 1ms。
pub fn find_listening_ports_for_tree(root_pid: u32) -> Vec<ListeningPort> {
    if root_pid == 0 {
        return Vec::new();
    }

    #[cfg(target_os = "windows")]
    {
        windows_impl::find_ports(root_pid)
    }

    #[cfg(target_os = "linux")]
    {
        linux_impl::find_ports(root_pid)
    }

    #[cfg(target_os = "macos")]
    {
        macos_impl::find_ports(root_pid)
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        let _ = root_pid;
        Vec::new()
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    pub fn find_ports(root_pid: u32) -> Vec<ListeningPort> {
        let pids = collect_process_tree(root_pid);
        let mut results = BTreeSet::new();

        unsafe {
            let mut size: u32 = 0;
            GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut size,
                0,
                AF_INET as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
            if size > 0 {
                let mut buf = vec![0u8; size as usize];
                if GetExtendedTcpTable(
                    buf.as_mut_ptr() as *mut c_void,
                    &mut size,
                    0,
                    AF_INET as u32,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                ) == 0
                {
                    let table = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
                    let rows = std::slice::from_raw_parts(
                        table.table.as_ptr(),
                        table.dwNumEntries as usize,
                    );
                    for row in rows {
                        if pids.contains(&row.dwOwningPid) {
                            let port = u16::from_be(row.dwLocalPort as u16);
                            results.insert(ListeningPort {
                                protocol: "TCP",
                                port,
                                pid: row.dwOwningPid,
                            });
                        }
                    }
                }
            }

            let mut size6: u32 = 0;
            GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut size6,
                0,
                AF_INET6 as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
            if size6 > 0 {
                let mut buf = vec![0u8; size6 as usize];
                if GetExtendedTcpTable(
                    buf.as_mut_ptr() as *mut c_void,
                    &mut size6,
                    0,
                    AF_INET6 as u32,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                ) == 0
                {
                    let table = &*(buf.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID);
                    let rows = std::slice::from_raw_parts(
                        table.table.as_ptr(),
                        table.dwNumEntries as usize,
                    );
                    for row in rows {
                        if pids.contains(&row.dwOwningPid) {
                            let port = u16::from_be(row.dwLocalPort as u16);
                            results.insert(ListeningPort {
                                protocol: "TCP6",
                                port,
                                pid: row.dwOwningPid,
                            });
                        }
                    }
                }
            }
        }

        results.into_iter().collect()
    }

    fn collect_process_tree(root_pid: u32) -> HashSet<u32> {
        let mut children_map: HashMap<u32, Vec<u32>> = HashMap::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap != INVALID_HANDLE_VALUE {
                let mut entry: PROCESSENTRY32W = std::mem::zeroed();
                entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
                if Process32FirstW(snap, &mut entry) != 0 {
                    loop {
                        children_map
                            .entry(entry.th32ParentProcessID)
                            .or_default()
                            .push(entry.th32ProcessID);
                        if Process32NextW(snap, &mut entry) == 0 {
                            break;
                        }
                    }
                }
                CloseHandle(snap);
            }
        }

        let mut tree = HashSet::new();
        let mut stack = vec![root_pid];
        while let Some(pid) = stack.pop() {
            if tree.insert(pid) {
                if let Some(kids) = children_map.get(&pid) {
                    stack.extend(kids);
                }
            }
        }
        tree
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::*;
    use std::fs;

    pub fn find_ports(root_pid: u32) -> Vec<ListeningPort> {
        let pids = collect_process_tree(root_pid);
        let inode_to_pid = collect_socket_inodes(&pids);
        if inode_to_pid.is_empty() {
            return Vec::new();
        }

        let mut results = BTreeSet::new();
        parse_proc_net("/proc/net/tcp", "TCP", &inode_to_pid, &mut results);
        parse_proc_net("/proc/net/tcp6", "TCP6", &inode_to_pid, &mut results);
        results.into_iter().collect()
    }

    fn collect_process_tree(root_pid: u32) -> HashSet<u32> {
        let mut tree = HashSet::new();
        let mut stack = vec![root_pid];
        while let Some(pid) = stack.pop() {
            if !tree.insert(pid) {
                continue;
            }
            let task_dir = format!("/proc/{pid}/task");
            if let Ok(entries) = fs::read_dir(task_dir) {
                for tid in entries.flatten() {
                    let children_path = tid.path().join("children");
                    if let Ok(content) = fs::read_to_string(children_path) {
                        for tok in content.split_whitespace() {
                            if let Ok(child_pid) = tok.parse::<u32>() {
                                stack.push(child_pid);
                            }
                        }
                    }
                }
            }
        }
        tree
    }

    fn collect_socket_inodes(pids: &HashSet<u32>) -> HashMap<u64, u32> {
        let mut map = HashMap::new();
        for &pid in pids {
            let fd_dir = format!("/proc/{pid}/fd");
            if let Ok(entries) = fs::read_dir(fd_dir) {
                for entry in entries.flatten() {
                    if let Ok(target) = fs::read_link(entry.path()) {
                        if let Some(s) = target.to_str() {
                            if let Some(inner) =
                                s.strip_prefix("socket:[").and_then(|v| v.strip_suffix(']'))
                            {
                                if let Ok(inode) = inner.parse::<u64>() {
                                    map.insert(inode, pid);
                                }
                            }
                        }
                    }
                }
            }
        }
        map
    }

    fn parse_proc_net(
        path: &str,
        proto: &'static str,
        inode_to_pid: &HashMap<u64, u32>,
        out: &mut BTreeSet<ListeningPort>,
    ) {
        let Ok(content) = fs::read_to_string(path) else {
            return;
        };
        for line in content.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 10 {
                continue;
            }
            if cols[3] != "0A" {
                continue;
            }
            let Ok(inode) = cols[9].parse::<u64>() else {
                continue;
            };
            if let Some(&pid) = inode_to_pid.get(&inode) {
                if let Some((_, port_hex)) = cols[1].split_once(':') {
                    if let Ok(port) = u16::from_str_radix(port_hex, 16) {
                        out.insert(ListeningPort {
                            protocol: proto,
                            port,
                            pid,
                        });
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use super::*;
    use std::process::Command;

    pub fn find_ports(root_pid: u32) -> Vec<ListeningPort> {
        let pid_str = root_pid.to_string();
        let Ok(out) = Command::new("lsof")
            .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-a", "-p", &pid_str])
            .output()
        else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let mut results = BTreeSet::new();
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 9 {
                continue;
            }
            if let Ok(pid) = cols[1].parse::<u32>() {
                if let Some((_, port_part)) = cols[8].rsplit_once(':') {
                    if let Ok(port) = port_part.parse::<u16>() {
                        results.insert(ListeningPort {
                            protocol: "TCP",
                            port,
                            pid,
                        });
                    }
                }
            }
        }
        results.into_iter().collect()
    }
}
