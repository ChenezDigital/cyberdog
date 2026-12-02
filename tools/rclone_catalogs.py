#!/usr/bin/env python3
"""Keeps the catalogs of rclone's option text, `apps/cyberdog/i18n/rclone/<code>.tsv`, in step with rclone.

The New Connection dialog shows each rclone option it has no curated field for by its name (underscores as spaces,
first letter capital, as `pretty` in dialogs.rs makes it) and the first line of its help. These are rclone's words,
so they live in catalogs of their own, embedded after each language's main catalog; a string no catalog has shows in
English.

  python tools/rclone_catalogs.py strings OUT.tsv
      Writes `id<TAB>English` for every label and help line of the installed rclone (`rclone config providers`) that
      the main catalogs do not already have: what each rclone catalog should hold.
  python tools/rclone_catalogs.py missing CODE
      Lists the strings that CODE's rclone catalog lacks (after an rclone upgrade), as `id<TAB>English`.
  python tools/rclone_catalogs.py write CODE STRINGS.tsv TRANSLATIONS.tsv
      Adds the `id<TAB>translation` rows of TRANSLATIONS (ids from STRINGS) to CODE's rclone catalog, replacing a
      row of the same English text, after checking each against the catalog rules (placeholders, a trailing …,
      no empty text, no control characters, only the \\n \\t \\\\ escapes).

`--providers FILE` reads rclone's option list from FILE instead of running rclone.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

I18N = Path(__file__).resolve().parent.parent / "apps" / "cyberdog" / "i18n"
HEADER = (
    "# rclone's option labels and help in {name}, for the New Connection dialog. Embedded after {code}.tsv;\n"
    "# rows are `<TAB>English<TAB>translation`. Made with tools/rclone_catalogs.py; written by a tool, review welcome.\n"
)


def pretty(name: str) -> str:
    s = name.replace("_", " ")
    return s[:1].upper() + s[1:]


def escape(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n")


def unescape(text: str) -> str:
    out, it = [], iter(text)
    for c in it:
        if c != "\\":
            out.append(c)
            continue
        n = next(it, "")
        if n not in "nt\\" or not n:
            raise ValueError(f"unknown escape \\{n}")
        out.append({"n": "\n", "t": "\t", "\\": "\\"}[n])
    return "".join(out)


def rows(path: Path) -> dict[str, str]:
    """The plain and @msg rows of a catalog: English (unescaped) to its row's translation (as written)."""
    found = {}
    if not path.exists():
        return found
    for line in path.read_bytes().decode("utf-8").split("\n"):
        line = line.rstrip("\r")
        cols = line.split("\t")
        if line.startswith("#") or len(cols) != 3:
            continue
        found.setdefault(unescape(cols[1]), cols[2])
    return found


def providers(args) -> list:
    if args.providers:
        return json.loads(Path(args.providers).read_text(encoding="utf-8"))
    out = subprocess.run(["rclone", "config", "providers"], capture_output=True, check=True)
    return json.loads(out.stdout.decode("utf-8"))


def strings(args) -> list[str]:
    """Every label, then every help line, that Cyberdog's main catalogs (the German one stands for all) lack."""
    have = set(rows(I18N / "de.tsv"))
    labels, helps = [], []
    for p in providers(args):
        for o in p["Options"]:
            label = pretty(o["Name"])
            if label not in have and label not in labels:
                labels.append(label)
            first = (o.get("Help") or "").split("\n")[0].removesuffix("\r")
            if first and first not in have and first not in helps and first not in labels:
                helps.append(first)
    return labels + helps


def read_ids(path: str) -> dict[str, str]:
    ids = {}
    for line in Path(path).read_bytes().decode("utf-8").split("\n"):
        line = line.rstrip("\r")
        if not line or line.startswith("#"):
            continue
        key, _, text = line.partition("\t")
        ids[key] = text
    return ids


def placeholders(text: str) -> list[str]:
    return sorted(re.findall(r"\{([^{}]*)\}", text))


def check(english: str, translation: str) -> str | None:
    if not translation.strip():
        return "empty translation"
    if any(c != "\t" and (ord(c) < 32 or c == "\ufeff") for c in translation):
        return "invisible character"
    if placeholders(english) != placeholders(translation):
        return "placeholders differ"
    if english.endswith("…") != translation.endswith("…"):
        return "trailing … differs"
    return None


def language_name(code: str) -> str:
    for line in (I18N / f"{code}.tsv").read_bytes().decode("utf-8").split("\n"):
        cols = line.rstrip("\r").split("\t")
        if len(cols) == 3 and cols[0] == "@id" and cols[1] == "language.name":
            return cols[2]
    return code


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--providers", help="rclone's option list as JSON, instead of running `rclone config providers`")
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("strings")
    s.add_argument("out")
    m = sub.add_parser("missing")
    m.add_argument("code")
    w = sub.add_parser("write")
    w.add_argument("code")
    w.add_argument("strings")
    w.add_argument("translations")
    args = ap.parse_args()

    if args.cmd == "strings":
        found = strings(args)
        with open(args.out, "w", encoding="utf-8", newline="\n") as out:
            for i, text in enumerate(found, 1):
                out.write(f"{i}\t{escape(text)}\n")
        print(f"{len(found)} strings")
        return 0

    if args.cmd == "missing":
        have = rows(I18N / "rclone" / f"{args.code}.tsv")
        for i, text in enumerate(strings(args), 1):
            if text not in have:
                print(f"{i}\t{escape(text)}")
        return 0

    english = {k: unescape(v) for k, v in read_ids(args.strings).items()}
    given = read_ids(args.translations)
    path = I18N / "rclone" / f"{args.code}.tsv"
    have = rows(path)
    problems = []
    for key, translation in given.items():
        if key not in english:
            problems.append(f"{key}: no such string")
            continue
        try:
            text = unescape(translation)
        except ValueError as e:
            problems.append(f"{key}: {e}")
            continue
        why = check(english[key], text)
        if why:
            problems.append(f"{key}: {why}: {translation!r}")
            continue
        have[english[key]] = escape(text)
    lacking = [k for k in english if english[k] not in have]
    path.parent.mkdir(exist_ok=True)
    order = {text: i for i, text in enumerate(english.values())}
    body = "".join(
        f"\t{escape(src)}\t{have[src]}\n" for src in sorted(have, key=lambda t: (order.get(t, len(order)), t))
    )
    path.write_bytes((HEADER.format(name=language_name(args.code), code=args.code) + body).encode("utf-8"))
    for p in problems:
        print(p, file=sys.stderr)
    print(f"{args.code}: {len(have)} rows, {len(problems)} problems, {len(lacking)} still untranslated")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
