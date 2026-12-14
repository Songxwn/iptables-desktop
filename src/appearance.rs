use eframe::egui::{self, vec2, Color32, RichText, Stroke, Ui};
use std::{env, fs, path::PathBuf};

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Preferences {
    pub english: bool,
    pub dark: bool,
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
        }
    }

    pub fn save(self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::other("Missing config directory"))?;
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(
            path,
            format!(
                "language={}\ntheme={}\n",
                self.t("zh", "en"),
                if self.dark { "dark" } else { "light" }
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

    pub fn header(&mut self, ui: &mut Ui) {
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
            ui.label(RichText::new("iptables-config-tool").size(21.).strong());
            ui.weak(concat!("v", env!("CARGO_PKG_VERSION")));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let light = self.t("浅色", "Light");
                let dark = self.t("深色", "Dark");
                ui.selectable_value(&mut self.dark, true, dark);
                ui.selectable_value(&mut self.dark, false, light);
                ui.separator();
                ui.selectable_value(&mut self.english, true, "English");
                ui.selectable_value(&mut self.english, false, "中文");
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
    egui::Frame::new()
        .fill(ui.visuals().panel_fill)
        .stroke(ui.visuals().window_stroke)
        .corner_radius(14)
        .inner_margin(18)
}

pub fn network(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(270., 110.), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let blue = ui.visuals().selection.stroke.color;
    for (x, y) in [(-104., -24.), (-104., 24.), (104., -24.), (104., 24.)] {
        let point = c + vec2(x, y);
        let color = if x < 0. { blue } else { accent(ui) };
        p.line_segment([point, c], Stroke::new(1.6, color.gamma_multiply(0.6)));
        p.circle_filled(point, 13., color.gamma_multiply(0.12));
        p.circle_filled(point, 6., color);
    }
    p.circle_filled(c, 47., blue.gamma_multiply(0.09));
    p.circle_filled(c, 36., ui.visuals().selection.bg_fill);
    for y in [-10., 10.] {
        let mid = c + vec2(0., y);
        p.rect_filled(
            egui::Rect::from_center_size(mid, vec2(42., 16.)),
            4,
            rgb(0x3265df),
        );
        p.circle_filled(mid - vec2(13., 0.), 2.5, rgb(0x87ffdc));
        p.line_segment(
            [mid + vec2(3., 0.), mid + vec2(14., 0.)],
            Stroke::new(2., Color32::WHITE),
        );
    }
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
    ("远端输出不是 UTF-8", "Remote output is not UTF-8."),
    ("SSH / 远端命令失败", "SSH / remote command failed"),
    (
        "输出不是 iptables -S 格式，请检查 SSH 横幅或 JumpServer 直连设置",
        "Expected iptables -S output. Check the SSH banner or JumpServer settings.",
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
