use crate::config::{BatPausePolicy, BatTaskConfig, CommandTaskConfig};
use crate::port_watch::{ListeningPort, find_listening_ports_for_tree};
use crate::shell_detect::{DetectedShell, split_command_args};
use cpui::Waker;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_LOG_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskStatus {
    Idle,
    Running,
    WaitingForKey,
    Exited(i32),
    Failed(String),
}

pub struct RuntimeTaskState {
    pub status: TaskStatus,
    pub pid: Option<u32>,
    pub ports: Vec<ListeningPort>,
    log_buf: VecDeque<u8>,
    stdin: Option<ChildStdin>,
    child: Option<Child>,
    #[cfg(target_os = "windows")]
    job_handle: Option<isize>,
}

impl Default for RuntimeTaskState {
    fn default() -> Self {
        Self {
            status: TaskStatus::Idle,
            pid: None,
            ports: Vec::new(),
            log_buf: VecDeque::with_capacity(4096),
            stdin: None,
            child: None,
            #[cfg(target_os = "windows")]
            job_handle: None,
        }
    }
}

impl RuntimeTaskState {
    pub fn push_log(&mut self, line: &str) {
        self.push_raw_bytes(line.as_bytes());
        self.push_raw_bytes(b"\n");
    }

    pub fn push_raw_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.log_buf.len() >= MAX_LOG_BYTES {
                self.log_buf.pop_front();
            }
            self.log_buf.push_back(b);
        }
    }

    pub fn log_text(&self) -> String {
        let (a, b) = self.log_buf.as_slices();
        let mut out = Vec::with_capacity(a.len() + b.len());
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        String::from_utf8_lossy(&out).into_owned()
    }
}

#[derive(Clone, Default)]
pub struct TaskManager {
    pub states: Arc<Mutex<HashMap<u64, RuntimeTaskState>>>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl TaskManager {
    pub fn set_waker(&self, waker: Waker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    fn wake_ui(&self) {
        if let Some(ref w) = *self.waker.lock().unwrap() {
            w.wake();
        }
    }

    pub fn running_count(&self) -> usize {
        let map = self.states.lock().unwrap();
        map.values()
            .filter(|s| matches!(s.status, TaskStatus::Running | TaskStatus::WaitingForKey))
            .count()
    }

    pub fn start_bat(&self, cfg: &BatTaskConfig) {
        self.stop_task(cfg.id);

        #[cfg(target_os = "windows")]
        let mut cmd = {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

            let mut c = Command::new("cmd.exe");
            c.arg("/C").arg(&cfg.script_path);
            for part in split_command_args(&cfg.args) {
                c.arg(part);
            }
            match cfg.pause_policy {
                BatPausePolicy::VisibleConsole => {
                    c.creation_flags(CREATE_NEW_CONSOLE);
                }
                BatPausePolicy::AutoPressKey | BatPausePolicy::ManualWait => {
                    c.creation_flags(CREATE_NO_WINDOW);
                }
            }
            c
        };

        #[cfg(not(target_os = "windows"))]
        let mut cmd = {
            let mut c = Command::new("sh");
            c.arg(&cfg.script_path);
            for part in split_command_args(&cfg.args) {
                c.arg(part);
            }
            c
        };

        if !cfg.working_dir.trim().is_empty() {
            cmd.current_dir(cfg.working_dir.trim());
        }

        let visible = cfg.pause_policy == BatPausePolicy::VisibleConsole;
        let auto_key = cfg.pause_policy == BatPausePolicy::AutoPressKey;
        self.spawn_managed(cfg.id, cmd, !visible, auto_key);
    }

    pub fn start_command(&self, cfg: &CommandTaskConfig, shell: &DetectedShell) {
        self.stop_task(cfg.id);

        let mut cmd = Command::new(&shell.executable);
        for arg in &shell.args_prefix {
            cmd.arg(arg);
        }
        cmd.arg(&cfg.command);

        if !cfg.working_dir.trim().is_empty() {
            cmd.current_dir(cfg.working_dir.trim());
        }

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        self.spawn_managed(cfg.id, cmd, true, false);
    }

    fn spawn_managed(&self, id: u64, mut cmd: Command, pipe_io: bool, auto_press_key: bool) {
        if pipe_io {
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let mut map = self.states.lock().unwrap();
                let st = map.entry(id).or_default();
                st.status = TaskStatus::Failed(e.to_string());
                st.push_log(&format!("[启动失败] {e}"));
                drop(map);
                self.wake_ui();
                return;
            }
        };

        let pid = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        #[cfg(target_os = "windows")]
        let job_handle = attach_to_kill_job(pid);

        {
            let mut map = self.states.lock().unwrap();
            let st = map.entry(id).or_default();
            st.log_buf.clear();
            st.status = TaskStatus::Running;
            st.pid = Some(pid);
            st.ports.clear();
            st.stdin = stdin;
            st.child = Some(child);
            #[cfg(target_os = "windows")]
            {
                st.job_handle = job_handle;
            }
            st.push_log(&format!("[已启动] PID={pid}"));
        }
        self.wake_ui();

        if let Some(mut out) = stdout {
            let mgr = self.clone();
            thread::spawn(move || {
                let mut buf = [0u8; 2048];
                let mut tail_window = String::new();
                let mut last_auto_press: Option<Instant> = None;

                while let Ok(n) = out.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let chunk = &buf[..n];
                    let text = String::from_utf8_lossy(chunk);
                    tail_window.push_str(&text);
                    if tail_window.len() > 256 {
                        let start = tail_window.len() - 256;
                        let safe = tail_window
                            .char_indices()
                            .find(|(idx, _)| *idx >= start)
                            .map(|(idx, _)| idx)
                            .unwrap_or(0);
                        tail_window.drain(..safe);
                    }

                    let is_pause = looks_like_pause_prompt(&tail_window);
                    let can_auto_fire = last_auto_press
                        .map(|t| t.elapsed() >= Duration::from_millis(500))
                        .unwrap_or(true);

                    {
                        let mut map = mgr.states.lock().unwrap();
                        if let Some(st) = map.get_mut(&id) {
                            st.push_raw_bytes(chunk);
                            if is_pause {
                                if auto_press_key && can_auto_fire {
                                    if let Some(ref mut sin) = st.stdin {
                                        let _ = sin.write_all(b"\r\n");
                                        let _ = sin.flush();
                                        st.push_log("\n[自动处理] 检测到按键等待提示，已自动发送回车继续");
                                        last_auto_press = Some(Instant::now());
                                        tail_window.clear();
                                    }
                                } else if !auto_press_key {
                                    st.status = TaskStatus::WaitingForKey;
                                }
                            }
                        }
                    }
                    mgr.wake_ui();
                }
            });
        }

        if let Some(err) = stderr {
            let mgr = self.clone();
            thread::spawn(move || {
                let reader = BufReader::new(err);
                for line in reader.lines().map_while(Result::ok) {
                    {
                        let mut map = mgr.states.lock().unwrap();
                        if let Some(st) = map.get_mut(&id) {
                            st.push_log(&format!("[ERR] {line}"));
                        }
                    }
                    mgr.wake_ui();
                }
            });
        }

        let mgr = self.clone();
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(1000));
                let ports = find_listening_ports_for_tree(pid);
                let mut changed = false;
                let mut done = false;
                {
                    let mut map = mgr.states.lock().unwrap();
                    let Some(st) = map.get_mut(&id) else {
                        break;
                    };
                    if st.ports != ports {
                        st.ports = ports;
                        changed = true;
                    }
                    if let Some(ref mut ch) = st.child {
                        match ch.try_wait() {
                            Ok(Some(code)) => {
                                let exit_code = code.code().unwrap_or(-1);
                                st.status = TaskStatus::Exited(exit_code);
                                st.pid = None;
                                st.ports.clear();
                                st.stdin = None;
                                st.child = None;
                                st.push_log(&format!("[已退出] code={exit_code}"));
                                changed = true;
                                done = true;
                            }
                            Ok(None) => {}
                            Err(_) => done = true,
                        }
                    } else {
                        done = true;
                    }
                }
                if changed {
                    mgr.wake_ui();
                }
                if done {
                    break;
                }
            }
        });
    }

    pub fn send_enter(&self, id: u64) {
        {
            let mut map = self.states.lock().unwrap();
            if let Some(st) = map.get_mut(&id) {
                if let Some(ref mut sin) = st.stdin {
                    let _ = sin.write_all(b"\r\n");
                    let _ = sin.flush();
                    st.status = TaskStatus::Running;
                    st.push_log("[交互] 已发送回车按键");
                }
            }
        }
        self.wake_ui();
    }

    pub fn clear_log(&self, id: u64) {
        let mut map = self.states.lock().unwrap();
        if let Some(st) = map.get_mut(&id) {
            st.log_buf.clear();
        }
    }

    pub fn stop_task(&self, id: u64) {
        {
            let mut map = self.states.lock().unwrap();
            if let Some(st) = map.get_mut(&id) {
                #[cfg(target_os = "windows")]
                if let Some(job) = st.job_handle.take() {
                    unsafe {
                        windows_sys::Win32::Foundation::CloseHandle(job as _);
                    }
                }
                if let Some(ref mut ch) = st.child {
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
                st.child = None;
                st.stdin = None;
                st.pid = None;
                st.ports.clear();
                if matches!(st.status, TaskStatus::Running | TaskStatus::WaitingForKey) {
                    st.status = TaskStatus::Idle;
                    st.push_log("[已手动停止]");
                }
            }
        }
        self.wake_ui();
    }

    pub fn stop_all(&self) {
        let ids: Vec<u64> = self.states.lock().unwrap().keys().copied().collect();
        for id in ids {
            self.stop_task(id);
        }
    }
}

/// 检测常见的脚本暂停等待提示（覆盖无换行符输出与中英文常见变体）。
pub fn looks_like_pause_prompt(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("press any key")
        || lower.contains("hit any key")
        || text.contains("按任意键")
        || lower.contains("pause")
}

#[cfg(target_os = "windows")]
fn attach_to_kill_job(pid: u32) -> Option<isize> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_ALL_ACCESS};

    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        let proc_h = OpenProcess(PROCESS_ALL_ACCESS, 0, pid);
        if !proc_h.is_null() {
            AssignProcessToJobObject(job, proc_h);
            CloseHandle(proc_h);
        }
        Some(job as isize)
    }
}
