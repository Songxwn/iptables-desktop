//! OpenSSH starts a fresh copy of iptables-config-tool with stdout connected to its askpass pipe.
use crate::{appearance::Preferences, install_fonts, primary};
use eframe::egui;
use std::{
    env,
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;

type Reply = Arc<Mutex<Option<Zeroizing<String>>>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Password,
    Passphrase,
    Otp,
    Choice,
    Other,
}

// Only a prompt that asks for a password (and nothing else) may consume the sidebar secret.
// OTP/MFA prompts and combined password+OTP prompts always open their own input window.
fn classify(prompt: &str) -> Kind {
    let text = prompt.to_ascii_lowercase();
    // JumpServer MFA option menus and login-confirmation questions expect a choice, not a secret.
    if text.contains("option>") || (text.contains("continue") && text.contains("[y/n]")) {
        return Kind::Choice;
    }
    let one_time_password = [
        "one-time password",
        "one time password",
        "otp password",
        "dynamic password",
        "dynamic code",
        "一次性密码",
        "动态口令",
        "动态密码",
    ]
    .iter()
    .any(|needle| text.contains(needle));
    let otp = one_time_password
        || [
            "otp",
            "mfa",
            "totp",
            "2fa",
            "two-factor",
            "two factor",
            "two-step",
            "two step",
            "multi-factor",
            "multifactor",
            "verification code",
            "verify code",
            "security code",
            "passcode",
            "authenticator",
            "one-time",
            "one time",
            "token",
            "动态口令",
            "动态密码",
            "验证码",
            "校验码",
            "二次验证",
            "双因子",
            "双因素",
            "令牌",
            "一次性",
        ]
        .iter()
        .any(|needle| text.contains(needle));
    let passphrase = ["passphrase", "私钥口令", "私钥密码"]
        .iter()
        .any(|needle| text.contains(needle));
    let password = ["password", "passwd", "密码", "口令"]
        .iter()
        .any(|needle| text.contains(needle));
    if otp && password && !one_time_password {
        Kind::Other
    } else if otp {
        Kind::Otp
    } else if passphrase {
        Kind::Passphrase
    } else if password {
        Kind::Password
    } else {
        Kind::Other
    }
}

// ProxyJump may first ask for the intermediate bastion. Never send the target secret there.
// OpenSSH uses "user@host's password:" for password auth and "(user@host) prompt" for kbdint.
fn inline_allowed(kind: Kind, prompt: &str, target: &str, proxy: bool) -> bool {
    if kind != Kind::Password {
        return false;
    }
    !proxy
        || (!target.is_empty()
            && (prompt.starts_with(&format!("{target}'s "))
                || prompt.starts_with(&format!("({target}) "))))
}

// One-use, per-command channel. Only the random ticket travels in the SSH environment.
pub struct Delivery {
    stop: std::sync::mpsc::Sender<()>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Delivery {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn offer(ssh: &mut std::process::Command, secret: Zeroizing<String>) -> io::Result<Delivery> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("Random source unavailable"))?;
    let ticket: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    ssh.env(
        "NAT_DESK_CHANNEL",
        format!("{}:{ticket}", listener.local_addr()?.port()),
    );
    let (stop, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        while matches!(
            rx.recv_timeout(Duration::from_millis(35)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            let Ok((mut stream, _)) = listener.accept() else {
                continue;
            };
            let mut proof = [0; 64];
            if stream.set_nonblocking(false).is_err()
                || stream
                    .set_read_timeout(Some(Duration::from_secs(1)))
                    .is_err()
            {
                continue;
            }
            if stream.read_exact(&mut proof).is_ok() && proof.as_slice() == ticket.as_bytes() {
                let _ = stream.write_all(secret.as_bytes());
                break;
            }
        }
    });
    Ok(Delivery {
        stop,
        worker: Some(worker),
    })
}

fn receive(channel: &str) -> Option<Zeroizing<String>> {
    let (port, ticket) = channel.split_once(':')?;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse::<u16>().ok()?)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    stream.write_all(ticket.as_bytes()).ok()?;
    let mut value = Zeroizing::new(String::new());
    stream.take(1024).read_to_string(&mut value).ok()?;
    (!value.is_empty()).then_some(value)
}

struct Prompt {
    prefs: Preferences,
    message: String,
    kind: Kind,
    jumpserver: bool,
    secret: Zeroizing<String>,
    reply: Reply,
    focus: bool,
}

impl eframe::App for Prompt {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let l = self.prefs;
        let heading = match (self.kind, self.jumpserver) {
            (Kind::Otp, _) => l.t("输入动态口令 / OTP", "Enter OTP"),
            (Kind::Password, true) => l.t("输入 JumpServer 密码", "Enter JumpServer password"),
            (Kind::Password, false) => l.t("输入 SSH 密码", "Enter SSH password"),
            (Kind::Passphrase, _) => l.t("输入私钥口令", "Enter key passphrase"),
            (Kind::Choice, _) => l.t(
                "选择验证方式 / 确认登录",
                "Choose verification / confirm login",
            ),
            (Kind::Other, _) => l.t("SSH 身份验证", "SSH authentication"),
        };
        let hint = match self.kind {
            Kind::Otp => l.t("动态口令 / 验证码", "OTP / verification code"),
            Kind::Password => l.t("登录密码", "Login password"),
            Kind::Passphrase => l.t("私钥口令", "Key passphrase"),
            Kind::Choice => l.t("按上方提示输入序号或 y/n", "Enter the option number or y/n"),
            Kind::Other => l.t("按上方提示输入", "Enter the requested value"),
        };
        let note = match self.kind {
            Kind::Otp => l.t(
                "仅提交给本次验证，不保存。",
                "Sent only to this verification. Not saved.",
            ),
            _ => l.t(
                "仅提交给本次 OpenSSH 请求，不保存。",
                "Sent only to this OpenSSH prompt. Not saved.",
            ),
        };
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                ui.heading(heading);
                if self.jumpserver {
                    ui.weak(l.t("JumpServer SSH 验证", "JumpServer SSH verification"));
                }
                egui::ScrollArea::vertical().max_height(70.).show(ui, |ui| {
                    ui.monospace(&self.message);
                });
                let input = ui.add(
                    egui::TextEdit::singleline(&mut *self.secret)
                        .password(matches!(
                            self.kind,
                            Kind::Password | Kind::Passphrase | Kind::Other
                        ))
                        .desired_width(f32::INFINITY)
                        .hint_text(hint),
                );
                if self.focus {
                    input.request_focus();
                    self.focus = false;
                }
                ui.weak(note);
                ui.horizontal(|ui| {
                    let cancel = ui.button(l.t("取消", "Cancel")).clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    let submit = primary(ui, l.t("提交", "Submit"))
                        || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if cancel || submit {
                        if submit && !cancel {
                            *self.reply.lock().unwrap() = Some(std::mem::take(&mut self.secret));
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
    }
}

pub fn run() -> eframe::Result {
    // Never use a password response to approve a host key or agent confirmation.
    if env::var_os("SSH_ASKPASS_PROMPT").is_some() {
        std::process::exit(1);
    }
    let Some(message) = env::args_os().nth(1) else {
        std::process::exit(1)
    };
    let message = message.to_string_lossy().into_owned();
    let kind = classify(&message);
    if kind == Kind::Password {
        if let Ok(channel) = env::var("NAT_DESK_CHANNEL") {
            let target = env::var("NAT_DESK_TARGET")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let proxy = env::var_os("NAT_DESK_PROXY").is_some();
            if inline_allowed(kind, &message.to_ascii_lowercase(), &target, proxy) {
                if let Some(secret) = receive(&channel) {
                    return respond(&secret);
                }
            }
        }
    }
    let jumpserver = env::var_os("NAT_DESK_JUMPSERVER").is_some();
    let reply = Reply::default();
    let output = reply.clone();
    let title = match kind {
        Kind::Otp => "iptables-config-tool · OTP",
        Kind::Password => "iptables-config-tool · SSH password",
        Kind::Passphrase => "iptables-config-tool · SSH key",
        Kind::Choice => "iptables-config-tool · SSH confirmation",
        Kind::Other => "iptables-config-tool · OpenSSH",
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("iptables-config-tool")
            .with_icon(crate::app_icon())
            .with_inner_size([520., 310.])
            .with_min_inner_size([430., 280.])
            .with_always_on_top(),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            let prefs = Preferences::load();
            prefs.apply(&cc.egui_ctx);
            Ok(Box::new(Prompt {
                prefs,
                message,
                kind,
                jumpserver,
                secret: Zeroizing::new(String::new()),
                reply,
                focus: true,
            }))
        }),
    )?;
    let Some(secret) = output.lock().unwrap().take() else {
        std::process::exit(1)
    };
    respond(&secret)
}

fn respond(secret: &str) -> eframe::Result {
    let mut pipe = io::stdout().lock();
    if secret.contains(['\r', '\n', '\0'])
        || pipe
            .write_all(secret.as_bytes())
            .and_then(|_| pipe.write_all(b"\n"))
            .and_then(|_| pipe.flush())
            .is_err()
    {
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivery_only_accepts_its_ticket_once() {
        let mut cmd = std::process::Command::new("ssh");
        let delivery = offer(&mut cmd, Zeroizing::new("example".into())).unwrap();
        let channel = cmd
            .get_envs()
            .find(|(k, _)| *k == "NAT_DESK_CHANNEL")
            .unwrap()
            .1
            .unwrap()
            .to_str()
            .unwrap();
        assert!(receive(&format!(
            "{}:{}",
            channel.split_once(':').unwrap().0,
            "x".repeat(64)
        ))
        .is_none());
        assert_eq!(receive(channel).unwrap().as_str(), "example");
        drop(delivery);
        assert!(receive(channel).is_none());
    }

    #[test]
    fn only_plain_password_prompts_use_the_inline_secret() {
        for prompt in [
            "alice@ops@12345678-1234-1234-1234-123456789abc@jms.example.com's password: ",
            "(alice@ops@12345678-1234-1234-1234-123456789abc@jms.example.com) Password: ",
            "Password:",
            "请输入登录密码：",
            "Enter passwd: ",
        ] {
            assert_eq!(classify(prompt), Kind::Password, "{prompt}");
        }
        for prompt in [
            "(alice@ops@12345678-1234-1234-1234-123456789abc@jms.example.com) Verification code: ",
            "Verification code: ",
            "MFA token: ",
            "One-time password: ",
            "OTP password: ",
            "Dynamic password: ",
            "Passcode: ",
            "动态口令：",
            "动态密码：",
            "请输入验证码：",
            "MFA 验证码: ",
            "Token: ",
        ] {
            assert_eq!(classify(prompt), Kind::Otp, "{prompt}");
        }
        for prompt in [
            "Password + MFA token: ",
            "Password and verification code: ",
            "密码 + 验证码：",
            "Enter PIN: ",
        ] {
            assert_ne!(classify(prompt), Kind::Password, "{prompt}");
        }
        assert_eq!(
            classify("Enter passphrase for key '/home/alice/.ssh/id_ed25519': "),
            Kind::Passphrase
        );
        assert_eq!(classify("私钥口令："), Kind::Passphrase);
        assert_eq!(classify("Enter PIN: "), Kind::Other);
        assert_eq!(
            classify("(alice@jms) \n1. TOTP\n2. SMS\nOption> "),
            Kind::Choice
        );
        assert_eq!(
            classify("(alice@jms) Do you want to continue [Y/n]? : "),
            Kind::Choice
        );
    }

    #[test]
    fn proxy_prompts_do_not_receive_the_target_secret() {
        let target = "ops@db.example.com";
        let target_prompt = "ops@db.example.com's password: ";
        let target_kbdint = "(ops@db.example.com) Password: ";
        let bastion_prompt = "admin@bastion.example.com's password: ";
        let bastion_kbdint = "(admin@bastion.example.com) Password: ";
        assert!(inline_allowed(Kind::Password, target_prompt, target, true));
        assert!(inline_allowed(Kind::Password, target_kbdint, target, true));
        assert!(!inline_allowed(
            Kind::Password,
            bastion_prompt,
            target,
            true
        ));
        assert!(!inline_allowed(
            Kind::Password,
            bastion_kbdint,
            target,
            true
        ));
        // Without ProxyJump the only SSH server is the target, so its prompt may use the secret.
        assert!(inline_allowed(
            Kind::Password,
            bastion_prompt,
            target,
            false
        ));
        assert!(!inline_allowed(Kind::Otp, "OTP: ", target, false));
        assert!(!inline_allowed(Kind::Otp, target_prompt, target, true));
    }
}
