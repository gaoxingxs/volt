# Volt（极速桌面工作台）

基于 **Rust + [CPUI](https://github.com/DEEIX-AI/cpui)** 构建的轻量级跨平台桌面工作台，主打 **极低内存占用**（CPU 软件渲染、无 WebView / 无异步重型运行时）与 **零冗余后台开销**。

## 核心功能

1. **BAT 脚本托管与智能处理（Windows）**
   - **静默托管模式（默认）**：隐藏黑框弹窗，直接接管 `stdin/stdout/stderr`，日志写入固定上限（256 KB）环形缓冲区，内存永不膨胀。
   - **暂停自动处理**：支持「自动跳过暂停」（检测到 `pause` / `请按任意键继续` / `Press any key` 时自动发送 `\r\n`）或手动点击「发送回车 / 任意键」，也可切换为「弹出独立终端窗口」模式。
   - **进程树与端口监听**：通过 Windows Job Object 跟踪父子进程树，直接调用 `GetExtendedTcpTable` 内核 API 实时识别该脚本启动的所有监听端口（无需频繁拉起 `netstat`）。

2. **终端探测与命令一键执行（跨平台）**
   - 启动时自动探测系统可用终端：
     - **Windows**：PowerShell 7 (`pwsh`)、Windows PowerShell、Git Bash (`bash.exe`)、CMD、WSL。
     - **macOS / Linux**：`$SHELL`、`/etc/shells`、`zsh`、`bash`、`fish`、`nu`、`pwsh`、`sh`。
   - 支持保存常用命令、指定终端与工作目录、引号安全参数分词、一键启动/停止、实时查看输出日志及关联监听端口。

3. **网站连通性探测与状态变更通知**
   - 基于轻量同步 HTTP 客户端 `ureq` + 单调度线程（`Condvar` 休眠，空闲 0% CPU）。
   - 支持自定义探测频率（秒）、超时时间、代理模式（直连 / 跟随系统 / 自定义 HTTP 或 SOCKS5 代理），状态翻转（不通→通 / 通→不通）时弹出跨平台系统桌面通知与应用内 Toast。

4. **开机自启、单实例保护与优雅退出**
   - 跨平台开机自启写入：
     - **Windows**：注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
     - **macOS**：`~/Library/LaunchAgents/com.volt.app.plist`
     - **Linux**：`~/.config/autostart/volt.desktop`
   - 每个 BAT 脚本、终端命令和探测任务均可独立勾选「随软件启动自动执行」。

## 编译与运行

需要 **Rust 1.89+**（CPUI 最低要求）：

```bash
cargo test
cargo build --release
```
