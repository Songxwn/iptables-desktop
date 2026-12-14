#![cfg_attr(windows, windows_subsystem = "windows")]

mod remote;
mod rules;

use eframe::egui::{self, Color32, RichText, Ui};
use remote::{Connection, Mode, Request};
use rules::Rule;
use std::sync::mpsc::{self, Receiver};

const TEAL: Color32 = Color32::from_rgb(12, 116, 109);
const RED: Color32 = Color32::from_rgb(184, 51, 57);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280., 800.])
            .with_min_inner_size([920., 640.]),
        ..Default::default()
    };
    eframe::run_native(
        "NAT Desk · iptables",
        options,
        Box::new(|cc| {
            let ctx = &cc.egui_ctx;
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "cn".into(),
                egui::FontData::from_static(include_bytes!("../NotoSansSC-Regular.otf")).into(),
            );
            for list in fonts.families.values_mut() {
                list.push("cn".into());
            }
            ctx.set_fonts(fonts);
            ctx.set_visuals(egui::Visuals::light());
            ctx.style_mut(|style| {
                style.spacing.button_padding = egui::vec2(12., 7.);
                style.spacing.item_spacing = egui::vec2(9., 9.);
                style.spacing.interact_size.y = 28.;
                for font in style.text_styles.values_mut() {
                    font.size += 2.;
                }
            });
            Ok(Box::new(Desk {
                conn: Connection {
                    port: "22".into(),
                    ..Default::default()
                },
                table: "nat",
                status: "填写连接信息，点击「读取规则」并确认命令。".into(),
                ..Default::default()
            }))
        }),
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Read,
    Write,
    Save,
}

type Output = Result<(String, String), String>;

#[derive(Default)]
struct Desk {
    conn: Connection,
    table: &'static str,
    view: usize,
    path: usize,
    snapshot: String,
    chains: Vec<String>,
    rows: Vec<Rule>,
    search: String,
    draft: Option<Rule>,
    error: String,
    pending: Option<(Task, Request)>,
    running: Option<(Task, Receiver<Output>)>,
    status: String,
    failed: bool,
}

fn primary(ui: &mut Ui, label: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(label).color(Color32::WHITE)).fill(TEAL))
        .clicked()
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
    fn clear(&mut self) {
        self.snapshot.clear();
        self.chains.clear();
        self.rows.clear();
        self.draft = None;
        self.error.clear();
    }

    fn prepare(&mut self, task: Task, cmd: String) {
        match self.conn.request(cmd) {
            Ok(req) => self.pending = Some((task, req)),
            Err(e) => {
                self.failed = true;
                self.status = e;
            }
        }
    }

    fn finish(&mut self, task: Task, output: Output) {
        if task != Task::Save {
            self.clear();
        }
        let result = output.and_then(|(stdout, stderr)| {
            let msg = match task {
                Task::Read => {
                    let (chains, rows) = rules::parse(&stdout)?;
                    self.chains = chains;
                    self.rows = rows;
                    self.snapshot = stdout.replace("\r\n", "\n");
                    format!(
                        "已读取 {} 条规则，{} 条链。",
                        self.rows.len(),
                        self.chains.len()
                    )
                }
                Task::Write => "已应用到运行中的规则。请重新读取核对，再保存到磁盘。".into(),
                Task::Save => format!("已保存全部 IPv4 表：{}", rules::PATHS[self.path]),
            };
            Ok(format!("{msg}  {stderr}"))
        });
        self.failed = result.is_err();
        self.status = result.unwrap_or_else(|e| e);
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let before = (self.conn.clone(), self.table);
        ui.heading(RichText::new("NAT Desk").strong().color(TEAL).size(26.));
        ui.label("远程 IPv4 规则管理");
        ui.separator();
        ui.strong("连接方式");
        let mode = self.conn.mode;
        for (m, label) in [
            (Mode::Direct, "SSH 直连"),
            (Mode::Proxy, "SSH 跳板 · ProxyJump"),
            (Mode::JumpServer, "JumpServer 资产直连"),
        ] {
            ui.radio_value(&mut self.conn.mode, m, label);
        }
        let js = self.conn.mode == Mode::JumpServer;
        if mode != self.conn.mode {
            self.conn.port = if js { "2222" } else { "22" }.into();
        }
        if self.conn.mode == Mode::Proxy {
            field(ui, "跳板地址", &mut self.conn.proxy, "user@bastion:22");
        }
        field(
            ui,
            if js {
                "JumpServer 主机"
            } else {
                "目标主机 / SSH 别名"
            },
            &mut self.conn.host,
            "host.example.com",
        );
        field(ui, "SSH 端口", &mut self.conn.port, "22");
        if js {
            field(ui, "完整资产登录名", &mut self.conn.login, "用户@账号@资产");
        } else {
            field(ui, "SSH 用户名", &mut self.conn.user, "admin");
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("规则表");
            egui::ComboBox::from_id_salt("table")
                .selected_text(self.table)
                .show_ui(ui, |ui| {
                    for table in ["nat", "filter", "mangle", "raw", "security"] {
                        ui.selectable_value(&mut self.table, table, table);
                    }
                });
        });
        if before.0 != self.conn || before.1 != self.table {
            self.clear();
            self.view = 0;
            self.failed = false;
            self.status = "连接或表已切换，请读取规则。".into();
        }
        if primary(ui, "读取规则 / 刷新") {
            self.prepare(Task::Read, rules::read(self.table));
        }
        ui.separator();
        ui.strong("持久化 · 全部 IPv4 表");
        for (i, p) in rules::PATHS.iter().enumerate() {
            ui.radio_value(&mut self.path, i, *p);
        }
        if ui
            .add_enabled(!self.snapshot.is_empty(), egui::Button::new("保存到服务器"))
            .clicked()
        {
            self.prepare(Task::Save, rules::save(self.path));
        }
        ui.weak("OpenSSH 密钥 / Agent · sudo -n");
    }

    fn list(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.heading(format!("{}  /  规则", self.table.to_uppercase()));
            ui.add(
                egui::TextEdit::singleline(&mut self.search).hint_text("搜索 IP、端口、链、备注"),
            );
            ui.add_enabled_ui(!self.chains.is_empty(), |ui| {
                if self.table == "nat" {
                    for t in ["SNAT", "DNAT"] {
                        if primary(ui, &format!("+ {t}")) {
                            self.draft = Some(Rule::new(t));
                        }
                    }
                }
                if ui.button("+ 自定义").clicked() {
                    self.draft = Some(Rule {
                        chain: self.chains[0].clone(),
                        ..Rule::new("")
                    });
                }
            });
        });
        if self.table == "nat" {
            ui.horizontal(|ui| {
                for (i, name) in ["全部", "SNAT", "DNAT"].iter().enumerate() {
                    let n = self
                        .rows
                        .iter()
                        .filter(|r| i == 0 || r.target == *name)
                        .count();
                    ui.selectable_value(&mut self.view, i, format!("{name}  {n}"));
                }
            });
        }
        ui.separator();
        if self.chains.is_empty() {
            ui.add_space(80.);
            ui.vertical_centered(|ui| {
                ui.heading("等待读取远程规则");
                ui.label("首次连接请先在系统终端确认主机指纹，并配置 SSH 密钥及免密 sudo。");
            });
            return;
        }
        let query = self.search.to_lowercase();
        let mut delete = None;
        egui::ScrollArea::both().show(ui, |ui| {
            egui::Grid::new("rules")
                .striped(true)
                .spacing([16., 9.])
                .show(ui, |ui| {
                    for h in [
                        "操作",
                        "链 / 序号",
                        "动作",
                        "协议",
                        "源 / 端口",
                        "目的 / 端口",
                        "转换至",
                        "备注 / 参数",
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
                        ui.horizontal(|ui| {
                            if ui.small_button("编辑").clicked() {
                                self.draft = Some(r.clone());
                            }
                            if ui.small_button(RichText::new("删除").color(RED)).clicked() {
                                delete = Some(r.clone());
                            }
                        });
                        ui.label(format!("{} #{}", r.chain, r.number));
                        ui.colored_label(TEAL, &r.target);
                        ui.label(if r.proto.is_empty() { "all" } else { &r.proto });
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
                self.failed = true;
                self.status = e;
            }
        }
    }

    fn editor(&mut self, ui: &mut Ui) {
        let Some(r) = self.draft.as_mut() else { return };
        let editing = r.number != 0;
        ui.heading(if editing {
            format!("编辑规则  /  {} #{}", r.chain, r.number)
        } else {
            format!("追加规则  /  {}", r.target)
        });
        ui.separator();
        if editing {
            ui.monospace(&r.spec);
        }
        egui::Grid::new("fields")
            .spacing([24., 10.])
            .show(ui, |ui| {
                ui.label("规则链");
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
                    ui.label("协议");
                    ui.horizontal(|ui| {
                        for p in ["", "tcp", "udp", "icmp"] {
                            ui.selectable_value(
                                &mut r.proto,
                                p.into(),
                                if p.is_empty() { "全部" } else { p },
                            );
                        }
                    });
                    ui.end_row();
                    field(ui, "源 IP / CIDR", &mut r.src, "任意");
                    field(ui, "源端口", &mut r.sport, "如 1024:65535");
                    field(ui, "目的 IP / CIDR", &mut r.dst, "任意");
                    field(ui, "目的端口", &mut r.dport, "如 443");
                    if r.chain != "POSTROUTING" && r.chain != "OUTPUT" {
                        field(ui, "入接口", &mut r.input, "如 eth0");
                    }
                    if r.chain != "PREROUTING" && r.chain != "INPUT" {
                        field(ui, "出接口", &mut r.output, "如 eth1");
                    }
                    field(
                        ui,
                        if r.target == "SNAT" {
                            "转换源地址"
                        } else {
                            "转换目的地址"
                        },
                        &mut r.to,
                        "IPv4 或 IPv4:端口",
                    );
                    field(ui, "备注", &mut r.comment, "可选");
                }
            });
        if r.advanced {
            ui.label("规则参数（不含 iptables、表、操作和链名）");
            ui.add(
                egui::TextEdit::singleline(&mut r.spec)
                    .desired_width(f32::INFINITY)
                    .hint_text("-p tcp --dport 443 -j ACCEPT"),
            );
        }
        ui.colored_label(RED, &self.error);
        let mut cancel = false;
        let mut submit = false;
        ui.horizontal(|ui| {
            submit = primary(ui, "预览命令");
            cancel = ui.button("取消").clicked();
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
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .max_height(110.)
                .show(ui, |ui| {
                    ui.colored_label(if self.failed { RED } else { TEAL }, &self.status);
                });
        });
        egui::SidePanel::left("connection")
            .exact_width(246.)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_enabled_ui(
                    self.pending.is_none() && self.running.is_none() && self.draft.is_none(),
                    |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| self.sidebar(ui));
                    },
                );
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.running.is_some() {
                ui.spinner();
                ui.label("正在执行已确认的命令…");
                return;
            }
            if let Some((task, req)) = &self.pending {
                ui.heading("执行前确认");
                ui.label(match task {
                    Task::Read => "读取远端当前表。",
                    Task::Write => "核对规则快照后立即修改运行中的规则。",
                    Task::Save => "将覆盖服务器上的规则文件，保存当前全部 IPv4 表。",
                });
                ui.separator();
                egui::ScrollArea::both()
                    .max_height(ui.available_height() - 100.)
                    .show(ui, |ui| {
                        ui.monospace(req.preview());
                    });
                if primary(ui, "确认执行") {
                    let (task, request) = self.pending.take().unwrap();
                    let (tx, rx) = mpsc::channel();
                    let ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(request.run());
                        ctx.request_repaint();
                    });
                    self.running = Some((task, rx));
                    self.status = "正在等待 SSH 返回…".into();
                    self.failed = false;
                } else if ui.button("返回").clicked() {
                    self.pending = None;
                }
            } else if self.draft.is_some() {
                egui::ScrollArea::vertical().show(ui, |ui| self.editor(ui));
            } else {
                self.list(ui);
            }
        });
    }
}
