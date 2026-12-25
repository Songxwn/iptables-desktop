#![cfg_attr(windows, windows_subsystem = "windows")]

mod appearance;
mod askpass;
mod assets;
mod export;
mod history;
mod jumpserver;
mod remote;
mod rules;
mod sessions;

use appearance::{accent, card, danger, rgb, Preferences};
use eframe::egui::{self, Color32, RichText, Ui};
use remote::{Auth, Connection, Mode, Request};
use rules::{Rule, System};
use std::sync::mpsc::{self, Receiver};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_appearance_while_editing() {
        let ctx = egui::Context::default();
        let mut desk = Desk {
            table: "nat",
            ..Default::default()
        };
        let (chains, rows) =
            rules::parse("-P POSTROUTING ACCEPT\n-A POSTROUTING -j SNAT --to-source 192.0.2.1\n")
                .unwrap();
        desk.chains = chains;
        desk.rows = rows;
        desk.draft = Some(desk.rows[0].clone());
        let command = desk.rows[0].action("nat", false).unwrap();
        for dark in [true, false] {
            for english in [true, false] {
                desk.prefs = Preferences {
                    english,
                    dark,
                    motion: true,
                };
                desk.prefs.apply(&ctx);
                let _ = ctx.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        assert_eq!(ui.visuals().dark_mode, dark);
                        desk.editor(ui);
                    });
                });
                assert_eq!(
                    desk.draft.as_ref().unwrap().action("nat", false).unwrap(),
                    command
                );
                let error = desk.prefs.message("端口无效：原文");
                assert_eq!(
                    error,
                    if english {
                        "Invalid port: 原文"
                    } else {
                        "端口无效：原文"
                    }
                );
            }
        }
    }
}

fn app_icon() -> std::sync::Arc<egui::IconData> {
    std::sync::Arc::new(
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
            .expect("bundled application icon is valid PNG"),
    )
}

fn main() -> eframe::Result {
    if std::env::var_os("NAT_DESK_ASKPASS").as_deref() == Some(std::ffi::OsStr::new("1")) {
        return askpass::run();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("iptables-config-tool")
            .with_icon(app_icon())
            .with_inner_size([1280., 800.])
            .with_min_inner_size([920., 640.]),
        ..Default::default()
    };
    eframe::run_native(
        "iptables-config-tool",
        options,
        Box::new(|cc| {
            let ctx = &cc.egui_ctx;
            install_fonts(ctx);
            let prefs = Preferences::load();
            prefs.apply(ctx);
            Ok(Box::new(Desk {
                sessions: sessions::Sessions::load(),
                prefs,
                conn: Connection {
                    port: "22".into(),
                    ..Default::default()
                },
                table: "nat",
                status: "填写连接信息，点击「读取规则」并确认命令。".into(),
                view_seen: u8::MAX,
                ..Default::default()
            }))
        }),
    )
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cn".into(),
        egui::FontData::from_static(include_bytes!("../NotoSansSC-Regular.otf")).into(),
    );
    for list in fonts.families.values_mut() {
        list.push("cn".into());
    }
    ctx.set_fonts(fonts);
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Read,
    Write,
    Save,
    Export,
}

type Output = Result<std::process::Output, String>;

#[derive(Default)]
struct Desk {
    history: history::History,
    export: export::State,
    sessions: sessions::Sessions,
    password: zeroize::Zeroizing<String>,
    assets: assets::Browser,
    prefs: Preferences,
    save_error: bool,
    conn: Connection,
    table: &'static str,
    view: usize,
    detected: Option<System>,
    system: Option<System>,
    snapshot: String,
    chains: Vec<String>,
    rows: Vec<Rule>,
    search: String,
    draft: Option<Rule>,
    error: String,
    pending: Option<(Task, Request)>,
    running: Option<(Task, Receiver<Output>)>,
    status: String,
    show_full: bool,
    loaded: bool,
    failed: bool,
    view_seen: u8,
    view_start: f32,
}

fn primary(ui: &mut Ui, label: &str) -> bool {
    appearance::primary_button(ui, true, label)
}

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str) {
    ui.label(label);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(218.),
    );
    ui.end_row();
}

impl Desk {
    fn anim_time(&self, ctx: &egui::Context) -> f32 {
        if self.prefs.motion {
            ctx.input(|i| i.time) as f32
        } else {
            0.0
        }
    }

    fn view_tag(&self) -> u8 {
        if self.assets.open {
            3
        } else if self.export.open && self.pending.is_none() && self.running.is_none() {
            4
        } else if self.running.is_some() {
            1
        } else if self.pending.is_some() {
            2
        } else if self.draft.is_some() {
            5
        } else {
            6
        }
    }

    fn clear(&mut self) {
        self.system = None;
        self.detected = None;
        self.loaded = false;
        self.snapshot.clear();
        self.chains.clear();
        self.rows.clear();
        self.draft = None;
        self.error.clear();
        self.export.reset();
    }

    fn prepare(&mut self, task: Task, cmd: String) {
        if task != Task::Export {
            self.loaded = false;
        }
        match self.conn.request(cmd) {
            Ok(req) => self.pending = Some((task, req)),
            Err(e) => {
                self.failed = true;
                if task == Task::Export {
                    self.export.fail(e.clone());
                }
                self.status = e;
            }
        }
    }

    fn finish(&mut self, task: Task, output: Output) {
        let decoded = output.and_then(|out| {
            self.history.capture(&out, &self.password, &self.conn.key);
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8(out.stdout).map_err(|_| "远端输出不是 UTF-8")?;
            if !out.status.success() {
                return Err(format!(
                    "SSH / 远端命令失败 ({})\n{stderr}\n{stdout}",
                    out.status
                ));
            }
            Ok((stdout, stderr))
        });
        self.apply_result(task, decoded);
        self.history
            .complete(self.failed, &self.status, &self.password, &self.conn.key);
    }

    fn apply_result(&mut self, task: Task, output: Result<(String, String), String>) {
        if task == Task::Export {
            // A backup export is a read-only side panel; it must not touch the loaded rules.
            let outcome = output.and_then(|(stdout, stderr)| {
                match export::parse(&stdout.replace("\r\n", "\n"), &self.export.requested) {
                    Ok(dumps) => Ok(dumps),
                    Err(problem) => Err(problem.message(&stderr, self.prefs)),
                }
            });
            match outcome {
                Ok(dumps) => {
                    let tables = dumps.len();
                    let rules: usize = dumps.iter().map(|d| d.rules).sum();
                    self.export
                        .set_result(dumps, &self.conn.host, &self.conn.port, export::now());
                    self.failed = false;
                    self.status = if self.prefs.english {
                        format!("Backup commands built: {tables} tables, {rules} rules.")
                    } else {
                        format!("已生成备份命令：{tables} 个表，{rules} 条规则。")
                    };
                }
                Err(message) => {
                    self.history
                        .detail(&message, &self.password, &self.conn.key);
                    self.export.fail(message);
                    self.failed = true;
                    self.status = self
                        .prefs
                        .t(
                            "备份导出失败，请查看导出页面的提示。",
                            "Backup export failed. See the message on the export page.",
                        )
                        .into();
                }
            }
            return;
        }
        if task != Task::Save {
            // A refreshed or changed table makes any earlier backup stale.
            self.clear();
        }
        let result = output.and_then(|(stdout, stderr)| {
            let msg = match task {
                Task::Read => {
                    let normalized = stdout.replace("\r\n", "\n");
                    let (system, snapshot) = rules::split_read(&normalized)?;
                    let (chains, rows) = rules::parse(snapshot)?;
                    self.system = system;
                    self.detected = system;
                    self.chains = chains;
                    self.rows = rows;
                    self.snapshot = snapshot.to_owned();
                    self.loaded = true;
                    String::new()
                }
                Task::Write => "已应用到运行中的规则。请重新读取核对，再保存到磁盘。".into(),
                Task::Save => format!(
                    "已保存全部 IPv4 表：{}",
                    self.system.ok_or("未收到链信息")?.path()
                ),
                Task::Export => unreachable!("handled above"),
            };
            Ok(format!("{msg}  {stderr}"))
        });
        self.failed = result.is_err();
        self.status = result.unwrap_or_else(|e| e);
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let l = self.prefs;
        if let Some(profile) =
            self.sessions
                .ui(ui, l, &self.conn, self.table, &self.assets.selected)
        {
            self.clear();
            self.assets = assets::Browser::default();
            self.assets.selected = profile.asset;
            self.conn = profile.conn;
            self.table = sessions::TABLES
                .into_iter()
                .find(|s| *s == profile.table)
                .unwrap_or("nat");
            self.password = Default::default();
            self.view = 0;
            self.search.clear();
            self.failed = false;
            self.status = "连接或表已切换，请读取规则。".into();
        }
        let before = (self.conn.clone(), self.table);
        ui.heading(l.t("服务器连接", "Connection"));
        let mode = self.conn.mode;
        let options = [
            (Mode::Direct, l.t("SSH 直连", "Direct SSH")),
            (Mode::Proxy, l.t("SSH 跳板 · ProxyJump", "SSH ProxyJump")),
            (
                Mode::JumpServer,
                l.t("JumpServer SSH 终端", "JumpServer SSH terminal"),
            ),
        ];
        egui::ComboBox::from_id_salt("mode")
            .width(220.)
            .selected_text(options.iter().find(|(m, _)| *m == mode).unwrap().1)
            .show_ui(ui, |ui| {
                for (m, label) in options {
                    ui.selectable_value(&mut self.conn.mode, m, label);
                }
            });
        let js = self.conn.mode == Mode::JumpServer;
        if mode != self.conn.mode {
            // Only move between the default ports; keep a custom SSH port intact.
            if js && self.conn.port.trim() == "22" {
                self.conn.port = "2222".into();
            } else if !js && self.conn.port.trim() == "2222" {
                self.conn.port = "22".into();
            } else if self.conn.port.trim().is_empty() {
                self.conn.port = if js { "2222" } else { "22" }.into();
            }
            // JumpServer logins usually combine a password with an OTP.
            if js && self.conn.auth == Auth::Agent {
                self.conn.auth = Auth::Password;
            }
        }
        if self.conn.mode == Mode::Proxy {
            field(
                ui,
                l.t("跳板地址", "Jump host"),
                &mut self.conn.proxy,
                "user@bastion:22",
            );
        }
        field(
            ui,
            if js {
                l.t("JumpServer 主机", "JumpServer host")
            } else {
                l.t("目标主机 / SSH 别名", "Host / SSH alias")
            },
            &mut self.conn.host,
            "host.example.com",
        );
        field(
            ui,
            l.t("SSH 端口", "SSH port"),
            &mut self.conn.port,
            if js { "2222" } else { "22" },
        );
        if js {
            ui.weak(l.t(
                "默认 2222，可填写任意自定义端口。",
                "Default 2222. Any custom SSH port is supported.",
            ));
        }
        if before.0.host != self.conn.host || mode != self.conn.mode {
            if self.assets.selected.is_some() {
                self.conn.asset.clear();
                self.conn.asset_name.clear();
                self.conn.account.clear();
            }
            self.assets = assets::Browser::default();
        }
        if js {
            field(
                ui,
                l.t("JumpServer 用户名", "JumpServer username"),
                &mut self.conn.user,
                "admin",
            );
            field(
                ui,
                l.t("目标资产 · 地址或名称", "Target asset · address or name"),
                &mut self.conn.asset,
                "10.0.0.10 / db-01",
            );
            field(
                ui,
                l.t("资产账号（可选）", "Asset account (optional)"),
                &mut self.conn.account,
                l.t("留空选第一项", "First if blank"),
            );
            if primary(ui, l.t("浏览 / 搜索我的资产", "Browse my assets")) {
                self.assets
                    .show(&self.conn.host, &self.conn.user, &self.conn.account);
            }
            // asset_name only disambiguates a browser-selected asset; hand edits drop it.
            if before.0.asset != self.conn.asset || before.0.user != self.conn.user {
                self.conn.asset_name.clear();
            }
            if before.0.user != self.conn.user
                || before.0.asset != self.conn.asset
                || before.0.asset_name != self.conn.asset_name
                || before.0.account != self.conn.account
            {
                self.assets.selected = None;
            }
            if let Some(asset) = &self.assets.selected {
                ui.colored_label(accent(ui), asset);
            }
            ui.weak(l.t(
                "登录后由 Opt> 文本菜单自动搜索并选择资产、协议和账号，再进入目标 shell 执行命令。",
                "Signs in, selects the asset, protocol and account in the Opt> text menu, then runs commands in the proxied shell.",
            ));
        } else {
            field(
                ui,
                l.t("SSH 用户名", "SSH username"),
                &mut self.conn.user,
                "admin",
            );
        }
        ui.separator();
        ui.strong(l.t("SSH 认证方式", "SSH authentication"));
        let password_label = if js {
            l.t("密码 + 动态口令 · 交互输入", "Password + OTP · prompt")
        } else {
            l.t("密码 / 动态口令 · 交互输入", "Password / OTP · prompt")
        };
        let methods = [
            (
                Auth::Agent,
                l.t("自动 · SSH Agent / 配置", "Auto · SSH Agent / config"),
            ),
            (Auth::Password, password_label),
            (Auth::Key, l.t("私钥文件", "Private key file")),
        ];
        egui::ComboBox::from_id_salt("auth")
            .width(220.)
            .selected_text(
                methods
                    .iter()
                    .find(|(m, _)| *m == self.conn.auth)
                    .unwrap()
                    .1,
            )
            .show_ui(ui, |ui| {
                for (method, label) in methods {
                    ui.selectable_value(&mut self.conn.auth, method, label);
                }
            });
        if before.0 != self.conn {
            self.password = Default::default();
        }
        match self.conn.auth {
            Auth::Agent => {
                if js {
                    ui.weak(l.t(
                        "使用密码 / OTP 登录时请选择「密码 + 动态口令」。",
                        "Choose Password + OTP for password / OTP login.",
                    ));
                }
            }
            Auth::Password => {
                ui.add(
                    egui::TextEdit::singleline(&mut *self.password)
                        .password(true)
                        .desired_width(218.)
                        .hint_text(if js {
                            l.t(
                                "JumpServer 登录密码（可留空）",
                                "JumpServer password (optional)",
                            )
                        } else {
                            l.t("SSH 登录密码（可留空）", "SSH password (optional)")
                        }),
                );
                if js {
                    ui.weak(l.t(
                        "留空时弹窗输入密码和 OTP / 验证码，随后自动在 JumpServer 菜单选择资产；均不保存。",
                        "Leave blank to enter the password and OTP in prompts, then select the asset in JumpServer's menu. Never saved.",
                    ));
                } else {
                    ui.weak(l.t(
                        "仅当前会话使用，留空则连接时询问密码或动态口令。",
                        "Memory only. Leave blank to be prompted for a password or OTP.",
                    ));
                }
            }
            Auth::Key => {
                if ui
                    .button(l.t("选择私钥文件…", "Choose private key…"))
                    .clicked()
                {
                    let mut dialog = rfd::FileDialog::new().set_title(l.t(
                        "选择 SSH 私钥（非 .pub）",
                        "Choose SSH private key (not .pub)",
                    ));
                    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                        .map(|p| std::path::PathBuf::from(p).join(".ssh"));
                    if let Some(dir) = std::path::Path::new(&self.conn.key)
                        .parent()
                        .filter(|d| d.is_dir())
                        .map(|d| d.to_owned())
                        .or(home.filter(|d| d.is_dir()))
                    {
                        dialog = dialog.set_directory(dir);
                    }
                    if let Some(file) = dialog.pick_file() {
                        self.conn.key = file.to_string_lossy().into_owned();
                    }
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.conn.key)
                        .desired_width(218.)
                        .hint_text(l.t("私钥绝对路径", "Absolute key path")),
                )
                .on_hover_text(&self.conn.key);
                ui.weak(l.t(
                    "选择 .ssh 下的 id_ed25519 或 id_rsa 等私钥，不要选 .pub。",
                    "Choose .ssh/id_ed25519 or id_rsa, not a .pub file.",
                ));
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(l.t("规则表", "Table"));
            egui::ComboBox::from_id_salt("table")
                .selected_text(self.table)
                .show_ui(ui, |ui| {
                    for table in sessions::TABLES {
                        ui.selectable_value(&mut self.table, table, table);
                    }
                });
        });
        if before.0 != self.conn || before.1 != self.table {
            self.sessions.changed();
            self.clear();
            self.view = 0;
            self.failed = false;
            self.status = "连接或表已切换，请读取规则。".into();
        }
        if ui
            .add_sized(
                [220., 38.],
                egui::Button::new(
                    RichText::new(if self.snapshot.is_empty() {
                        l.t("读取规则", "Load rules")
                    } else {
                        l.t("刷新规则", "Refresh rules")
                    })
                    .strong()
                    .color(Color32::WHITE),
                )
                .fill(rgb(0x305fd4)),
            )
            .clicked()
        {
            self.prepare(Task::Read, rules::read(self.table));
        }
        ui.separator();
        ui.strong(l.t("持久化 · 全部 IPv4 表", "Save all IPv4 tables"));
        if let Some(system) = self.detected {
            ui.colored_label(
                accent(ui),
                format!("{} · {}", l.t("自动", "Auto"), system.label()),
            );
        } else if self.snapshot.is_empty() {
            ui.weak(l.t("读取规则时自动识别系统", "OS detected when loading rules"));
        } else {
            ui.label(l.t("未知系统，请选择保存格式", "Unknown OS. Choose a format:"));
            for system in [System::Debian, System::CentOS] {
                ui.radio_value(&mut self.system, Some(system), system.label());
            }
        }
        if let Some(system) = self.system {
            ui.monospace(system.path());
        }
        if ui
            .add_enabled(
                self.system.is_some() && !self.snapshot.is_empty(),
                egui::Button::new(l.t("保存到服务器", "Save to server"))
                    .min_size(egui::vec2(220., 34.)),
            )
            .clicked()
        {
            if let Some(system) = self.system {
                self.prepare(Task::Save, system.save());
            }
        }
        ui.separator();
        ui.strong(l.t("备份导出", "Backup export"));
        ui.weak(l.t(
            "把选定的表导出为可执行的命令行，便于备份。",
            "Export selected tables as runnable command lines for backup.",
        ));
        if ui
            .add(
                egui::Button::new(l.t("打开备份导出", "Open backup export"))
                    .min_size(egui::vec2(220., 34.)),
            )
            .clicked()
        {
            self.export.open = true;
            self.draft = None;
        }
        ui.weak("OpenSSH · sudo -n");
    }

    fn list(&mut self, ui: &mut Ui) {
        let l = self.prefs;
        ui.horizontal_wrapped(|ui| {
            ui.heading(
                RichText::new(format!(
                    "{}  /  {}",
                    self.table.to_uppercase(),
                    l.t("规则管理", "Rules")
                ))
                .size(24.)
                .strong(),
            );
            ui.add_space(12.);
            ui.add_enabled_ui(!self.chains.is_empty(), |ui| {
                if self.table == "nat" {
                    for t in ["SNAT", "DNAT"] {
                        if primary(ui, &format!("+ {t}")) {
                            self.draft = Some(Rule::new(t));
                        }
                    }
                }
                if ui.button(l.t("+ 自定义", "+ Custom")).clicked() {
                    self.draft = Some(Rule {
                        chain: self.chains[0].clone(),
                        ..Rule::new("")
                    });
                }
            });
        });
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            for (i, name) in [l.t("全部规则", "All rules"), "SNAT", "DNAT"]
                .iter()
                .enumerate()
            {
                if self.table != "nat" && i > 0 {
                    break;
                }
                let n = self
                    .rows
                    .iter()
                    .filter(|r| i == 0 || r.target == *name)
                    .count();
                let count = if self.chains.is_empty() {
                    "–".to_string()
                } else {
                    n.to_string()
                };
                ui.selectable_value(
                    &mut self.view,
                    i,
                    RichText::new(format!("{name}   {count}")).strong(),
                );
            }
            ui.separator();
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .desired_width(195.)
                    .hint_text(l.t("搜索 IP、端口、链、备注", "IP, port, chain, comment")),
            );
            if !self.search.is_empty() && ui.small_button(l.t("清空", "Clear")).clicked() {
                self.search.clear();
            }
        });
        ui.separator();
        if self.chains.is_empty() {
            ui.add_space((ui.available_height() * 0.24).min(120.));
            let time = self.anim_time(ui.ctx());
            ui.vertical_centered(|ui| {
                appearance::network(ui, time);
                ui.heading(l.t("等待读取远程规则", "Load your remote rules"));
                ui.label(l.t(
                    "填写左侧连接信息，点击「读取规则」并确认命令。",
                    "Enter the connection details, then select Load rules and review the command.",
                ));
                ui.weak(l.t(
                    "首次连接请先确认主机指纹，并配置免密 sudo。",
                    "First verify the host key and set up passwordless sudo.",
                ));
            });
            return;
        }
        let query = self.search.to_lowercase();
        let mut delete = None;
        let mut visible = 0;
        egui::ScrollArea::both().show(ui, |ui| {
            egui::Grid::new("rules")
                .striped(true)
                .spacing([16., 9.])
                .show(ui, |ui| {
                    for h in [
                        l.t("操作", "Actions"),
                        l.t("链 / 序号", "Chain / #"),
                        l.t("动作", "Target"),
                        l.t("协议", "Protocol"),
                        l.t("源 / 端口", "Source / port"),
                        l.t("目的 / 端口", "Destination / port"),
                        l.t("转换至", "Translate to"),
                        l.t("备注 / 参数", "Comment / arguments"),
                    ] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for r in &self.rows {
                        if self.view != 0 && r.target != ["", "SNAT", "DNAT"][self.view] {
                            continue;
                        }
                        if !format!("{} {}", r.chain, r.spec)
                            .to_lowercase()
                            .contains(&query)
                        {
                            continue;
                        }
                        visible += 1;
                        ui.horizontal(|ui| {
                            if ui.small_button(l.t("编辑", "Edit")).clicked() {
                                self.draft = Some(r.clone());
                            }
                            if ui
                                .small_button(
                                    RichText::new(l.t("删除", "Delete")).color(danger(ui)),
                                )
                                .clicked()
                            {
                                delete = Some(r.clone());
                            }
                        });
                        ui.label(format!("{} #{}", r.chain, r.number));
                        let color = match r.target.as_str() {
                            "SNAT" => accent(ui),
                            "DNAT" => ui.visuals().selection.stroke.color,
                            _ => ui.visuals().text_color(),
                        };
                        egui::Frame::new()
                            .fill(color.gamma_multiply(0.12))
                            .corner_radius(6)
                            .inner_margin(4)
                            .show(ui, |ui| {
                                ui.label(RichText::new(&r.target).color(color).strong());
                            });
                        ui.label(if r.proto.is_empty() {
                            l.t("全部", "all")
                        } else {
                            &r.proto
                        });
                        for (addr, port) in [(&r.src, &r.sport), (&r.dst, &r.dport)] {
                            let mut text = if addr.is_empty() {
                                "*".into()
                            } else {
                                addr.clone()
                            };
                            if !port.is_empty() {
                                text.push_str(&format!(":{port}"));
                            }
                            ui.monospace(text);
                        }
                        ui.monospace(&r.to);
                        ui.label(if r.advanced { &r.spec } else { &r.comment })
                            .on_hover_text(&r.spec);
                        ui.end_row();
                    }
                });
        });
        if visible == 0 {
            ui.vertical_centered(|ui| {
                ui.label(l.t("没有匹配的规则", "No matching rules"));
            });
        }
        if let Some(r) = delete {
            self.change(&r, true);
        }
    }

    fn change(&mut self, r: &Rule, delete: bool) {
        match r.action(self.table, delete) {
            Ok(cmd) => self.prepare(
                Task::Write,
                rules::guarded(self.table, &self.snapshot, &cmd),
            ),
            Err(e) => {
                self.error = e.clone();
                self.loaded = false;
                self.failed = true;
                self.status = e;
            }
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let l = self.prefs;
        let Some(r) = self.draft.as_mut() else { return };
        let editing = r.number != 0;
        ui.heading(if editing {
            format!(
                "{}  /  {} #{}",
                l.t("编辑规则", "Edit rule"),
                r.chain,
                r.number
            )
        } else {
            format!(
                "{}  /  {}",
                l.t("追加规则", "Append rule"),
                if r.target.is_empty() {
                    l.t("自定义", "Custom")
                } else {
                    &r.target
                }
            )
        });
        ui.separator();
        if editing {
            ui.monospace(&r.spec);
        }
        egui::Grid::new("fields")
            .spacing([24., 10.])
            .show(ui, |ui| {
                ui.label(l.t("规则链", "Chain"));
                ui.add_enabled_ui(!editing, |ui| {
                    egui::ComboBox::from_id_salt("chain")
                        .selected_text(&r.chain)
                        .show_ui(ui, |ui| {
                            for c in &self.chains {
                                ui.selectable_value(&mut r.chain, c.clone(), c);
                            }
                        });
                });
                ui.end_row();
                if !r.advanced {
                    ui.label(l.t("协议", "Protocol"));
                    ui.horizontal(|ui| {
                        for p in ["", "tcp", "udp", "icmp"] {
                            ui.selectable_value(
                                &mut r.proto,
                                p.into(),
                                if p.is_empty() {
                                    l.t("全部", "All")
                                } else {
                                    p
                                },
                            );
                        }
                    });
                    ui.end_row();
                    field(
                        ui,
                        l.t("源 IP / CIDR", "Source IP / CIDR"),
                        &mut r.src,
                        l.t("任意", "Any"),
                    );
                    field(ui, l.t("源端口", "Source port"), &mut r.sport, "1024:65535");
                    field(
                        ui,
                        l.t("目的 IP / CIDR", "Destination IP / CIDR"),
                        &mut r.dst,
                        l.t("任意", "Any"),
                    );
                    field(ui, l.t("目的端口", "Destination port"), &mut r.dport, "443");
                    if r.chain != "POSTROUTING" && r.chain != "OUTPUT" {
                        field(ui, l.t("入接口", "Input interface"), &mut r.input, "eth0");
                    }
                    if r.chain != "PREROUTING" && r.chain != "INPUT" {
                        field(ui, l.t("出接口", "Output interface"), &mut r.output, "eth1");
                    }
                    field(
                        ui,
                        if r.target == "SNAT" {
                            l.t("转换源地址", "Translated source")
                        } else {
                            l.t("转换目的地址", "Translated destination")
                        },
                        &mut r.to,
                        l.t("IPv4 或 IPv4:端口", "IPv4 or IPv4:port"),
                    );
                    field(
                        ui,
                        l.t("备注", "Comment"),
                        &mut r.comment,
                        l.t("可选", "Optional"),
                    );
                }
            });
        if r.advanced {
            ui.label(l.t(
                "规则参数（不含 iptables、表、操作和链名）",
                "Rule arguments only (omit iptables, table, operation and chain)",
            ));
            ui.add(
                egui::TextEdit::singleline(&mut r.spec)
                    .desired_width(f32::INFINITY)
                    .hint_text("-p tcp --dport 443 -j ACCEPT"),
            );
        }
        ui.colored_label(danger(ui), l.message(&self.error));
        let mut cancel = false;
        let mut submit = false;
        ui.horizontal(|ui| {
            submit = primary(ui, l.t("预览命令", "Preview command"));
            cancel = ui.button(l.t("取消", "Cancel")).clicked();
        });
        if submit {
            let row = r.clone();
            self.change(&row, false);
        }
        if cancel {
            self.draft = None;
            self.error.clear();
        }
    }
}

impl eframe::App for Desk {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some((task, rx)) = &self.running {
            let result = match rx.try_recv() {
                Ok(x) => Some(x),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err("SSH 工作线程中断，请重新读取".into())),
            };
            if let Some(out) = result {
                self.finish(*task, out);
                self.running = None;
            }
        }
        let previous = self.prefs;
        let time = self.anim_time(ctx);
        egui::TopBottomPanel::top("toolbar")
            .exact_height(64.)
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(egui::Margin::symmetric(20, 0)),
            )
            .show(ctx, |ui| {
                self.prefs.header(ui, self.running.is_some(), time);
                let rect = ui.max_rect();
                let line = ctx.style().visuals.window_stroke.color;
                ui.painter()
                    .hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1.0, line));
                if self.prefs.motion {
                    appearance::shimmer(
                        ui.painter(),
                        rect.left(),
                        rect.right(),
                        rect.bottom(),
                        ctx.style().visuals.selection.stroke.color,
                        time,
                    );
                }
            });
        let l = self.prefs;
        if previous != l {
            l.apply(ctx);
            self.save_error = l.save().is_err();
            ctx.request_repaint();
        }
        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(egui::Margin::symmetric(20, 10)),
            )
            .show(ctx, |ui| {
                let t = time;
                ui.horizontal(|ui| {
                    self.history.button(ui, l);
                    let pulse = if self.prefs.motion {
                        0.55 + 0.45 * (t * 3.2).sin()
                    } else {
                        1.0
                    };
                    let dot = if self.failed { danger(ui) } else { accent(ui) };
                    ui.colored_label(dot.gamma_multiply(pulse), RichText::new("●").size(10.));
                    egui::ScrollArea::vertical()
                        .max_height(110.)
                        .show(ui, |ui| {
                            let msg = if self.loaded {
                                if l.english {
                                    format!(
                                        "Loaded {} rules across {} chains.{}",
                                        self.rows.len(),
                                        self.chains.len(),
                                        self.status
                                    )
                                } else {
                                    format!(
                                        "已读取 {} 条规则，{} 条链。{}",
                                        self.rows.len(),
                                        self.chains.len(),
                                        self.status
                                    )
                                }
                            } else {
                                l.message(&self.status)
                            };
                            ui.colored_label(
                                if self.failed { danger(ui) } else { accent(ui) },
                                msg,
                            );
                            if self.save_error {
                                ui.colored_label(
                                    danger(ui),
                                    l.t("无法保存外观设置", "Could not save appearance settings."),
                                );
                            }
                        });
                });
            });
        egui::SidePanel::left("connection")
            .exact_width(264.)
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(18),
            )
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_enabled_ui(
                    !self.assets.open
                        && self.pending.is_none()
                        && self.running.is_none()
                        && self.draft.is_none(),
                    |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| self.sidebar(ui));
                    },
                );
            });
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(if l.dark { rgb(0x0e1727) } else { rgb(0xeff4fb) })
                    .inner_margin(18),
            )
            .show(ctx, |ui| {
                appearance::ambient(ui, time);
                let tag = self.view_tag();
                if tag != self.view_seen {
                    self.view_seen = tag;
                    self.view_start = time;
                }
                let progress = if self.prefs.motion {
                    ((time - self.view_start) / 0.24).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let eased = 1.0 - (1.0 - progress).powi(3);
                ui.add_space((1.0 - eased) * 14.0);
                ui.set_opacity(0.2 + 0.8 * eased);
                card(ui).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    if self.assets.open {
                        let choice = egui::ScrollArea::vertical()
                            .id_salt("asset-browser")
                            .show(ui, |ui| self.assets.ui(ui, l))
                            .inner;
                        if let Some(choice) = choice {
                            if self.conn.user != choice.user {
                                self.password = Default::default();
                            }
                            self.conn.user = choice.user;
                            self.conn.asset = choice.asset;
                            self.conn.asset_name = choice.name;
                            self.conn.account = choice.account;
                            self.conn.login.clear();
                            self.sessions.changed();
                            self.clear();
                            self.view = 0;
                            self.search.clear();
                            self.failed = false;
                            self.status = "连接或表已切换，请读取规则。".into();
                        }
                        return;
                    }
                    if self.export.open && self.pending.is_none() && self.running.is_none() {
                        let request = egui::ScrollArea::vertical()
                            .id_salt("backup-export")
                            .show(ui, |ui| self.export.ui(ui, l))
                            .inner;
                        match request {
                            Some(export::Request::Load(tables)) => {
                                self.export.requested = tables.clone();
                                self.prepare(Task::Export, export::script(&tables));
                            }
                            Some(export::Request::Close) => self.export.open = false,
                            None => {}
                        }
                        return;
                    }
                    if self.running.is_some() {
                        let t = self.anim_time(ctx);
                        appearance::activity(
                            ui,
                            t,
                            l.t(
                                "正在连接 JumpServer 并执行命令… 如有密码 / OTP 弹窗请完成验证",
                                "Connecting to JumpServer and running the command… Complete any password / OTP prompt",
                            ),
                        );
                        return;
                    }
                    if let Some((task, req)) = &self.pending {
                        let mut show_full = self.show_full;
                        ui.heading(l.t("执行前确认", "Review command"));
                        if self.conn.mode == Mode::JumpServer {
                            let target = if self.conn.account.trim().is_empty() {
                                format!("{} → {}", self.conn.user, self.conn.asset)
                            } else {
                                format!(
                                    "{} → {}@{}",
                                    self.conn.user, self.conn.asset, self.conn.account
                                )
                            };
                            ui.strong(target);
                            if let Some(asset) = &self.assets.selected {
                                ui.weak(asset);
                            }
                        } else if let Some(asset) = &self.assets.selected {
                            ui.strong(asset);
                        }
                        ui.label(match task {
                            Task::Read => l.t(
                                "识别远端系统并读取当前表。",
                                "Detect the remote OS and read the selected table.",
                            ),
                            Task::Write => l.t(
                                "核对规则快照后立即修改运行中的规则。",
                                "Verify the snapshot, then modify the live rules immediately.",
                            ),
                            Task::Save => l.t(
                                "将覆盖服务器上的规则文件，保存当前全部 IPv4 表。",
                                "Overwrite the server’s rules file with all current IPv4 tables.",
                            ),
                            Task::Export => l.t(
                                "只读取选定的表，生成备份命令，不修改服务器。",
                                "Read the selected tables to build backup commands. Nothing is changed.",
                            ),
                        });
                        if *task == Task::Save {
                            if let Some(system) = self.system {
                                ui.strong(format!("{}  →  {}", system.label(), system.path()));
                            }
                        }
                        ui.add_space(6.);
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(
                                if l.dark { rgb(0x8fa8c8) } else { rgb(0x5b6b82) },
                                l.t(
                                    "只列出在服务器上以 sudo 执行的 iptables 命令：",
                                    "Only the iptables commands run on the server under sudo:",
                                ),
                            );
                            ui.checkbox(&mut show_full, l.t("显示完整脚本", "Show full script"))
                                .on_hover_text(l.t(
                                    "包含系统识别、快照校验和文件写入等辅助步骤",
                                    "Includes OS detection, snapshot checks and file writes",
                                ));
                        });
                        let shown = if show_full {
                            req.full_preview().to_owned()
                        } else {
                            req.preview()
                        };
                        egui::Frame::new()
                            .fill(rgb(0x0b1425))
                            .corner_radius(10)
                            .inner_margin(16)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.colored_label(
                                        rgb(0x79ead5),
                                        format!("{}:{}", self.conn.host, self.conn.port),
                                    );
                                    ui.colored_label(rgb(0xffd479), "sudo -n");
                                    if ui
                                        .small_button(l.t("复制服务器命令", "Copy server command"))
                                        .on_hover_text(l.t(
                                            "复制在服务器上执行的完整 sudo 命令",
                                            "Copy the exact sudo command sent to the server",
                                        ))
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(req.command().to_owned());
                                    }
                                });
                                ui.add_space(4.);
                                egui::ScrollArea::both()
                                    .max_height((ui.available_height() - 120.).max(60.))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(shown).monospace().color(rgb(0xd9e9ff)),
                                        );
                                    });
                            });
                        self.show_full = show_full;
                        if primary(ui, l.t("确认执行", "Confirm and run")) {
                            let (task, request) = self.pending.take().unwrap();
                            self.history.start(task,&self.conn,&request,&self.password);
                            let (tx, rx) = mpsc::channel();
                            let ctx = ctx.clone();
                            let password = if self.conn.auth == Auth::Password {
                                self.password.clone()
                            } else {
                                Default::default()
                            };
                            std::thread::spawn(move || {
                                let _ = tx.send(request.run(password));
                                ctx.request_repaint();
                            });
                            self.running = Some((task, rx));
                            self.status = "正在等待 SSH 返回…".into();
                            self.failed = false;
                        } else if ui.button(l.t("返回", "Back")).clicked() {
                            self.pending = None;
                        }
                    } else if self.draft.is_some() {
                        egui::ScrollArea::vertical().show(ui, |ui| self.editor(ui));
                    } else {
                        self.list(ui);
                    }
                });
                if progress < 1.0 {
                    ctx.request_repaint_after(std::time::Duration::from_millis(16));
                }
            });
        self.history.window(ctx, l);
        if self.prefs.motion && ctx.input(|i| i.focused) {
            // Keep the ambient hero animations running at a calm ~30 fps.
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
    }
}
