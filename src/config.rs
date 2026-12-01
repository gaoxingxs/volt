use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum BatPausePolicy {
    /// 检测到 pause / Press any key / 按任意键 时自动发送回车
    AutoPressKey,
    /// 保持等待，由用户在界面点击“发送回车”
    ManualWait,
    /// 弹出独立终端窗口运行（不隐藏黑框）
    VisibleConsole,
}

impl Default for BatPausePolicy {
    fn default() -> Self {
        Self::AutoPressKey
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatTaskConfig {
    pub id: u64,
    pub name: String,
    pub script_path: String,
    pub args: String,
    pub working_dir: String,
    pub pause_policy: BatPausePolicy,
    pub auto_run_on_launch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandTaskConfig {
    pub id: u64,
    pub name: String,
    pub shell_id: String,
    pub command: String,
    pub working_dir: String,
    pub auto_run_on_launch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ProxyMode {
    Direct,
    System,
    Custom(String),
}

impl Default for ProxyMode {
    fn default() -> Self {
        Self::Direct
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeTargetConfig {
    pub id: u64,
    pub name: String,
    pub url: String,
    pub interval_secs: u64,
    pub timeout_secs: u64,
    pub proxy: ProxyMode,
    pub enabled: bool,
    pub auto_run_on_launch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    pub launch_on_boot: bool,
    /// 关闭主窗口时是否隐藏到系统托盘后台运行（false 表示直接退出）
    #[serde(default)]
    pub close_to_tray: bool,
    pub next_id: u64,
    pub bat_tasks: Vec<BatTaskConfig>,
    pub command_tasks: Vec<CommandTaskConfig>,
    pub probe_targets: Vec<ProbeTargetConfig>,
}

impl AppConfig {
    pub fn alloc_id(&mut self) -> u64 {
        self.next_id = self.next_id.saturating_add(1).max(1);
        self.next_id
    }

    pub fn config_path() -> PathBuf {
        #[cfg(target_os = "windows")]
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));

        #[cfg(target_os = "macos")]
        let base = std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Library/Application Support"))
            .unwrap_or_else(|| PathBuf::from("."));

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));

        base.join("volt").join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(cfg) = serde_json::from_slice::<AppConfig>(&bytes) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            let _ = fs::write(path, data);
        }
    }
}
