use crate::{
    appearance::{danger, Preferences},
    remote::{Auth, Connection, Mode},
};
use eframe::egui::{self, Ui};
use std::{collections::BTreeMap, fs, io, path::PathBuf};

pub const TABLES: [&str; 5] = ["nat", "filter", "mangle", "raw", "security"];

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub conn: Connection,
    pub table: String,
    pub asset: Option<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            conn: Connection {
                port: "22".into(),
                ..Default::default()
            },
            table: "nat".into(),
            asset: None,
        }
    }
}

#[derive(Default)]
pub struct Sessions {
    items: BTreeMap<String, Profile>,
    name: String,
    error: Option<String>,
    saved: bool,
    confirm: bool,
    blocked: bool,
}

impl Sessions {
    fn path() -> io::Result<PathBuf> {
        Preferences::path()
            .map(|p| p.with_file_name("sessions.json"))
            .ok_or_else(|| io::Error::other("Missing config directory"))
    }

    pub fn load() -> Self {
        let current = Self::path().and_then(fs::read);
        let bytes = match current {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                match Preferences::legacy_path()
                    .map(|p| p.with_file_name("sessions.json"))
                    .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
                    .and_then(fs::read)
                {
                    Ok(bytes) => bytes,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Self::default(),
                    Err(e) => {
                        return Self {
                            blocked: true,
                            error: Some(e.to_string()),
                            ..Default::default()
                        }
                    }
                }
            }
            Err(e) => {
                return Self {
                    blocked: true,
                    error: Some(e.to_string()),
                    ..Default::default()
                }
            }
        };
        match serde_json::from_slice(&bytes).map_err(io::Error::other) {
            Ok(items) => Self {
                items,
                ..Default::default()
            },
            Err(e) => Self {
                blocked: true,
                error: Some(e.to_string()),
                ..Default::default()
            },
        }
    }

    fn write(&mut self, profile: Option<Profile>) -> io::Result<()> {
        self.write_to(Self::path()?, profile)
    }

    pub fn changed(&mut self) {
        self.saved = false;
        self.confirm = false;
    }

    fn write_to(&mut self, path: PathBuf, profile: Option<Profile>) -> io::Result<()> {
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut next = self.items.clone();
        let key = self.name.trim().to_string();
        if let Some(p) = profile {
            next.insert(key, p);
        } else {
            next.remove(&key);
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut tmp, &next).map_err(io::Error::other)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|e| e.error)?;
        self.items = next;
        self.name = self.name.trim().to_string();
        self.error = None;
        Ok(())
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        l: Preferences,
        conn: &Connection,
        table: &str,
        asset: &Option<String>,
    ) -> Option<Profile> {
        let mut selection = None;
        ui.horizontal(|ui| {
            ui.strong(format!(
                "{} · {}",
                l.t("我的会话", "Sessions"),
                self.items.len()
            ));
            if ui.small_button(l.t("新建", "New")).clicked() {
                self.name.clear();
                selection = Some(Profile::default());
            }
        });
        if !self.items.is_empty() {
            egui::ComboBox::from_id_salt("sessions")
                .width(220.)
                .selected_text(l.t("打开已保存的会话…", "Open saved session…"))
                .show_ui(ui, |ui| {
                    for (name, p) in &self.items {
                        if ui
                            .selectable_label(self.name == *name, name)
                            .on_hover_text(format!("{}:{}", p.conn.host, p.conn.port))
                            .clicked()
                        {
                            self.name = name.clone();
                            selection = Some(p.clone());
                        }
                    }
                });
        }
        if ui
            .add(
                egui::TextEdit::singleline(&mut self.name)
                    .desired_width(218.)
                    .hint_text(l.t("会话名称", "Session name")),
            )
            .changed()
            || selection.is_some()
        {
            self.saved = false;
            self.confirm = false;
        }
        let exists = self.items.contains_key(self.name.trim());
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.blocked
                        && selection.is_none()
                        && !self.name.trim().is_empty()
                        && !conn.host.trim().is_empty(),
                    egui::Button::new(if exists {
                        l.t("更新会话", "Update")
                    } else {
                        l.t("保存会话", "Save session")
                    }),
                )
                .clicked()
            {
                let mut config = conn.clone();
                if config.auth != Auth::Key {
                    config.key.clear();
                }
                if config.mode != Mode::Proxy {
                    config.proxy.clear();
                }
                if config.mode != Mode::JumpServer {
                    config.login.clear();
                } else {
                    config.user.clear();
                }
                let profile = Profile {
                    conn: config,
                    table: table.into(),
                    asset: asset.clone(),
                };
                match self.write(Some(profile)) {
                    Ok(()) => {
                        self.saved = true;
                        self.confirm = false;
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            if exists && ui.small_button(l.t("删除", "Delete")).clicked() {
                self.confirm = !self.confirm;
            }
            if self.saved {
                ui.weak(l.t("已保存", "Saved"));
            }
        });
        if self.confirm
            && ui
                .button(l.t("确认删除此会话", "Confirm deletion"))
                .clicked()
        {
            match self.write(None) {
                Ok(()) => {
                    self.name.clear();
                    self.confirm = false;
                    self.saved = false;
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if let Some(err) = &self.error {
            ui.colored_label(
                danger(ui),
                format!("{}: {err}", l.t("会话文件错误", "Session file error")),
            );
        }
        ui.separator();
        selection
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles_survive_update_and_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sessions.json");
        let mut sessions = Sessions::default();
        sessions.name = "测试".into();
        sessions
            .write_to(file.clone(), Some(Profile::default()))
            .unwrap();
        sessions.name = "production".into();
        let mut p = Profile::default();
        p.conn.mode = Mode::JumpServer;
        p.conn.auth = Auth::Key;
        p.conn.key = "/home/demo/.ssh/id_ed25519".into();
        sessions.write_to(file.clone(), Some(p.clone())).unwrap();
        p.conn.port = "2222".into();
        sessions.write_to(file.clone(), Some(p.clone())).unwrap();
        assert_eq!(sessions.items.len(), 2);
        sessions.name = "测试".into();
        sessions.write_to(file.clone(), None).unwrap();
        let loaded: BTreeMap<String, Profile> =
            serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(loaded.len(), 1);
        assert!(loaded["production"].conn == p.conn);
    }
}
