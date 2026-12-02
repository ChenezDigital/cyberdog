//! Encodings and line endings a text file can be read and saved as.
//!
//! The list is the encodings in `encoding_rs`, grouped by the country or region that uses them.
//! UTF-8 and UTF-16 also have a byte-order mark. The text in memory is always Unicode with `\n`
//! line breaks; this module converts at the edges.

use encoding_rs::Encoding;
use super::tl;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Charset {
    /// An `encoding_rs` label. Empty means the bytes were not a known encoding.
    pub name: &'static str,
    pub bom: bool,
}

impl Charset {
    pub const UNKNOWN: Self = Self { name: "", bom: false };
    pub const UTF8: Self = Self { name: "UTF-8", bom: false };

    pub fn label(self) -> String {
        if self.name.is_empty() {
            return tl!("Unknown").to_owned();
        }
        CHOICES.iter().find(|c| c.name == self.name && c.bom == self.bom).map_or_else(|| self.name.to_owned(), |c| c.label())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endings {
    Lf,
    Crlf,
    Cr,
}

impl Endings {
    pub const ALL: [Self; 3] = [Self::Lf, Self::Crlf, Self::Cr];

    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::Crlf => "CRLF",
            Self::Cr => "CR",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Lf => "Unix, Linux and macOS",
            Self::Crlf => "Windows",
            Self::Cr => "Classic Mac",
        }
    }

    pub fn apply(self, text: &str) -> String {
        match self {
            Self::Lf => text.to_owned(),
            Self::Crlf => text.replace('\n', "\r\n"),
            Self::Cr => text.replace('\n', "\r"),
        }
    }
}

struct Choice {
    group: &'static str,
    label: &'static str,
    name: &'static str,
    bom: bool,
}

impl Choice {
    fn label(&self) -> String {
        if self.bom { format!("{} {}", tl!(self.label), tl!("with BOM")) } else { tl!(self.label).to_owned() }
    }
}

const CHOICES: &[Choice] = &[
    Choice { group: "Unicode", label: "UTF-8", name: "UTF-8", bom: false },
    Choice { group: "Unicode", label: "UTF-8", name: "UTF-8", bom: true },
    Choice { group: "Unicode", label: "UTF-16 LE", name: "UTF-16LE", bom: false },
    Choice { group: "Unicode", label: "UTF-16 LE", name: "UTF-16LE", bom: true },
    Choice { group: "Unicode", label: "UTF-16 BE", name: "UTF-16BE", bom: false },
    Choice { group: "Unicode", label: "UTF-16 BE", name: "UTF-16BE", bom: true },
    Choice { group: "Western Europe", label: "Windows-1252", name: "windows-1252", bom: false },
    Choice { group: "Western Europe", label: "ISO-8859-15", name: "iso-8859-15", bom: false },
    Choice { group: "Western Europe", label: "Macintosh", name: "macintosh", bom: false },
    Choice { group: "Central Europe", label: "Windows-1250", name: "windows-1250", bom: false },
    Choice { group: "Central Europe", label: "ISO-8859-2", name: "iso-8859-2", bom: false },
    Choice { group: "Romania", label: "ISO-8859-16", name: "iso-8859-16", bom: false },
    Choice { group: "South-Eastern Europe", label: "ISO-8859-3", name: "iso-8859-3", bom: false },
    Choice { group: "Turkey", label: "Windows-1254", name: "windows-1254", bom: false },
    Choice { group: "Greece", label: "Windows-1253", name: "windows-1253", bom: false },
    Choice { group: "Greece", label: "ISO-8859-7", name: "iso-8859-7", bom: false },
    Choice { group: "Russia", label: "Windows-1251", name: "windows-1251", bom: false },
    Choice { group: "Russia", label: "KOI8-R", name: "koi8-r", bom: false },
    Choice { group: "Russia", label: "IBM866", name: "ibm866", bom: false },
    Choice { group: "Russia", label: "ISO-8859-5", name: "iso-8859-5", bom: false },
    Choice { group: "Ukraine", label: "KOI8-U", name: "koi8-u", bom: false },
    Choice { group: "Ukraine", label: "Windows-1251", name: "windows-1251", bom: false },
    Choice { group: "Baltic", label: "Windows-1257", name: "windows-1257", bom: false },
    Choice { group: "Baltic", label: "ISO-8859-13", name: "iso-8859-13", bom: false },
    Choice { group: "Baltic", label: "ISO-8859-4", name: "iso-8859-4", bom: false },
    Choice { group: "Nordic", label: "ISO-8859-10", name: "iso-8859-10", bom: false },
    Choice { group: "Celtic", label: "ISO-8859-14", name: "iso-8859-14", bom: false },
    Choice { group: "Arabic", label: "Windows-1256", name: "windows-1256", bom: false },
    Choice { group: "Arabic", label: "ISO-8859-6", name: "iso-8859-6", bom: false },
    Choice { group: "Hebrew", label: "Windows-1255", name: "windows-1255", bom: false },
    Choice { group: "Hebrew", label: "ISO-8859-8", name: "iso-8859-8", bom: false },
    Choice { group: "Thailand", label: "Windows-874", name: "windows-874", bom: false },
    Choice { group: "Vietnam", label: "Windows-1258", name: "windows-1258", bom: false },
    Choice { group: "China", label: "GBK", name: "gbk", bom: false },
    Choice { group: "China", label: "GB18030", name: "gb18030", bom: false },
    Choice { group: "Taiwan and Hong Kong", label: "Big5", name: "big5", bom: false },
    Choice { group: "Japan", label: "Shift_JIS", name: "shift_jis", bom: false },
    Choice { group: "Japan", label: "EUC-JP", name: "euc-jp", bom: false },
    Choice { group: "Japan", label: "ISO-2022-JP", name: "iso-2022-jp", bom: false },
    Choice { group: "Korea", label: "EUC-KR", name: "euc-kr", bom: false },
];

/// What `bytes` are: a recognised encoding, its line endings, and the text with `\n` breaks.
pub fn open_bytes(bytes: &[u8]) -> (Charset, Endings, String) {
    if let Some(charset) = bom_charset(bytes) {
        let body = strip_bom(bytes, charset.name);
        let (endings, text) = normalize(&decode(charset, body));
        return (charset, endings, text);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        let (endings, text) = normalize(text);
        return (Charset::UTF8, endings, text);
    }
    let (endings, text) = normalize(&String::from_utf8_lossy(bytes));
    (Charset::UNKNOWN, endings, text)
}

/// Read `bytes` as `charset`. A byte-order mark for that encoding is not part of the text.
pub fn reinterpret(bytes: &[u8], charset: Charset) -> (Endings, String) {
    normalize(&decode(charset, strip_bom(bytes, charset.name)))
}

pub fn encode(charset: Charset, endings: Endings, text: &str) -> Vec<u8> {
    let body = endings.apply(text);
    // `encoding_rs` decodes UTF-16, but its encoder writes UTF-8 for those labels.
    let encoded = if charset.name == "UTF-16LE" || charset.name == "UTF-16BE" {
        let mut bytes = Vec::with_capacity(body.len() * 2);
        for unit in body.encode_utf16() {
            let part = if charset.name == "UTF-16LE" { unit.to_le_bytes() } else { unit.to_be_bytes() };
            bytes.extend_from_slice(&part);
        }
        bytes
    } else {
        lookup(charset.name).encode(&body).0.into_owned()
    };
    let mut out = Vec::with_capacity(encoded.len() + 3);
    if charset.bom {
        out.extend_from_slice(bom_bytes(charset.name));
    }
    out.extend_from_slice(&encoded);
    out
}

/// The encoding menu. `Some` when a row was chosen.
pub fn encoding_menu(ui: &mut egui::Ui, current: Charset) -> Option<Charset> {
    let mut picked = None;
    let mut start = 0;
    while start < CHOICES.len() {
        let group = CHOICES[start].group;
        let end = CHOICES[start..].iter().position(|c| c.group != group).map_or(CHOICES.len(), |n| start + n);
        ui.menu_button(tl!(group), |ui| {
            for choice in &CHOICES[start..end] {
                let on = choice.name == current.name && choice.bom == current.bom;
                if ui.selectable_label(on, choice.label()).clicked() {
                    picked = Some(Charset { name: choice.name, bom: choice.bom });
                }
            }
        });
        start = end;
    }
    picked
}

pub fn endings_menu(ui: &mut egui::Ui, current: Endings) -> Option<Endings> {
    let mut picked = None;
    for endings in Endings::ALL {
        let label = format!("{}  {}", tl!(endings.label()), tl!(endings.detail()));
        if ui.selectable_label(endings == current, label).clicked() {
            picked = Some(endings);
        }
    }
    picked
}

fn lookup(name: &str) -> &'static Encoding {
    Encoding::for_label(name.as_bytes()).unwrap_or(encoding_rs::UTF_8)
}

fn decode(charset: Charset, bytes: &[u8]) -> String {
    let (text, _, _) = lookup(charset.name).decode(bytes);
    text.into_owned()
}

fn normalize(text: &str) -> (Endings, String) {
    if text.contains("\r\n") {
        (Endings::Crlf, text.replace("\r\n", "\n"))
    } else if text.contains('\r') {
        (Endings::Cr, text.replace('\r', "\n"))
    } else {
        (Endings::Lf, text.to_owned())
    }
}

fn bom_charset(bytes: &[u8]) -> Option<Charset> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some(Charset { name: "UTF-8", bom: true })
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        Some(Charset { name: "UTF-16LE", bom: true })
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        Some(Charset { name: "UTF-16BE", bom: true })
    } else {
        None
    }
}

fn bom_bytes(name: &str) -> &'static [u8] {
    match name {
        "UTF-8" => &[0xEF, 0xBB, 0xBF],
        "UTF-16LE" => &[0xFF, 0xFE],
        "UTF-16BE" => &[0xFE, 0xFF],
        _ => &[],
    }
}

fn strip_bom<'a>(bytes: &'a [u8], name: &str) -> &'a [u8] {
    let bom = bom_bytes(name);
    if !bom.is_empty() && bytes.starts_with(bom) { &bytes[bom.len()..] } else { bytes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_encoding_is_real() {
        for choice in CHOICES {
            assert!(Encoding::for_label(choice.name.as_bytes()).is_some(), "{}", choice.name);
        }
    }

    #[test]
    fn a_byte_order_mark_selects_utf_16() {
        let (charset, endings, text) = open_bytes(&[0xFF, 0xFE, b'A', 0x00, b'\n', 0x00]);
        assert!(charset.bom && charset.name == "UTF-16LE");
        assert_eq!(endings, Endings::Lf);
        assert_eq!(text, "A\n");
        assert_eq!(encode(charset, endings, &text), [0xFF, 0xFE, b'A', 0x00, b'\n', 0x00]);
    }

    #[test]
    fn windows_1252_round_trips_the_euro() {
        let bytes = [b'a', 0x80, b'b'];
        let (charset, _, _) = open_bytes(&bytes);
        assert_eq!(charset, Charset::UNKNOWN);
        let (endings, text) = reinterpret(&bytes, Charset { name: "windows-1252", bom: false });
        assert_eq!(text, "a€b");
        assert_eq!(encode(Charset { name: "windows-1252", bom: false }, endings, &text), bytes);
    }
}
