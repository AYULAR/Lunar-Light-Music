#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt: what the distributed app contains besides its own code.

Run it after changing a dependency. The Rust crates of all three platforms are read from
Cargo.lock; the bundled programs are listed below by hand.
"""
import collections, json, os, re, subprocess

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TARGETS = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-apple-darwin"]
PROGRAMS = """Programs shipped next to the app and run as separate programs:
yt-dlp: source code under the Unlicense; the bundled executable contains GPL-3.0-or-later parts. https://github.com/yt-dlp/yt-dlp
FFmpeg: https://ffmpeg.org/ On Windows built with GPL parts, under the GNU General Public License (https://www.gyan.dev/ffmpeg/builds/). On Linux and macOS under the GNU Lesser General Public License 2.1 or later, with LAME (https://lame.sourceforge.io/ , LGPL); packaging/ffmpeg.sh of the app's source code names their source files and builds them

The Linux AppImage also contains shared libraries from Ubuntu 22.04, such as GTK and WebKitGTK (mostly LGPL). Their source and license texts are at https://packages.ubuntu.com/"""
# Bundled C sources: crate, file, name.
VENDORED = [("audiopus_sys", "opus/COPYING", "libopus"), ("rquickjs-sys", "quickjs/LICENSE", "QuickJS")]

def cargo(*a):
    return subprocess.run(["cargo", *a], cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout

used = set()
for target in TARGETS:
    tree = cargo("tree", "-p", "llm-desktop", "-p", "llm-login", "--target", target, "-e", "normal", "--prefix", "none", "--locked")
    used |= {tuple(l.split()[:2]) for l in tree.splitlines() if l.strip()}
packages = [p for p in json.loads(cargo("metadata", "--format-version", "1", "--locked"))["packages"]
            if (p["name"], "v" + p["version"]) in used and p["source"]]
texts, names, apache, bare = collections.OrderedDict(), [], None, []

def add(text, who):
    text = text.replace("\r\n", "\n").strip()
    texts.setdefault(re.sub(r"\s+", " ", text), [text, []])[1].append(who)

for p in packages:
    if "Slint" in (p["license"] or ""):  # A choice of licenses, of which this one fits the app.
        p["license"] = "GPL-3.0-only"

for p in sorted(packages, key=lambda p: (p["name"] != "rustypipe", p["name"], p["version"])):
    who = f"{p['name']} {p['version']}"
    names.append(f"{who} ({p['license'] or 'see its text below'})")
    d = os.path.dirname(p["manifest_path"])
    found = [f for f in sorted(os.listdir(d)) if re.match(r"(LICEN[CS]E|COPYING|NOTICE|UNLICENSE)", f, re.I) and os.path.isfile(os.path.join(d, f))]
    for f in found:
        with open(os.path.join(d, f), encoding="utf-8", errors="replace") as file:
            text = file.read()
        if "Apache License" in text[:400] and "Version 2.0" in text[:600] and len(text) > 9000:
            apache = apache or text
            continue  # Given once, below.
        if "GNU GENERAL PUBLIC LICENSE" in text[:200] and "Version 3" in text[:300]:
            text = "GNU General Public License version 3. The text is in LICENSE-GPL-3.0, and in the app's settings."
        add(text, who)
    if not found:
        bare.append(who)
        by = "SixtyFPS GmbH <info@slint.dev>" if "slint" in p["name"] else ", ".join(p["authors"]) or "the " + p["name"] + " authors"
        add(f"Copyright (c) {by}\nLicensed under {p['license']}.", who)
    for crate, path, name in VENDORED:
        if p["name"] == crate:
            with open(os.path.join(d, path), encoding="utf-8") as file:
                add(file.read(), name)

out = ["Third-party software in Lunar Light Music", PROGRAMS, "Rust libraries (the source of each is at https://crates.io/crates/ followed by its name):\n" + "\n".join(names)]
for text, who in texts.values():
    out += ["――――――――\n" + ", ".join(who), text]
out += ["――――――――\nApache License 2.0", apache.strip()]
path = os.path.join(ROOT, "THIRD-PARTY-LICENSES.txt")
with open(path, "w", encoding="utf-8", newline="\n") as file:
    file.write("\n\n".join(out) + "\n")
print(f"{path}: {len(packages)} crates, {len(texts)} texts, {os.path.getsize(path) // 1024} KiB")
print("no license file in the crate:", ", ".join(bare))
