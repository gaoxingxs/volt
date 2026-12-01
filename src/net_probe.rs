use crate::config::{ProbeTargetConfig, ProxyMode};
use crate::notify::{ConnectivityTransition, detect_transition, send_desktop_notification};
use cpui::Waker;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub reachable: Option<bool>,
    #[allow(dead_code)]
    pub status_code: Option<u16>,
    #[allow(dead_code)]
    pub latency_ms: Option<u64>,
    pub message: String,
}

impl Default for ProbeResult {
    fn default() -> Self {
        Self {
            reachable: None,
            status_code: None,
            latency_ms: None,
            message: "尚未探测".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProbeToastEvent {
    pub recovered: bool,
    pub title: String,
    pub description: String,
}

struct SchedulerShared {
    targets: Vec<ProbeTargetConfig>,
    next_run: HashMap<u64, Instant>,
    results: HashMap<u64, ProbeResult>,
    pending_toasts: Vec<ProbeToastEvent>,
    waker: Option<Waker>,
}

#[derive(Clone)]
pub struct ProbeScheduler {
    shared: Arc<(Mutex<SchedulerShared>, Condvar)>,
}

impl ProbeScheduler {
    pub fn start(initial_targets: Vec<ProbeTargetConfig>) -> Self {
        let mut next_run = HashMap::new();
        let now = Instant::now();
        for t in &initial_targets {
            if t.enabled && t.auto_run_on_launch {
                next_run.insert(t.id, now);
            }
        }

        let shared = Arc::new((
            Mutex::new(SchedulerShared {
                targets: initial_targets,
                next_run,
                results: HashMap::new(),
                pending_toasts: Vec::new(),
                waker: None,
            }),
            Condvar::new(),
        ));

        let bg = shared.clone();
        thread::spawn(move || worker_loop(bg));

        Self { shared }
    }

    pub fn set_waker(&self, waker: Waker) {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap().waker = Some(waker);
    }

    pub fn sync_targets(&self, targets: Vec<ProbeTargetConfig>) {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock().unwrap();
        let now = Instant::now();
        for t in &targets {
            if t.enabled && !guard.next_run.contains_key(&t.id) {
                guard.next_run.insert(t.id, now);
            }
        }
        guard.targets = targets;
        cvar.notify_one();
    }

    pub fn trigger_now(&self, id: u64) {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock().unwrap();
        guard.next_run.insert(id, Instant::now());
        cvar.notify_one();
    }

    pub fn snapshot_results(&self) -> HashMap<u64, ProbeResult> {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap().results.clone()
    }

    pub fn drain_toasts(&self) -> Vec<ProbeToastEvent> {
        let (lock, _) = &*self.shared;
        let mut guard = lock.lock().unwrap();
        std::mem::take(&mut guard.pending_toasts)
    }
}

fn worker_loop(shared: Arc<(Mutex<SchedulerShared>, Condvar)>) {
    let (lock, cvar) = &*shared;
    loop {
        let due_target: Option<ProbeTargetConfig>;
        {
            let mut guard = lock.lock().unwrap();
            let now = Instant::now();

            let mut earliest: Option<(Instant, usize)> = None;
            for (idx, t) in guard.targets.iter().enumerate() {
                if !t.enabled {
                    continue;
                }
                let when = *guard.next_run.get(&t.id).unwrap_or(&now);
                match earliest {
                    None => earliest = Some((when, idx)),
                    Some((best, _)) if when < best => earliest = Some((when, idx)),
                    _ => {}
                }
            }

            match earliest {
                None => {
                    drop(cvar.wait(guard).unwrap());
                    continue;
                }
                Some((when, _idx)) if when > now => {
                    let wait_dur = when - now;
                    drop(cvar.wait_timeout(guard, wait_dur).unwrap());
                    continue;
                }
                Some((_, idx)) => {
                    let t = guard.targets[idx].clone();
                    let next = Instant::now() + Duration::from_secs(t.interval_secs.max(1));
                    guard.next_run.insert(t.id, next);
                    due_target = Some(t);
                }
            }
        }

        if let Some(target) = due_target {
            let res = run_single_probe(&target);
            let (transition, waker) = {
                let mut guard = lock.lock().unwrap();
                let prev = guard.results.get(&target.id).and_then(|r| r.reachable);
                let next = res.reachable;
                guard.results.insert(target.id, res.clone());
                let tr = detect_transition(prev, next);
                if let Some(t) = tr {
                    let (recovered, title, description) = match t {
                        ConnectivityTransition::Recovered => (
                            true,
                            format!("{} 已恢复连通", target.name),
                            format!("{} · {}", target.url, res.message),
                        ),
                        ConnectivityTransition::Disconnected => (
                            false,
                            format!("{} 连接断开", target.name),
                            format!("{} · {}", target.url, res.message),
                        ),
                    };
                    guard.pending_toasts.push(ProbeToastEvent {
                        recovered,
                        title,
                        description,
                    });
                }
                (tr, guard.waker.clone())
            };

            if let Some(tr) = transition {
                match tr {
                    ConnectivityTransition::Recovered => {
                        send_desktop_notification(
                            "网站恢复连通",
                            &format!("{} ({}) 已恢复访问：{}", target.name, target.url, res.message),
                        );
                    }
                    ConnectivityTransition::Disconnected => {
                        send_desktop_notification(
                            "网站连接断开",
                            &format!("{} ({}) 无法访问：{}", target.name, target.url, res.message),
                        );
                    }
                }
            }

            if let Some(w) = waker {
                w.wake();
            }
        }
    }
}

fn run_single_probe(target: &ProbeTargetConfig) -> ProbeResult {
    let mut builder = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(target.timeout_secs.max(1)))
        .redirects(3);

    match &target.proxy {
        ProxyMode::Direct => {}
        ProxyMode::System => {
            if let Ok(p) = std::env::var("HTTPS_PROXY")
                .or_else(|_| std::env::var("HTTP_PROXY"))
                .or_else(|_| std::env::var("ALL_PROXY"))
            {
                if let Ok(proxy) = ureq::Proxy::new(&p) {
                    builder = builder.proxy(proxy);
                }
            }
        }
        ProxyMode::Custom(addr) => {
            if !addr.trim().is_empty() {
                match ureq::Proxy::new(addr.trim()) {
                    Ok(proxy) => builder = builder.proxy(proxy),
                    Err(e) => {
                        return ProbeResult {
                            reachable: Some(false),
                            status_code: None,
                            latency_ms: None,
                            message: format!("代理格式错误: {e}"),
                        };
                    }
                }
            }
        }
    }

    let agent = builder.build();
    let start = Instant::now();
    match agent.head(&target.url).call() {
        Ok(resp) => {
            let ms = start.elapsed().as_millis() as u64;
            ProbeResult {
                reachable: Some(true),
                status_code: Some(resp.status()),
                latency_ms: Some(ms),
                message: format!("HTTP {} · {ms} ms", resp.status()),
            }
        }
        Err(ureq::Error::Status(code, _)) => {
            let ms = start.elapsed().as_millis() as u64;
            ProbeResult {
                reachable: Some(code < 500),
                status_code: Some(code),
                latency_ms: Some(ms),
                message: format!("HTTP {code} · {ms} ms"),
            }
        }
        Err(e) => {
            let ms = start.elapsed().as_millis() as u64;
            ProbeResult {
                reachable: Some(false),
                status_code: None,
                latency_ms: Some(ms),
                message: format!("不可达: {e}"),
            }
        }
    }
}
