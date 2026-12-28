#!/usr/bin/env python3
"""Writes THIRD_PARTY.txt: the licence of everything inside the Windows app.

Fails when a dependency has a licence that nobody has looked at, or no text.
With --check it only tells whether the file is up to date.
"""

import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD_PARTY.txt"
EXTRA = ROOT / "licences"
# For "A OR B" one allowed name is enough. For "A AND B" all must be here.
ALLOWED = {
    "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "ISC", "MIT",
    "MIT-0", "MPL-2.0", "Unicode-3.0", "Unlicense", "Zlib", "bzip2-1.0.6",
}
# These packages forgot to include their text.
MISSING = {
    "alloc-stdlib": "rust-alloc-no-stdlib-LICENSE.txt",
    "webview2-com": "webview2-rs-LICENSE.txt",
    "webview2-com-macros": "webview2-rs-LICENSE.txt",
    "webview2-com-sys": "webview2-rs-LICENSE.txt",
}
# Without a text of their own, but under a licence that another package brings.
SAME_AS = {"dasp_sample": "Apache-2.0", "selectors": "MPL-2.0"}
NAMES = re.compile(r"^(licen[cs]e|copying|notice|unlicense)", re.IGNORECASE)


def allowed(expression: str) -> bool:
    either = re.split(r"\s+OR\s+|\s*/\s*", expression.replace("(", " ").replace(")", " ").strip())
    if " AND " in expression:
        names = re.split(r"\s+(?:AND|OR)\s+", expression.replace("(", "").replace(")", ""))
        return all(n.strip() in ALLOWED for n in names)
    return any(n.strip() in ALLOWED for n in either)


def rust_packages():
    command = ["cargo", "metadata", "--format-version", "1", "--locked",
               "--filter-platform", "x86_64-pc-windows-msvc"]
    data = json.loads(subprocess.run(command, cwd=ROOT, check=True, capture_output=True).stdout)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    todo = [i for i, p in packages.items() if p["name"] == "updraft-desktop"]
    seen = set()
    while todo:
        current = todo.pop()
        if current in seen:
            continue
        seen.add(current)
        todo += [d["pkg"] for d in nodes[current]["deps"]
                 if any(k["kind"] is None for k in d["dep_kinds"])]
    for i in seen:
        p = packages[i]
        if p["source"]:
            folder = pathlib.Path(p["manifest_path"]).parent
            yield p["name"], p["version"], p["license"] or "none", p["repository"] or "", folder


def web_packages():
    # Only what ends up in the built pages.
    for name in ("react", "react-dom", "scheduler", "@tauri-apps/api"):
        folder = ROOT / "apps/desktop/node_modules" / name
        info = json.loads((folder / "package.json").read_text())
        repository = info.get("repository", {})
        address = repository.get("url", "") if isinstance(repository, dict) else repository
        yield name, info["version"], info["license"], address.removeprefix("git+"), folder


def main() -> int:
    problems, texts = [], {}
    packages = sorted([*rust_packages(), *web_packages()], key=lambda p: (p[0].lower(), p[1]))
    lines = []
    for name, version, licence, address, folder in packages:
        if not allowed(licence):
            problems.append(f"{name} {version} has the licence {licence}, which is not allowed yet")
        files = sorted(f for f in folder.iterdir() if f.is_file() and NAMES.match(f.name))
        if name in MISSING:
            files = [EXTRA / MISSING[name]]
        if not files and name not in SAME_AS:
            problems.append(f"{name} {version} has no licence text")
        for f in files:
            text = "\n".join(l.rstrip() for l in f.read_text(errors="replace").strip().splitlines())
            texts.setdefault(text, []).append(f"{name} {version}")
        lines.append(f"{name} {version}  |  {licence}  |  {address}")
    for name, files in {
        "sherpa-onnx 2.0.4": ["sherpa-onnx-LICENSE.txt"],
        "ONNX Runtime 1.28.2": ["onnxruntime-LICENSE.txt", "onnxruntime-ThirdPartyNotices.txt"],
    }.items():
        lines.append(f"{name}  |  speech library  |  see its licence below")
        for f in files:
            text = (EXTRA / f).read_text(errors="replace").strip().replace("\r\n", "\n")
            texts.setdefault("\n".join(l.rstrip() for l in text.splitlines()), []).append(name)
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    rule = "\n\n" + "=" * 78 + "\n"
    out = (
        "Updraft contains the software listed here. Thank you to everyone who wrote it.\n"
        "Packages under MPL-2.0 are used without changes. Their source is at the address\n"
        "next to their name. This file is made by tools/licences.py.\n\n"
        + "\n".join(lines) + rule
        + rule.join("For " + ", ".join(who) + "\n\n" + text for text, who in texts.items()) + "\n"
    )
    if "--check" in sys.argv:
        if not OUT.exists() or OUT.read_text() != out:
            print("THIRD_PARTY.txt is out of date. Run tools/licences.py", file=sys.stderr)
            return 1
        return 0
    OUT.write_text(out)
    print(f"{len(packages) + 2} packages, {len(texts)} texts, {len(out) // 1024} KB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
