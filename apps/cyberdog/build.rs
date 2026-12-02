//! Embeds the app's icon and version details in the Windows executable, which Explorer, the taskbar and shortcuts
//! show. Other targets take their icons from elsewhere (the window, the Linux `.desktop` entry, a macOS bundle).
//!
//! Also shrinks the services' logos in `assets/connections` (some thousands of pixels a side) to [`LOGO`] pixels,
//! centred on a transparent square, and writes `logos.rs` listing them for `src/logos.rs` to embed.

use std::path::Path;

/// The side of an embedded logo: twice the largest size the app shows one at, for sharp high-DPI screens.
const LOGO: u32 = 64;

fn main() {
    logos();
    let icon = "../../assets/icon/cyberdog.ico";
    println!("cargo::rerun-if-changed={icon}");
    // The target, not the host: a cross build to Windows embeds too, given a resource compiler.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon).set("ProductName", "Cyberdog").set("FileDescription", "Cyberdog");
    if let Err(e) = res.compile() {
        // A build without the Windows SDK's resource compiler still works, without the icon.
        println!("cargo::warning=no icon in cyberdog.exe: {e}");
    }
}

/// Each `<name>.png` of `assets/connections` (not its subfolders) as a small square in `OUT_DIR/logos`, and
/// `OUT_DIR/logos.rs`: `LOGOS`, the names and their bytes, sorted by name.
fn logos() {
    let source = Path::new("../../assets/connections");
    println!("cargo::rerun-if-changed={}", source.display());
    let out = Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("logos");
    std::fs::create_dir_all(&out).expect("the logos folder");
    let mut names: Vec<String> = std::fs::read_dir(source)
        .map(|dir| {
            dir.flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| e.file_name().to_str()?.strip_suffix(".png").map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut table = String::from("/// The services' logos, by the name the app looks them up by, as PNG.\npub static LOGOS: &[(&str, &[u8])] = &[\n");
    for name in &names {
        let from = source.join(format!("{name}.png"));
        println!("cargo::rerun-if-changed={}", from.display());
        let picture = match image::open(&from) {
            Ok(p) => p,
            Err(e) => {
                println!("cargo::warning=logo {name}.png does not load: {e}");
                continue;
            }
        };
        // Transparent margins go first, so a logo drawn small in a large canvas fills its square as the others do.
        let rgba = picture.to_rgba8();
        let (w, h) = rgba.dimensions();
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for (x, y, p) in rgba.enumerate_pixels() {
            if p[3] > 8 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
        let picture = if x0 <= x1 && y0 <= y1 { picture.crop_imm(x0, y0, x1 - x0 + 1, y1 - y0 + 1) } else { picture };
        let small = picture.resize(LOGO, LOGO, image::imageops::FilterType::Lanczos3).to_rgba8();
        let mut square = image::RgbaImage::new(LOGO, LOGO);
        let (x, y) = ((LOGO - small.width()) / 2, (LOGO - small.height()) / 2);
        image::imageops::overlay(&mut square, &small, x.into(), y.into());
        let to = out.join(format!("{name}.png"));
        square.save(&to).expect("the small logo");
        table.push_str(&format!("    ({name:?}, include_bytes!({:?})),\n", to.display().to_string()));
    }
    table.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("logos.rs"), table).expect("logos.rs");
}
