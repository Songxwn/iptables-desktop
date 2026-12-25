//! Drives the JumpServer KoKo SSH terminal menu (`Opt>`) over a remote PTY and runs the
//! confirmed command in the proxied asset shell.
use crate::remote::JumpTarget;
use std::{
    io::{Read, Write},
    process::{Child, ChildStdin, Command, ExitStatus, Output, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

const AUTH_WAIT: Duration = Duration::from_secs(300);
const MENU_WAIT: Duration = Duration::from_secs(30);
const SHELL_QUIET: Duration = Duration::from_millis(8000);
const COMMAND_WAIT: Duration = Duration::from_secs(180);
// Newer KoKo text mode uses Asset>/Protocol>/Account>; v4.10 uses Opt>/[Host]> and ID>.
const PROMPTS: [&str; 6] = ["Opt>", "Asset>", "[Host]>", "ID>", "Protocol>", "Account>"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Prompt(&'static str),
    Password,
    Shell,
    Other,
}

struct Step {
    screen: Screen,
    text: String,
}

#[derive(Clone, Copy)]
enum Stream {
    Out,
    Err,
}

struct Chunk {
    stream: Stream,
    data: Vec<u8>,
}

pub fn run(mut ssh: Command, command: &str, target: &JumpTarget) -> Result<Output, String> {
    ssh.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = ssh.spawn().map_err(|e| format!("无法运行 OpenSSH：{e}"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "无法打开 OpenSSH 标准输入".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 OpenSSH 标准输出".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 OpenSSH 错误输出".to_string())?;
    let (tx, rx) = mpsc::channel();
    forward(stdout, tx.clone(), Stream::Out);
    forward(stderr, tx.clone(), Stream::Err);
    drop(tx);
    let mut session = Session {
        child,
        stdin,
        rx,
        out: Vec::new(),
        err: Vec::new(),
    };
    let result = session.converse(command, target);
    session.close();
    result
}

fn forward(mut reader: impl Read + Send + 'static, tx: Sender<Chunk>, stream: Stream) {
    thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if tx
                        .send(Chunk {
                            stream,
                            data: buffer[..n].to_vec(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Chunk>,
    out: Vec<u8>,
    err: Vec<u8>,
}

impl Session {
    fn absorb(&mut self, chunk: Chunk) {
        match chunk.stream {
            Stream::Out => self.out.extend_from_slice(&chunk.data),
            Stream::Err => self.err.extend_from_slice(&chunk.data),
        }
    }

    fn send(&mut self, input: &str) -> Result<(), String> {
        self.stdin
            .write_all(input.as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("无法向 JumpServer 会话发送菜单输入：{e}"))
    }

    fn send_marked(&mut self, input: &str) -> Result<usize, String> {
        let mark = self.out.len();
        self.send(input)?;
        Ok(mark)
    }

    fn detail(&self, step: &str) -> String {
        let mut detail = String::new();
        let step = step.trim();
        if !step.is_empty() {
            detail.push_str("\n--- JumpServer 终端 ---\n");
            detail.push_str(&tail(step, 2200));
        }
        let err = terminal_text(&self.err);
        let err = err.trim();
        if !err.is_empty() {
            detail.push_str("\n--- SSH 错误 ---\n");
            detail.push_str(&tail(err, 1200));
        }
        detail
    }

    fn failure(&self, title: &str, step: &str) -> String {
        format!("{title}{}", self.detail(step))
    }

    fn close(&mut self) {
        // Leave the proxied shell before dropping the connection; if the menu is showing,
        // `exit` is harmless. Give SSH a moment to close cleanly, then stop it.
        let _ = self.stdin.write_all(b"exit\r");
        let _ = self.stdin.flush();
        let deadline = Instant::now() + Duration::from_millis(900);
        while Instant::now() < deadline {
            match self.rx.recv_timeout(Duration::from_millis(60)) {
                Ok(chunk) => self.absorb(chunk),
                Err(RecvTimeoutError::Timeout) => {
                    if matches!(self.child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = self.child.wait();
                    return;
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn converse(&mut self, command: &str, target: &JumpTarget) -> Result<Output, String> {
        self.wait_for_opt()?;
        let mut mark = self.send_marked(&format!("/{}\r", target.asset))?;
        let mut pages = 0u8;
        let mut ready = false;
        for _ in 0..24 {
            let step = self.wait_screen(mark, MENU_WAIT, SHELL_QUIET)?;
            match step.screen {
                // v4.10 keeps the Opt> prompt (or [Host]>) after a /search list; newer
                // KoKo uses Asset>. An Opt> with no matching rows means the menu came back
                // without a usable result, which is reported below.
                Screen::Prompt("Opt>") | Screen::Prompt("Asset>") | Screen::Prompt("[Host]>") => {
                    if let Some(number) = choose_asset(&step.text, target) {
                        mark = self.send_marked(&format!("{number}\r"))?;
                    } else if has_next_page(&step.text) && pages < 20 {
                        pages += 1;
                        mark = self.send_marked("n\r")?;
                    } else {
                        return Err(self.failure(
                            &format!("未在 JumpServer 资产列表中找到「{}」", target.asset),
                            &step.text,
                        ));
                    }
                }
                Screen::Prompt("Protocol>") => {
                    let Some(number) = choose_protocol(&step.text) else {
                        return Err(self.failure("目标资产未提供可用的 SSH 协议。", &step.text));
                    };
                    mark = self.send_marked(&format!("{number}\r"))?;
                }
                Screen::Prompt("Account>") => {
                    let Some(number) = choose_account(&step.text, &target.account) else {
                        return Err(self.failure(
                            &format!("未在目标资产账号列表中找到「{}」", target.account),
                            &step.text,
                        ));
                    };
                    mark = self.send_marked(&format!("{number}\r"))?;
                }
                // v4.10 uses one ID> prompt for both the protocol and account tables.
                Screen::Prompt("ID>") => match id_menu(&step.text) {
                    IdMenu::Protocol => {
                        let Some(number) = choose_protocol(&step.text) else {
                            return Err(self.failure("目标资产未提供可用的 SSH 协议。", &step.text));
                        };
                        mark = self.send_marked(&format!("{number}\r"))?;
                    }
                    IdMenu::Account => {
                        let Some(number) = choose_account(&step.text, &target.account) else {
                            return Err(self.failure(
                                &format!("未在目标资产账号列表中找到「{}」", target.account),
                                &step.text,
                            ));
                        };
                        mark = self.send_marked(&format!("{number}\r"))?;
                    }
                },
                Screen::Prompt(_) => {
                    return Err(self.failure("JumpServer 菜单返回了未预期的提示。", &step.text));
                }
                Screen::Password => {
                    return Err(self.failure(
                        "目标资产账号需要手动输入密码，当前仅支持 JumpServer 中已托管凭据的账号。",
                        &step.text,
                    ));
                }
                Screen::Shell => {
                    ready = true;
                    break;
                }
                Screen::Other => {
                    return Err(self.failure("JumpServer 菜单返回了未预期的输出。", &step.text));
                }
            }
        }
        if !ready {
            return Err(self.failure(
                "JumpServer 菜单交互步骤过多，已停止。",
                &terminal_text(&self.out[mark..]),
            ));
        }
        let (line, begin, exit_prefix) = marker_command(command);
        let mark = self.send_marked(&format!("{line}\r"))?;
        self.collect(mark, &begin, &exit_prefix)
    }

    fn wait_for_opt(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + AUTH_WAIT;
        let mut switched_tui = None;
        loop {
            let text = terminal_text(&self.out);
            if parse_prompt(&text) == Some("Opt>") {
                return Ok(());
            }
            // Newer KoKo versions can enter a full-screen TUI. In versions with text mode,
            // `t` switches back to the classic numbered menu; KoKo stores that as the user's
            // terminal preference.
            if switched_tui.is_none() && enters_alt_screen(&self.out) {
                // TUI shortcuts are single key presses; do not queue an extra Enter for the
                // classic menu that follows.
                self.send("t")?;
                switched_tui = Some(Instant::now());
                continue;
            }
            if let Some(at) = switched_tui {
                if at.elapsed() > Duration::from_secs(12) {
                    return Err(self.failure(
                        "检测到 JumpServer TUI 模式，但未能切换到 Opt> 文本菜单。",
                        &text,
                    ));
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(self.failure("等待 JumpServer 登录或 Opt> 菜单超时。", &text));
            }
            match self
                .rx
                .recv_timeout((deadline - now).min(Duration::from_millis(100)))
            {
                Ok(chunk) => self.absorb(chunk),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = self.child.wait();
                    let text = terminal_text(&self.out);
                    return Err(self.failure("JumpServer SSH 登录或菜单启动失败。", &text));
                }
            }
        }
    }

    fn wait_screen(
        &mut self,
        mark: usize,
        timeout: Duration,
        quiet: Duration,
    ) -> Result<Step, String> {
        let deadline = Instant::now() + timeout;
        let mut last_data = Instant::now();
        loop {
            let text = terminal_text(&self.out[mark..]);
            let screen = classify_screen(&text);
            if screen != Screen::Other {
                return Ok(Step { screen, text });
            }
            if !text.trim().is_empty() && last_data.elapsed() >= quiet {
                // No known prompt or shell prompt appeared, but output has settled. Send the
                // marker command; it is buffered safely if the target shell is still starting.
                return Ok(Step {
                    screen: Screen::Shell,
                    text,
                });
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(self.failure("等待 JumpServer 菜单响应超时。", &text));
            }
            let mut wait = (deadline - now).min(Duration::from_millis(80));
            wait = wait.min(
                quiet
                    .saturating_sub(last_data.elapsed())
                    .max(Duration::from_millis(5)),
            );
            match self.rx.recv_timeout(wait) {
                Ok(chunk) => {
                    self.absorb(chunk);
                    last_data = Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = self.child.wait();
                    return Err(
                        self.failure("JumpServer SSH 会话已结束，未能进入目标资产。", &text)
                    );
                }
            }
        }
    }

    fn collect(&mut self, mark: usize, begin: &str, exit_prefix: &str) -> Result<Output, String> {
        let deadline = Instant::now() + COMMAND_WAIT;
        loop {
            let text = terminal_text(&self.out[mark..]);
            if let Some((stdout, code)) = parse_markers(&text, begin, exit_prefix) {
                return Ok(Output {
                    status: exit_status(code),
                    stdout: stdout.into_bytes(),
                    stderr: Vec::new(),
                });
            }
            if parse_prompt(&text).is_some() {
                return Err(self.failure("JumpServer 未能进入目标资产会话，已返回菜单。", &text));
            }
            if ends_with_password_prompt(&text) {
                return Err(self.failure(
                    "目标资产账号需要手动输入密码，当前仅支持 JumpServer 中已托管凭据的账号。",
                    &text,
                ));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(self.failure("等待目标资产命令执行结果超时。", &text));
            }
            match self
                .rx
                .recv_timeout((deadline - now).min(Duration::from_millis(100)))
            {
                Ok(chunk) => self.absorb(chunk),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = self.child.wait();
                    let text = terminal_text(&self.out[mark..]);
                    if let Some((stdout, code)) = parse_markers(&text, begin, exit_prefix) {
                        return Ok(Output {
                            status: exit_status(code),
                            stdout: stdout.into_bytes(),
                            stderr: Vec::new(),
                        });
                    }
                    return Err(self.failure("目标资产会话在返回结果前已结束。", &text));
                }
            }
        }
    }
}

fn tail(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let skip = text.chars().count() - limit;
    format!("…{}", text.chars().skip(skip).collect::<String>())
}

fn terminal_text(raw: &[u8]) -> String {
    let source = String::from_utf8_lossy(raw);
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('(') | Some(')') => {
                    chars.next();
                    chars.next();
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            },
            '\r' => {}
            '\n' | '\t' => out.push(c),
            '\u{8}' => {
                out.pop();
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn enters_alt_screen(raw: &[u8]) -> bool {
    [
        b"\x1b[?1049h".as_slice(),
        b"\x1b[?1047h".as_slice(),
        b"\x1b[?47h".as_slice(),
    ]
    .iter()
    .any(|needle| raw.windows(needle.len()).any(|window| window == *needle))
}

fn parse_prompt(text: &str) -> Option<&'static str> {
    let trimmed = text.trim_end_matches([' ', '\t', '\n', '\r']);
    PROMPTS
        .iter()
        .copied()
        .find(|prompt| trimmed.ends_with(*prompt))
}

fn last_nonempty_line(text: &str) -> Option<&str> {
    text.lines().rev().find(|line| !line.trim().is_empty())
}

fn looks_like_shell_prompt(text: &str) -> bool {
    let Some(line) = last_nonempty_line(text) else {
        return false;
    };
    let line = line.trim_end();
    if line.chars().count() > 160 || parse_prompt(line).is_some() {
        return false;
    }
    matches!(line.chars().last(), Some('$' | '#' | '%' | '>' | '❯'))
}

fn ends_with_password_prompt(text: &str) -> bool {
    let Some(line) = last_nonempty_line(text) else {
        return false;
    };
    let line = line.trim_end().to_ascii_lowercase();
    (line.ends_with(':') || line.ends_with('：'))
        && (line.contains("password") || line.contains("密码") || line.contains("口令"))
        && !line.contains("mfa")
        && !line.contains("otp")
        && !line.contains("验证码")
}

fn classify_screen(text: &str) -> Screen {
    if let Some(prompt) = parse_prompt(text) {
        return Screen::Prompt(prompt);
    }
    if ends_with_password_prompt(text) {
        return Screen::Password;
    }
    if looks_like_shell_prompt(text) {
        return Screen::Shell;
    }
    Screen::Other
}

// Returns (row number, row text, compact). Compact `N. Name` rows have indented detail lines;
// wide table rows are single-line and must never absorb footer hints that contain the target.
fn parse_row(line: &str) -> Option<(u32, &str, bool)> {
    let line = line.trim_start();
    let digits = line
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit())
        .map(|(i, c)| i + c.len_utf8())
        .last()?;
    if digits == 0 || digits > 4 {
        return None;
    }
    let number = line[..digits].parse::<u32>().ok()?;
    if number == 0 {
        return None;
    }
    let rest = &line[digits..];
    if let Some(after) = rest.strip_prefix('.') {
        if !after.chars().next().is_some_and(|c| c == ' ' || c == '\t') {
            return None;
        }
        return Some((number, after.trim_start(), true));
    }
    if rest.chars().next().is_some_and(char::is_whitespace) {
        return Some((number, rest.trim_start(), false));
    }
    None
}

fn rows(text: &str) -> Vec<(u32, String)> {
    let mut rows: Vec<(u32, String)> = Vec::new();
    let mut compact_last = false;
    for line in text.lines() {
        if let Some((number, rest, compact)) = parse_row(line) {
            rows.push((number, rest.to_owned()));
            compact_last = compact;
        } else if compact_last
            && (line.starts_with(' ') || line.starts_with('\t'))
            && !line.trim().is_empty()
        {
            if let Some(last) = rows.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
        } else if !line.trim().is_empty() {
            compact_last = false;
        }
    }
    rows
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum IdMenu {
    Protocol,
    Account,
}

// v4.10 reuses the ID> prompt for protocol and account tables. Prefer the visible labels
// and fall back to the table shape when the user's interface language is neither zh nor en.
fn id_menu(text: &str) -> IdMenu {
    let lower = text.to_ascii_lowercase();
    let account = lower.contains("username")
        || lower.contains("account")
        || text.contains("账号")
        || text.contains("帳號")
        || text.contains("用户名")
        || text.contains("用戶名");
    if account {
        return IdMenu::Account;
    }
    let protocol = lower.contains("protocol") || text.contains("协议") || text.contains("協議");
    if protocol {
        return IdMenu::Protocol;
    }
    if choose_protocol(text).is_some() {
        IdMenu::Protocol
    } else {
        IdMenu::Account
    }
}

fn has_next_page(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.contains("[n]")
        || lower.contains("page down")
        || text.contains("下一页")
        || text.contains("下页")
        || text.contains("下一頁")
        || text.contains("下頁")
}

fn choose_asset(text: &str, target: &JumpTarget) -> Option<String> {
    let rows = rows(text);
    let asset = target.asset.trim().to_ascii_lowercase();
    let name = target.asset_name.trim().to_ascii_lowercase();
    let pick = |require_asset: bool, require_name: bool| {
        rows.iter().find_map(|(number, row)| {
            let row = row.to_ascii_lowercase();
            let asset_ok = !require_asset || asset.is_empty() || row.contains(&asset);
            let name_ok = !require_name || name.is_empty() || row.contains(&name);
            (asset_ok && name_ok).then(|| number.to_string())
        })
    };
    if !asset.is_empty() && !name.is_empty() {
        pick(true, true)
            .or_else(|| pick(true, false))
            .or_else(|| pick(false, true))
    } else if !asset.is_empty() {
        pick(true, false)
    } else if !name.is_empty() {
        pick(false, true)
    } else {
        rows.first().map(|(number, _)| number.to_string())
    }
}

fn choose_protocol(text: &str) -> Option<String> {
    rows(text).into_iter().find_map(|(number, row)| {
        row.split_whitespace()
            .next()
            .is_some_and(|protocol| protocol.eq_ignore_ascii_case("ssh"))
            .then(|| number.to_string())
    })
}

fn choose_account(text: &str, wanted: &str) -> Option<String> {
    let rows = rows(text);
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return rows.first().map(|(number, _)| number.to_string());
    }
    let wanted_lower = wanted.to_ascii_lowercase();
    let exact = rows.iter().find(|(_, row)| {
        row.split_whitespace()
            .any(|token| token.eq_ignore_ascii_case(wanted))
    });
    exact
        .or_else(|| {
            rows.iter()
                .find(|(_, row)| row.to_ascii_lowercase().contains(&wanted_lower))
        })
        .map(|(number, _)| number.to_string())
}

fn marker_token() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_ok() {
        return bytes.iter().map(|b| format!("{b:02x}")).collect();
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        "{:08x}{:08x}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

fn marker_command(command: &str) -> (String, String, String) {
    let token = marker_token();
    let begin = format!("__ICT_BEGIN_{token}__");
    let exit_prefix = format!("__ICT_EXIT_{token}__:");
    // `if` keeps a failing command from tripping `set -e` in an interactive profile before
    // the exit marker is printed; the marker command is excluded from the captured stdout.
    let line = format!(
        "printf '\\n%s\\n' '{begin}'; if {command}; then __ict_rc=0; else __ict_rc=$?; fi; printf '\\n%s%s\\n' '{exit_prefix}' \"$__ict_rc\""
    );
    (line, begin, exit_prefix)
}

fn parse_markers(text: &str, begin: &str, exit_prefix: &str) -> Option<(String, i32)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut start = None;
    for (index, line) in lines.iter().enumerate() {
        let line = line.trim_end();
        if start.is_none() {
            if line == begin {
                start = Some(index);
            }
        } else if let Some(rest) = line.strip_prefix(exit_prefix) {
            let code = rest.trim().parse::<i32>().ok()?;
            let start = start?;
            let mut body: Vec<&str> = lines[start + 1..index].to_vec();
            if body.last().is_some_and(|line| line.is_empty()) {
                body.pop();
            }
            return Some((body.join("\n"), code));
        }
    }
    None
}

#[cfg(unix)]
fn exit_status(code: i32) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt;
    ExitStatus::from_raw(code << 8)
}

#[cfg(windows)]
fn exit_status(code: i32) -> ExitStatus {
    use std::os::windows::process::ExitStatusExt;
    ExitStatus::from_raw(code as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_output_is_cleaned_without_touching_markers() {
        let raw = b"\x1b[32mWelcome\x1b[0m\r\n1. TOTP\r\nNo.  Name\r\nOpt> ";
        assert_eq!(terminal_text(raw), "Welcome\n1. TOTP\nNo.  Name\nOpt> ");
        assert_eq!(parse_prompt(&terminal_text(raw)), Some("Opt>"));
        assert!(enters_alt_screen(b"\x1b[?1049hhello"));
        assert!(!enters_alt_screen(b"plain classic menu"));
    }

    #[test]
    fn extracts_output_between_markers_but_ignores_echoed_command() {
        let (line, begin, exit_prefix) = marker_command("printf 'ok'; false");
        assert!(line.contains("printf"));
        let text = format!(
            "[root@db ~]# {line}\r\n{begin}\r\nfirst line\r\nsecond line\r\n\r\n{exit_prefix}1\r\n[root@db ~]# "
        );
        let text = terminal_text(text.as_bytes());
        assert_eq!(
            parse_markers(&text, &begin, &exit_prefix),
            Some(("first line\nsecond line".into(), 1))
        );
        assert_eq!(parse_markers(&text[..20], &begin, &exit_prefix), None);
    }

    #[test]
    fn selects_rows_from_wide_and_compact_koko_tables() {
        let wide = "Search: 10.0.0.5\n  No.  Name  Address  Platform  Organization\n  1    web   10.0.0.5 Linux DEFAULT\n  2    db    10.0.0.5 Linux DEFAULT\n[n] Next page\nAsset> ";
        let target = JumpTarget {
            asset: "10.0.0.5".into(),
            asset_name: "db".into(),
            account: "root".into(),
        };
        assert_eq!(choose_asset(wide, &target).as_deref(), Some("2"));
        let only_address = JumpTarget {
            asset: "10.0.0.5".into(),
            asset_name: String::new(),
            account: String::new(),
        };
        assert_eq!(choose_asset(wide, &only_address).as_deref(), Some("1"));

        let compact = "  1. web\n    Address: 10.0.0.5\n  2. db\n    Address: 10.0.0.5\nAsset> ";
        assert_eq!(choose_asset(compact, &target).as_deref(), Some("2"));

        // Footer hints that repeat the search term must not be appended to a wide table row.
        let wide_with_footer =
            "1 web 10.0.0.1 Linux\n2 db 10.0.0.2 Linux\n  Search: 10.0.0.99\nAsset> ";
        let missing = JumpTarget {
            asset: "10.0.0.99".into(),
            asset_name: String::new(),
            account: String::new(),
        };
        assert_eq!(choose_asset(wide_with_footer, &missing), None);

        let protocols = "ID Protocol\n1 sftp\n2 ssh\nProtocol> ";
        assert_eq!(choose_protocol(protocols).as_deref(), Some("2"));
        assert_eq!(choose_protocol("1. rdp\n2. vnc\nProtocol> "), None);

        let accounts = "ID Name Username\n1 app app\n2 ops root\nAccount> ";
        assert_eq!(choose_account(accounts, "root").as_deref(), Some("2"));
        assert_eq!(choose_account(accounts, "").as_deref(), Some("1"));
        assert_eq!(
            choose_account("1. app\n  Username: app\n2. ops\n  Username: root\n", "ops").as_deref(),
            Some("2")
        );
        assert_eq!(choose_account(accounts, "missing"), None);
        assert!(!rows("[n] Next page\n1-16 / 20\n")
            .iter()
            .any(|(n, _)| *n == 1));
    }

    #[test]
    fn supports_v410_classic_prompts_and_shared_id_menu() {
        let old_list = "Search: db\n  ID  Name  Address  Platform  Organization  Comment\n  1   db    10.0.0.5 Linux     DEFAULT       -\nEnter ID number directly login\nPage up: b    Page down: n\nOpt> ";
        assert_eq!(parse_prompt(old_list), Some("Opt>"));
        assert!(has_next_page(old_list));
        let target = JumpTarget {
            asset: "10.0.0.5".into(),
            asset_name: "db".into(),
            account: "root".into(),
        };
        assert_eq!(choose_asset(old_list, &target).as_deref(), Some("1"));
        assert_eq!(
            parse_prompt("1. web\n  Address: 10.0.0.1\n[Host]> "),
            Some("[Host]>")
        );

        let protocol_en = "ID Protocol\n1 ssh\n2 sftp\nTips: Enter protocol ID\nBack: B/b\nID> ";
        let protocol_zh = "ID 协议\n1 ssh\n2 sftp\n提示：请输入协议ID\n返回: B/b\nID> ";
        let account_en = "ID Name Username\n1 app app\n2 ops root\nTips: Enter asset[db] account ID\nBack: B/b\nID> ";
        let account_zh =
            "ID 名称 用户名\n1 app app\n2 ops root\n提示：请输入资产[db]的账号ID\n返回: B/b\nID> ";
        let account_no_labels = "1 app app\n2 ops root\nID> ";
        assert_eq!(id_menu(protocol_en), IdMenu::Protocol);
        assert_eq!(id_menu(protocol_zh), IdMenu::Protocol);
        assert_eq!(id_menu(account_en), IdMenu::Account);
        assert_eq!(id_menu(account_zh), IdMenu::Account);
        assert_eq!(id_menu(account_no_labels), IdMenu::Account);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn drives_v410_opt_host_and_id_prompts() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake_koko_v410.py");
        fs::write(
            &script,
            r#"import subprocess, sys
def out(s):
    sys.stdout.write(s); sys.stdout.flush()
def read():
    data = bytearray()
    while True:
        c = sys.stdin.buffer.read(1)
        if not c: sys.exit(90)
        if c in (b"\r", b"\n"):
            return data.decode("utf-8", "replace")
        data.extend(c)
out("Welcome to JumpServer v4\r\nOpt> ")
if read() != "/db-01":
    sys.exit(2)
out("\r\nSearch: db-01\r\nID Name Address Platform Organization Comment\r\n1 db-01 10.0.0.5 Linux DEFAULT -\r\nEnter ID number directly login\r\nPage up: b    Page down: n\r\nOpt> ")
if read() != "1":
    sys.exit(3)
out("\r\nID Protocol\r\n1 ssh\r\n2 sftp\r\nTips: Enter protocol ID\r\nBack: B/b\r\nID> ")
if read() != "1":
    sys.exit(4)
out("\r\nID Name Username\r\n1 app app\r\n2 ops root\r\nTips: Enter asset[db-01] account ID\r\nBack: B/b\r\nID> ")
if read() != "2":
    sys.exit(5)
out("\r\n[root@old ~]# ")
line = read()
done = subprocess.run(["/bin/sh", "-c", line], capture_output=True)
out(done.stdout.decode("utf-8", "replace").replace("\n", "\r\n"))
read()
"#,
        )
        .unwrap();
        let mut command = Command::new("python3");
        command.arg(&script);
        let target = JumpTarget {
            asset: "db-01".into(),
            asset_name: "db-01".into(),
            account: "root".into(),
        };
        let output = run(command, "printf 'old-menu-ok'", &target).unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "old-menu-ok");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn drives_interactive_menu_and_collects_remote_status() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake_koko.py");
        fs::write(
            &script,
            r#"import subprocess, sys
def out(s):
    sys.stdout.write(s); sys.stdout.flush()
def read():
    data = bytearray()
    while True:
        c = sys.stdin.buffer.read(1)
        if not c: sys.exit(90)
        if c in (b"\r", b"\n"):
            return data.decode("utf-8", "replace")
        data.extend(c)
out("\x1b[32mWelcome to JumpServer\x1b[0m\r\nOpt> ")
if read() != "/10.0.0.5":
    sys.exit(2)
out("\r\nSearch: 10.0.0.5\r\nNo. Name Address Platform Organization\r\n1 web 10.0.0.5 Linux DEFAULT\r\n2 db 10.0.0.5 Linux DEFAULT\r\n[n] Next page\r\nAsset> ")
if read() != "2":
    sys.exit(3)
out("\r\nID Protocol\r\n1 ssh\r\n2 sftp\r\nProtocol> ")
if read() != "1":
    sys.exit(4)
out("\r\nID Name Username\r\n1 app app\r\n2 ops root\r\nAccount> ")
if read() != "2":
    sys.exit(5)
out("\r\n[root@db ~]# ")
line = read()
done = subprocess.run(["/bin/sh", "-c", line], capture_output=True)
out(done.stdout.decode("utf-8", "replace").replace("\n", "\r\n"))
read()
"#,
        )
        .unwrap();
        let mut command = Command::new("python3");
        command.arg(&script);
        let target = JumpTarget {
            asset: "10.0.0.5".into(),
            asset_name: "db".into(),
            account: "root".into(),
        };
        let output = run(command, "printf 'ok'; false", &target).unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "ok");
        assert!(output.stderr.is_empty());
    }
}
