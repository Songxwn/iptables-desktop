//! Session-local SSH execution history. Never retain the SSH arguments or environment.
use crate::{
    appearance::{accent, danger, Preferences},
    export,
    remote::{Connection, Mode, Request},
    Task,
};
use eframe::egui::{self, Ui};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const LIMIT: usize = 100;
const MAX_BYTES: usize = 16 * 1024;

#[derive(Default)]
pub struct History {
    entries: VecDeque<Entry>,
    next: u64,
    open: bool,
    failures_only: bool,
    query: String,
    full: bool,
    notice: String,
}

struct Entry {
    id: u64,
    timestamp: String,
    started: Instant,
    elapsed: Option<Duration>,
    failed: bool,
    code: Option<i32>,
    operation: (&'static str, &'static str),
    target: String,
    preview: String,
    command: String,
    stdout: String,
    stderr: String,
    note: String,
}

// Apply redaction before truncating so a secret crossing the size limit cannot leak a prefix.
fn bounded(value: &str, password: &str, key: &str) -> String {
    let mut s = value.to_owned();
    for secret in [password, key] {
        if !secret.is_empty() {
            s = s.replace(secret, "[redacted]");
        }
    }
    if s.len() > MAX_BYTES {
        let mut end = MAX_BYTES;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
        s.push_str("\n… [truncated]");
    }
    s
}

impl Entry {
    fn summary(&self, l: Preferences) -> String {
        let state = if self.elapsed.is_none() {
            l.t("执行中", "Running")
        } else if self.failed {
            l.t("失败", "Failed")
        } else {
            l.t("成功", "Success")
        };
        let elapsed = self.elapsed.unwrap_or_else(|| self.started.elapsed());
        let code = self
            .code
            .map(|n| format!(" · exit {n}"))
            .unwrap_or_default();
        format!(
            "#{}  {} UTC · {} · {} · {} ms{code}",
            self.id,
            self.timestamp,
            l.t(self.operation.0, self.operation.1),
            state,
            elapsed.as_millis()
        )
    }

    fn text(&self, l: Preferences, full: bool) -> String {
        let mut s = format!(
            "{}\n{}\n\n{}\n{}",
            self.summary(l),
            self.target,
            if full {
                l.t("远端命令", "Remote command")
            } else {
                l.t("iptables 命令 · sudo 执行", "iptables commands · via sudo")
            },
            if full { &self.command } else { &self.preview }
        );
        for (title, value) in [
            (l.t("诊断", "Diagnostic"), &self.note),
            ("stderr", &self.stderr),
            ("stdout", &self.stdout),
        ] {
            if !value.is_empty() {
                s.push_str(&format!("\n\n{title}\n{value}"));
            }
        }
        s
    }
}

impl History {
    pub fn start(&mut self, task: Task, conn: &Connection, request: &Request, password: &str) {
        let preview = request.preview();
        let operation = match task {
            Task::Read => ("读取规则", "Read rules"),
            Task::Save => ("保存配置", "Save tables"),
            Task::Export => ("备份导出", "Export backup"),
            Task::Write => match preview.split_whitespace().nth(3) {
                Some("-D") => ("删除规则", "Delete rule"),
                Some("-R") => ("修改规则", "Replace rule"),
                _ => ("追加规则", "Append rule"),
            },
        };
        let route = match conn.mode {
            Mode::Direct => "SSH".to_owned(),
            Mode::Proxy => format!("ProxyJump ({})", conn.proxy),
            Mode::JumpServer => "JumpServer".to_owned(),
        };
        let login = if conn.mode == Mode::JumpServer {
            if conn.account.trim().is_empty() {
                format!("{} → {}", conn.user, conn.asset)
            } else {
                format!("{} → {}@{}", conn.user, conn.asset, conn.account)
            }
        } else {
            conn.user.clone()
        };
        self.next += 1;
        self.entries.push_front(Entry {
            id: self.next,
            timestamp: export::stamp(export::now()),
            started: Instant::now(),
            elapsed: None,
            failed: false,
            code: None,
            operation,
            target: bounded(
                &format!("{route} · {login} → {}:{}", conn.host, conn.port),
                password,
                &conn.key,
            ),
            preview: bounded(&preview, password, &conn.key),
            command: bounded(request.command(), password, &conn.key),
            stdout: String::new(),
            stderr: String::new(),
            note: String::new(),
        });
        self.entries.truncate(LIMIT);
        self.notice.clear();
    }

    pub fn capture(&mut self, out: &std::process::Output, password: &str, key: &str) {
        if let Some(e) = self.entries.front_mut() {
            e.code = out.status.code();
            e.stdout = bounded(&String::from_utf8_lossy(&out.stdout), password, key);
            e.stderr = bounded(&String::from_utf8_lossy(&out.stderr), password, key);
        }
    }

    pub fn detail(&mut self, msg: &str, password: &str, key: &str) {
        if let Some(e) = self.entries.front_mut() {
            e.note = bounded(msg, password, key);
        }
    }

    pub fn complete(&mut self, failed: bool, msg: &str, password: &str, key: &str) {
        if let Some(e) = self.entries.front_mut() {
            e.elapsed = Some(e.started.elapsed());
            e.failed = failed;
            if failed && e.note.is_empty() {
                // SSH failures already include both streams in the status message.
                let detail = if e.code.is_some_and(|n| n != 0) {
                    msg.lines().next().unwrap_or(msg)
                } else {
                    msg
                };
                e.note = bounded(detail, password, key);
            }
        }
    }

    pub fn button(&mut self, ui: &mut Ui, l: Preferences) {
        let caption = format!("{}  {}", l.t("执行日志", "SSH logs"), self.entries.len());
        if ui.selectable_label(self.open, caption).clicked() {
            self.open = !self.open;
        }
    }

    pub fn window(&mut self, ctx: &egui::Context, l: Preferences) {
        if !self.open {
            return;
        }
        let mut open = true;
        egui::Window::new(l.t("SSH 执行日志", "SSH execution log"))
            .id(egui::Id::new("ssh-log"))
            .open(&mut open)
            .default_size([780., 480.])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.query).hint_text(
                            l.t("搜索目标、命令、输出", "Search target, command, output"),
                        ),
                    );
                    ui.checkbox(&mut self.failures_only, l.t("仅失败", "Failures only"));
                    ui.checkbox(&mut self.full, l.t("完整命令", "Full command"));
                    if ui.button(l.t("清空已完成", "Clear finished")).clicked() {
                        self.entries.retain(|e| e.elapsed.is_none());
                        self.notice.clear();
                    }
                });
                if self.entries.front().is_some_and(|e| e.elapsed.is_none()) {
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
                let query = self.query.trim().to_lowercase();
                let filtered: Vec<_> = self
                    .entries
                    .iter()
                    .filter(|e| {
                        (!self.failures_only || e.failed)
                            && (query.is_empty()
                                || [&e.target, &e.command, &e.note, &e.stdout, &e.stderr]
                                    .iter()
                                    .any(|s| s.to_lowercase().contains(&query)))
                    })
                    .collect();
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!(
                        "{} / {} · {}",
                        filtered.len(),
                        self.entries.len(),
                        l.t("仅本次运行 · 最近 100 条", "In memory · last 100")
                    ));
                    if ui
                        .add_enabled(
                            !filtered.is_empty(),
                            egui::Button::new(l.t("导出筛选结果…", "Export filtered…")),
                        )
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("iptables-ssh.log")
                            .add_filter("Log", &["log", "txt"])
                            .save_file()
                        {
                            let text = filtered
                                .iter()
                                .rev()
                                .map(|e| e.text(l, self.full))
                                .collect::<Vec<_>>()
                                .join("\n\n--------------------------------\n\n");
                            self.notice = match std::fs::write(&path, text) {
                                Ok(()) => format!("{} {}", l.t("已保存", "Saved"), path.display()),
                                Err(err) => err.to_string(),
                            };
                        }
                    }
                    if !self.notice.is_empty() {
                        ui.label(&self.notice);
                    }
                });
                ui.separator();
                if filtered.is_empty() {
                    ui.label(l.t(
                        "没有匹配的执行记录。确认执行 SSH 命令后会在这里显示。",
                        "No matching entries. Confirm an SSH command to see it here.",
                    ));
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for e in filtered {
                            let color = if e.failed {
                                danger(ui)
                            } else if e.elapsed.is_none() {
                                ui.visuals().selection.stroke.color
                            } else {
                                accent(ui)
                            };
                            egui::CollapsingHeader::new(
                                egui::RichText::new(format!("{}\n{}", e.summary(l), e.target))
                                    .color(color),
                            )
                            .id_salt(("log", e.id))
                            .default_open(e.elapsed.is_none() || e.failed)
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.strong("sudo -n");
                                    if ui.small_button(l.t("复制记录", "Copy entry")).clicked()
                                    {
                                        ui.ctx().copy_text(e.text(l, self.full));
                                    }
                                });
                                ui.monospace(if self.full { &e.command } else { &e.preview });
                                if !e.note.is_empty() {
                                    ui.colored_label(danger(ui), l.message(&e.note));
                                }
                                for (label, text) in [("stderr", &e.stderr), ("stdout", &e.stdout)]
                                {
                                    if !text.is_empty() {
                                        ui.push_id((e.id, label), |ui| {
                                            ui.collapsing(label, |ui| {
                                                ui.monospace(text);
                                            });
                                        });
                                    }
                                }
                            });
                            ui.separator();
                        }
                    });
            });
        self.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_precedes_utf8_limit() {
        let text = format!("{}secret-value", "测".repeat(MAX_BYTES / 3));
        let result = bounded(&text, "secret-value", "");
        assert!(!result.contains("sec"));
        assert!(result.ends_with("[truncated]"));
        assert_eq!(
            bounded("ssh -i /private/key", "", "/private/key"),
            "ssh -i [redacted]"
        );
    }

    #[cfg(unix)]
    #[test]
    fn process_success_can_still_mean_export_failure() {
        use std::os::unix::process::ExitStatusExt;
        let mut desk = crate::Desk::default();
        desk.conn = Connection {
            host: "server".into(),
            port: "22".into(),
            user: "ops".into(),
            ..Default::default()
        };
        desk.export.requested = vec!["security"];
        let req = desk
            .conn
            .request(crate::export::script(&desk.export.requested))
            .unwrap();
        desk.history.start(Task::Export, &desk.conn, &req, "");
        desk.finish(
            Task::Export,
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: b"NAT-DESK-TABLE:security\nNAT-DESK-FAILED:security\n".to_vec(),
                stderr: b"table unavailable".to_vec(),
            }),
        );
        let e = &desk.history.entries[0];
        assert_eq!(e.code, Some(0));
        assert!(e.failed && e.note.contains("security") && e.elapsed.is_some());
        assert!(e
            .text(Preferences::default(), false)
            .contains("table unavailable"));
    }
}
