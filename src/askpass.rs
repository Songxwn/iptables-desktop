//! OpenSSH starts a fresh copy of NAT Desk with stdout connected to its askpass pipe.
use crate::{appearance::Preferences, install_fonts, primary};
use eframe::egui;
use std::{
    env,
    io::{self, Write},
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;

type Reply = Arc<Mutex<Option<Zeroizing<String>>>>;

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
    let reply = Reply::default();
    let output = reply.clone();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([500., 260.])
            .with_min_inner_size([410., 260.])
            .with_always_on_top(),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "NAT Desk · OpenSSH",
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
