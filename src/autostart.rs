/// 跨平台开机自启管理（Windows 注册表 / macOS LaunchAgent / Linux XDG autostart）
pub fn set_launch_on_boot(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;

    #[cfg(target_os = "windows")]
    {
        windows_impl::set_run_key(&exe, enabled)
    }

    #[cfg(target_os = "macos")]
    {
        macos_impl::set_plist(&exe, enabled)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        linux_impl::set_desktop_entry(&exe, enabled)
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
        RegSetValueExW,
    };

    const SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const VALUE_NAME: &str = "Volt";

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub fn set_run_key(exe: &Path, enabled: bool) -> Result<(), String> {
        let subkey_w = to_wide(SUBKEY);
        let name_w = to_wide(VALUE_NAME);
        unsafe {
            let mut hkey = std::ptr::null_mut();
            let rc = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            );
            if rc != 0 {
                return Err(format!("打开注册表失败: {rc}"));
            }

            let res = if enabled {
                let cmd = format!("\"{}\" --autostart", exe.display());
                let cmd_w = to_wide(&cmd);
                RegSetValueExW(
                    hkey,
                    name_w.as_ptr(),
                    0,
                    REG_SZ,
                    cmd_w.as_ptr() as *const u8,
                    (cmd_w.len() * 2) as u32,
                )
            } else {
                let rc = RegDeleteValueW(hkey, name_w.as_ptr());
                if rc == 2 { 0 } else { rc }
            };
            RegCloseKey(hkey);
            if res != 0 {
                return Err(format!("写入自启配置失败: {res}"));
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod macos_impl {
    use std::fs;
    use std::path::{Path, PathBuf};

    pub fn set_plist(exe: &Path, enabled: bool) -> Result<(), String> {
        let home = std::env::var_os("HOME").ok_or("找不到 HOME 目录")?;
        let dir = PathBuf::from(home).join("Library/LaunchAgents");
        let plist = dir.join("com.volt.app.plist");
        if !enabled {
            let _ = fs::remove_file(plist);
            return Ok(());
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let content = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>com.volt.app</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
        <string>--autostart</string>
    </array>
    <key>RunAtLoad</key><true/>
</dict>
</plist>
"#,
            exe.display()
        );
        fs::write(plist, content).map_err(|e| e.to_string())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod linux_impl {
    use std::fs;
    use std::path::{Path, PathBuf};

    pub fn set_desktop_entry(exe: &Path, enabled: bool) -> Result<(), String> {
        let home = std::env::var_os("HOME").ok_or("找不到 HOME 目录")?;
        let dir = PathBuf::from(home).join(".config/autostart");
        let file = dir.join("volt.desktop");
        if !enabled {
            let _ = fs::remove_file(file);
            return Ok(());
        }
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=Volt\nExec=\"{}\" --autostart\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        fs::write(file, content).map_err(|e| e.to_string())
    }
}
