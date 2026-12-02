//! Manage Connections, laid out as Preferences is: the connections on the left, each with its service's logo, its name
//! and its service under it, and New Connection under them; on the right the chosen one's page, its name and service over Open, Edit and Delete, then its settings and its secrets (hidden; shown on
//! request when they are in the keyring). Delete takes the connection out of rclone.conf without reaching its server,
//! so it works for one that cannot connect.

use crate::dialogs::row;
use crate::i18n::tr;
use crate::prefs::{LABEL_AND_FORM, help, line, section};
use crate::secrets::SecretSpec;
use cyberdog_rclone::{Provider, Remote};
use gui::behavior::{ColumnKey, ColumnWidth, IconId, Selection, SelectionChange, keyed};
use gui::theme::TypeRole;
use gui::theme::variant::Tone;
use gui::ui::contract::{CollectionEvent, ColumnSpec, Props as _, ShowCollection as _};
use gui::ui::dialog::Dialog;
use gui::ui::display::Divider;
use gui::ui::list::{List, ListRow, ThumbSize};
use gui::ui::primitives::IconSpec;
use gui::ui::sections::{DialogRole, FooterButton};
use serde_json::{Map, Value};
use skeleton_ui::prelude::*;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// How a hidden secret is shown.
const HIDDEN: &str = "••••••••";

/// The list's one column.
const NAME: ColumnKey = ColumnKey::new("name");

/// The connections column: a logo, a name and a service line.
const LIST_WIDTH: f32 = 250.0;

/// What the dialog shows, read fresh each frame.
pub struct ConnectionsInfo<'a> {
    pub remotes: &'a [Remote],
    /// Each remote's settings in rclone.conf, once rclone has given them.
    pub configs: &'a BTreeMap<String, Map<String, Value>>,
    /// The secrets Cyberdog keeps outside rclone.conf, by remote.
    pub specs: &'a BTreeMap<String, SecretSpec>,
    pub providers: &'a [Provider],
    /// rclone runs: without it there are no connections to show.
    pub rclone: bool,
}

/// What the dialog asks the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionsAction {
    Close,
    /// New Connection.
    Add,
    Edit(String),
    Delete(String),
    /// Show the connection in the active pane.
    Open(String),
}

/// The dialog's own state while it is open.
#[derive(Default)]
pub struct Connections {
    selected: Option<String>,
    /// The connection whose Delete waits for its confirmation.
    confirm: Option<String>,
    /// Secrets read from the keyring on Show, by key, for the selected connection.
    revealed: Option<(String, BTreeMap<String, String>)>,
}

impl Connections {
    /// Opens on the connection `selected`, else the first.
    pub fn new(selected: Option<String>) -> Self {
        Self { selected, ..Self::default() }
    }

    /// The connection shown now.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn show(&mut self, ui: &mut Ui, info: &ConnectionsInfo<'_>) -> Option<ConnectionsAction> {
        let mut open = true;
        let mut action = None;
        if self.selected.as_ref().is_none_or(|s| !info.remotes.iter().any(|r| &r.name == s)) {
            self.selected = info.remotes.first().map(|r| r.name.clone());
        }
        let buttons = [FooterButton::new(tr("Close"), DialogRole::Cancel)];
        // New Connection in the footer, at its start under the list, level with Close.
        let mut add = false;
        let rclone = info.rclone;
        let dialog = Dialog::new(tr("Connections")).opened(Bind::bound(&mut open)).buttons(buttons).footer(|ui, _| {
            if rclone && Button::new(tr("New Connection…")).icon(IconSpec::svg(IconId::new("plus"))).show(ui).clicked() {
                add = true;
            }
        });
        let shown = dialog.show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                ui.vertical(|ui| {
                    ui.set_width(LIST_WIDTH);
                    // A content column as wide as its widest child: a strut of the column's width makes it the column, so
                    // the rows span it (their hover too) and a service line is cut only when the column cannot hold it.
                    Stack::new().fill_width().show(ui, |ui, _| {
                        ui.allocate_exact_size(egui::vec2(LIST_WIDTH, 0.0), egui::Sense::hover());
                        self.list(ui, info);
                    });
                });
                Divider::vertical().show(ui);
                ui.add_space(8.0);
                // One height whichever connection is shown: a long one scrolls inside it instead of growing the
                // window. The toolkit's scrolling body, as Preferences has.
                let height = (ui.ctx().content_rect().height() * 0.6).clamp(320.0, 520.0);
                ui.vertical(|ui| {
                    ui.set_width(LABEL_AND_FORM);
                    ui.set_min_height(height);
                    Stack::new().room_height(height).fill_width().show(ui, |ui, _| {
                        Stack::new().scroll(gui::ui::contract::Scroll::vertical()).fill_width().show(ui, |ui, _| match self.selected.clone() {
                            Some(name) => action = self.page(ui, &name, info),
                            None => empty_page(ui, info),
                        });
                    });
                });
            });
        });
        if add {
            return Some(ConnectionsAction::Add);
        }
        if shown.output.picked.is_some() || shown.output.closed.is_some() {
            return Some(ConnectionsAction::Close);
        }
        action
    }

    fn list(&mut self, ui: &mut Ui, info: &ConnectionsInfo<'_>) {
        let remotes = info.remotes;
        if !info.rclone || remotes.is_empty() {
            return;
        }
        let at = self.selected.clone();
        let mut selection = Selection::new(at.iter().cloned().collect(), at.clone(), at);
        let source = keyed(remotes, |r: &Remote| r.name.clone()).with_text(|r: &Remote| Cow::Borrowed(r.name.as_str()));
        let mut picked = None;
        let ctx = ui.ctx().clone();
        let out = List::<String>::new(tr("Connections"))
            .id_salt("cyberdog.connections")
            .select(gui::ui::contract::SelectMode::Single)
            // As wide as the column, so a row's service line is cut only when the column cannot hold it.
            .sizing(gui::ui::contract::Sizing::FillWidth)
            // A few rows in a dialog that scrolls: the list takes their height.
            .natural_height(true)
            // One column filling the width: rows as wide as the list, so the hover and the selection span it.
            .header(false)
            .columns(vec![ColumnSpec::new(NAME, tr("Connection"), ColumnWidth::fill(1.0))])
            .selection(Bind::bound(&mut selection))
            .show_items(ui, &source, &mut |name, icx| {
                // The service's logo, the name, and the service under it.
                let config = info.configs.get(name);
                let kind = config.and_then(|c| c.get("type")).and_then(Value::as_str).unwrap_or_default();
                let s3 = config.and_then(|c| c.get("provider")).and_then(Value::as_str);
                let provider = info.providers.iter().find(|p| p.name == kind);
                let icon = logo(&ctx, kind, s3);
                ListRow::new(name.clone())
                    .detail(service_label(kind, s3, provider))
                    .thumb(ThumbSize::Medium, move |cx, rect| cx.with_draw(|draw| draw.icon(rect, &icon)))
                    .cells(icx.cells())
                    .state(icx.row.clone())
            });
        for event in out.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event {
                picked = keys.last().cloned();
            }
        }
        if let Some(name) = picked {
            if self.selected.as_ref() != Some(&name) {
                self.confirm = None;
                self.revealed = None;
            }
            self.selected = Some(name);
        }
    }

    /// The connection's page: its name and service, what can be done with it, its settings and its secrets.
    fn page(&mut self, ui: &mut Ui, name: &str, info: &ConnectionsInfo<'_>) -> Option<ConnectionsAction> {
        let mut action = None;
        let config = info.configs.get(name);
        let kind = config.and_then(|c| c.get("type")).and_then(Value::as_str).unwrap_or_default();
        let provider = info.providers.iter().find(|p| p.name == kind);
        Text::new(name.to_string()).role(TypeRole::Title).show(ui);
        ui.add_space(2.0);
        help(ui, &service_label(kind, config.and_then(|c| c.get("provider")).and_then(Value::as_str), provider));
        ui.add_space(8.0);
        if self.confirm.as_deref() == Some(name) {
            Text::new(tr("Delete this connection? Its settings and saved passwords go; files on it are not touched.")).tone(Tone::Warn).show(ui);
            Row::new().show(ui, |ui, _| {
                if Button::new(tr("Delete")).show(ui).clicked() {
                    self.confirm = None;
                    action = Some(ConnectionsAction::Delete(name.to_string()));
                }
                if Button::new(tr("Cancel")).show(ui).clicked() {
                    self.confirm = None;
                }
            });
        } else {
            Row::new().show(ui, |ui, _| {
                if Button::new(tr("Open")).show(ui).clicked() {
                    action = Some(ConnectionsAction::Open(name.to_string()));
                }
                if Button::new(tr("Edit…")).show(ui).clicked() {
                    action = Some(ConnectionsAction::Edit(name.to_string()));
                }
                if Button::new(tr("Delete…")).show(ui).clicked() {
                    self.confirm = Some(name.to_string());
                }
            });
        }
        ui.add_space(8.0);
        Divider::horizontal().show(ui);
        ui.add_space(12.0);
        let Some(config) = config else {
            help(ui, "Reading the settings from rclone…");
            return action;
        };
        section(ui, "Settings");
        let settings = settings(config, provider);
        if settings.is_empty() {
            row(ui, "", |ui| line(ui, |ui| help(ui, "None beyond the service.")));
        }
        for (key, text) in settings {
            row(ui, &key, |ui| {
                line(ui, |ui| Text::new(text).role(TypeRole::Mono).elide(gui::ui::display::Elide::Middle).show(ui));
            });
        }
        // The secrets Cyberdog keeps out of rclone.conf.
        if let Some(spec) = info.specs.get(name).filter(|s| !s.keys.is_empty()) {
            ui.add_space(4.0);
            section(ui, "Secrets");
            let shown = self.revealed.as_ref().filter(|(n, _)| n == name).map(|(_, v)| v.clone());
            for k in &spec.keys {
                let value = shown.as_ref().and_then(|v| v.get(&k.key)).cloned().unwrap_or_else(|| HIDDEN.to_string());
                row(ui, &k.key, |ui| long_value(ui, &value));
            }
            row(ui, "", |ui| {
                help(ui, if spec.keyring { "Stored in the system keyring." } else { "Asked for once per session." });
                if spec.keyring {
                    let label = if shown.is_some() { "Hide Secrets" } else { "Show Secrets" };
                    if Button::new(tr(label)).show(ui).clicked() {
                        self.revealed = match shown {
                            Some(_) => None,
                            None => Some((
                                name.to_string(),
                                spec.keys.iter().filter_map(|k| crate::secrets::load(name, &k.key).map(|v| (k.key.clone(), v))).collect(),
                            )),
                        };
                    }
                }
            });
        }
        action
    }
}

/// A value in monospace that may be longer than its column, such as an API key: text breaks only at spaces, and a key
/// has none, so it is cut into lines that fit here. The first line sits level with the label, as a short value does;
/// the rest run under it.
fn long_value(ui: &mut Ui, value: &str) {
    let lines = split_to_width(value, chars_per_line(ui));
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut lines = lines.into_iter();
    let first = lines.next().unwrap_or_default();
    line(ui, |ui| Text::new(first).role(TypeRole::Mono).show(ui));
    for rest in lines {
        Text::new(rest).role(TypeRole::Mono).show(ui);
    }
}

/// How many monospace characters fit across `ui`, a little under, as the monospace font's own size is the theme's.
fn chars_per_line(ui: &Ui) -> usize {
    let size = ui.text_style_height(&egui::TextStyle::Body);
    let width = ui.fonts_mut(|f| f.glyph_width(&egui::FontId::monospace(size), '0')).max(1.0);
    ((ui.available_width() * 0.9 / width) as usize).max(8)
}

/// `value` in lines of at most `per_line` characters.
fn split_to_width(value: &str, per_line: usize) -> Vec<String> {
    let chars: Vec<char> = value.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars.chunks(per_line.max(1)).map(|c| c.iter().collect()).collect()
}

/// The right side when no connection is shown: why, and what to do.
fn empty_page(ui: &mut Ui, info: &ConnectionsInfo<'_>) {
    let (title, text) = if !info.rclone {
        ("Connections", "Connections need rclone, which is not running.")
    } else {
        ("No connections yet", "New Connection… makes one: a server, a cloud drive or object storage.")
    };
    Text::new(tr(title)).role(TypeRole::Title).show(ui);
    ui.add_space(2.0);
    help(ui, text);
}

/// The logo a connection's row shows: an icon for its kind of service in a colour of its own (Cloudflare and AWS
/// orange for their S3). Real logos would replace this one function.
/// The icon of a connection's service: its logo (`assets/connections`), else a tinted icon of its sort.
pub fn logo(ctx: &egui::Context, kind: &str, s3_provider: Option<&str>) -> IconSpec<'static> {
    if let Some(logo) = crate::logos::of(ctx, kind, s3_provider) {
        return logo;
    }
    let tint = crate::icons::tint;
    let (icon, color) = match (kind, s3_provider.unwrap_or_default()) {
        ("s3", "Cloudflare") => ("cloud", tint(243, 128, 32)),
        ("s3", "AWS") => ("cloud", tint(255, 153, 0)),
        ("s3" | "b2" | "google cloud storage" | "azureblob" | "swift" | "oracleobjectstorage", _) => ("cloud", tint(70, 140, 220)),
        ("drive" | "onedrive" | "dropbox" | "box" | "pcloud" | "jottacloud" | "mega" | "filen" | "protondrive" | "google photos", _) => ("cloud", tint(60, 170, 110)),
        ("sftp" | "ftp" | "smb" | "webdav" | "http", _) => ("monitor", tint(150, 110, 220)),
        ("crypt", _) => ("lock", tint(225, 85, 85)),
        ("alias" | "local" | "union" | "combine", _) => ("folder", tint(232, 176, 58)),
        _ => ("globe", tint(120, 135, 150)),
    };
    IconSpec::svg(IconId::new(icon)).data_color(color)
}

/// A connection's service in a few words: an S3 one by its provider ("S3 · Cloudflare"), another by rclone's
/// description when that is short (S3's lists every provider), else by the back end's name.
pub fn service_label(kind: &str, s3_provider: Option<&str>, provider: Option<&Provider>) -> String {
    match (kind, s3_provider) {
        ("s3", Some(p)) if !p.is_empty() => format!("S3 · {p}"),
        _ => match provider.map(|p| p.description.as_str()).filter(|d| !d.is_empty() && d.chars().count() <= 48) {
            Some(d) => format!("{d} ({kind})"),
            None => kind.to_string(),
        },
    }
}

/// A connection's settings in rclone.conf as the dialog lists them, by option: its secrets hidden. `type` is shown
/// as the service instead.
pub fn settings(config: &Map<String, Value>, provider: Option<&Provider>) -> Vec<(String, String)> {
    let secret = |k: &str| {
        provider.is_some_and(|p| p.options.iter().any(|o| o.name == k && crate::secrets::is_secret(o))) || k.contains("pass") || k.contains("secret") || k.contains("token")
    };
    config
        .iter()
        .filter(|(k, _)| k.as_str() != "type")
        .map(|(k, v)| {
            let text = match v {
                Value::String(s) if secret(k) && !s.is_empty() => format!("{HIDDEN} (rclone.conf)"),
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            (k.clone(), text)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long key is cut into whole lines of the width, the last one holding what is left; characters stay whole.
    #[test]
    fn splits_long_values_into_lines() {
        assert_eq!(split_to_width("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(split_to_width("short", 40), ["short"]);
        assert_eq!(split_to_width("", 40), [""]);
        assert_eq!(split_to_width("ééééé", 2), ["éé", "éé", "é"]);
    }

    #[test]
    fn service_labels_are_short() {
        let long: Provider = serde_json::from_value(serde_json::json!({ "Name": "s3", "Description": "Amazon S3 Compliant Storage Providers including AWS, Alibaba, ArvanCloud, Ceph, ChinaMobile, Cloudflare, DigitalOcean" })).unwrap();
        let sftp: Provider = serde_json::from_value(serde_json::json!({ "Name": "sftp", "Description": "SSH/SFTP" })).unwrap();
        assert_eq!(service_label("s3", Some("Cloudflare"), Some(&long)), "S3 · Cloudflare");
        assert_eq!(service_label("s3", None, Some(&long)), "s3", "too long to show");
        assert_eq!(service_label("sftp", None, Some(&sftp)), "SSH/SFTP (sftp)");
        assert_eq!(service_label("alias", None, None), "alias");
    }

    /// Every logo is an icon of the bundled set, so none draws as nothing.
    #[test]
    fn logos_exist() {
        let kinds = [("s3", Some("Cloudflare")), ("s3", Some("AWS")), ("s3", None), ("drive", None), ("sftp", None), ("crypt", None), ("alias", None), ("zoho", None)];
        let ctx = egui::Context::default();
        for (kind, provider) in kinds {
            let spec = logo(&ctx, kind, provider);
            if crate::logos::of(&ctx, kind, provider).is_some() {
                continue;
            }
            let gui::ui::primitives::IconSource::Svg(id) = &spec.source else { panic!("{kind}: not an icon of the set") };
            assert!(gui::ui::primitives::has_icon(id), "{kind}: {id:?} is not in the bundled set");
        }
    }

    #[test]
    fn settings_hide_secrets() {
        let mut config = Map::new();
        config.insert("type".into(), Value::String("s3".into()));
        config.insert("provider".into(), Value::String("Cloudflare".into()));
        config.insert("secret_access_key".into(), Value::String("abc".into()));
        config.insert("pass".into(), Value::String("obscured".into()));
        config.insert("endpoint".into(), Value::String("https://x.r2.cloudflarestorage.com".into()));
        let shown = settings(&config, None);
        assert!(!shown.iter().any(|(k, _)| k == "type"), "the service is shown apart");
        let get = |k: &str| shown.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
        assert_eq!(get("provider").as_deref(), Some("Cloudflare"));
        assert_eq!(get("endpoint").as_deref(), Some("https://x.r2.cloudflarestorage.com"));
        assert_eq!(get("secret_access_key").as_deref(), Some("•••••••• (rclone.conf)"));
        assert_eq!(get("pass").as_deref(), Some("•••••••• (rclone.conf)"));
    }
}
