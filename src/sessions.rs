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
            Ok(mut items) => {
                migrate(&mut items);
                Self {
                    items,
                    ..Default::default()
                }
            }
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
                if config.mode == Mode::JumpServer {
                    config.login.clear();
                    config.proxy.clear();
                } else {
                    config.login.clear();
                    config.asset.clear();
                    config.asset_name.clear();
                    config.account.clear();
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

fn is_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// v0.13 and earlier stored `user@account@assetUUID` for direct login. The Opt> menu
/// searches by address/name, so keep the username/account and drop unusable UUID targets.
fn migrate(items: &mut BTreeMap<String, Profile>) {
    for profile in items.values_mut() {
        let conn = &mut profile.conn;
        if conn.mode != Mode::JumpServer {
            continue;
        }
        if conn.asset.trim().is_empty() && !conn.login.trim().is_empty() {
            let parts: Vec<&str> = conn.login.trim().split('@').collect();
            if parts.len() >= 3 {
                if conn.user.trim().is_empty() {
                    conn.user = parts[0].to_string();
                }
                if conn.account.trim().is_empty() {
                    conn.account = parts[1].to_string();
                }
                let target = parts[2..].join("@");
                conn.asset = if is_uuid(&target) {
                    String::new()
                } else {
                    target
                };
            }
        }
        conn.login.clear();
        conn.proxy.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_jumpserver_login_is_migrated_for_the_menu_flow() {
        let mut items = BTreeMap::new();
        let mut legacy = Profile::default();
        legacy.conn.mode = Mode::JumpServer;
        legacy.conn.login = "alice@ops@10.0.0.5".into();
        items.insert("address".into(), legacy);
        let mut uuid = Profile::default();
        uuid.conn.mode = Mode::JumpServer;
        uuid.conn.login = "alice@ops@12345678-1234-1234-1234-123456789abc".into();
        items.insert("uuid".into(), uuid);
        migrate(&mut items);
        let address = &items["address"].conn;
        assert_eq!(
            (
                address.user.as_str(),
                address.account.as_str(),
                address.asset.as_str()
            ),
            ("alice", "ops", "10.0.0.5")
        );
        assert!(address.login.is_empty());
        let uuid = &items["uuid"].conn;
        assert_eq!(
            (uuid.user.as_str(), uuid.account.as_str()),
            ("alice", "ops")
        );
        assert!(uuid.asset.is_empty() && uuid.login.is_empty());
    }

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
        p.conn.user = "alice".into();
        p.conn.asset = "10.0.0.5".into();
        p.conn.asset_name = "db".into();
        p.conn.account = "ops".into();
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
