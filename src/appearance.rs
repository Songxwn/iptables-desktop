use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, RichText, Stroke, Ui};
use std::{env, fs, path::PathBuf};

#[derive(Clone, Copy, PartialEq)]
pub struct Preferences {
    pub english: bool,
    pub dark: bool,
    pub motion: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            english: false,
            dark: false,
            motion: true,
        }
    }
}

impl Preferences {
    fn root() -> Option<PathBuf> {
        Some(if cfg!(windows) {
            PathBuf::from(env::var_os("APPDATA")?)
        } else if cfg!(target_os = "macos") {
            PathBuf::from(env::var_os("HOME")?).join("Library/Application Support")
        } else {
            env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".config")))?
        })
    }

    pub(crate) fn path() -> Option<PathBuf> {
        Some(Self::root()?.join("iptables-config-tool/appearance.conf"))
    }

    /// Older builds stored settings under `NAT-Desk`; keep reading them until resaved.
    pub(crate) fn legacy_path() -> Option<PathBuf> {
        Some(Self::root()?.join("NAT-Desk/appearance.conf"))
    }

    pub fn load() -> Self {
        let data = Self::path()
            .and_then(|p| fs::read_to_string(p).ok())
            .or_else(|| Self::legacy_path().and_then(|p| fs::read_to_string(p).ok()))
            .unwrap_or_default();
        Self {
            english: data.lines().any(|s| s == "language=en"),
            dark: data.lines().any(|s| s == "theme=dark"),
            motion: !data.lines().any(|s| s == "motion=off"),
        }
    }

    pub fn save(self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::other("Missing config directory"))?;
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(
            path,
            format!(
                "language={}\ntheme={}\nmotion={}\n",
                self.t("zh", "en"),
                if self.dark { "dark" } else { "light" },
                if self.motion { "on" } else { "off" }
            ),
        )
    }

    pub fn t<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english {
            en
        } else {
            zh
        }
    }

    pub fn message(self, text: &str) -> String {
        if self.english {
            // Only translate application prefixes, never the server's output or user arguments.
            for &(prefix, translation) in MESSAGES {
                if let Some(rest) = text.strip_prefix(prefix) {
                    return format!("{translation}{rest}");
                }
            }
        }
        text.to_owned()
    }

    pub fn apply(self, ctx: &egui::Context) {
        let mut style = egui::Style::default();
        let mut v = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let pair = |light, dark| if self.dark { dark } else { light };
        let surface = pair(rgb(0xffffff), rgb(0x182438));
        let border = Stroke::new(1., pair(rgb(0xdbe3ef), rgb(0x304059)));
        let ink = pair(rgb(0x24344c), rgb(0xe1eaf7));
        v.window_fill = surface;
        v.panel_fill = surface;
        v.window_stroke = border;
        v.extreme_bg_color = pair(rgb(0xf5f8fc), rgb(0x0e182a));
        v.faint_bg_color = pair(rgb(0xf6f9fd), rgb(0x1e2c42));
        v.selection.bg_fill = pair(rgb(0xdbe8ff), rgb(0x253f69));
        v.selection.stroke = Stroke::new(1.5, pair(rgb(0x225acc), rgb(0x97caff)));
        v.widgets.noninteractive.bg_stroke = border;
        v.widgets.noninteractive.fg_stroke.color = ink;
        v.widgets.inactive.bg_fill = v.extreme_bg_color;
        v.widgets.inactive.weak_bg_fill = v.faint_bg_color;
        v.widgets.inactive.bg_stroke = border;
        v.widgets.inactive.fg_stroke.color = ink;
        for w in [
            &mut v.widgets.active,
            &mut v.widgets.hovered,
            &mut v.widgets.open,
        ] {
            w.bg_fill = v.selection.bg_fill;
            w.weak_bg_fill = v.selection.bg_fill;
            w.bg_stroke = v.selection.stroke;
            w.fg_stroke.color = ink;
        }
        for w in [
            &mut v.widgets.active,
            &mut v.widgets.hovered,
            &mut v.widgets.open,
            &mut v.widgets.inactive,
        ] {
            w.corner_radius = 7.into();
        }
        style.visuals = v;
        style.animation_time = 0.16;
        style.spacing.button_padding = vec2(12., 7.);
        style.spacing.item_spacing = vec2(9., 8.);
        style.spacing.interact_size.y = 30.;
        style.spacing.text_edit_width = 220.;
        for font in style.text_styles.values_mut() {
            font.size += 2.;
        }
        let theme = if self.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.set_style_of(theme, style);
        ctx.set_theme(theme);
    }

    pub fn header(&mut self, ui: &mut Ui, busy: bool, time: f32) {
        let motion = self.motion;
        let t = if motion { time } else { 0.0 };
        ui.horizontal_centered(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(36., 36.), egui::Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 10, rgb(0x3265df));
            for sign in [-1., 1.] {
                let tip = rect.center() + vec2(10., -5.) * sign;
                let stroke = Stroke::new(
                    2.3,
                    if sign > 0. {
                        Color32::WHITE
                    } else {
                        rgb(0x87ffdc)
                    },
                );
                p.line_segment([tip - vec2(20., 0.) * sign, tip], stroke);
                p.line_segment([tip, tip - vec2(5., 5.) * sign], stroke);
            }
            if motion {
                // A soft highlight glides across the logo tile every few seconds.
                let phase = (t / 2.6).fract();
                let x = rect.left() - 18.0 + phase * (rect.width() + 36.0);
                let shine = vec![
                    pos2(x, rect.top()),
                    pos2(x + 9.0, rect.top()),
                    pos2(x - 3.0, rect.bottom()),
                    pos2(x - 12.0, rect.bottom()),
                ];
                let clip = p.with_clip_rect(Rect::from_x_y_ranges(
                    rect.x_range(),
                    egui::Rangef::new(rect.top() + 6.0, rect.bottom() - 6.0),
                ));
                let _ = clip.add(egui::Shape::convex_polygon(
                    shine,
                    with_alpha(Color32::WHITE, 0.24),
                    Stroke::NONE,
                ));
            }
            ui.label(RichText::new("iptables-config-tool").size(21.).strong());
            ui.weak(concat!("v", env!("CARGO_PKG_VERSION")));
            if busy {
                let pulse = if motion {
                    0.45 + 0.55 * (t * 6.0).sin().abs()
                } else {
                    0.9
                };
                ui.colored_label(accent(ui).gamma_multiply(pulse), "●");
                ui.weak(self.t("SSH 执行中", "SSH busy"));
            }
            let light = self.t("浅色", "Light");
            let dark = self.t("深色", "Dark");
            let motion_label = self.t("动效", "Motion");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.selectable_value(&mut self.dark, true, dark);
                ui.selectable_value(&mut self.dark, false, light);
                ui.separator();
                ui.selectable_value(&mut self.english, true, "English");
                ui.selectable_value(&mut self.english, false, "中文");
                ui.separator();
                ui.checkbox(&mut self.motion, motion_label);
            });
        });
    }
}

pub fn rgb(n: u32) -> Color32 {
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}
pub fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        rgb(0x54dfca)
    } else {
        rgb(0x007865)
    }
}
pub fn danger(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        rgb(0xff929f)
    } else {
        rgb(0xb62846)
    }
}
pub fn card(ui: &Ui) -> egui::Frame {
    let fill = ui.visuals().panel_fill;
    // Slightly translucent so the drifting background glows show through.
    let alpha = if ui.visuals().dark_mode { 236 } else { 242 };
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            fill.r(),
            fill.g(),
            fill.b(),
            alpha,
        ))
        .stroke(ui.visuals().window_stroke)
        .corner_radius(14)
        .inner_margin(18)
}

pub fn with_alpha(color: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// A smooth radial/elliptical falloff built from a triangle fan with vertex colours.
fn glow_mesh(center: Pos2, rx: f32, ry: f32, color: Color32) -> egui::epaint::Mesh {
    let mut mesh = egui::epaint::Mesh::default();
    mesh.colored_vertex(center, color);
    let edge = with_alpha(color, 0.0);
    let n = 44usize;
    for i in 0..n {
        let a = std::f32::consts::TAU * i as f32 / n as f32;
        mesh.colored_vertex(center + vec2(a.cos() * rx, a.sin() * ry), edge);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.add_triangle(0, 1 + i as u32, 1 + j as u32);
    }
    mesh
}

pub fn glow(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32, strength: f32) {
    if strength <= 0.004 || radius <= 0.0 {
        return;
    }
    let c = with_alpha(color, strength * color.a() as f32 / 255.0);
    let _ = painter.add(egui::Shape::mesh(glow_mesh(center, radius, radius, c)));
}

/// Brand button with a soft halo that fades in on hover.
pub fn primary_button(ui: &mut Ui, enabled: bool, label: &str) -> bool {
    if !enabled {
        return ui.add_enabled(false, egui::Button::new(label)).clicked();
    }
    let dark = ui.visuals().dark_mode;
    let base = if dark { rgb(0x2f6df2) } else { rgb(0x2f63e0) };
    let hover = if dark { rgb(0x4c8cff) } else { rgb(0x4a80f0) };
    let active = if dark { rgb(0x2558d4) } else { rgb(0x214fc2) };
    let halo = if dark { rgb(0x4c8cff) } else { rgb(0x305fd4) };
    let slot = ui.painter().add(egui::Shape::Noop);
    let response = ui
        .scope(|ui| {
            let v = &mut ui.style_mut().visuals.widgets;
            v.inactive.weak_bg_fill = base;
            v.hovered.weak_bg_fill = hover;
            v.active.weak_bg_fill = active;
            v.inactive.bg_stroke = Stroke::NONE;
            v.hovered.bg_stroke = Stroke::new(1.0, with_alpha(Color32::WHITE, 0.28));
            v.active.bg_stroke = Stroke::new(1.0, with_alpha(Color32::WHITE, 0.16));
            ui.add(egui::Button::new(
                RichText::new(label).color(Color32::WHITE).strong(),
            ))
        })
        .inner;
    let t = ui
        .ctx()
        .animate_bool_with_time(response.id.with("halo"), response.hovered(), 0.22);
    if t > 0.01 {
        let rect = response.rect;
        let mesh = glow_mesh(
            rect.center(),
            rect.width() * 0.62,
            rect.height() * 1.05,
            with_alpha(halo, 0.5 * t),
        );
        ui.painter().set(slot, egui::Shape::mesh(mesh));
    }
    response.clicked()
}

/// Soft colour blobs that drift slowly behind the main card.
pub fn ambient(ui: &Ui, time: f32) {
    let rect = ui.max_rect();
    let dark = ui.visuals().dark_mode;
    let p = ui.painter().with_clip_rect(rect);
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let blue = ui.visuals().selection.stroke.color;
    let teal = accent(ui);
    let violet = if dark { rgb(0x7c5cff) } else { rgb(0x7c6cf0) };
    let k = if dark { 0.22 } else { 0.13 };
    let t = time;
    let c1 = rect.left_top()
        + vec2(
            w * (0.22 + 0.10 * (t * 0.23).sin()),
            h * (0.18 + 0.08 * (t * 0.31).cos()),
        );
    let c2 = rect.left_top()
        + vec2(
            w * (0.80 + 0.09 * (t * 0.19).cos()),
            h * (0.82 + 0.10 * (t * 0.27).sin()),
        );
    let c3 = rect.left_top()
        + vec2(
            w * (0.55 + 0.16 * (t * 0.15).sin()),
            h * (0.42 + 0.14 * (t * 0.21).cos()),
        );
    glow(&p, c1, w * 0.36, blue, k * (0.85 + 0.15 * (t * 0.5).sin()));
    glow(
        &p,
        c2,
        w * 0.32,
        teal,
        k * 0.75 * (0.85 + 0.15 * (t * 0.43).cos()),
    );
    glow(&p, c3, w * 0.22, violet, k * 0.5);
}

/// A light beam sweeping along a hairline.
pub fn shimmer(painter: &egui::Painter, x0: f32, x1: f32, y: f32, color: Color32, time: f32) {
    if x1 <= x0 {
        return;
    }
    let w = 180.0_f32.min((x1 - x0) * 0.45);
    let phase = (time / 6.0).fract();
    let head = x0 - w + phase * (x1 - x0 + w);
    let mid = head + w * 0.5;
    let tail = head + w;
    let strength = (phase * std::f32::consts::PI).sin().max(0.2);
    let clear = with_alpha(color, 0.0);
    let mut mesh = egui::epaint::Mesh::default();
    for (x, c) in [
        (head, clear),
        (mid, color.gamma_multiply(strength)),
        (tail, clear),
    ] {
        mesh.colored_vertex(pos2(x, y - 1.2), c);
        mesh.colored_vertex(pos2(x, y + 1.2), c);
    }
    mesh.add_triangle(0, 2, 1);
    mesh.add_triangle(1, 2, 3);
    mesh.add_triangle(2, 4, 3);
    mesh.add_triangle(3, 4, 5);
    let _ = painter
        .with_clip_rect(Rect::from_x_y_ranges(
            egui::Rangef::new(x0, x1),
            egui::Rangef::new(y - 3.0, y + 3.0),
        ))
        .add(egui::Shape::mesh(mesh));
}

/// Animated diagram shown while no rules are loaded: packets travel the links,
/// nodes pulse and the hub rings turn.
pub fn network(ui: &mut Ui, time: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(330., 170.), egui::Sense::hover());
    let p = ui.painter().with_clip_rect(rect.expand(4.0));
    let c = rect.center();
    let dark = ui.visuals().dark_mode;
    let blue = ui.visuals().selection.stroke.color;
    let teal = accent(ui);
    let tau = std::f32::consts::TAU;
    let t = time;

    glow(&p, c, 150.0, blue, 0.10 + 0.04 * (t * 1.1).sin());

    let nodes = [
        (c + vec2(-122., -42.), blue, 0.0_f32, false),
        (c + vec2(-122., 42.), blue, 1.3, false),
        (c + vec2(122., -42.), teal, 2.1, true),
        (c + vec2(122., 42.), teal, 3.4, true),
    ];

    for (pos, color, phase, outgoing) in &nodes {
        let dir = (c - *pos).normalized();
        let start = *pos + dir * 15.0;
        let end = c - dir * 45.0;
        let pulse = 0.22 + 0.08 * (t * 1.6 + phase).sin();
        p.line_segment([start, end], Stroke::new(1.6, color.gamma_multiply(pulse)));
        for k in 0..2 {
            let progress = (t * 0.42 + k as f32 * 0.5 + phase * 0.13).fract();
            let alpha = (std::f32::consts::PI * progress).sin();
            let (from, to) = if *outgoing {
                (end, start)
            } else {
                (start, end)
            };
            let at = from + (to - from) * progress;
            glow(&p, at, 14.0, *color, 0.65 * alpha);
            p.circle_filled(at, 3.0, color.gamma_multiply(0.3 + 0.7 * alpha));
        }
    }

    for (pos, color, phase, _) in &nodes {
        let pulse = 0.5 + 0.5 * (t * 2.0 + phase).sin();
        glow(&p, *pos, 26.0 + pulse * 6.0, *color, 0.18 + 0.14 * pulse);
        p.circle_stroke(
            *pos,
            12.0 + pulse * 2.5,
            Stroke::new(1.4, color.gamma_multiply(0.35 + 0.35 * pulse)),
        );
        p.circle_filled(*pos, 5.0, *color);
    }

    let breathe = 0.5 + 0.5 * (t * 1.5).sin();
    for k in 0..2 {
        let phase = (t * 0.38 + k as f32 * 0.5).fract();
        p.circle_stroke(
            c,
            41.0 + phase * 44.0,
            Stroke::new(1.6, teal.gamma_multiply((1.0 - phase) * 0.42)),
        );
    }
    glow(&p, c, 80.0 + breathe * 10.0, blue, 0.20 + 0.10 * breathe);

    for (ring, speed, color, base_alpha) in [
        (45.0_f32, 0.9_f32, blue, 0.70_f32),
        (51.0_f32, -0.55_f32, teal, 0.45_f32),
    ] {
        for k in 0..3 {
            let mut pts = Vec::with_capacity(11);
            for s in 0..=10 {
                let a = t * speed + k as f32 * tau / 3.0 + s as f32 / 10.0 * 0.72;
                pts.push(c + vec2(a.cos(), a.sin()) * ring);
            }
            let _ = p.add(egui::Shape::line(
                pts,
                Stroke::new(2.0, color.gamma_multiply(base_alpha)),
            ));
        }
    }

    let hub = c + vec2(0.0, (t * 1.3).sin() * 1.6);
    p.circle_filled(hub, 35.0, if dark { rgb(0x16233a) } else { rgb(0xf4f8ff) });
    p.circle_stroke(hub, 35.0, Stroke::new(1.5, blue.gamma_multiply(0.6)));
    for (y, color, flip) in [
        (-10.0_f32, rgb(0x7ef5dd), true),
        (10.0_f32, rgb(0x3f7bff), false),
    ] {
        let bar = Rect::from_center_size(
            hub + vec2(if flip { -4.0 } else { 4.0 }, y),
            vec2(27.0, 9.0),
        );
        p.rect_filled(bar, 4, color);
        let (bx, dir) = if flip {
            (bar.left() - 1.0, -1.0_f32)
        } else {
            (bar.right() + 1.0, 1.0_f32)
        };
        let head = vec![
            pos2(bx + dir * 11.0, hub.y + y),
            pos2(bx, hub.y + y - 8.0),
            pos2(bx, hub.y + y + 8.0),
        ];
        let _ = p.add(egui::Shape::convex_polygon(head, color, Stroke::NONE));
    }
}

/// Radar rings, bouncing dots and an indeterminate bar shown while a command runs.
pub fn activity(ui: &mut Ui, time: f32, label: &str) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 320.), egui::Sense::hover());
    let p = ui.painter();
    let c = pos2(rect.center().x, rect.top() + 120.0);
    let color = accent(ui);
    let blue = ui.visuals().selection.stroke.color;
    let t = time;

    glow(p, c, 120.0, blue, 0.12 + 0.05 * (t * 1.8).sin());
    for i in 0..3 {
        let phase = (t * 0.65 + i as f32 / 3.0).fract();
        p.circle_stroke(
            c,
            14.0 + phase * 54.0,
            Stroke::new(2.0, color.gamma_multiply((1.0 - phase) * 0.55)),
        );
    }
    p.circle_filled(c, 24.0, color.gamma_multiply(0.16));
    p.circle_filled(c, 15.0, blue.gamma_multiply(0.9));
    for i in 0..3 {
        let lift = (t * 5.0 - i as f32 * 0.8).sin() * 0.5 + 0.5;
        let pos = c + vec2((i as f32 - 1.0) * 8.0, 2.5 - lift * 9.0);
        p.circle_filled(pos, 2.6, Color32::WHITE.gamma_multiply(0.55 + 0.45 * lift));
    }
    let bar = Rect::from_center_size(
        pos2(rect.center().x, c.y + 104.0),
        vec2(width.min(260.0), 6.0),
    );
    p.rect_filled(bar, 3, color.gamma_multiply(0.14));
    let phase = (t * 0.75).fract();
    let seg = bar.width() * 0.34;
    let x = bar.left() - seg + phase * (bar.width() + seg);
    let left = x.max(bar.left());
    let right = (x + seg).min(bar.right());
    if right > left {
        let seg_rect = Rect::from_min_max(pos2(left, bar.top()), pos2(right, bar.bottom()));
        p.with_clip_rect(bar).rect_filled(seg_rect, 3, color);
    }
    p.text(
        pos2(rect.center().x, bar.bottom() + 26.0),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(16.0),
        ui.visuals().weak_text_color(),
    );
}

const MESSAGES: &[(&str, &str)] = &[
    (
        "请选择有效的私钥文件（绝对路径）",
        "Select an existing private key file using its absolute path.",
    ),
    (
        "填写连接信息，点击「读取规则」并确认命令。",
        "Enter connection details, select Load rules and confirm the command.",
    ),
    (
        "连接或表已切换，请读取规则。",
        "Connection or table changed. Load rules to continue.",
    ),
    (
        "已应用到运行中的规则。请重新读取核对，再保存到磁盘。",
        "Rules updated. Reload and verify before saving to disk.",
    ),
    ("已保存全部 IPv4 表：", "Saved all IPv4 tables to "),
    ("正在等待 SSH 返回…", "Waiting for SSH…"),
    (
        "SSH 工作线程中断，请重新读取",
        "SSH worker stopped. Reload rules.",
    ),
    (
        "请检查主机名和 SSH 登录名",
        "Check the host and SSH username.",
    ),
    ("端口应为 1–65535", "Port must be between 1 and 65535."),
    (
        "请填写跳板，例如 admin@bastion:22",
        "Enter a jump host, e.g. admin@bastion:22",
    ),
    ("无法运行 OpenSSH：", "Cannot run OpenSSH: "),
    (
        "请检查 JumpServer 用户名（不能包含 @ 或 #）",
        "Check the JumpServer username (it cannot contain @ or #).",
    ),
    (
        "请填写要在 JumpServer 终端选择的资产（地址或名称）",
        "Enter the asset address or name to select in the JumpServer terminal.",
    ),
    ("资产或账号不能包含控制字符", "Asset and account fields cannot contain control characters."),
    (
        "JumpServer SSH 登录或菜单启动失败。",
        "JumpServer SSH login or menu startup failed.",
    ),
    (
        "等待 JumpServer 登录或 Opt> 菜单超时。",
        "Timed out waiting for JumpServer login or the Opt> menu.",
    ),
    (
        "无法向 JumpServer 会话发送菜单输入：",
        "Cannot send menu input to the JumpServer session: ",
    ),
    (
        "JumpServer SSH 会话已结束，未能进入目标资产。",
        "JumpServer SSH session ended before entering the target asset.",
    ),
    (
        "等待 JumpServer 菜单响应超时。",
        "Timed out waiting for the JumpServer menu.",
    ),
    (
        "JumpServer 菜单没有找到匹配的资产，或返回了初始菜单。",
        "JumpServer menu did not find a matching asset or returned to the initial menu.",
    ),
    (
        "检测到 JumpServer TUI 模式，但未能切换到 Opt> 文本菜单。",
        "JumpServer TUI mode was detected, but switching to the Opt> text menu failed.",
    ),
    (
        "JumpServer 菜单返回了未预期的提示。",
        "JumpServer menu returned an unexpected prompt.",
    ),
    (
        "JumpServer 菜单未能进入目标资产会话，已返回菜单。",
        "JumpServer did not enter the target asset session and returned to the menu.",
    ),
    (
        "JumpServer 菜单交互步骤过多，已停止。",
        "Too many JumpServer menu steps; stopped.",
    ),
    (
        "未在 JumpServer 资产列表中找到「",
        "Asset not found in the JumpServer list: ",
    ),
    (
        "目标资产未提供可用的 SSH 协议。",
        "The target asset does not offer an SSH protocol.",
    ),
    (
        "未在目标资产账号列表中找到「",
        "Account not found in the target asset's account list: ",
    ),
    (
        "目标资产账号需要手动输入密码，当前仅支持 JumpServer 中已托管凭据的账号。",
        "This asset account needs a manual password; only accounts with stored credentials are supported.",
    ),
    (
        "等待目标资产命令执行结果超时。",
        "Timed out waiting for the command result from the target asset.",
    ),
    (
        "目标资产会话在返回结果前已结束。",
        "The target asset session ended before returning a result.",
    ),
    ("无法打开 OpenSSH 标准输入", "Cannot open OpenSSH stdin."),
    ("无法读取 OpenSSH 标准输出", "Cannot read OpenSSH stdout."),
    ("无法读取 OpenSSH 错误输出", "Cannot read OpenSSH stderr."),
    ("远端输出不是 UTF-8", "Remote output is not UTF-8."),
    ("SSH / 远端命令失败", "SSH / remote command failed"),
    (
        "输出不是 iptables -S 格式，请检查 SSH 横幅或 JumpServer 菜单设置",
        "Expected iptables -S output. Check the SSH banner or JumpServer menu settings.",
    ),
    ("无法识别规则：", "Unrecognized rule: "),
    ("未收到链信息", "No chains returned."),
    ("端口无效：", "Invalid port: "),
    ("IPv4 地址无效：", "Invalid IPv4 address: "),
    ("端口范围顺序错误", "Port range is reversed."),
    ("协议无效", "Invalid protocol."),
    ("CIDR 前缀应为 0–32", "CIDR prefix must be 0–32."),
    ("网卡名无效", "Invalid interface name."),
    (
        "转换地址范围顺序错误",
        "Translated address range is reversed.",
    ),
    (
        "使用端口时请选择 tcp 或 udp",
        "Select TCP or UDP to use ports.",
    ),
    ("请填写规则参数", "Enter rule arguments."),
    (
        "这里只能填写匹配与动作参数：",
        "Only match and target arguments are allowed: ",
    ),
    ("不支持的操作参数：", "Unsupported argument: "),
    (
        "参数不能包含控制字符",
        "Arguments cannot contain control characters.",
    ),
    (
        "规则参数为空，无法精确匹配删除",
        "The rule specification is empty; exact-match deletion is impossible.",
    ),
];
