# SPDX-License-Identifier: MPL-2.0
"""Write THIRD-PARTY-NOTICES.txt: the licenses of the icons, the fonts and the
Rust packages that are inside the app on Windows, macOS and Linux. Run it from
the root of the repository after a change of Cargo.lock:

    python packaging/notices.py
"""
import json
import re
import subprocess
from pathlib import Path

TARGETS = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
]
LINE = "\n" + "=" * 72 + "\n"
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""


def cargo(*args):
    return subprocess.run(
        ["cargo", *args, "--locked"], check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout


def read(path):
    text = path.read_text(encoding="utf-8", errors="replace").lstrip("\ufeff")
    return "\n".join(line.rstrip() for line in text.splitlines()).strip() + "\n"


def licenses(package):
    """The texts to pass on. With a choice, the MIT license is the one taken."""
    folder = Path(package["manifest_path"]).parent
    files = sorted(
        f
        for f in folder.iterdir()
        if f.is_file() and re.match(r"(un)?licen[cs]e|copying|copyright|notice", f.name, re.I)
    )
    if " AND " not in (package["license"] or "") and any("mit" in f.name.lower() for f in files):
        files = [f for f in files if re.search(r"mit|copyright|notice", f.name, re.I)]
    # What the package holds of others, such as the fonts of the print preview.
    files += sorted(folder.glob("assets/LICENSE*"))
    return [read(f) for f in files]


packages = {
    (p["name"], p["version"]): p
    for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]
}
used = set()
for target in TARGETS:
    tree = cargo("tree", "-p", "shara2e7", "-e", "normal", "--target", target, "--prefix", "none")
    for line in tree.splitlines():
        found = re.match(r"(\S+) v(\S+)", line)
        # A macro runs in the compiler and is not in the app.
        if found and "(proc-macro)" not in line:
            used.add(found.groups())

root = Path(".")
kit = next(p for p in packages.values() if p["name"] == "maktab-kit")
tabler = Path(kit["manifest_path"]).parent / "ui/icons/tabler-LICENSE.txt"
out = "Third-party notices for Shara2e7\nShara2e7 itself is under the MPL-2.0: see LICENSE.\n"
out += LINE + "Icons\nSome icons are adapted from Tabler Icons, https://tabler.io/icons\n\n" + read(tabler)
for font in sorted((root / "docs/font-licenses").glob("*-OFL.txt")):
    name = re.sub(r"(?<=[a-z])(?=[A-Z0-9])", " ", font.name.removesuffix("-OFL.txt"))
    out += LINE + f"Font: {name}\n\n" + read(font)

texts, ours, slint = {}, [], []
for key in sorted(used):
    package = packages[key]
    name, terms = key[0], package["license"] or ""
    if "Slint-Royalty-free" in terms:
        slint.append(name)
        continue
    if terms == "MPL-2.0":
        ours.append(f"{name}: {package['repository'] or 'https://github.com/Hamza-Labs-Core/Shara2e7'}")
        continue
    found = licenses(package)
    if not found and "MIT" in terms:
        holders = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in package["authors"])
        found = [f"MIT License\n\nCopyright (c) {holders or f'the {name} authors'}\n\n{MIT}"]
    for text in found or [f"Under the license {terms}, whose text is in this file.\n"]:
        texts.setdefault(text, set()).add(name)

out += LINE + "Slint\nMade with Slint, https://slint.dev, under the Slint Royalty-free License 2.0:\n"
out += "\n".join(sorted(set(slint))) + "\n"
out += LINE + "Under the MPL-2.0, whose text is in LICENSE. The source code is at these places:\n"
out += "\n".join(sorted(set(ours))) + "\n"
for text, names in sorted(texts.items(), key=lambda item: sorted(item[1])):
    out += LINE + "Used by: " + ", ".join(sorted(names)) + "\n\n" + text
(root / "THIRD-PARTY-NOTICES.txt").write_text(out, encoding="utf-8", newline="\n")
print(f"{len(used)} packages, {len(texts)} texts, {len(out) // 1024} KB")
