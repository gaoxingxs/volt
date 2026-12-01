use crate::runner::TaskManager;

/// 跨平台系统托盘控制器（Windows 完整原生托盘图标 + 隐藏/唤回主窗口 + 右键退出菜单）。
pub struct TrayController {
    #[cfg(target_os = "windows")]
    initialized: bool,
}

impl TrayController {
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            initialized: false,
        }
    }

    /// 将主窗口隐藏到系统托盘后台运行；返回 true 表示已成功隐藏并接管托盘。
    pub fn hide_to_tray(&mut self, tasks: TaskManager) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.ensure_tray_started(tasks);
            windows_impl::hide_main_window()
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = tasks;
            false
        }
    }

    #[cfg(target_os = "windows")]
    fn ensure_tray_started(&mut self, tasks: TaskManager) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        windows_impl::spawn_tray_thread(tasks);
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use crate::runner::TaskManager;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::thread;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{Icon, MouseButton, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, FindWindowW, GetMessageW, MSG, SW_HIDE, SW_RESTORE, SW_SHOW,
        SetForegroundWindow, ShowWindow, TranslateMessage,
    };

    fn find_volt_hwnd() -> HWND {
        let title: Vec<u16> = OsStr::new("Volt").encode_wide().chain(Some(0)).collect();
        unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) }
    }

    pub fn hide_main_window() -> bool {
        let hwnd = find_volt_hwnd();
        if hwnd.is_null() {
            return false;
        }
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
        true
    }

    pub fn show_main_window() {
        let hwnd = find_volt_hwnd();
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_SHOW);
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
        }
    }

    pub fn spawn_tray_thread(tasks: TaskManager) {
        thread::spawn(move || {
            let menu = Menu::new();
            let item_show = MenuItem::new("显示 Volt 主界面", true, None);
            let item_quit = MenuItem::new("退出 Volt", true, None);
            let show_id = item_show.id().clone();
            let quit_id = item_quit.id().clone();
            let _ = menu.append(&item_show);
            let _ = menu.append(&item_quit);

            let rgba = include_bytes!(concat!(env!("OUT_DIR"), "/icon_32.rgba")).to_vec();
            let icon = Icon::from_rgba(rgba, 32, 32).ok();

            let mut builder = TrayIconBuilder::new()
                .with_tooltip("Volt · 极速桌面工作台")
                .with_menu(Box::new(menu));
            if let Some(ic) = icon {
                builder = builder.with_icon(ic);
            }
            let _tray = match builder.build() {
                Ok(t) => t,
                Err(_) => return,
            };

            // 监听托盘点击事件（左键单击/双击唤回主窗口）
            let tasks_for_menu = tasks.clone();
            thread::spawn(move || {
                let tray_rx = TrayIconEvent::receiver();
                let menu_rx = MenuEvent::receiver();
                loop {
                    if let Ok(ev) = tray_rx.try_recv() {
                        match ev {
                            TrayIconEvent::Click {
                                button: MouseButton::Left,
                                ..
                            }
                            | TrayIconEvent::DoubleClick {
                                button: MouseButton::Left,
                                ..
                            } => {
                                show_main_window();
                            }
                            _ => {}
                        }
                    }
                    if let Ok(ev) = menu_rx.try_recv() {
                        if ev.id == show_id {
                            show_main_window();
                        } else if ev.id == quit_id {
                            tasks_for_menu.stop_all();
                            std::process::exit(0);
                        }
                    }
                    thread::sleep(std::time::Duration::from_millis(80));
                }
            });

            // 阻塞式 Win32 消息循环驱动托盘菜单，空闲 0% CPU
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });
    }
}
