#!/usr/bin/env python3
"""Makes the service logos in assets/connections one size: each is trimmed of its empty margins, centred on a
transparent square of --size pixels with --padding around it, and saved as PNG under its own name.

Quality:
  * Resampling is Lanczos in linear light on premultiplied alpha: no dark fringes around transparent edges and no
    colours darkened by averaging gamma-encoded values.
  * A picture with an embedded colour profile is converted to sRGB first.
  * Every file is made from its original, kept in --originals (by default `assets/connections/originals`, a
    subfolder the build ignores): running the script again, at another size or padding, never resamples a resampled
    picture. A file already made by the script is left alone unless --force.

Pictures smaller than the logo's room are scaled up (still Lanczos), and listed at the end: a larger source makes
them sharper.

Usage:
  python tools/normalize_logos.py                    # normalise assets/connections in place
  python tools/normalize_logos.py --check            # list what would change, write nothing
  python tools/normalize_logos.py --size 512 --force # remake every logo at another size, from the originals

Needs Pillow and numpy (pip install pillow numpy).
"""

from __future__ import annotations

import argparse
import io
import shutil
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageCms, PngImagePlugin

HERE = Path(__file__).resolve().parent
DEFAULT_FOLDER = HERE.parent / "assets" / "connections"
# Formats read; the result is always PNG.
SOURCES = {".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".ico", ".tif", ".tiff", ".avif"}
# The PNG text key that marks a file this script made, with the size and padding it was made at.
MARK = "cyberdog-logo"
# Alpha at or under this (of 255) counts as empty when trimming: anti-aliasing dust, not the logo.
EMPTY_ALPHA = 3
# How far (per channel, of 255) a pixel may differ from an opaque picture's corner colour and still be its background.
BACKGROUND_TOLERANCE = 10


def srgb_to_linear(c: np.ndarray) -> np.ndarray:
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def linear_to_srgb(c: np.ndarray) -> np.ndarray:
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * np.power(np.clip(c, 0.0, None), 1 / 2.4) - 0.055)


def load_rgba(path: Path) -> Image.Image:
    """The picture as sRGB RGBA, whatever its mode or profile."""
    im = Image.open(path)
    im.load()
    if getattr(im, "n_frames", 1) > 1:
        im.seek(0)
    icc = im.info.get("icc_profile")
    if im.mode in ("P", "LA", "L", "1", "PA") or (im.mode == "RGB" and "transparency" in im.info):
        im = im.convert("RGBA")
    elif im.mode == "CMYK":
        im = im.convert("RGB")
    if icc:
        try:
            src = ImageCms.ImageCmsProfile(io.BytesIO(icc))
            dst = ImageCms.createProfile("sRGB")
            mode = "RGBA" if im.mode == "RGBA" else "RGB"
            im = ImageCms.profileToProfile(im.convert(mode), src, dst, outputMode=mode)
        except (ImageCms.PyCMSError, OSError) as e:
            print(f"  note: {path.name}: colour profile ignored ({e})")
    return im.convert("RGBA")


def content_box(im: Image.Image) -> tuple[tuple[int, int, int, int], bool]:
    """The box around the logo, and whether the picture is opaque (its background drawn, not transparent).

    A picture with transparency is trimmed to its visible pixels. An opaque one is trimmed of a border of its
    corners' colour, when all four corners share it; otherwise it stays whole."""
    a = np.asarray(im)
    alpha = a[:, :, 3]
    if (alpha < 255).any():
        ys, xs = np.nonzero(alpha > EMPTY_ALPHA)
        if len(xs) == 0:
            return (0, 0, im.width, im.height), False
        return (int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1), False
    rgb = a[:, :, :3].astype(np.int16)
    corners = np.array([rgb[0, 0], rgb[0, -1], rgb[-1, 0], rgb[-1, -1]])
    if (np.abs(corners - corners[0]).max()) > BACKGROUND_TOLERANCE:
        return (0, 0, im.width, im.height), True
    differs = np.abs(rgb - corners[0]).max(axis=2) > BACKGROUND_TOLERANCE
    ys, xs = np.nonzero(differs)
    if len(xs) == 0:
        return (0, 0, im.width, im.height), True
    return (int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1), True


def resample(im: Image.Image, size: tuple[int, int]) -> Image.Image:
    """`im` at `size`: Lanczos in linear light on premultiplied alpha."""
    a = np.asarray(im).astype(np.float64) / 255.0
    alpha = a[:, :, 3]
    channels = [srgb_to_linear(a[:, :, i]) * alpha for i in range(3)] + [alpha]
    out = []
    for c in channels:
        f = Image.fromarray(c.astype(np.float32), mode="F")
        out.append(np.asarray(f.resize(size, Image.Resampling.LANCZOS, reducing_gap=None), dtype=np.float64))
    alpha = np.clip(out[3], 0.0, 1.0)
    safe = np.where(alpha > 1e-6, alpha, 1.0)
    rgb = [np.clip(linear_to_srgb(np.clip(out[i] / safe, 0.0, 1.0)), 0.0, 1.0) for i in range(3)]
    rgba = np.stack(rgb + [alpha], axis=2)
    rgba[alpha <= 1e-6] = 0.0
    return Image.fromarray(np.round(rgba * 255.0).astype(np.uint8), mode="RGBA")


def normalise(im: Image.Image, size: int, padding: float) -> tuple[Image.Image, float, bool]:
    """The logo of `im` centred on a `size` square: the result, the scale it took, and whether it was opaque."""
    box, opaque = content_box(im)
    logo = im.crop(box)
    room = size * (1.0 - 2.0 * padding)
    scale = min(room / logo.width, room / logo.height)
    w, h = max(1, round(logo.width * scale)), max(1, round(logo.height * scale))
    small = resample(logo, (w, h))
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    canvas.alpha_composite(small, ((size - w) // 2, (size - h) // 2))
    return canvas, scale, opaque


def mark_of(path: Path) -> str | None:
    try:
        with Image.open(path) as im:
            return im.info.get(MARK) if im.format == "PNG" else None
    except OSError:
        return None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("folder", nargs="?", type=Path, default=DEFAULT_FOLDER, help="the logos (default: assets/connections)")
    ap.add_argument("--size", type=int, default=256, help="the side of every logo, in pixels (default 256)")
    ap.add_argument("--padding", type=float, default=0.06, help="the empty margin on each side, as a fraction of --size (default 0.06)")
    ap.add_argument("--originals", type=Path, help="where originals are kept (default: <folder>/originals)")
    ap.add_argument("--force", action="store_true", help="remake logos the script already made, from their originals")
    ap.add_argument("--check", action="store_true", help="list what would change; write nothing")
    args = ap.parse_args()
    if not 0.0 <= args.padding < 0.5 or args.size < 16:
        ap.error("--padding must be in [0, 0.5) and --size at least 16")

    folder: Path = args.folder.resolve()
    originals: Path = (args.originals or folder / "originals").resolve()
    stamp = f"{args.size}/{args.padding}"
    files = sorted(p for p in folder.iterdir() if p.is_file() and p.suffix.lower() in SOURCES)
    skipped_svg = sorted(p.name for p in folder.iterdir() if p.suffix.lower() == ".svg")
    upscaled, opaque_ones, failed, done = [], [], [], 0

    for path in files:
        target = path.with_suffix(".png")
        # The original: kept from an earlier run, else the file itself.
        kept = next((o for o in sorted(originals.glob(path.stem + ".*")) if o.suffix.lower() in SOURCES), None) if originals.exists() else None
        made = mark_of(path)
        if made and not args.force:
            continue
        if made and kept is None:
            print(f"  skip {path.name}: made by this script, but its original is not in {originals}")
            continue
        source = kept or path
        try:
            im = load_rgba(source)
        except Exception as e:  # noqa: BLE001 - any unreadable file is reported, not fatal
            failed.append(f"{path.name}: {e}")
            continue
        result, scale, opaque = normalise(im, args.size, args.padding)
        note = f"{im.width}x{im.height} -> {args.size}x{args.size} (scale {scale:.2f})"
        if scale > 1.0:
            upscaled.append(f"{target.name} ({im.width}x{im.height}, scaled up {scale:.1f}x)")
        if opaque:
            opaque_ones.append(target.name)
        print(f"  {path.name}: {note}" + (" [opaque]" if opaque else ""))
        if args.check:
            continue
        if kept is None:
            originals.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, originals / path.name)
        info = PngImagePlugin.PngInfo()
        info.add_text(MARK, stamp)
        result.save(target, format="PNG", optimize=True, pnginfo=info)
        if path != target:
            path.unlink()
        done += 1

    print()
    print("Check only: nothing written." if args.check else f"Made {done} logo(s); originals in {originals}")
    if upscaled:
        print(f"\nScaled up, so softer than the rest ({len(upscaled)}); a larger source would be sharper:")
        print("  " + "\n  ".join(upscaled))
    if opaque_ones:
        print(f"\nOpaque, drawn on their own background ({len(opaque_ones)}); a transparent source would blend in better:")
        print("  " + ", ".join(opaque_ones))
    if skipped_svg:
        print("\nSVG files are not read; export them to PNG first: " + ", ".join(skipped_svg))
    if failed:
        print("\nCould not read:\n  " + "\n  ".join(failed))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
