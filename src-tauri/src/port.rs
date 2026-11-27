use std::{
    collections::BTreeSet,
    io,
    mem::{offset_of, size_of},
    net::{Ipv4Addr, Ipv6Addr},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER,
        HANDLE, NO_ERROR, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
        MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
    System::Threading::{
        IsProcessCritical, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
        WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        PROCESS_TERMINATE,
    },
};

struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn release(port: u16, lan: bool, mut log: impl FnMut(String)) -> Result<usize, String> {
    let mut released = 0;
    for pid in owners(port, lan)? {
        let address = if lan {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        if std::net::TcpListener::bind((address, port)).is_ok() {
            break;
        }
        if pid <= 4 {
            return Err(format!("端口由系统进程 PID {pid} 占用，无法自动结束。"));
        }
        if pid == std::process::id() {
            return Err("端口仍被当前代理使用，请稍后再启动。".into());
        }
        let handle = unsafe {
            OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                continue;
            }
            return Err(process_error(pid, error));
        }
        let process = Process(handle);
        // Hold the process handle and recheck ownership before terminating it.
        if unsafe { WaitForSingleObject(process.0, 0) } == WAIT_OBJECT_0
            || !owners(port, lan)?.contains(&pid)
        {
            continue;
        }
        let mut critical = 0;
        if unsafe { IsProcessCritical(process.0, &mut critical) } == 0 {
            return Err(format!(
                "无法确认占用进程 PID {pid} 的状态：{}",
                io::Error::last_os_error()
            ));
        }
        if critical != 0 {
            return Err(format!("端口由系统关键进程 PID {pid} 占用，无法自动结束。"));
        }
        let name = process_name(&process);
        if unsafe { TerminateProcess(process.0, 1) } == 0 {
            let error = io::Error::last_os_error();
            if unsafe { WaitForSingleObject(process.0, 0) } == WAIT_OBJECT_0 {
                continue;
            }
            return Err(process_error(pid, error));
        }
        match unsafe { WaitForSingleObject(process.0, 3000) } {
            WAIT_OBJECT_0 => {
                released += 1;
                log(format!("已结束端口 {port} 的占用进程 · {name} · PID {pid}"));
            }
            WAIT_TIMEOUT => {
                return Err(format!(
                    "已请求结束 {name}（PID {pid}），进程尚未退出，请稍后再启动。"
                ))
            }
            _ => {
                return Err(format!(
                    "等待占用进程 PID {pid} 退出失败：{}",
                    io::Error::last_os_error()
                ))
            }
        }
    }
    Ok(released)
}

fn process_error(pid: u32, error: io::Error) -> String {
    if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
        format!("权限不足，无法结束占用进程 PID {pid}。请以管理员身份运行代理后重试。")
    } else {
        format!("无法结束占用进程 PID {pid}：{error}")
    }
}

fn process_name(process: &Process) -> String {
    let mut name = vec![0u16; 32768];
    let mut length = name.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process.0, 0, name.as_mut_ptr(), &mut length) } == 0 {
        return "进程".into();
    }
    String::from_utf16_lossy(&name[..length as usize])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("进程")
        .to_owned()
}

fn owners(port: u16, lan: bool) -> Result<Vec<u32>, String> {
    let overlaps =
        |address: Ipv4Addr| lan || address.is_unspecified() || address == Ipv4Addr::LOCALHOST;
    let mut owners = BTreeSet::new();
    // Both native row types contain only integer fields and accept all bit patterns.
    let ipv4 = unsafe {
        tcp_rows::<MIB_TCPROW_OWNER_PID>(AF_INET as u32, offset_of!(MIB_TCPTABLE_OWNER_PID, table))?
    };
    for row in ipv4 {
        if u16::from_be(row.dwLocalPort as u16) == port
            && overlaps(Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()))
        {
            owners.insert(row.dwOwningPid);
        }
    }
    // Prefer IPv4 owners; a separate IPv6-only listener need not be stopped.
    let mut ordered: Vec<u32> = owners.iter().copied().collect();
    let ipv6 = unsafe {
        tcp_rows::<MIB_TCP6ROW_OWNER_PID>(
            AF_INET6 as u32,
            offset_of!(MIB_TCP6TABLE_OWNER_PID, table),
        )?
    };
    for row in ipv6 {
        let address = Ipv6Addr::from(row.ucLocalAddr);
        if u16::from_be(row.dwLocalPort as u16) == port
            && (address.is_unspecified() || address.to_ipv4_mapped().is_some_and(overlaps))
        {
            if owners.insert(row.dwOwningPid) {
                ordered.push(row.dwOwningPid);
            }
        }
    }
    Ok(ordered)
}

// T must be the OWNER_PID row type matching the address family and table offset.
unsafe fn tcp_rows<T: Copy>(family: u32, offset: usize) -> Result<Vec<T>, String> {
    let mut size = 0u32;
    let result = GetExtendedTcpTable(
        ptr::null_mut(),
        &mut size,
        0,
        family,
        TCP_TABLE_OWNER_PID_LISTENER,
        0,
    );
    if result != ERROR_INSUFFICIENT_BUFFER && result != NO_ERROR {
        return Err(format!(
            "查询端口占用失败：{}",
            io::Error::from_raw_os_error(result as i32)
        ));
    }
    // The table may grow between the size query and the actual read.
    for _ in 0..4 {
        let mut buffer = vec![0u32; (size as usize).div_ceil(size_of::<u32>()).max(1)];
        let result = GetExtendedTcpTable(
            buffer.as_mut_ptr().cast(),
            &mut size,
            0,
            family,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if result == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if result != NO_ERROR {
            return Err(format!(
                "查询端口占用失败：{}",
                io::Error::from_raw_os_error(result as i32)
            ));
        }
        let count = buffer[0] as usize;
        let end = count
            .checked_mul(size_of::<T>())
            .and_then(|bytes| offset.checked_add(bytes));
        if !end.is_some_and(|end| end <= size as usize && end <= buffer.len() * size_of::<u32>()) {
            return Err("系统返回的端口占用信息不完整。".into());
        }
        let rows = buffer.as_ptr().cast::<u8>().add(offset).cast::<T>();
        return Ok((0..count)
            .map(|index| rows.add(index).read_unaligned())
            .collect());
    }
    Err("端口占用信息正在变化，请稍后再启动。".into())
}
