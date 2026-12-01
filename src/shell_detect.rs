use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct DetectedShell {
    pub id: String,
    pub display_name: String,
    pub executable: PathBuf,
    pub args_prefix: Vec<String>,
}

/// 借鉴 Winc `shells.rs` 的引号感知参数分词器：
/// 双引号包裹的含空格路径不会被拆分，且保留 Windows 反斜杠 `\` 不误转义。
pub fn split_command_args(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut started) = (false, false);

    for c in input.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if std::mem::take(&mut started) {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

/// 探测当前操作系统中可用的终端解释器（参考 Winc，覆盖 /etc/shells、Homebrew 及常用路径）。
pub fn detect_shells() -> Vec<DetectedShell> {
    let mut shells = Vec::new();

    #[cfg(target_os = "windows")]
    {
        if let Some(pwsh) = find_in_path("pwsh.exe")
            .or_else(|| existing_path(r"C:\Program Files\PowerShell\7\pwsh.exe"))
        {
            shells.push(DetectedShell {
                id: "pwsh7".into(),
                display_name: "PowerShell 7".into(),
                executable: pwsh,
                args_prefix: vec!["-NoLogo".into(), "-Command".into()],
            });
        }

        if let Some(git_bash) = existing_path(r"C:\Program Files\Git\bin\bash.exe")
            .or_else(|| existing_path(r"C:\Program Files\Git\usr\bin\bash.exe"))
            .or_else(find_git_bash_from_git_exe)
        {
            shells.push(DetectedShell {
                id: "git-bash".into(),
                display_name: "Git Bash".into(),
                executable: git_bash,
                args_prefix: vec!["-lc".into()],
            });
        }

        if let Some(win_ps) = find_in_path("powershell.exe")
            .or_else(|| existing_path(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"))
        {
            shells.push(DetectedShell {
                id: "powershell".into(),
                display_name: "Windows PowerShell".into(),
                executable: win_ps,
                args_prefix: vec!["-NoLogo".into(), "-Command".into()],
            });
        }

        let cmd = std::env::var_os("ComSpec")
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        if cmd.exists() {
            shells.push(DetectedShell {
                id: "cmd".into(),
                display_name: "CMD".into(),
                executable: cmd,
                args_prefix: vec!["/C".into()],
            });
        }

        if let Some(wsl) = find_in_path("wsl.exe") {
            shells.push(DetectedShell {
                id: "wsl".into(),
                display_name: "WSL".into(),
                executable: wsl,
                args_prefix: vec!["sh".into(), "-lc".into()],
            });
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        const UNIX_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"];
        let candidates = [
            ("zsh", "Zsh", vec!["-lc"]),
            ("bash", "Bash", vec!["-lc"]),
            ("fish", "Fish", vec!["-c"]),
            ("nu", "Nushell", vec!["-c"]),
            ("pwsh", "PowerShell", vec!["-NoLogo", "-Command"]),
            ("sh", "POSIX sh", vec!["-lc"]),
        ];

        if let Ok(env_shell) = std::env::var("SHELL") {
            let p = PathBuf::from(&env_shell);
            if p.is_file() {
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("shell")
                    .to_string();
                let prefix = if name == "fish" || name == "nu" {
                    vec!["-c".into()]
                } else {
                    vec!["-lc".into()]
                };
                shells.push(DetectedShell {
                    id: name.clone(),
                    display_name: format!("默认终端 ({name})"),
                    executable: p,
                    args_prefix: prefix,
                });
            }
        }

        let etc_shells: Vec<PathBuf> = std::fs::read_to_string("/etc/shells")
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with('/'))
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect();

        for (id, label, prefix) in candidates {
            if shells.iter().any(|s| s.id == id) {
                continue;
            }
            let found = etc_shells
                .iter()
                .find(|p| p.file_name().and_then(|n| n.to_str()) == Some(id))
                .cloned()
                .or_else(|| find_in_path(id))
                .or_else(|| {
                    UNIX_DIRS
                        .iter()
                        .map(|d| PathBuf::from(d).join(id))
                        .find(|p| p.is_file())
                });

            if let Some(p) = found {
                shells.push(DetectedShell {
                    id: id.into(),
                    display_name: label.into(),
                    executable: p,
                    args_prefix: prefix.into_iter().map(String::from).collect(),
                });
            }
        }
    }

    shells
}

#[cfg(target_os = "windows")]
fn existing_path(p: &str) -> Option<PathBuf> {
    let pb = PathBuf::from(p);
    if pb.exists() { Some(pb) } else { None }
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn find_git_bash_from_git_exe() -> Option<PathBuf> {
    let git_exe = find_in_path("git.exe")?;
    let root = git_exe.parent()?.parent()?;
    let bash = root.join("bin").join("bash.exe");
    if bash.is_file() { Some(bash) } else { None }
}
