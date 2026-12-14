//! Batch export of remote tables as runnable iptables command lines.

use crate::{
    appearance::{accent, danger, rgb, Preferences},
    sessions::TABLES,
};
use eframe::egui::{self, RichText, Ui};
use std::{
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const MARKER: &str = "NAT-DESK-TABLE:";
const FAILED: &str = "NAT-DESK-FAILED:";
const TABLE_COUNT: usize = TABLES.len();
const PREVIEW_LINES: usize = 500;

pub struct Dump {
    pub table: &'static str,
    pub commands: Vec<String>,
    pub rules: usize,
}

#[derive(Debug)]
pub enum Problem {
    Aborted(String),
    Banner,
    Line(String),
    Mismatch,
}

impl Problem {
    pub fn message(&self, stderr: &str, l: Preferences) -> String {
        match self {
            Self::Aborted(table) => {
                let detail = clean(stderr.trim());
                let prefix = l.t("读取失败：", "Read failed: ");
                let separator = l.t("：", ": ");
                match (table.is_empty(), detail.is_empty()) {
                    (true, true) => format!(
                        "{prefix}{}",
                        l.t("服务器没有返回任何内容。", "the server returned nothing.")
                    ),
                    (true, false) => format!("{prefix}{detail}"),
                    (false, true) => format!("{prefix}{table}"),
                    (false, false) => format!("{prefix}{table}{separator}{detail}"),
                }
            }
            Self::Banner => l
                .t(
                    "输出不是 iptables -S 格式，请检查 SSH 横幅或 JumpServer 直连设置",
                    "Expected iptables -S output. Check the SSH banner or JumpServer settings.",
                )
                .into(),
            Self::Line(line) => format!(
                "{}{}",
                l.t("无法识别规则：", "Unrecognized rule: "),
                clean(line)
            ),
            Self::Mismatch => l
                .t(
                    "导出结果与所选表不一致，请重新导出。",
                    "The export does not match the selected tables. Export again.",
                )
                .into(),
        }
    }
}

fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() && c != '\n' { '?' } else { c })
        .take(400)
        .collect()
}

/// Quote one argument for POSIX sh. Unlike a plain single-quote wrapper this also survives
/// text that itself contains single quotes, such as an iptables `--comment`.
fn sh_quote(word: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !word.is_empty() && word.chars().all(safe) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// One SSH command reads every selected table. Each `iptables -S` stays on its own line and
/// the script stops at the first table that fails, naming it in the output. The command still
/// exits 0 so the client can report the failing table instead of a generic SSH error.
pub fn script(tables: &[&'static str]) -> String {
    let mut script = String::from("set +e\n");
    for table in tables {
        script.push_str(&format!("printf '{MARKER}%s\\n' {table}\n"));
        script.push_str(&format!("iptables -t {table} -S\n"));
        script.push_str(&format!(
            "[ $? -eq 0 ] || {{ printf '{FAILED}%s\\n' {table}; exit 0; }}\n"
        ));
    }
    script
}

pub fn parse(output: &str, requested: &[&'static str]) -> Result<Vec<Dump>, Problem> {
    #[derive(Default)]
    struct Open {
        table: &'static str,
        chains: Vec<String>,
        rules: Vec<String>,
        policy: Vec<String>,
    }

    impl Open {
        fn finish(self) -> Result<Dump, Problem> {
            if self.chains.is_empty() && self.rules.is_empty() && self.policy.is_empty() {
                return Err(Problem::Aborted(self.table.to_owned()));
            }
            let rules = self.rules.len();
            // Chains first, rules next, policies last: a restore never applies a DROP policy
            // before the rules that keep the session open.
            let commands = self
                .chains
                .into_iter()
                .chain(self.rules)
                .chain(self.policy)
                .collect();
            Ok(Dump {
                table: self.table,
                commands,
                rules,
            })
        }
    }

    let token = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && s.chars().all(|c| !c.is_whitespace() && !c.is_control())
    };
    let known = |name: &str| requested.iter().copied().find(|t| *t == name);
    let mut dumps = Vec::new();
    let mut open: Option<Open> = None;
    let mut seen: Vec<&'static str> = Vec::new();
    for raw in output.lines() {
        let line = raw.trim_end();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix(MARKER) {
            if let Some(previous) = open.take() {
                dumps.push(previous.finish()?);
            }
            let Some(table) = known(name) else {
                return Err(Problem::Mismatch);
            };
            if seen.contains(&table) {
                return Err(Problem::Mismatch);
            }
            seen.push(table);
            open = Some(Open {
                table,
                ..Default::default()
            });
            continue;
        }
        if let Some(name) = line.strip_prefix(FAILED) {
            return Err(match known(name) {
                Some(table) => Problem::Aborted(table.to_owned()),
                None => Problem::Mismatch,
            });
        }
        let Some(current) = open.as_mut() else {
            return Err(Problem::Banner);
        };
        // A tab or other control character would be silently split into separate arguments.
        if line.chars().any(char::is_control) {
            return Err(Problem::Line(line.to_owned()));
        }
        let mut parts = line.splitn(3, ' ');
        let op = parts.next().unwrap_or_default();
        let chain = parts.next().unwrap_or_default();
        let rest = parts.next().unwrap_or_default();
        if !token(chain) {
            return Err(Problem::Line(line.to_owned()));
        }
        let mut args = vec![
            "-t".to_owned(),
            current.table.to_owned(),
            op.to_owned(),
            chain.to_owned(),
        ];
        let bucket = match op {
            "-P" if token(rest) => {
                args.push(rest.to_owned());
                2
            }
            "-N" if rest.is_empty() => 0,
            "-A" => {
                let words = shell_words::split(rest).map_err(|_| Problem::Line(line.to_owned()))?;
                if words.is_empty() || words.iter().any(|w| w.chars().any(char::is_control)) {
                    return Err(Problem::Line(line.to_owned()));
                }
                args.extend(words);
                1
            }
            _ => return Err(Problem::Line(line.to_owned())),
        };
        // Quote every argument so comment text is passed literally and never expanded by a shell.
        let command = format!(
            "sudo iptables {}",
            args.iter()
                .map(|arg| sh_quote(arg))
                .collect::<Vec<_>>()
                .join(" ")
        );
        match bucket {
            0 => current.chains.push(command),
            1 => current.rules.push(command),
            _ => current.policy.push(command),
        }
    }
    if let Some(last) = open.take() {
        dumps.push(last.finish()?);
    }
    if dumps.len() != requested.len() {
        // Output ended early: the first requested table without a dump is the one that failed.
        let failed = requested.get(dumps.len()).copied().unwrap_or_default();
        return Err(Problem::Aborted(failed.to_owned()));
    }
    Ok(dumps)
}

pub fn render(dumps: &[Dump], host: &str, port: &str, stamp: &str) -> String {
    let mut text = String::from("# iptables-config-tool backup\n");
    text.push_str(&format!("# host: {host}:{port}\n"));
    text.push_str(&format!("# exported (UTC): {stamp}\n"));
    let tables: Vec<&str> = dumps.iter().map(|d| d.table).collect();
    text.push_str(&format!("# tables: {}\n", tables.join(", ")));
    text.push_str("# order: create chains, append rules, then set policies; nothing is flushed.\n");
    for dump in dumps {
        text.push_str(&format!("\n# table: {}\n", dump.table));
        for command in &dump.commands {
            text.push_str(command);
            text.push('\n');
        }
    }
    text
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

pub fn stamp(epoch: u64) -> String {
    let (year, month, day) = civil((epoch / 86_400) as i64);
    let secs = epoch % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        secs / 3_600,
        secs % 3_600 / 60,
        secs % 60
    )
}

pub fn file_name(host: &str, stamp: &str) -> String {
    let safe: String = host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let compact: String = stamp.chars().filter(char::is_ascii_digit).collect();
    format!("iptables-backup-{safe}-{compact}.txt")
}

pub enum Request {
    Load(Vec<&'static str>),
    Close,
}

pub struct State {
    pub open: bool,
    pub requested: Vec<&'static str>,
    selected: [bool; TABLE_COUNT],
    dumps: Option<Vec<Dump>>,
    text: String,
    host: String,
    port: String,
    stamp: String,
    error: String,
    saved: String,
    copied: bool,
}

impl Default for State {
    fn default() -> Self {
        // `security` is absent on most hosts, so it is not selected by default.
        let mut selected = [true; TABLE_COUNT];
        selected[TABLE_COUNT - 1] = false;
        Self {
            open: false,
            requested: Vec::new(),
            selected,
            dumps: None,
            text: String::new(),
            host: String::new(),
            port: String::new(),
            stamp: String::new(),
            error: String::new(),
            saved: String::new(),
            copied: false,
        }
    }
}

impl State {
    fn tables(&self) -> Vec<&'static str> {
        TABLES
            .iter()
            .zip(self.selected)
            .filter(|(_, on)| *on)
            .map(|(table, _)| *table)
            .collect()
    }

    pub fn set_result(&mut self, dumps: Vec<Dump>, host: &str, port: &str, epoch: u64) {
        let stamp = stamp(epoch);
        self.text = render(&dumps, host, port, &stamp);
        self.host = host.to_owned();
        self.port = port.to_owned();
        self.stamp = stamp;
        self.dumps = Some(dumps);
        self.error.clear();
        self.saved.clear();
        self.copied = false;
    }

    pub fn fail(&mut self, message: String) {
        self.dumps = None;
        self.text.clear();
        self.error = message;
        self.saved.clear();
        self.copied = false;
    }

    /// Drop a previous export when the loaded rules or the target server are no longer valid.
    pub fn reset(&mut self) {
        self.requested.clear();
        self.fail(String::new());
    }

    fn write(&mut self, path: &Path, l: Preferences) {
        self.saved.clear();
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        // Write beside the target and rename, so a failure never leaves a truncated backup.
        let result = tempfile::NamedTempFile::new_in(dir).and_then(|mut tmp| {
            tmp.write_all(self.text.as_bytes())?;
            tmp.as_file().sync_all()?;
            tmp.persist(path).map_err(|e| e.error)
        });
        match result {
            Ok(_) => {
                self.saved = path.display().to_string();
                self.error.clear();
            }
            Err(e) => {
                self.error = format!(
                    "{}{e}",
                    l.t("无法保存备份文件：", "Could not save the backup file: ")
                )
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, l: Preferences) -> Option<Request> {
        let mut request = None;
        ui.heading(l.t("备份导出", "Backup export"));
        ui.label(l.t(
            "选择要导出的表，读取后生成可在服务器上逐行执行的备份命令。",
            "Select tables to read, then build backup commands you can run on the server.",
        ));
        ui.horizontal_wrapped(|ui| {
            for (table, on) in TABLES.iter().zip(self.selected.iter_mut()) {
                ui.checkbox(on, *table);
            }
        });
        ui.weak(l.t(
            "任一表读取失败则整体失败；服务器没有的表请取消勾选。",
            "If any table fails the whole export fails. Uncheck tables the server does not have.",
        ));
        let tables = self.tables();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !tables.is_empty(),
                    egui::Button::new(l.t("读取并生成命令", "Load and build commands")),
                )
                .clicked()
            {
                request = Some(Request::Load(tables));
            }
            if ui.button(l.t("返回", "Back")).clicked() {
                request = Some(Request::Close);
            }
        });
        if !self.error.is_empty() {
            ui.colored_label(danger(ui), l.message(&self.error));
        }
        if self.dumps.is_none() {
            return request;
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for dump in self.dumps.iter().flatten() {
                ui.label(format!(
                    "{} {} {}",
                    dump.table,
                    dump.rules,
                    l.t("条规则", "rules")
                ));
            }
        });
        ui.weak(l.t(
            "以下备份命令仅供审阅、复制或保存，不会被自动执行。",
            "The backup commands below are for review, copying or saving. They are not run automatically.",
        ));
        let lines: Vec<&str> = self.text.lines().collect();
        let shown = lines.len().min(PREVIEW_LINES);
        let mut preview = lines[..shown].join("\n");
        if shown < lines.len() {
            preview.push_str(&format!("\n… {shown} / {}", lines.len()));
        }
        egui::Frame::new()
            .fill(rgb(0x0b1425))
            .corner_radius(10)
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::ScrollArea::both()
                    .max_height((ui.available_height() - 110.).max(80.))
                    .show(ui, |ui| {
                        ui.label(RichText::new(preview).monospace().color(rgb(0xd9e9ff)));
                    });
            });
        ui.horizontal_wrapped(|ui| {
            if ui.button(l.t("复制全部", "Copy all")).clicked() {
                ui.ctx().copy_text(self.text.clone());
                self.copied = true;
            }
            if ui.button(l.t("保存到文件…", "Save to file…")).clicked() {
                let dialog = rfd::FileDialog::new()
                    .set_title(l.t("保存 iptables 备份", "Save iptables backup"))
                    .set_file_name(&file_name(&self.host, &self.stamp))
                    .add_filter(l.t("文本文件", "Text file"), &["txt"]);
                if let Some(path) = dialog.save_file() {
                    self.write(&path, l);
                }
            }
            if self.copied {
                ui.weak(l.t("已复制", "Copied"));
            }
        });
        if !self.saved.is_empty() {
            ui.colored_label(
                accent(ui),
                format!("{}{}", l.t("备份已保存：", "Backup saved: "), self.saved),
            );
        }
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = "NAT-DESK-TABLE:nat\n-P PREROUTING ACCEPT\n-P POSTROUTING ACCEPT\n-A POSTROUTING -s 10.0.0.0/24 -o eth0 -j SNAT --to-source 192.0.2.1\n-A POSTROUTING -m comment --comment \"$(id) it's\" -j MASQUERADE\nNAT-DESK-TABLE:filter\n-P INPUT DROP\n-N DOCKER-USER\n-A INPUT -j DOCKER-USER\n-A DOCKER-USER -j RETURN\n";

    #[test]
    fn commands_are_ordered_and_quoted() {
        let dumps = parse(OUT, &["nat", "filter"]).unwrap();
        assert_eq!(dumps.len(), 2);
        assert_eq!(dumps[0].rules, 2);
        assert_eq!(dumps[1].rules, 2);
        // Chains first, then rules in their original order, policies last.
        let lines: Vec<&str> = dumps[1].commands.iter().map(String::as_str).collect();
        assert_eq!(
            lines,
            [
                "sudo iptables -t filter -N DOCKER-USER",
                "sudo iptables -t filter -A INPUT -j DOCKER-USER",
                "sudo iptables -t filter -A DOCKER-USER -j RETURN",
                "sudo iptables -t filter -P INPUT DROP",
            ]
        );
        // A comment with shell syntax is passed literally, never expanded.
        let original =
            shell_words::split("-A POSTROUTING -m comment --comment \"$(id) it's\" -j MASQUERADE")
                .unwrap();
        let exported = shell_words::split(&dumps[0].commands[1]).unwrap();
        assert_eq!(exported[..3], ["sudo", "iptables", "-t"]);
        assert_eq!(&exported[4..], &original[..]);
        assert!(!dumps[0].commands[1].contains("\"$(id)"));
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(sh_quote("10.0.0.0/24"), "10.0.0.0/24");
    }

    #[test]
    fn incomplete_or_foreign_output_fails() {
        let zh = Preferences::default();
        let en = Preferences {
            english: true,
            dark: false,
        };
        assert!(matches!(
            parse(
                "NAT-DESK-TABLE:nat\n-P INPUT ACCEPT\nNAT-DESK-TABLE:filter\nNAT-DESK-FAILED:filter\n",
                &["nat", "filter"]
            ),
            Err(Problem::Aborted(table)) if table == "filter"
        ));
        assert!(matches!(
            parse("NAT-DESK-TABLE:nat\n-P INPUT ACCEPT\n", &["nat", "filter"]),
            Err(Problem::Aborted(table)) if table == "filter"
        ));
        assert!(matches!(
            parse("", &["nat"]),
            Err(Problem::Aborted(table)) if table == "nat"
        ));
        assert!(matches!(
            parse("welcome\nNAT-DESK-TABLE:nat\n-P INPUT ACCEPT\n", &["nat"]),
            Err(Problem::Banner)
        ));
        assert!(matches!(
            parse("NAT-DESK-TABLE:raw\n-P PREROUTING ACCEPT\n", &["nat"]),
            Err(Problem::Mismatch)
        ));
        assert!(matches!(
            parse(
                "NAT-DESK-TABLE:nat\n-P INPUT ACCEPT\nNAT-DESK-TABLE:nat\n-P INPUT ACCEPT\n",
                &["nat"]
            ),
            Err(Problem::Mismatch)
        ));
        assert!(matches!(
            parse("NAT-DESK-TABLE:nat\nNAT-DESK-FAILED:mangle\n", &["nat"]),
            Err(Problem::Mismatch)
        ));
        for bad in [
            "NAT-DESK-TABLE:nat\n-P INPUT\n",
            "NAT-DESK-TABLE:nat\n-N DOCKER USER\n",
            "NAT-DESK-TABLE:nat\n-A\n",
            "NAT-DESK-TABLE:nat\n-A -x -j ACCEPT\n",
            "NAT-DESK-TABLE:nat\n-F INPUT\n",
            "NAT-DESK-TABLE:nat\n-A INPUT -m comment --comment \"open\n",
            "NAT-DESK-TABLE:nat\n-A INPUT -m comment --comment \"a\tb\" -j ACCEPT\n",
        ] {
            assert!(
                matches!(parse(bad, &["nat"]), Err(Problem::Line(_))),
                "{bad:?}"
            );
        }
        assert_eq!(
            Problem::Aborted("security".into()).message("can't initialize\u{1b}[2J table", zh),
            "读取失败：security：can't initialize?[2J table"
        );
        assert_eq!(
            Problem::Aborted("security".into()).message("", en),
            "Read failed: security"
        );
    }

    #[test]
    fn script_reads_each_selected_table() {
        let script = script(&["nat", "filter"]);
        assert_eq!(
            script,
            "set +e\nprintf 'NAT-DESK-TABLE:%s\\n' nat\niptables -t nat -S\n[ $? -eq 0 ] || { printf 'NAT-DESK-FAILED:%s\\n' nat; exit 0; }\nprintf 'NAT-DESK-TABLE:%s\\n' filter\niptables -t filter -S\n[ $? -eq 0 ] || { printf 'NAT-DESK-FAILED:%s\\n' filter; exit 0; }\n"
        );
        // The confirmation view shows only these lines.
        let shown: Vec<&str> = script
            .lines()
            .filter(|line| line.starts_with("iptables"))
            .collect();
        assert_eq!(shown, ["iptables -t nat -S", "iptables -t filter -S"]);
        let mut state = State::default();
        assert_eq!(state.tables(), &TABLES[..TABLE_COUNT - 1]);
        state.selected[TABLE_COUNT - 1] = true;
        assert_eq!(state.tables(), TABLES);
    }

    #[test]
    fn stamps_and_names() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00");
        assert_eq!(stamp(1_797_247_353), "2026-12-14 11:22:33");
        assert_eq!(
            file_name("2001:db8::1", "2026-12-14 11:22:33"),
            "iptables-backup-2001_db8__1-20261214112233.txt"
        );
        let dumps = parse(OUT, &["nat", "filter"]).unwrap();
        let text = render(&dumps, "example.org", "22", "2026-12-14 11:22:33");
        assert!(text.starts_with("# iptables-config-tool backup\n# host: example.org:22\n# exported (UTC): 2026-12-14 11:22:33\n# tables: nat, filter\n"));
        assert!(text.contains("\n# table: nat\nsudo iptables -t nat -A POSTROUTING -s 10.0.0.0/24 -o eth0 -j SNAT --to-source 192.0.2.1\n"));
        assert!(!text.contains(" -F "));
        assert!(!text.contains(" -D "));
    }

    #[test]
    fn reset_drops_a_previous_export() {
        let mut state = State::default();
        state.requested = vec!["nat", "filter"];
        state.set_result(
            parse(OUT, &["nat", "filter"]).unwrap(),
            "example.org",
            "22",
            0,
        );
        assert!(state.dumps.is_some());
        state.reset();
        assert!(state.dumps.is_none());
        assert!(state.text.is_empty());
        assert!(state.requested.is_empty());
    }
}
