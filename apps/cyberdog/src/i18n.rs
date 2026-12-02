//! The interface language: Cyberdog's catalogs, the language in use, and the lookups that show text in it.
//!
//! Each `i18n/<code>.tsv` holds one language's rows, as gui-i18n reads them (`context ⇥ English ⇥ translation`):
//! plain rows for fixed text, `@msg` rows for messages with `{placeholders}` (matched against the filled-in English,
//! so code keeps writing `format!`), `@msgplural` rows for counts, and `@id language.name` for the language's own
//! name in the picker. The same rows serve the toolkit's words (Cancel, Columns…), which fall back to plain rows of
//! their English text.

use gui::host::{AppInfo, Host};
use gui::i18n::{Embedded, I18n, Lang};
use gui::ui::fonts::{I18nScripts, SystemCandidates, UiFonts};
use std::sync::{Arc, LazyLock, RwLock};

/// Each language's rows: Cyberdog's own, then rclone's option labels and help (`i18n/rclone/`, made from rclone's
/// option list by `tools/rclone_catalogs.py`).
static CATALOGS: &Embedded = &[
    ("bn", "", concat!(include_str!("../i18n/bn.tsv"), include_str!("../i18n/rclone/bn.tsv"))),
    ("cs", "", concat!(include_str!("../i18n/cs.tsv"), include_str!("../i18n/rclone/cs.tsv"))),
    ("de", "", concat!(include_str!("../i18n/de.tsv"), include_str!("../i18n/rclone/de.tsv"))),
    ("es", "", concat!(include_str!("../i18n/es.tsv"), include_str!("../i18n/rclone/es.tsv"))),
    ("fr", "", concat!(include_str!("../i18n/fr.tsv"), include_str!("../i18n/rclone/fr.tsv"))),
    ("hi", "", concat!(include_str!("../i18n/hi.tsv"), include_str!("../i18n/rclone/hi.tsv"))),
    ("id", "", concat!(include_str!("../i18n/id.tsv"), include_str!("../i18n/rclone/id.tsv"))),
    ("it", "", concat!(include_str!("../i18n/it.tsv"), include_str!("../i18n/rclone/it.tsv"))),
    ("ja", "", concat!(include_str!("../i18n/ja.tsv"), include_str!("../i18n/rclone/ja.tsv"))),
    ("ko", "", concat!(include_str!("../i18n/ko.tsv"), include_str!("../i18n/rclone/ko.tsv"))),
    ("nl", "", concat!(include_str!("../i18n/nl.tsv"), include_str!("../i18n/rclone/nl.tsv"))),
    ("pl", "", concat!(include_str!("../i18n/pl.tsv"), include_str!("../i18n/rclone/pl.tsv"))),
    ("pt-br", "", concat!(include_str!("../i18n/pt-br.tsv"), include_str!("../i18n/rclone/pt-br.tsv"))),
    ("ru", "", concat!(include_str!("../i18n/ru.tsv"), include_str!("../i18n/rclone/ru.tsv"))),
    ("sk", "", concat!(include_str!("../i18n/sk.tsv"), include_str!("../i18n/rclone/sk.tsv"))),
    ("th", "", concat!(include_str!("../i18n/th.tsv"), include_str!("../i18n/rclone/th.tsv"))),
    ("tr", "", concat!(include_str!("../i18n/tr.tsv"), include_str!("../i18n/rclone/tr.tsv"))),
    ("uk", "", concat!(include_str!("../i18n/uk.tsv"), include_str!("../i18n/rclone/uk.tsv"))),
    ("vi", "", concat!(include_str!("../i18n/vi.tsv"), include_str!("../i18n/rclone/vi.tsv"))),
    ("zh-hans", "", concat!(include_str!("../i18n/zh-hans.tsv"), include_str!("../i18n/rclone/zh-hans.tsv"))),
    ("zh-hant", "", concat!(include_str!("../i18n/zh-hant.tsv"), include_str!("../i18n/rclone/zh-hant.tsv"))),
];

/// The languages Preferences offers besides English.
const OFFERED: [&str; 21] = ["bn", "cs", "de", "es", "fr", "hi", "id", "it", "ja", "ko", "nl", "pl", "pt-br", "ru", "sk", "th", "tr", "uk", "vi", "zh-hans", "zh-hant"];

static I18N: LazyLock<Arc<I18n>> = LazyLock::new(|| {
    let (i18n, problems) = I18n::new(CATALOGS, &OFFERED);
    for p in problems {
        log::warn!("translations: {p}");
    }
    Arc::new(i18n)
});

static LANG: RwLock<Lang> = RwLock::new(Lang::EN);

fn lang() -> Lang {
    *LANG.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The language for a saved choice: a language code, or `None` for the system's language (English when the system
/// asks for one Cyberdog does not have).
fn resolve(code: Option<&str>) -> Lang {
    code.and_then(|c| I18N.from_code(c)).unwrap_or_else(|| I18N.system_lang())
}

/// Shows the interface in `code` (`None`: the system's language), Cyberdog's text and the toolkit's alike.
pub fn set(ctx: &egui::Context, info: AppInfo, code: Option<&str>) {
    let lang = resolve(code);
    *LANG.write().unwrap_or_else(std::sync::PoisonError::into_inner) = lang;
    Host::builder(info).i18n(Arc::clone(&I18N)).lang(lang).install(ctx);
    // The fonts again, for the language: faces for its script come from the installed fonts as text needs them,
    // and Han characters take the language's forms (Japanese, Simplified or Traditional Chinese).
    let code = I18N.code(lang);
    let os = std::env::var("LANG").ok();
    let mut fonts = UiFonts::new(&I18nScripts).ui_language(code).on_demand(Arc::new(SystemCandidates));
    if let Some(os) = os.as_deref() {
        fonts = fonts.os_locale(os);
    }
    fonts.install(ctx);
    ctx.request_repaint();
}

/// The languages to choose from, as (code, name in itself), English first.
pub fn languages() -> Vec<(String, String)> {
    I18N.languages().into_iter().map(|l| (I18N.code(l).to_string(), I18N.name(l).to_string())).collect()
}

/// The name, in itself, of the language the system asks for, for the Automatic choice.
pub fn system_name() -> String {
    I18N.name(I18N.system_lang()).to_string()
}

/// `text` in the interface language: its plain row, else a matching `@msg` or `@msgplural` row (the values in its
/// placeholders translated in turn), else `text` itself.
pub fn tr(text: &str) -> String {
    let lang = lang();
    let plain = I18N.t(lang, text);
    if plain != text { plain.to_string() } else { I18N.message(lang, text) }
}

/// `text` from its plain row only, else `text` itself: for text that is not Cyberdog's own, such as rclone's option
/// labels and help, which must never be read as a message with placeholders.
pub fn tr_plain(text: &str) -> String {
    I18N.t(lang(), text).to_string()
}

/// `text` translated, as a string that lives as long as the app: each translation is kept once (so bounded by the
/// catalogs), for code that wants `&'static str`, as the text editor does.
pub fn tr_static(text: &str) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static KEPT: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let translated = tr(text);
    let mut kept = KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = kept.get(&translated) {
        return s;
    }
    let s: &'static str = Box::leak(translated.clone().into_boxed_str());
    kept.insert(translated, s);
    s
}

/// `{n} one` or `{n} other` in English as the count wants, for `tr` to match against a `@msgplural` row.
pub fn count(n: u64, one: &str, other: &str) -> String {
    (if n == 1 { one } else { other }).replace("{n}", &n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_reads_without_problems() {
        let (i18n, problems) = I18n::new(CATALOGS, &OFFERED);
        assert!(problems.is_empty(), "{problems:#?}");
        let rows = i18n.check_all();
        assert!(rows.is_empty(), "{rows:#?}");
        assert_eq!(i18n.languages().len(), OFFERED.len() + 1);
    }

    /// Every language translates every row English has: the English rows are the German catalog's sources.
    #[test]
    fn every_catalog_has_every_row() {
        let rows = |text: &str| -> Vec<(String, String)> {
            text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(|l| {
                let mut c = l.split('\t');
                Some((c.next()?.to_string(), c.next()?.to_string()))
            }).collect()
        };
        let reference = rows(CATALOGS.iter().find(|c| c.0 == "de").map_or("", |c| c.2));
        for (code, _, text) in CATALOGS {
            let have = rows(text);
            let missing: Vec<_> = reference.iter().filter(|r| !have.contains(r)).collect();
            let extra: Vec<_> = have.iter().filter(|r| !reference.contains(r)).collect();
            assert!(missing.is_empty() && extra.is_empty(), "{code}: missing {missing:#?}, extra {extra:#?}");
        }
    }

    #[test]
    fn messages_and_counts_translate() {
        let (i18n, _) = I18n::new(CATALOGS, &OFFERED);
        let de = i18n.from_code("de").unwrap();
        assert_eq!(i18n.t(de, "Cancel"), "Abbrechen");
        assert_eq!(i18n.message(de, &count(1, "{n} folder", "{n} folders")), "1 Ordner");
        let cs = i18n.from_code("cs").unwrap();
        assert_eq!(i18n.message(cs, &count(3, "{n} file", "{n} files")), "3 soubory");
        assert_eq!(i18n.message(cs, &count(5, "{n} file", "{n} files")), "5 souborů");
    }

    #[test]
    fn nested_values_translate_and_quoted_names_stay() {
        let (i18n, _) = I18n::new(CATALOGS, &OFFERED);
        let de = i18n.from_code("de").unwrap();
        // A value that is itself a message is translated in turn.
        assert_eq!(i18n.message(de, "Local (Home)"), "Lokal (Persönlich)");
        let summary = format!("{}, {} · 3.3 KB", count(10, "{n} folder", "{n} folders"), count(1, "{n} file", "{n} files"));
        assert_eq!(i18n.message(de, &summary), "10 Ordner, 1 Datei · 3.3 KB");
        // A name between quotes is shown as it is, even one that reads like a message.
        assert_eq!(i18n.message(de, "Copied “Delete”"), "„Delete“ kopiert");
        let ru = i18n.from_code("ru").unwrap();
        assert_eq!(i18n.message(ru, &count(22, "{n} file", "{n} files")), "22 файла");
        assert_eq!(i18n.message(ru, &count(11, "{n} file", "{n} files")), "11 файлов");
        let ja = i18n.from_code("ja").unwrap();
        assert_eq!(i18n.message(ja, &count(4, "{n} file", "{n} files")), "4 個のファイル");
    }

    /// rclone's option labels and help come from `i18n/rclone/`; text rclone adds later stays in English.
    #[test]
    fn rclone_options_translate() {
        let (i18n, _) = I18n::new(CATALOGS, &OFFERED);
        let de = i18n.from_code("de").unwrap();
        assert_eq!(i18n.t(de, "Chunk size"), "Blockgröße");
        assert_eq!(i18n.t(de, "Upload and download chunk size."), "Blockgröße für Uploads und Downloads.");
        let ja = i18n.from_code("ja").unwrap();
        assert_eq!(i18n.t(ja, "Disable using EPSV even if server advertises support."), "サーバーが対応していても EPSV を使いません。");
        assert_eq!(i18n.t(de, "An option rclone adds next year."), "An option rclone adds next year.");
    }

    /// The text of the file commands, Properties and the transfer records, as the code fills it in.
    #[test]
    fn file_tools_translate() {
        let (i18n, _) = I18n::new(CATALOGS, &OFFERED);
        let de = i18n.from_code("de").unwrap();
        assert_eq!(i18n.message(de, "Copy · /home/me → gdrive:backup"), "Kopieren · /home/me → gdrive:backup");
        assert_eq!(i18n.message(de, "14:02 · took 1m 05s"), "14:02 · Dauer 1m 05s");
        assert_eq!(i18n.message(de, "1.5 MB (1,572,864 bytes)"), "1.5 MB (1,572,864 Bytes)");
        let total = format!("2.0 GB (2,147,483,648 bytes) in {}", count(12, "{n} file", "{n} files"));
        assert_eq!(i18n.message(de, &total), "2.0 GB (2,147,483,648 Bytes) in 12 Dateien");
        assert_eq!(i18n.message(de, "Downloading “report.pdf” to open it…"), "„report.pdf“ wird zum Öffnen heruntergeladen…");
        assert_eq!(i18n.message(de, "Folder Properties…"), "Ordnereigenschaften…");
        assert_eq!(i18n.message(de, "8 bits per channel"), "8 Bit pro Kanal");
        assert_eq!(i18n.message(de, "Cannot preview this file: This file is larger than 256 MB."), "Vorschau nicht möglich: Diese Datei ist größer als 256 MB.");
    }
}
