use crate::config::{AppConfig, BatPausePolicy, BatTaskConfig, CommandTaskConfig, ProbeTargetConfig, ProxyMode};
use crate::net_probe::ProbeScheduler;
use crate::notify::{ConnectivityTransition, detect_transition};
use crate::port_watch::find_listening_ports_for_tree;
use crate::runner::{RuntimeTaskState, TaskManager, TaskStatus};
use crate::shell_detect::{detect_shells, split_command_args};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn test_config_roundtrip_and_id_alloc() {
    let mut cfg = AppConfig::default();
    let id1 = cfg.alloc_id();
    let id2 = cfg.alloc_id();
    assert_eq!(id1, 1);
    assert_eq!(id2, 2);

    cfg.bat_tasks.push(BatTaskConfig {
        id: id1,
        name: "Dev Server".into(),
        script_path: "run.bat".into(),
        args: "--port 3000".into(),
        working_dir: ".".into(),
        pause_policy: BatPausePolicy::AutoPressKey,
        auto_run_on_launch: true,
    });

    let json = serde_json::to_string(&cfg).expect("serialize config");
    let decoded: AppConfig = serde_json::from_str(&json).expect("deserialize config");
    assert_eq!(decoded.bat_tasks.len(), 1);
    assert_eq!(decoded.bat_tasks[0].pause_policy, BatPausePolicy::AutoPressKey);
}

#[test]
fn test_shell_detection_finds_system_shells() {
    let shells = detect_shells();
    assert!(!shells.is_empty(), "should detect at least one shell on host OS");
}

#[test]
fn test_split_command_args_preserves_quotes_and_windows_paths() {
    let args = split_command_args(r#"--config "C:\Program Files\My App\cfg.json" --port 8080"#);
    assert_eq!(
        args,
        vec!["--config", r"C:\Program Files\My App\cfg.json", "--port", "8080"]
    );
}

#[test]
fn test_port_watch_detects_bound_tcp_port() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = listener.local_addr().unwrap().port();
    let pid = std::process::id();

    let found = find_listening_ports_for_tree(pid);
    assert!(
        found.iter().any(|p| p.port == port && p.pid == pid),
        "expected port {port} for pid {pid}, got {found:?}"
    );
    drop(listener);
}

#[test]
fn test_runtime_log_ring_buffer_is_bounded() {
    let mut st = RuntimeTaskState::default();
    let chunk = "A".repeat(4096);
    for _ in 0..100 {
        st.push_log(&chunk);
    }
    let text = st.log_text();
    assert!(text.len() <= 256 * 1024, "log buffer exceeded 256 KB cap: {}", text.len());
}

#[test]
fn test_runner_command_execution_and_port_capture() {
    let shells = detect_shells();
    let sh = shells.first().expect("need at least one shell");
    let mgr = TaskManager::default();

    let cmd = CommandTaskConfig {
        id: 100,
        name: "echo test".into(),
        shell_id: sh.id.clone(),
        command: "echo toolbox_ok".into(),
        working_dir: String::new(),
        auto_run_on_launch: false,
    };

    mgr.start_command(&cmd, sh);

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        {
            let map = mgr.states.lock().unwrap();
            if let Some(st) = map.get(&100) {
                if st.status == TaskStatus::Exited(0) {
                    assert!(st.log_text().contains("toolbox_ok"));
                    break;
                }
            }
        }
        assert!(Instant::now() < deadline, "command did not exit in time");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn test_net_probe_local_http_server() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test HTTP server");
    let addr = listener.local_addr().unwrap();

    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });

    let target = ProbeTargetConfig {
        id: 200,
        name: "Local Test".into(),
        url: format!("http://{addr}/health"),
        interval_secs: 60,
        timeout_secs: 3,
        proxy: ProxyMode::Direct,
        enabled: true,
        auto_run_on_launch: true,
    };

    let scheduler = ProbeScheduler::start(vec![target]);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let snap = scheduler.snapshot_results();
        if let Some(res) = snap.get(&200) {
            assert_eq!(res.reachable, Some(true));
            assert_eq!(res.status_code, Some(200));
            break;
        }
        assert!(Instant::now() < deadline, "probe did not complete in time");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn test_probe_state_transition_notification_rules() {
    assert_eq!(detect_transition(None, Some(true)), None);
    assert_eq!(detect_transition(None, Some(false)), None);
    assert_eq!(detect_transition(Some(true), Some(true)), None);
    assert_eq!(detect_transition(Some(false), Some(false)), None);
    assert_eq!(
        detect_transition(Some(false), Some(true)),
        Some(ConnectivityTransition::Recovered)
    );
    assert_eq!(
        detect_transition(Some(true), Some(false)),
        Some(ConnectivityTransition::Disconnected)
    );
}

#[test]
fn test_offscreen_render_light_and_dark_themes() {
    use cpui::{Context, Offscreen, Theme};
    let mut app = crate::app::ToolboxApp::demo_for_preview();
    for theme in [Theme::light(), Theme::dark()] {
        let mut target = Offscreen::new(1080.0, 720.0, 1.0).expect("create offscreen");
        let mut ctx = Context::new(theme);
        ctx.frame(&mut target, &mut app);
        let snap = target.snapshot();
        assert_eq!((snap.width, snap.height), (1080, 720));
        assert_eq!(snap.pixels.len(), 1080 * 720);
    }
}

#[test]
fn test_pause_prompt_detection_covers_close_and_chinese_variants() {
    use crate::runner::looks_like_pause_prompt;
    assert!(looks_like_pause_prompt("Press any key to close"));
    assert!(looks_like_pause_prompt("Press any key to continue . . ."));
    assert!(looks_like_pause_prompt("请按任意键继续"));
    assert!(looks_like_pause_prompt("按任意键关闭窗口"));
    assert!(!looks_like_pause_prompt("[OK] 系统代理已关闭"));
}
