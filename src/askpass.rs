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
    secret: Zeroizing<String>,
    reply: Reply,
    focus: bool,
}

impl eframe::App for Prompt {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let l = self.prefs;
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                ui.heading(l.t("SSH 身份验证", "SSH authentication"));
                egui::ScrollArea::vertical().max_height(70.).show(ui, |ui| {
                    ui.monospace(&self.message);
                });
                let input = ui.add(
                    egui::TextEdit::singleline(&mut *self.secret)
                        .password(true)
                        .desired_width(f32::INFINITY)
                        .hint_text(l.t("密码或私钥口令", "Password or passphrase")),
                );
                if self.focus {
                    input.request_focus();
                    self.focus = false;
                }
                ui.weak(l.t(
                    "仅提交给本次 OpenSSH 请求，不保存。",
                    "Sent only to this OpenSSH prompt. Not saved.",
                ));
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
    if let Ok(channel) = env::var("NAT_DESK_CHANNEL") {
        let prompt = message.to_string_lossy().to_ascii_lowercase();
        let target = env::var("NAT_DESK_TARGET")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let password_prompt = prompt.trim_end().ends_with("password:");
        let intended = env::var_os("NAT_DESK_PROXY").is_none()
            || (!target.is_empty() && prompt.starts_with(&target));
        if password_prompt && intended {
            if let Some(secret) = receive(&channel) {
                return respond(&secret);
            }
        }
    }
    let reply = Reply::default();
    let output = reply.clone();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("iptables-config-tool")
            .with_icon(crate::app_icon())
            .with_inner_size([500., 260.])
            .with_min_inner_size([410., 260.])
            .with_always_on_top(),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "iptables-config-tool · OpenSSH",
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            let prefs = Preferences::load();
            prefs.apply(&cc.egui_ctx);
            Ok(Box::new(Prompt {
                prefs,
                message: message.to_string_lossy().into_owned(),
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
}
