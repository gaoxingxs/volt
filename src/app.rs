use crate::autostart::set_launch_on_boot;
use crate::config::{
    AppConfig, BatPausePolicy, BatTaskConfig, CommandTaskConfig, ProbeTargetConfig, ProxyMode,
};
use crate::net_probe::ProbeScheduler;
use crate::runner::{TaskManager, TaskStatus};
use crate::shell_detect::{DetectedShell, detect_shells};
use crate::tray::TrayController;
use cpui::{App, Appearance, Bitmap, FileDialog, Ui, Window};
use cpui_icons::IconName;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ActiveTab {
    BatScripts,
    TerminalCommands,
    WebsiteProbes,
    Settings,
}

const DIALOG_BAT_FILE: &str = "pick_bat_file";
const DIALOG_BAT_DIR: &str = "pick_bat_dir";
const DIALOG_CMD_DIR: &str = "pick_cmd_dir";

pub struct ToolboxApp {
    tab: ActiveTab,
    appearance: Appearance,
    brand_icon: Option<Bitmap>,
    waker_installed: bool,
    config: AppConfig,
    shells: Vec<DetectedShell>,
    tasks: TaskManager,
    probes: ProbeScheduler,
    tray: TrayController,
    selected_task_id: Option<u64>,
    show_bat_form: bool,
    show_cmd_form: bool,
    show_probe_form: bool,

    // 新建 BAT 表单状态
    new_bat_name: String,
    new_bat_path: String,
    new_bat_args: String,
    new_bat_dir: String,
    new_bat_auto_key: bool,
    new_bat_visible: bool,
    new_bat_autorun: bool,

    // 新建终端命令表单状态
    new_cmd_name: String,
    new_cmd_shell_idx: usize,
    new_cmd_text: String,
    new_cmd_dir: String,
    new_cmd_autorun: bool,

    // 新建网站探测表单状态
    new_probe_name: String,
    new_probe_url: String,
    new_probe_interval: String,
    new_probe_proxy: String,
    new_probe_use_system_proxy: bool,
    new_probe_autorun: bool,
}

impl ToolboxApp {
    pub fn new(is_autostart: bool) -> Self {
        let config = AppConfig::load();
        let shells = detect_shells();
        let tasks = TaskManager::default();
        let probes = ProbeScheduler::start(config.probe_targets.clone());

        for bat in &config.bat_tasks {
            if bat.auto_run_on_launch {
                tasks.start_bat(bat);
            }
        }
        for cmd in &config.command_tasks {
            if cmd.auto_run_on_launch {
                if let Some(shell) = shells.iter().find(|s| s.id == cmd.shell_id).or(shells.first()) {
                    tasks.start_command(cmd, shell);
                }
            }
        }

        let _ = is_autostart;

        Self {
            tab: ActiveTab::BatScripts,
            appearance: Appearance::System,
            brand_icon: Bitmap::from_rgba(32, 32, include_bytes!(concat!(env!("OUT_DIR"), "/icon_32.rgba")).to_vec()),
            waker_installed: false,
            show_bat_form: config.bat_tasks.is_empty(),
            show_cmd_form: config.command_tasks.is_empty(),
            show_probe_form: config.probe_targets.is_empty(),
            config,
            shells,
            tasks,
            probes,
            tray: TrayController::new(),
            selected_task_id: None,
            new_bat_name: String::new(),
            new_bat_path: String::new(),
            new_bat_args: String::new(),
            new_bat_dir: String::new(),
            new_bat_auto_key: true,
            new_bat_visible: false,
            new_bat_autorun: false,
            new_cmd_name: String::new(),
            new_cmd_shell_idx: 0,
            new_cmd_text: String::new(),
            new_cmd_dir: String::new(),
            new_cmd_autorun: false,
            new_probe_name: String::new(),
            new_probe_url: "https://example.com".into(),
            new_probe_interval: "30".into(),
            new_probe_proxy: String::new(),
            new_probe_use_system_proxy: false,
            new_probe_autorun: true,
        }
    }

    fn ensure_waker(&mut self, ui: &Ui<'_>) {
        if !self.waker_installed {
            let waker = ui.waker();
            self.tasks.set_waker(waker.clone());
            self.probes.set_waker(waker);
            self.waker_installed = true;
        }
    }

    fn handle_file_dialogs_and_drops(&mut self, ui: &mut Ui<'_>) {
        if let Some(paths) = ui.file_dialog_result(DIALOG_BAT_FILE) {
            if let Some(p) = paths.first() {
                self.new_bat_path = p.display().to_string();
                if self.new_bat_name.trim().is_empty() {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        self.new_bat_name = stem.to_string();
                    }
                }
                if self.new_bat_dir.trim().is_empty() {
                    if let Some(parent) = p.parent() {
                        self.new_bat_dir = parent.display().to_string();
                    }
                }
            }
        }
        if let Some(paths) = ui.file_dialog_result(DIALOG_BAT_DIR) {
            if let Some(p) = paths.first() {
                self.new_bat_dir = p.display().to_string();
            }
        }
        if let Some(paths) = ui.file_dialog_result(DIALOG_CMD_DIR) {
            if let Some(p) = paths.first() {
                self.new_cmd_dir = p.display().to_string();
            }
        }

        // 支持直接将 .bat / .cmd / .sh 脚本拖放到窗口快速填充
        let dropped = ui.dropped_files().to_vec();
        if let Some(first) = dropped.first() {
            self.tab = ActiveTab::BatScripts;
            self.show_bat_form = true;
            self.new_bat_path = first.display().to_string();
            if let Some(stem) = first.file_stem().and_then(|s| s.to_str()) {
                self.new_bat_name = stem.to_string();
            }
            if let Some(parent) = first.parent() {
                self.new_bat_dir = parent.display().to_string();
            }
            ui.toast("已载入拖放的脚本路径").icon(IconName::FileShell).primary();
        }
    }

    fn flush_probe_toasts(&self, ui: &mut Ui<'_>) {
        for ev in self.probes.drain_toasts() {
            if ev.recovered {
                ui.toast(&ev.title)
                    .description(&ev.description)
                    .icon(IconName::Wifi)
                    .success();
            } else {
                ui.toast(&ev.title)
                    .description(&ev.description)
                    .icon(IconName::WifiOff)
                    .danger();
            }
        }
    }

    fn render_sidebar(&mut self, ui: &mut Ui<'_>) {
        let running = self.tasks.running_count();
        let bat_count = self.config.bat_tasks.len();
        let cmd_count = self.config.command_tasks.len();
        let probe_count = self.config.probe_targets.len();

        ui.column()
            .w(236)
            .h_fill()
            .bg_muted()
            .p(14)
            .gap(6)
            .children(|ui| {
                // 品牌头部
                ui.row().items_center().gap(10).px(6).py(6).children(|ui| {
                    if let Some(ref bmp) = self.brand_icon {
                        ui.image(bmp).size(32, 32);
                    } else {
                        ui.icon(IconName::Zap);
                    }
                    ui.column().gap(1).children(|ui| {
                        ui.text("Volt").font_bold();
                        ui.text("极速桌面工作台").text_sm().muted();
                    });
                });

                ui.separator();

                ui.sidebar_label("工作台");
                render_nav_item(ui, &mut self.tab, ActiveTab::BatScripts, "BAT 脚本", IconName::FileShell, bat_count);
                render_nav_item(ui, &mut self.tab, ActiveTab::TerminalCommands, "终端命令", IconName::Terminal, cmd_count);
                render_nav_item(ui, &mut self.tab, ActiveTab::WebsiteProbes, "网站探测", IconName::Globe, probe_count);

                ui.sidebar_label("系统");
                render_nav_item(ui, &mut self.tab, ActiveTab::Settings, "开机与设置", IconName::Settings, 0);

                ui.spacer();

                // 底部运行状态卡片 + 分段式外观快捷切换
                let theme = ui.theme();
                ui.card().w_fill().px(12).py(10).gap(10).children(|ui| {
                    ui.row().w_fill().items_center().justify_between().children(|ui| {
                        ui.row().items_center().gap(6).children(|ui| {
                            ui.icon(IconName::Cpu).text_color(theme.muted_foreground);
                            ui.text("活跃任务").text_sm().muted();
                        });
                        if running > 0 {
                            ui.badge(format!("{running} 运行中")).success();
                        } else {
                            ui.badge("空闲");
                        }
                    });

                    ui.separator();

                    ui.row().w_fill().items_center().justify_between().children(|ui| {
                        ui.text("外观").text_sm().muted();
                        ui.row()
                            .items_center()
                            .gap(2)
                            .p(2)
                            .rounded_md()
                            .bg_muted()
                            .children(|ui| {
                                let modes = [
                                    (Appearance::System, IconName::Monitor, "跟随系统"),
                                    (Appearance::Light, IconName::Sun, "浅色模式"),
                                    (Appearance::Dark, IconName::Moon, "深色模式"),
                                ];
                                for (mode, icon, tip) in modes {
                                    let is_cur = self.appearance == mode;
                                    let clicked = if is_cur {
                                        ui.button(tip)
                                            .icon(icon)
                                            .icon_only()
                                            .tooltip(tip)
                                            .primary()
                                            .small()
                                            .clicked()
                                    } else {
                                        ui.button(tip)
                                            .icon(icon)
                                            .icon_only()
                                            .tooltip(tip)
                                            .ghost()
                                            .small()
                                            .clicked()
                                    };
                                    if clicked {
                                        self.appearance = mode;
                                        ui.set_appearance(mode);
                                    }
                                }
                            });
                    });
                });
            });
    }

    fn render_bat_tab(&mut self, ui: &mut Ui<'_>) {
        // 顶部标题栏
        ui.row().w_fill().items_center().justify_between().children(|ui| {
            ui.column().gap(2).children(|ui| {
                ui.heading("BAT 脚本托管");
                ui.text("静默隐藏黑框、自动跳过 pause 暂停提示，并实时追踪子进程监听端口（支持直接拖放脚本）")
                    .text_sm()
                    .muted();
            });
            let toggle_label = if self.show_bat_form { "收起表单" } else { "新建脚本" };
            let toggle_icon = if self.show_bat_form { IconName::ChevronUp } else { IconName::Plus };
            if ui.button(toggle_label).icon(toggle_icon).primary().clicked() {
                self.show_bat_form = !self.show_bat_form;
            }
        });

        // 折叠式添加卡片
        if self.show_bat_form {
            ui.card().w_fill().p(16).gap(12).children(|ui| {
                ui.row().w_fill().gap(10).children(|ui| {
                    ui.text_input(&mut self.new_bat_name)
                        .placeholder("任务名称（如：本地 API）")
                        .w(200);
                    ui.text_input(&mut self.new_bat_path)
                        .placeholder("脚本路径（如 D:\\scripts\\start.bat）");
                    if ui.button("浏览").icon(IconName::FolderOpen).outline().clicked() {
                        ui.show_file_dialog(
                            DIALOG_BAT_FILE,
                            FileDialog::open_file()
                                .title("选择脚本文件")
                                .filter("脚本文件", &["bat", "cmd", "sh"]),
                        );
                    }
                });

                ui.row().w_fill().gap(10).children(|ui| {
                    ui.text_input(&mut self.new_bat_args)
                        .placeholder("启动参数（支持双引号包裹含空格路径）");
                    ui.text_input(&mut self.new_bat_dir)
                        .placeholder("工作目录（可选，默认脚本所在目录）");
                    if ui.button("目录").icon(IconName::Folder).outline().clicked() {
                        ui.show_file_dialog(
                            DIALOG_BAT_DIR,
                            FileDialog::open_folder().title("选择工作目录"),
                        );
                    }
                });

                ui.row().w_fill().items_center().justify_between().children(|ui| {
                    ui.row().items_center().gap(16).children(|ui| {
                        ui.switch(&mut self.new_bat_auto_key, "自动跳过暂停 (pause)");
                        ui.switch(&mut self.new_bat_visible, "弹出独立终端");
                        ui.switch(&mut self.new_bat_autorun, "启动软件后自动执行");
                    });
                    if ui.button("保存脚本").icon(IconName::Check).primary().clicked() {
                        if self.new_bat_path.trim().is_empty() {
                            ui.toast("请先选择或填写脚本路径").icon(IconName::Alert).warning();
                        } else {
                            let id = self.config.alloc_id();
                            let policy = if self.new_bat_visible {
                                BatPausePolicy::VisibleConsole
                            } else if self.new_bat_auto_key {
                                BatPausePolicy::AutoPressKey
                            } else {
                                BatPausePolicy::ManualWait
                            };
                            let name = if self.new_bat_name.trim().is_empty() {
                                self.new_bat_path.trim().to_string()
                            } else {
                                self.new_bat_name.trim().to_string()
                            };
                            self.config.bat_tasks.push(BatTaskConfig {
                                id,
                                name: name.clone(),
                                script_path: self.new_bat_path.trim().to_string(),
                                args: self.new_bat_args.trim().to_string(),
                                working_dir: self.new_bat_dir.trim().to_string(),
                                pause_policy: policy,
                                auto_run_on_launch: self.new_bat_autorun,
                            });
                            self.config.save();
                            self.new_bat_name.clear();
                            self.new_bat_path.clear();
                            self.new_bat_args.clear();
                            self.new_bat_dir.clear();
                            self.show_bat_form = false;
                            ui.toast(format!("已添加脚本「{name}」")).icon(IconName::Check).success();
                        }
                    }
                });
            });
        }

        // 任务列表
        if self.config.bat_tasks.is_empty() {
            ui.card().w_fill().p(32).center().children(|ui| {
                ui.empty("还没有托管任何 BAT 脚本")
                    .icon(IconName::FileShell)
                    .description("点击右上角「新建脚本」，或直接将 .bat 文件拖放到窗口中即可添加");
            });
            return;
        }

        let mut start_idx = None;
        let mut stop_id = None;
        let mut enter_id = None;
        let mut del_idx = None;
        let mut copy_port: Option<u16> = None;

        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                for (idx, bat) in self.config.bat_tasks.iter().enumerate() {
                    let (status, pid, ports) = {
                        let map = self.tasks.states.lock().unwrap();
                        if let Some(st) = map.get(&bat.id) {
                            (st.status.clone(), st.pid, st.ports.clone())
                        } else {
                            (TaskStatus::Idle, None, Vec::new())
                        }
                    };
                    let is_running = matches!(status, TaskStatus::Running | TaskStatus::WaitingForKey);
                    let waiting_key = status == TaskStatus::WaitingForKey;

                    ui.card().w_fill().p(14).gap(8).children(|ui| {
                        ui.row().w_fill().items_center().justify_between().children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.icon(IconName::FileShell);
                                ui.text(&bat.name).font_semibold();
                                render_status_badge(ui, &status, pid);
                                if bat.auto_run_on_launch {
                                    ui.badge("自启").icon(IconName::Zap).primary();
                                }
                            });

                            ui.row().items_center().gap(6).children(|ui| {
                                if waiting_key
                                    && ui.button("发送回车").icon(IconName::ReturnKey).primary().small().clicked()
                                {
                                    enter_id = Some(bat.id);
                                }
                                if is_running {
                                    if ui.button("停止").icon(IconName::Stop).danger().small().clicked() {
                                        stop_id = Some(bat.id);
                                    }
                                } else if ui.button("启动").icon(IconName::Play).primary().small().clicked() {
                                    start_idx = Some(idx);
                                    self.selected_task_id = Some(bat.id);
                                }
                                if ui.button("日志").icon(IconName::Terminal).outline().small().clicked() {
                                    self.selected_task_id = Some(bat.id);
                                }
                                if ui.button("删除").icon(IconName::Trash).icon_only().tooltip("删除").ghost().small().clicked() {
                                    del_idx = Some(idx);
                                }
                            });
                        });

                        // 路径与实时监听端口行
                        ui.row().w_fill().items_center().justify_between().children(|ui| {
                            ui.text(&bat.script_path).text_sm().mono().muted().truncate();
                            ui.row().items_center().gap(6).children(|ui| {
                                for lp in &ports {
                                    if ui
                                        .button(format!("{}:{}", lp.protocol, lp.port))
                                        .icon(IconName::Server)
                                        .outline()
                                        .small()
                                        .clicked()
                                    {
                                        copy_port = Some(lp.port);
                                    }
                                }
                            });
                        });
                    });
                }
            });
        });

        if let Some(port) = copy_port {
            ui.copy_text(format!("http://127.0.0.1:{port}"));
            ui.toast(format!("已复制端口地址 http://127.0.0.1:{port}"))
                .icon(IconName::Copy)
                .success();
        }
        if let Some(i) = start_idx {
            self.tasks.start_bat(&self.config.bat_tasks[i]);
        }
        if let Some(id) = enter_id {
            self.tasks.send_enter(id);
        }
        if let Some(id) = stop_id {
            self.tasks.stop_task(id);
        }
        if let Some(i) = del_idx {
            let removed = self.config.bat_tasks.remove(i);
            self.tasks.stop_task(removed.id);
            if self.selected_task_id == Some(removed.id) {
                self.selected_task_id = None;
            }
            self.config.save();
            ui.toast(format!("已删除脚本「{}」", removed.name)).icon(IconName::Trash);
        }
    }

    fn render_commands_tab(&mut self, ui: &mut Ui<'_>) {
        ui.row().w_fill().items_center().justify_between().children(|ui| {
            ui.column().gap(2).children(|ui| {
                ui.heading("终端命令预设");
                ui.text(format!(
                    "已自动探测到 {} 个本机终端（支持 Git Bash、PowerShell 7、CMD、Zsh、Bash 等）",
                    self.shells.len()
                ))
                .text_sm()
                .muted();
            });
            ui.row().gap(8).children(|ui| {
                if ui.button("刷新终端").icon(IconName::Refresh).outline().clicked() {
                    self.shells = detect_shells();
                    self.new_cmd_shell_idx = 0;
                    ui.toast(format!("探测完成，共发现 {} 个终端", self.shells.len()))
                        .icon(IconName::Terminal)
                        .primary();
                }
                let toggle_label = if self.show_cmd_form { "收起表单" } else { "新建命令" };
                let toggle_icon = if self.show_cmd_form { IconName::ChevronUp } else { IconName::Plus };
                if ui.button(toggle_label).icon(toggle_icon).primary().clicked() {
                    self.show_cmd_form = !self.show_cmd_form;
                }
            });
        });

        if self.show_cmd_form {
            let shell_options: Vec<(usize, String)> = self
                .shells
                .iter()
                .enumerate()
                .map(|(i, s)| (i, s.display_name.clone()))
                .collect();

            ui.card().w_fill().p(16).gap(12).children(|ui| {
                ui.row().w_fill().gap(10).children(|ui| {
                    ui.text_input(&mut self.new_cmd_name)
                        .placeholder("预设名称（如：前端开发服）")
                        .w(210);
                    if !shell_options.is_empty() {
                        ui.select(&mut self.new_cmd_shell_idx, &shell_options).w(190);
                    }
                    ui.text_input(&mut self.new_cmd_dir)
                        .placeholder("工作目录（可选）");
                    if ui.button("目录").icon(IconName::Folder).outline().clicked() {
                        ui.show_file_dialog(
                            DIALOG_CMD_DIR,
                            FileDialog::open_folder().title("选择命令工作目录"),
                        );
                    }
                });

                ui.row().w_fill().gap(10).children(|ui| {
                    ui.text_input(&mut self.new_cmd_text)
                        .placeholder("输入要执行的终端命令（如：pnpm dev 或 python3 -m http.server 8000）");
                });

                ui.row().w_fill().items_center().justify_between().children(|ui| {
                    ui.switch(&mut self.new_cmd_autorun, "启动软件后自动执行");
                    if ui.button("保存命令").icon(IconName::Check).primary().clicked() {
                        if self.new_cmd_text.trim().is_empty() {
                            ui.toast("请输入要执行的命令").icon(IconName::Alert).warning();
                        } else {
                            let shell_id = self
                                .shells
                                .get(self.new_cmd_shell_idx)
                                .map(|s| s.id.clone())
                                .unwrap_or_else(|| "sh".into());
                            let id = self.config.alloc_id();
                            let name = if self.new_cmd_name.trim().is_empty() {
                                self.new_cmd_text.trim().to_string()
                            } else {
                                self.new_cmd_name.trim().to_string()
                            };
                            self.config.command_tasks.push(CommandTaskConfig {
                                id,
                                name: name.clone(),
                                shell_id,
                                command: self.new_cmd_text.trim().to_string(),
                                working_dir: self.new_cmd_dir.trim().to_string(),
                                auto_run_on_launch: self.new_cmd_autorun,
                            });
                            self.config.save();
                            self.new_cmd_name.clear();
                            self.new_cmd_text.clear();
                            self.new_cmd_dir.clear();
                            self.show_cmd_form = false;
                            ui.toast(format!("已保存命令「{name}」")).icon(IconName::Check).success();
                        }
                    }
                });
            });
        }

        if self.config.command_tasks.is_empty() {
            ui.card().w_fill().p(32).center().children(|ui| {
                ui.empty("还没有保存任何终端命令")
                    .icon(IconName::Terminal)
                    .description("把常用的服务启动、构建或调试命令存成预设，一键运行并自动监听端口");
            });
            return;
        }

        let mut run_idx = None;
        let mut stop_id = None;
        let mut del_idx = None;
        let mut copy_port: Option<u16> = None;

        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                for (idx, cmd) in self.config.command_tasks.iter().enumerate() {
                    let (status, pid, ports) = {
                        let map = self.tasks.states.lock().unwrap();
                        if let Some(st) = map.get(&cmd.id) {
                            (st.status.clone(), st.pid, st.ports.clone())
                        } else {
                            (TaskStatus::Idle, None, Vec::new())
                        }
                    };
                    let is_running = matches!(status, TaskStatus::Running | TaskStatus::WaitingForKey);

                    ui.card().w_fill().p(14).gap(8).children(|ui| {
                        ui.row().w_fill().items_center().justify_between().children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.icon(IconName::Terminal);
                                ui.text(&cmd.name).font_semibold();
                                ui.badge(&cmd.shell_id);
                                render_status_badge(ui, &status, pid);
                                if cmd.auto_run_on_launch {
                                    ui.badge("自启").icon(IconName::Zap).primary();
                                }
                            });

                            ui.row().items_center().gap(6).children(|ui| {
                                if is_running {
                                    if ui.button("停止").icon(IconName::Stop).danger().small().clicked() {
                                        stop_id = Some(cmd.id);
                                    }
                                } else if ui.button("执行").icon(IconName::Play).primary().small().clicked() {
                                    run_idx = Some(idx);
                                    self.selected_task_id = Some(cmd.id);
                                }
                                if ui.button("日志").icon(IconName::FileText).outline().small().clicked() {
                                    self.selected_task_id = Some(cmd.id);
                                }
                                if ui.button("删除").icon(IconName::Trash).icon_only().tooltip("删除").ghost().small().clicked() {
                                    del_idx = Some(idx);
                                }
                            });
                        });

                        ui.row().w_fill().items_center().justify_between().children(|ui| {
                            ui.text(&cmd.command).text_sm().mono().muted().truncate();
                            ui.row().items_center().gap(6).children(|ui| {
                                for lp in &ports {
                                    if ui
                                        .button(format!("{}:{}", lp.protocol, lp.port))
                                        .icon(IconName::Server)
                                        .outline()
                                        .small()
                                        .clicked()
                                    {
                                        copy_port = Some(lp.port);
                                    }
                                }
                            });
                        });
                    });
                }
            });
        });

        if let Some(port) = copy_port {
            ui.copy_text(format!("http://127.0.0.1:{port}"));
            ui.toast(format!("已复制端口地址 http://127.0.0.1:{port}"))
                .icon(IconName::Copy)
                .success();
        }
        if let Some(i) = run_idx {
            let cmd = &self.config.command_tasks[i];
            if let Some(shell) = self
                .shells
                .iter()
                .find(|s| s.id == cmd.shell_id)
                .or(self.shells.first())
            {
                self.tasks.start_command(cmd, shell);
            }
        }
        if let Some(id) = stop_id {
            self.tasks.stop_task(id);
        }
        if let Some(i) = del_idx {
            let removed = self.config.command_tasks.remove(i);
            self.tasks.stop_task(removed.id);
            if self.selected_task_id == Some(removed.id) {
                self.selected_task_id = None;
            }
            self.config.save();
            ui.toast(format!("已删除命令「{}」", removed.name)).icon(IconName::Trash);
        }
    }

    fn render_probes_tab(&mut self, ui: &mut Ui<'_>) {
        ui.row().w_fill().items_center().justify_between().children(|ui| {
            ui.column().gap(2).children(|ui| {
                ui.heading("网站连通性探测");
                ui.text("单线程低功耗调度，支持直连 / 系统代理 / HTTP & SOCKS5 代理，状态翻转时自动弹出系统通知")
                    .text_sm()
                    .muted();
            });
            let toggle_label = if self.show_probe_form { "收起表单" } else { "新增站点" };
            let toggle_icon = if self.show_probe_form { IconName::ChevronUp } else { IconName::Plus };
            if ui.button(toggle_label).icon(toggle_icon).primary().clicked() {
                self.show_probe_form = !self.show_probe_form;
            }
        });

        if self.show_probe_form {
            ui.card().w_fill().p(16).gap(12).children(|ui| {
                ui.row().w_fill().gap(10).children(|ui| {
                    ui.text_input(&mut self.new_probe_name)
                        .placeholder("站点名称（如：GitHub）")
                        .w(190);
                    ui.text_input(&mut self.new_probe_url)
                        .placeholder("https://example.com");
                    ui.text_input(&mut self.new_probe_interval)
                        .placeholder("频率(秒)")
                        .w(100);
                });

                ui.row().w_fill().gap(10).children(|ui| {
                    ui.text_input(&mut self.new_probe_proxy)
                        .placeholder("自定义代理（留空则直连，例：http://127.0.0.1:7890 或 socks5://127.0.0.1:1080）");
                });

                ui.row().w_fill().items_center().justify_between().children(|ui| {
                    ui.row().items_center().gap(16).children(|ui| {
                        ui.switch(&mut self.new_probe_use_system_proxy, "无自定义代理时跟随系统代理");
                        ui.switch(&mut self.new_probe_autorun, "启动软件后自动探测");
                    });
                    if ui.button("添加站点").icon(IconName::Check).primary().clicked() {
                        if self.new_probe_url.trim().is_empty() {
                            ui.toast("请填写探测网址").icon(IconName::Alert).warning();
                        } else {
                            let id = self.config.alloc_id();
                            let interval = self.new_probe_interval.trim().parse::<u64>().unwrap_or(30).max(1);
                            let proxy = if !self.new_probe_proxy.trim().is_empty() {
                                ProxyMode::Custom(self.new_probe_proxy.trim().to_string())
                            } else if self.new_probe_use_system_proxy {
                                ProxyMode::System
                            } else {
                                ProxyMode::Direct
                            };
                            let name = if self.new_probe_name.trim().is_empty() {
                                self.new_probe_url.trim().to_string()
                            } else {
                                self.new_probe_name.trim().to_string()
                            };
                            self.config.probe_targets.push(ProbeTargetConfig {
                                id,
                                name: name.clone(),
                                url: self.new_probe_url.trim().to_string(),
                                interval_secs: interval,
                                timeout_secs: 5,
                                proxy,
                                enabled: true,
                                auto_run_on_launch: self.new_probe_autorun,
                            });
                            self.config.save();
                            self.probes.sync_targets(self.config.probe_targets.clone());
                            self.new_probe_name.clear();
                            self.show_probe_form = false;
                            ui.toast(format!("已添加探测站点「{name}」"))
                                .icon(IconName::Bell)
                                .success();
                        }
                    }
                });
            });
        }

        if self.config.probe_targets.is_empty() {
            ui.card().w_fill().p(32).center().children(|ui| {
                ui.empty("还没有添加探测站点")
                    .icon(IconName::Globe)
                    .description("添加任意 HTTP/HTTPS 地址与检测频率，网络从不通变为连通时将自动弹窗提醒");
            });
            return;
        }

        let results = self.probes.snapshot_results();
        let mut del_idx = None;
        let mut toggle_idx = None;
        let mut trigger_id = None;

        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                for (idx, p) in self.config.probe_targets.iter().enumerate() {
                    let res = results.get(&p.id);
                    let proxy_label = match &p.proxy {
                        ProxyMode::Direct => "直连",
                        ProxyMode::System => "系统代理",
                        ProxyMode::Custom(_) => "自定义代理",
                    };

                    ui.card().w_fill().p(14).gap(8).children(|ui| {
                        ui.row().w_fill().items_center().justify_between().children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.icon(IconName::Globe);
                                ui.text(&p.name).font_semibold();
                                match res.and_then(|r| r.reachable) {
                                    Some(true) => {
                                        ui.badge(res.map(|r| r.message.as_str()).unwrap_or("在线"))
                                            .icon(IconName::Wifi)
                                            .success();
                                    }
                                    Some(false) => {
                                        ui.badge(res.map(|r| r.message.as_str()).unwrap_or("不可达"))
                                            .icon(IconName::WifiOff)
                                            .danger();
                                    }
                                    None => {
                                        ui.badge(if p.enabled { "等待探测" } else { "已暂停" });
                                    }
                                }
                                ui.badge(proxy_label);
                                ui.badge(format!("每 {}s", p.interval_secs));
                            });

                            ui.row().items_center().gap(6).children(|ui| {
                                if ui.button("立即探测").icon(IconName::Refresh).outline().small().clicked() {
                                    trigger_id = Some(p.id);
                                }
                                if ui
                                    .button(if p.enabled { "暂停" } else { "启用" })
                                    .icon(if p.enabled { IconName::Pause } else { IconName::Play })
                                    .ghost()
                                    .small()
                                    .clicked()
                                {
                                    toggle_idx = Some(idx);
                                }
                                if ui.button("删除").icon(IconName::Trash).icon_only().tooltip("删除").ghost().small().clicked() {
                                    del_idx = Some(idx);
                                }
                            });
                        });

                        ui.text(&p.url).text_sm().mono().muted().truncate();
                    });
                }
            });
        });

        if let Some(id) = trigger_id {
            self.probes.trigger_now(id);
        }
        if let Some(i) = toggle_idx {
            self.config.probe_targets[i].enabled = !self.config.probe_targets[i].enabled;
            self.config.save();
            self.probes.sync_targets(self.config.probe_targets.clone());
        }
        if let Some(i) = del_idx {
            let removed = self.config.probe_targets.remove(i);
            self.config.save();
            self.probes.sync_targets(self.config.probe_targets.clone());
            ui.toast(format!("已移除站点「{}」", removed.name)).icon(IconName::Trash);
        }
    }

    fn render_settings_tab(&mut self, ui: &mut Ui<'_>) {
        ui.column().gap(2).children(|ui| {
            ui.heading("开机与系统设置");
            ui.text("管理开机自启、关闭窗口后台驻留、界面主题外观与本机配置路径").text_sm().muted();
        });

        ui.card().w_fill().p(16).gap(14).children(|ui| {
            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text("开机自动启动").font_semibold();
                    ui.text("随操作系统登录自动启动，并触发已勾选的脚本、命令与网站探测")
                        .text_sm()
                        .muted();
                });
                let mut boot = self.config.launch_on_boot;
                if ui.switch(&mut boot, "").changed() {
                    match set_launch_on_boot(boot) {
                        Ok(()) => {
                            self.config.launch_on_boot = boot;
                            self.config.save();
                            ui.toast(if boot { "已开启开机自启" } else { "已关闭开机自启" })
                                .icon(IconName::Power)
                                .success();
                        }
                        Err(e) => {
                            ui.toast(format!("设置开机自启失败: {e}"))
                                .icon(IconName::Alert)
                                .danger();
                        }
                    }
                }
            });

            ui.separator();

            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text("关闭窗口时在后台运行").font_semibold();
                    ui.text("开启后点击右上角关闭按钮将隐藏到状态栏托盘图标，脚本与网站探测继续在后台运行")
                        .text_sm()
                        .muted();
                });
                let mut to_tray = self.config.close_to_tray;
                if ui.switch(&mut to_tray, "").changed() {
                    self.config.close_to_tray = to_tray;
                    self.config.save();
                    ui.toast(if to_tray {
                        "关闭窗口将最小化到托盘后台运行"
                    } else {
                        "关闭窗口将直接退出程序"
                    })
                    .icon(IconName::Settings)
                    .success();
                }
            });

            ui.separator();

            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text("界面外观主题").font_semibold();
                    ui.text("支持跟随系统自动切换浅色或深色主题").text_sm().muted();
                });
                let options = [
                    (Appearance::System, "跟随系统"),
                    (Appearance::Light, "浅色模式"),
                    (Appearance::Dark, "深色模式"),
                ];
                if ui.select(&mut self.appearance, &options).w(150).changed() {
                    ui.set_appearance(self.appearance);
                }
            });

            ui.separator();

            let cfg_path = AppConfig::config_path().display().to_string();
            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.column().gap(2).children(|ui| {
                    ui.text("本地配置文件").font_semibold();
                    ui.text(&cfg_path).text_sm().mono().muted();
                });
                if ui.button("复制路径").icon(IconName::Copy).outline().small().clicked() {
                    ui.copy_text(&cfg_path);
                    ui.toast("已复制配置文件路径").icon(IconName::Copy).success();
                }
            });
        });

        // 已探测到的本机终端清单
        ui.card().w_fill().p(16).gap(10).children(|ui| {
            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.text("已探测到的本机终端").font_semibold();
                ui.badge(format!("{} 个可用", self.shells.len())).primary();
            });
            for sh in &self.shells {
                ui.row().w_fill().items_center().justify_between().children(|ui| {
                    ui.text(&sh.display_name).text_sm().font_medium();
                    ui.text(sh.executable.display().to_string())
                        .text_sm()
                        .mono()
                        .muted();
                });
            }
        });
    }

    fn render_log_drawer(&mut self, ui: &mut Ui<'_>) {
        let Some(id) = self.selected_task_id else {
            return;
        };

        let (text, pid) = {
            let map = self.tasks.states.lock().unwrap();
            map.get(&id)
                .map(|s| (s.log_text(), s.pid))
                .unwrap_or_else(|| (String::from("暂无输出日志..."), None))
        };

        let mut close_drawer = false;
        let mut clear_now = false;
        let mut copy_now = false;

        ui.card().w_fill().bg_muted().p(12).gap(8).children(|ui| {
            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.row().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Terminal);
                    ui.text(format!("任务 #{id} 实时输出")).font_semibold().text_sm();
                    if let Some(p) = pid {
                        ui.badge(format!("PID {p}")).success();
                    }
                    ui.text("环形缓冲上限 256 KB").text_sm().muted();
                });
                ui.row().items_center().gap(6).children(|ui| {
                    if ui.button("复制").icon(IconName::Copy).outline().small().clicked() {
                        copy_now = true;
                    }
                    if ui.button("清空").icon(IconName::Eraser).outline().small().clicked() {
                        clear_now = true;
                    }
                    if ui.button("关闭").icon(IconName::Close).icon_only().tooltip("关闭日志").outline().small().clicked() {
                        close_drawer = true;
                    }
                });
            });

            ui.scroll().w_fill().max_h(170).children(|ui| {
                let display = if text.is_empty() {
                    "暂无输出日志...".to_string()
                } else {
                    text.clone()
                };
                ui.text(display).mono().text_sm().selectable();
            });
        });

        if copy_now {
            ui.copy_text(&text);
            ui.toast("已复制任务日志").icon(IconName::Copy).success();
        }
        if clear_now {
            self.tasks.clear_log(id);
        }
        if close_drawer {
            self.selected_task_id = None;
        }
    }
}

fn render_nav_item(
    ui: &mut Ui<'_>,
    current: &mut ActiveTab,
    value: ActiveTab,
    label: &str,
    icon: IconName,
    count: usize,
) {
    let active = *current == value;
    let theme = ui.theme();
    let (_, resp) = ui
        .row()
        .w_fill()
        .items_center()
        .justify_between()
        .px(10)
        .py(8)
        .rounded_md()
        .when(active, |c| c.bg(theme.accent).shadow_sm())
        .when(!active, |c| c.hover(|s| s.bg(theme.surface)))
        .children_with_response(|ui| {
            ui.row().items_center().gap(8).children(|ui| {
                if active {
                    ui.icon(icon).text_color(theme.accent_foreground);
                    ui.text(label).font_semibold().text_color(theme.accent_foreground);
                } else {
                    ui.icon(icon).text_color(theme.muted_foreground);
                    ui.text(label).text_color(theme.foreground);
                }
            });
            if count > 0 {
                if active {
                    ui.text(count.to_string())
                        .text_sm()
                        .font_semibold()
                        .text_color(theme.accent_foreground);
                } else {
                    ui.text(count.to_string()).text_sm().muted();
                }
            }
        });
    if resp.clicked() {
        *current = value;
    }
}

fn render_status_badge(ui: &mut Ui<'_>, status: &TaskStatus, pid: Option<u32>) {
    match status {
        TaskStatus::Idle => {
            ui.badge("空闲");
        }
        TaskStatus::Running => {
            let label = pid.map(|p| format!("运行中 · {p}")).unwrap_or_else(|| "运行中".into());
            ui.badge(label).success();
        }
        TaskStatus::WaitingForKey => {
            ui.badge("等待按键继续").icon(IconName::ReturnKey).warning();
        }
        TaskStatus::Exited(0) => {
            ui.badge("已完成").icon(IconName::Check);
        }
        TaskStatus::Exited(c) => {
            ui.badge(format!("已退出 ({c})")).warning();
        }
        TaskStatus::Failed(_) => {
            ui.badge("启动失败").icon(IconName::Alert).danger();
        }
    }
}

impl App for ToolboxApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.ensure_waker(ui);
        self.handle_file_dialogs_and_drops(ui);
        self.flush_probe_toasts(ui);

        ui.row().fill().children(|ui| {
            self.render_sidebar(ui);

            ui.column().fill().p(22).gap(16).children(|ui| {
                match self.tab {
                    ActiveTab::BatScripts => self.render_bat_tab(ui),
                    ActiveTab::TerminalCommands => self.render_commands_tab(ui),
                    ActiveTab::WebsiteProbes => self.render_probes_tab(ui),
                    ActiveTab::Settings => self.render_settings_tab(ui),
                }

                if matches!(self.tab, ActiveTab::BatScripts | ActiveTab::TerminalCommands) {
                    self.render_log_drawer(ui);
                }
            });
        });
    }

    fn close_requested(&mut self, _window: Window) -> bool {
        if self.config.close_to_tray && self.tray.hide_to_tray(self.tasks.clone()) {
            return false;
        }
        // 优雅退出：关闭所有托管子进程与 Windows Job Object，防止残留孤儿进程
        self.tasks.stop_all();
        true
    }
}

#[cfg(test)]
impl ToolboxApp {
    pub fn demo_for_preview() -> Self {
        let mut app = Self::new(false);
        app.show_bat_form = true;
        app.config.bat_tasks = vec![
            BatTaskConfig {
                id: 1,
                name: "本地后端 API 服务".into(),
                script_path: r"D:\workspace\api\start-dev.bat".into(),
                args: "--port 8080".into(),
                working_dir: r"D:\workspace\api".into(),
                pause_policy: BatPausePolicy::AutoPressKey,
                auto_run_on_launch: true,
            },
            BatTaskConfig {
                id: 2,
                name: "数据同步批处理".into(),
                script_path: r"D:\scripts\sync-db.bat".into(),
                args: String::new(),
                working_dir: r"D:\scripts".into(),
                pause_policy: BatPausePolicy::ManualWait,
                auto_run_on_launch: false,
            },
        ];
        app.config.command_tasks.push(CommandTaskConfig {
            id: 3,
            name: "Vite 前端开发服".into(),
            shell_id: "pwsh7".into(),
            command: "pnpm dev --port 5173".into(),
            working_dir: r"D:\workspace\web".into(),
            auto_run_on_launch: true,
        });
        app.config.probe_targets.push(ProbeTargetConfig {
            id: 4,
            name: "GitHub".into(),
            url: "https://github.com".into(),
            interval_secs: 30,
            timeout_secs: 5,
            proxy: ProxyMode::System,
            enabled: true,
            auto_run_on_launch: true,
        });
        {
            let mut map = app.tasks.states.lock().unwrap();
            let st1 = map.entry(1).or_default();
            st1.status = TaskStatus::Running;
            st1.pid = Some(14820);
            st1.ports.push(crate::port_watch::ListeningPort {
                protocol: "TCP",
                port: 8080,
                pid: 14820,
            });
            st1.push_log("[已启动] PID=14820");
            st1.push_log("2026-12-01 07:15:01 INFO  Server listening on http://127.0.0.1:8080");
            st1.push_log("[自动处理] 检测到暂停提示，已自动发送回车继续");

            let st2 = map.entry(2).or_default();
            st2.status = TaskStatus::WaitingForKey;
            st2.pid = Some(9312);
        }
        app.selected_task_id = Some(1);
        app
    }
}
