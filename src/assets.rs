use crate::appearance::{accent, danger, Preferences};
use eframe::egui::{self, Ui};
use reqwest::{blocking::Client, header::AUTHORIZATION, redirect::Policy, Url};
use serde::Deserialize;
use std::{io::Read, sync::mpsc, time::Duration};

const ENDPOINT: &str = "api/v1/perms/users/self/assets/";
const LIMIT: usize = 50;

#[derive(Deserialize)]
struct Asset {
    id: String,
    name: String,
    address: String,
    org_name: Option<String>,
    comment: Option<String>,
    is_active: Option<bool>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Choice {
    pub user: String,
    pub account: String,
    /// Asset address (or name when no address is set), searched in JumpServer's Opt> menu.
    pub asset: String,
    /// Asset name kept to disambiguate assets that share one address.
    pub name: String,
}

impl Asset {
    fn choice(&self, user: &str, account: &str) -> Option<Choice> {
        let valid = |s: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
        };
        let address = self.address.trim();
        let name = self.name.trim();
        let asset = if address.is_empty() { name } else { address };
        let usable = |s: &str| !s.is_empty() && !s.chars().any(char::is_control);
        (self.is_active != Some(false)
            && valid(user)
            && valid(account)
            && usable(asset)
            && usable(name))
        .then(|| Choice {
            user: user.to_string(),
            account: account.to_string(),
            asset: asset.to_string(),
            name: name.to_string(),
        })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Response {
    Page {
        results: Vec<Asset>,
        count: Option<usize>,
        next: Option<String>,
    },
    List(Vec<Asset>),
}

#[derive(Default)]
struct Page {
    rows: Vec<Asset>,
    offset: usize,
    next: bool,
    count: Option<usize>,
}

impl Page {
    fn parse(data: &[u8], offset: usize) -> Result<Self, Error> {
        match serde_json::from_slice(data).map_err(|_| Error::Format)? {
            Response::Page {
                results,
                count,
                next,
            } => {
                let more = !results.is_empty()
                    && (next.is_some() || count.is_some_and(|n| offset + results.len() < n));
                Ok(Self {
                    rows: results,
                    offset,
                    next: more,
                    count,
                })
            }
            Response::List(rows) => Ok(Self {
                count: Some(rows.len()),
                rows,
                ..Default::default()
            }),
        }
    }
}

#[derive(Debug)]
enum Error {
    Url,
    Http(u16),
    Network,
    Format,
}

impl Error {
    fn label(&self, l: Preferences) -> String {
        match self {
            Self::Url => l.t(
                "请输入 HTTPS 站点地址，不含用户名、查询参数或片段。",
                "Enter the HTTPS site URL without credentials, query or fragment.",
            ),
            Self::Http(401) => l.t(
                "认证失败，请检查令牌类型和有效期。",
                "Authentication failed. Check token type and expiry.",
            ),
            Self::Http(403) => l.t(
                "无权查看我的资产，请确认组织和权限。",
                "Access denied. Check organization and My Assets permissions.",
            ),
            Self::Http(404) => l.t(
                "找不到资产接口，请检查 Web 地址和反向代理路径。",
                "Assets endpoint not found. Check the web URL and proxy path.",
            ),
            Self::Http(code) => return format!("JumpServer HTTP {code}"),
            Self::Network => l.t(
                "无法访问 JumpServer，请检查网络及 HTTPS 证书。",
                "Cannot reach JumpServer. Check network and HTTPS certificate.",
            ),
            Self::Format => l.t(
                "无法识别资产列表，请确认指向 JumpServer API。",
                "Unexpected response. Verify the JumpServer API address.",
            ),
        }
        .into()
    }
}

fn endpoint(base: &str, search: &str, offset: usize) -> Result<Url, Error> {
    let mut url = Url::parse(base.trim()).map_err(|_| Error::Url)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::Url);
    }
    url.set_path(&format!("{}/{ENDPOINT}", url.path().trim_end_matches('/')));
    url.query_pairs_mut()
        .append_pair("limit", &LIMIT.to_string())
        .append_pair("offset", &offset.to_string())
        .append_pair("ordering", "name");
    if !search.trim().is_empty() {
        url.query_pairs_mut().append_pair("search", search.trim());
    }
    Ok(url)
}

fn fetch(url: Url, auth: String, org: String, offset: usize) -> Result<Page, Error> {
    let client = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| Error::Network)?;
    let mut request = client
        .get(url)
        .header(AUTHORIZATION, auth)
        .header("Accept", "application/json");
    if !org.trim().is_empty() {
        request = request.header("X-JMS-ORG", org.trim());
    }
    let response = request.send().map_err(|_| Error::Network)?;
    if !response.status().is_success() {
        return Err(Error::Http(response.status().as_u16()));
    }
    let mut buf = Vec::new();
    response
        .take(8 * 1024 * 1024)
        .read_to_end(&mut buf)
        .map_err(|_| Error::Network)?;
    Page::parse(&buf, offset)
}

#[derive(Default)]
pub struct Browser {
    pub open: bool,
    base: String,
    token: String,
    bearer: bool,
    org: String,
    query: String,
    user: String,
    account: String,
    page: Option<Page>,
    waiting: Option<mpsc::Receiver<Result<Page, Error>>>,
    error: Option<Error>,
    pub selected: Option<String>,
}

impl Browser {
    pub fn show(&mut self, host: &str, user: &str, account: &str) {
        self.open = true;
        if self.base.is_empty() && !host.is_empty() {
            self.base = if host.contains(':') {
                format!("https://[{host}]")
            } else {
                format!("https://{host}")
            };
        }
        self.user = user.to_string();
        self.account = account.to_string();
    }

    fn load(&mut self, ui: &Ui, offset: usize) {
        let url = match endpoint(&self.base, &self.query, offset) {
            Ok(url) => url,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let auth = format!(
            "{} {}",
            if self.bearer { "Bearer" } else { "Token" },
            self.token.trim()
        );
        let org = self.org.clone();
        let (tx, rx) = mpsc::channel();
        self.waiting = Some(rx);
        self.error = None;
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let _ = tx.send(fetch(url, auth, org, offset));
            ctx.request_repaint();
        });
    }

    pub fn ui(&mut self, ui: &mut Ui, l: Preferences) -> Option<Choice> {
        if let Some(rx) = &self.waiting {
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(Error::Network)),
                Err(_) => None,
            };
            if let Some(result) = result {
                self.waiting = None;
                match result {
                    Ok(page) => self.page = Some(page),
                    Err(e) => self.error = Some(e),
                }
            }
        }
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading(l.t("JumpServer · 我的资产", "JumpServer · My assets"));
            if ui.button(l.t("返回", "Back")).clicked() {
                self.open = false;
                self.waiting = None;
            }
            if ui
                .button(l.t("清除令牌和列表", "Clear token and list"))
                .clicked()
            {
                self.token.clear();
                self.page = None;
                self.error = None;
                self.waiting = None;
            }
        });
        ui.separator();
        let mut go = None;
        ui.add_enabled_ui(self.waiting.is_none(), |ui| {
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.label(l.t("Web 地址", "Web URL"));
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.base)
                            .hint_text("https://jms.example.com"),
                    )
                    .changed()
                {
                    self.token.clear();
                    changed = true;
                }
                ui.label(l.t("组织 ID", "Org ID"));
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.org)
                            .desired_width(150.)
                            .hint_text(l.t("可选", "Optional")),
                    )
                    .changed();
            });
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .selectable_value(&mut self.bearer, false, "Token")
                    .changed();
                changed |= ui
                    .selectable_value(&mut self.bearer, true, "Bearer")
                    .changed();
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.token)
                            .password(true)
                            .hint_text(l.t("API 令牌 · 仅本次运行", "API token · memory only")),
                    )
                    .changed();
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(l.t("堡垒机用户", "JumpServer user"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.user)
                        .desired_width(135.)
                        .hint_text("alice"),
                );
                ui.label(l.t("资产账号", "Asset account"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.account)
                        .desired_width(135.)
                        .hint_text("admin"),
                );
            });
            ui.horizontal_wrapped(|ui| {
                let query = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .desired_width(275.)
                        .hint_text(l.t(
                            "名称、地址、备注 · 留空列出全部",
                            "Name, address, comment · blank for all",
                        )),
                );
                changed |= query.changed();
                let ready = !self.token.trim().is_empty() && !self.base.trim().is_empty();
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new(l.t("查询授权资产", "Search my assets")),
                    )
                    .clicked()
                    || (ready
                        && query.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    go = Some(0);
                }
            });
            if changed {
                self.page = None;
                self.error = None;
            }
        });
        if let Some(e) = &self.error {
            ui.colored_label(danger(ui), e.label(l));
        }
        if self.waiting.is_some() {
            ui.spinner();
            return None;
        }
        if let Some(page) = &self.page {
            ui.horizontal_wrapped(|ui| {
                let end = page.offset + page.rows.len();
                ui.colored_label(
                    accent(ui),
                    format!(
                        "{}–{} / {}",
                        if page.rows.is_empty() {
                            0
                        } else {
                            page.offset + 1
                        },
                        end,
                        page.count
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "?".into())
                    ),
                );
                if ui
                    .add_enabled(
                        page.offset > 0,
                        egui::Button::new(l.t("上一页", "Previous")),
                    )
                    .clicked()
                {
                    go = Some(page.offset.saturating_sub(LIMIT));
                }
                if ui
                    .add_enabled(page.next, egui::Button::new(l.t("下一页", "Next")))
                    .clicked()
                {
                    go = Some(end);
                }
            });
            if page.rows.is_empty() {
                ui.label(l.t("没有匹配的授权资产", "No matching assets"));
            } else if self.user.is_empty() || self.account.is_empty() {
                ui.weak(l.t(
                    "填写堡垒机用户和资产账号后可选择资产。",
                    "Enter the JumpServer user and asset account to select an asset.",
                ));
            }
            egui::ScrollArea::horizontal()
                .id_salt("asset-results")
                .show(ui, |ui| {
                    egui::Grid::new("assets")
                        .striped(true)
                        .spacing([16., 8.])
                        .show(ui, |ui| {
                            for label in [
                                l.t("操作", "Action"),
                                l.t("资产名称", "Name"),
                                l.t("地址", "Address"),
                                l.t("组织", "Organization"),
                                l.t("备注", "Comment"),
                            ] {
                                ui.strong(label);
                            }
                            ui.end_row();
                            for row in &page.rows {
                                let choice = row.choice(self.user.trim(), self.account.trim());
                                let label = if row.is_active == Some(false) {
                                    l.t("已停用", "Inactive")
                                } else {
                                    l.t("选择", "Select")
                                };
                                if ui
                                    .add_enabled(choice.is_some(), egui::Button::new(label))
                                    .clicked()
                                {
                                    if let Some(choice) = choice {
                                        self.selected =
                                            Some(format!("{} · {}", row.name, row.address));
                                        self.open = false;
                                        chosen = Some(choice);
                                    }
                                }
                                ui.label(&row.name).on_hover_text(&row.id);
                                ui.monospace(&row.address);
                                ui.label(row.org_name.as_deref().unwrap_or("–"));
                                ui.label(row.comment.as_deref().unwrap_or(""));
                                ui.end_row();
                            }
                        });
                });
        }
        if let Some(offset) = go {
            self.load(ui, offset);
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_stays_on_configured_origin() {
        let url = endpoint("https://jms.example.org:8443/proxy/", "上海 & db+1", 50).unwrap();
        assert_eq!(url.path(), "/proxy/api/v1/perms/users/self/assets/");
        assert_eq!(url.port(), Some(8443));
        assert!(url
            .query_pairs()
            .any(|(k, v)| k == "search" && v == "上海 & db+1"));
        assert!(url.query_pairs().any(|(k, v)| k == "offset" && v == "50"));
        for invalid in [
            "http://example.org",
            "https://user@example.org/",
            "https://example.org/?a=b",
        ] {
            assert!(endpoint(invalid, "", 0).is_err());
        }
    }

    #[test]
    fn permed_assets_fill_menu_target_and_account() {
        let page=Page::parse(br#"{"count":51,"next":"https://other.invalid/", "results":[{"id":"12345678-1234-1234-1234-123456789abc","name":"db","address":"10.0.0.1","is_active":true,"platform":{"name":"Linux"},"comment":null}]}"#,0).unwrap();
        assert!(page.next);
        assert_eq!(
            page.rows[0].choice("alice", "ops").unwrap(),
            Choice {
                user: "alice".into(),
                account: "ops".into(),
                asset: "10.0.0.1".into(),
                name: "db".into(),
            }
        );
        assert!(page.rows[0].choice("alice", "ops@other").is_none());
        let flat=Page::parse(br#"[{"id":"1","name":"db","address":"","is_active":false},{"id":"2","name":"db","address":"","is_active":true}]"#,0).unwrap();
        assert!(!flat.next);
        assert!(flat.rows[0].choice("alice", "ops").is_none());
        // Assets without an address can still be searched by name in the Opt> menu.
        assert_eq!(flat.rows[1].choice("alice", "ops").unwrap().asset, "db");
        assert!(Page::parse(br#"{"detail":"permission denied"}"#, 0).is_err());
    }
}
