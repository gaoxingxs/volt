/// 轻量级跨平台单实例锁：防止开机自启或重复双击同时启动多个 Volt 实例。
pub struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    handle: *mut core::ffi::c_void,
    #[cfg(not(target_os = "windows"))]
    _lock_path: std::path::PathBuf,
}

impl SingleInstanceGuard {
    pub fn acquire() -> Option<Self> {
        #[cfg(target_os = "windows")]
        {
            use std::ffi::OsStr;
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
            use windows_sys::Win32::System::Threading::CreateMutexW;

            let name: Vec<u16> = OsStr::new("Local\\VoltSingleInstanceMutex")
                .encode_wide()
                .chain(Some(0))
                .collect();
            unsafe {
                let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
                if handle.is_null() {
                    return None;
                }
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    CloseHandle(handle);
                    return None;
                }
                Some(Self { handle })
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            use std::fs;
            use std::io::Write;

            let lock_path = std::env::temp_dir().join("volt.pid");
            if let Ok(content) = fs::read_to_string(&lock_path) {
                if let Ok(pid) = content.trim().parse::<u32>() {
                    if is_unix_pid_alive(pid) {
                        return None;
                    }
                }
            }
            if let Ok(mut f) = fs::File::create(&lock_path) {
                let _ = write!(f, "{}", std::process::id());
            }
            Some(Self {
                _lock_path: lock_path,
            })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = std::fs::remove_file(&self._lock_path);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn is_unix_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}
