use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectivityTransition {
    Recovered,
    Disconnected,
}

/// 仅当探测状态从已知状态发生翻转时返回变更事件（首次探测或状态未变不重复打扰）。
pub fn detect_transition(
    previous: Option<bool>,
    current: Option<bool>,
) -> Option<ConnectivityTransition> {
    match (previous, current) {
        (Some(false), Some(true)) => Some(ConnectivityTransition::Recovered),
        (Some(true), Some(false)) => Some(ConnectivityTransition::Disconnected),
        _ => None,
    }
}

/// 异步触发跨平台桌面原生通知，不阻塞探测线程，且无需引入重型通知依赖。
pub fn send_desktop_notification(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        dispatch_os_notification(&title, &body);
    });
}

#[cfg(target_os = "macos")]
fn dispatch_os_notification(title: &str, body: &str) {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        esc(body),
        esc(title)
    );
    let _ = Command::new("osascript")
        .args(["-e", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(target_os = "linux")]
fn dispatch_os_notification(title: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "Volt", title, body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(target_os = "windows")]
fn dispatch_os_notification(title: &str, body: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let xml_esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    };
    let t = xml_esc(title);
    let b = xml_esc(body);

    // 使用系统内置 PowerShell 调用 WinRT Toast，无需引入重型 windows-winrt 依赖
    let ps = format!(
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
         $xml = New-Object Windows.Data.Xml.Dom.XmlDocument; \
         $xml.LoadXml('<toast><visual><binding template=\"ToastText02\"><text id=\"1\">{t}</text><text id=\"2\">{b}</text></binding></visual></toast>'); \
         $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Volt').Show($toast)"
    );

    let _ = Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn dispatch_os_notification(_title: &str, _body: &str) {}
