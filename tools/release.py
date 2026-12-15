#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""Assemble a Sovereign Browser release from a finished build.

    release.py VERSION SERVO_TREE BINARY FONTS_TARBALL OUT_DIR

OUT_DIR gets the release assets, each a plain file:

* sovereign-browser   the static binary
* DejaVu*.ttf         the fonts, start.html, test.html, signin.html: the browser's pages
* LICENSES.txt        every component's licence text, with a list of them
* LICENSE, NOTICE, LICENSING.md, TRADEMARKS.md
                      Sovereign Browser's own legal files, as in the repository
* sbom.spdx.json      SPDX 2.3: every Rust package compiled in (from
                      `cargo tree`), every C/C++ component, every file
* MANIFEST            SHA-256, size and install path of each asset

Sovereign OS pins MANIFEST's SHA-256 and checks every file against it
(`cargo xtask fetch-browser`). Nothing here depends on the time or on git
history: the same sources give the same assets.
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TARGET = "x86_64-unknown-linux-musl"
SHARE = "usr/share/sovereign-browser"
FONTS = [
    "DejaVuSans.ttf", "DejaVuSans-Bold.ttf", "DejaVuSans-Oblique.ttf", "DejaVuSans-BoldOblique.ttf",
    "DejaVuSerif.ttf", "DejaVuSerif-Bold.ttf", "DejaVuSerif-Italic.ttf", "DejaVuSerif-BoldItalic.ttf",
    "DejaVuSansMono.ttf", "DejaVuSansMono-Bold.ttf", "DejaVuSansMono-Oblique.ttf", "DejaVuSansMono-BoldOblique.ttf",
]
PAGES = ["start.html", "test.html", "signin.html"]
# The project's own legal files, shipped beside LICENSES.txt as they are in
# the repository (TRADEMARKS.md asks every copy to keep LICENSE and NOTICE).
LEGAL = ["LICENSE", "NOTICE", "LICENSING.md", "TRADEMARKS.md"]

# C/C++ inside crates that declare `links` (or build native code): what it
# is and its licence. A new native crate stops the release until it is
# described here.
NATIVE = {
    "mozjs_sys": [("SpiderMonkey", "MPL-2.0", "the JavaScript engine (C++), from Firefox"),
                  ("ICU", "Unicode-3.0", "international components inside SpiderMonkey")],
    "freetype-sys": [("FreeType", "FTL", "font rasteriser (C); FTL chosen of FTL OR GPL-2.0-or-later")],
    "harfbuzz-sys": [("HarfBuzz", "MIT", "text shaping (C++)")],
    "libsqlite3-sys": [("SQLite", "blessing", "storage (C), public domain")],
    "swgl": [("SWGL", "MPL-2.0", "WebRender's software OpenGL (C++, generated from GLSL)")],
    "mozangle": [("ANGLE shader translator", "BSD-3-Clause", "GLSL translation (C++)")],
    "tikv-jemalloc-sys": [("jemalloc", "BSD-2-Clause", "memory allocator (C)")],
    "libz-sys": [("zlib", "Zlib", "compression (C)")],
    "png-sys": [("libpng", "Libpng", "PNG (C)")],
    "expat-sys": [("Expat", "MIT", "XML parser (C)")],
    "zstd-sys": [("Zstandard", "BSD-3-Clause", "compression (C)")],
    "servo-fontconfig-sys": [("Fontconfig (not linked: dlopen only)", "MIT", "font configuration")],
    "yeslogic-fontconfig-sys": [("Fontconfig (not linked: dlopen only)", "MIT", "font configuration")],
}
# Crates that declare `links` only to name Rust FFI symbols they export or
# to keep one copy in a build: no C or C++ of their own.
LINKS_ONLY = {
    "encoding_c", "encoding_c_mem", "mozjs_collator_glue", "mozjs_locale_glue", "mozjs_normalizer_glue",
    "mozjs_properties_glue", "mozjs_unicode_bidi_ffi", "prettyplease", "rayon-core", "servo-script-bindings",
    "stylo", "wuff-capi",
}
TOOLCHAIN = [
    ("musl", "MIT", "C library, linked statically (from Zig {zig})"),
    ("LLVM libc++, libc++abi, libunwind", "Apache-2.0 WITH LLVM-exception", "C++ runtime, linked statically (from Zig {zig})"),
    ("LLVM compiler-rt", "Apache-2.0 WITH LLVM-exception", "compiler runtime (from Zig {zig})"),
]
LICENCE_FILES = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE", "AUTHORS")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def run(cmd, cwd):
    return subprocess.run(cmd, cwd=cwd, check=True, capture_output=True, text=True).stdout


def source_hash():
    """SHA-256 over this repository's tracked inputs (content, not commits)."""
    h = hashlib.sha256()
    files = run(["git", "ls-files", "--cached", "--others", "--exclude-standard"], HERE).split()
    for rel in sorted(files):
        p = os.path.join(HERE, rel)
        if os.path.isfile(p) and not rel.startswith("spike/"):
            h.update(rel.encode() + b"\0" + sha256(p).encode() + b"\n")
    return h.hexdigest()


def local_os():
    """cargo arguments for a development build against a local Sovereign OS
    checkout (SOVEREIGN_OS_DIR, tools/local-os.sh), or none."""
    out = subprocess.run(["sh", os.path.join(HERE, "tools", "local-os.sh")], check=True,
                         capture_output=True, text=True).stdout
    return [line for line in out.splitlines() if line]


def packages(servo):
    """The packages compiled into the binary: (name, version, source, licence, manifest dir, links)."""
    tree = run(["cargo", "tree", "-p", "sovereign-browser", "--target", TARGET, "-e", "normal",
                "--prefix", "none", "--format", "{p}"] + local_os(), servo)
    wanted = set()
    for line in tree.splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[1].startswith("v"):
            wanted.add((parts[0], parts[1][1:]))
    meta = json.loads(run(["cargo", "metadata", "--format-version", "1", "--filter-platform", TARGET] + local_os(),
                          servo))
    out = []
    for p in meta["packages"]:
        if (p["name"], p["version"]) in wanted:
            out.append(p)
    missing = wanted - {(p["name"], p["version"]) for p in out}
    if missing:
        sys.exit(f"release: no metadata for {sorted(missing)[:5]}")
    return sorted(out, key=lambda p: (p["name"], p["version"]))


def licence_texts(p):
    d = os.path.dirname(p["manifest_path"])
    texts = []
    for name in sorted(os.listdir(d)):
        if name.upper().startswith(LICENCE_FILES) and os.path.isfile(os.path.join(d, name)):
            with open(os.path.join(d, name), encoding="utf-8", errors="replace") as f:
                texts.append((name, f.read()))
    if p.get("license_file"):
        lf = os.path.join(d, p["license_file"])
        if os.path.isfile(lf) and all(n != os.path.basename(lf) for n, _ in texts):
            with open(lf, encoding="utf-8", errors="replace") as f:
                texts.append((os.path.basename(lf), f.read()))
    return texts


def purl(p):
    src = p.get("source") or ""
    if src.startswith("registry+"):
        return f"pkg:cargo/{p['name']}@{p['version']}", f"https://crates.io/crates/{p['name']}/{p['version']}"
    if src.startswith("git+"):
        return f"pkg:cargo/{p['name']}@{p['version']}", src.split("+", 1)[1]
    return f"pkg:cargo/{p['name']}@{p['version']}", "NOASSERTION"


def main():
    if len(sys.argv) != 6:
        sys.exit(__doc__)
    version, servo, binary, fonts_tar, out = sys.argv[1:]
    pins = {}
    with open(os.path.join(HERE, "tools", "pins.sh")) as f:
        for line in f:
            if "=" in line and not line.startswith("#"):
                k, v = line.strip().split("=", 1)
                pins[k] = v
    if sha256(fonts_tar) != pins["DEJAVU_SHA256"]:
        sys.exit("release: the DejaVu tarball does not match its pin")
    if os.path.exists(out):
        shutil.rmtree(out)
    os.makedirs(out)

    # Assets.
    assets = [("bin/sovereign-browser", "sovereign-browser")]
    shutil.copyfile(binary, os.path.join(out, "sovereign-browser"))
    os.chmod(os.path.join(out, "sovereign-browser"), 0o755)
    dejavu_licence = None
    with tarfile.open(fonts_tar) as t:
        members = {os.path.basename(m.name): m for m in t.getmembers() if m.isfile()}
        for font in FONTS:
            data = t.extractfile(members[font]).read()
            with open(os.path.join(out, font), "wb") as f:
                f.write(data)
            assets.append((f"{SHARE}/fonts/{font}", font))
        dejavu_licence = t.extractfile(members["LICENSE"]).read().decode("utf-8", "replace")
    for page in PAGES:
        shutil.copyfile(os.path.join(HERE, "pages", page), os.path.join(out, page))
        assets.append((f"{SHARE}/pages/{page}", page))

    # Licences and SBOM.
    pkgs = packages(servo)
    native = []
    for p in pkgs:
        if not p.get("license"):
            sys.exit(f"release: {p['name']} {p['version']} declares no SPDX licence")
        if (p.get("links") and p["name"] not in LINKS_ONLY) or p["name"] in NATIVE:
            if p["name"] not in NATIVE:
                sys.exit(f"release: {p['name']} builds native code (links = {p.get('links')}): describe it in NATIVE")
            native.extend((p["name"], *c) for c in NATIVE[p["name"]])
    zig = pins["ZIG_VERSION"]
    toolchain = [(n, l, d.format(zig=zig)) for n, l, d in TOOLCHAIN]

    lines = [
        f"Sovereign Browser {version} for {TARGET}: licences",
        "",
        "Sovereign Browser itself is MPL-2.0 (see MPL-2.0 below, and LICENSE beside this file).",
        "Its attributions are in NOTICE, its names and logo in TRADEMARKS.md, and LICENSING.md",
        "explains both.",
        "The binary contains the Rust packages, C/C++ components and runtime listed here; the",
        "fonts are DejaVu " + pins["DEJAVU_VERSION"] + ". Each component's licence texts follow the list.",
        "",
        "== Components ==",
    ]
    for p in pkgs:
        lines.append(f"{p['name']} {p['version']}: {p['license']}")
    for crate, name, lic, what in native:
        lines.append(f"{name} (in {crate}): {lic} -- {what}")
    for name, lic, what in toolchain:
        lines.append(f"{name}: {lic} -- {what}")
    lines.append(f"DejaVu fonts {pins['DEJAVU_VERSION']}: LicenseRef-DejaVu (Bitstream Vera and Arev licences)")
    lines += ["", "== Licence texts ==", ""]
    with open(os.path.join(HERE, "LICENSE"), encoding="utf-8") as f:
        lines += ["---- Sovereign Browser: MPL-2.0 ----", f.read(), ""]
    for p in pkgs:
        texts = licence_texts(p)
        if not texts:
            lines += [f"---- {p['name']} {p['version']}: {p['license']} (no licence file in the package) ----", ""]
        for name, text in texts:
            lines += [f"---- {p['name']} {p['version']}: {name} ----", text.rstrip(), ""]
    lines += ["---- DejaVu fonts: LICENSE ----", dejavu_licence.rstrip(), ""]
    with open(os.path.join(out, "LICENSES.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    assets.append((f"{SHARE}/LICENSES.txt", "LICENSES.txt"))
    for name in LEGAL:
        shutil.copyfile(os.path.join(HERE, name), os.path.join(out, name))
        assets.append((f"{SHARE}/{name}", name))

    src = source_hash()
    # A development build links a local Sovereign OS checkout: said so in
    # the SBOM and the MANIFEST (it cannot be rebuilt from them).
    dev = os.environ.get("SOVEREIGN_OS_DIR")
    dev_note = ", sovereign-os local checkout (development build, not reproducible)" if dev else ""
    sbom_pkgs = [{
        "SPDXID": "SPDXRef-sovereign-browser",
        "name": "sovereign-browser",
        "versionInfo": version,
        "downloadLocation": "https://github.com/ZeroAetherion/sovereign-browser",
        "licenseConcluded": "MPL-2.0",
        "licenseDeclared": "MPL-2.0",
        "copyrightText": "NOASSERTION",
        "filesAnalyzed": False,
        "checksums": [{"algorithm": "SHA256", "checksumValue": sha256(binary)}],
        "comment": f"static {TARGET} binary; sources: sovereign-browser tree sha256 {src}, "
                   f"servo {pins['SERVO_COMMIT']}, mozjs_sys {pins['MOZJS_SYS_VERSION']}{dev_note}",
    }]
    rels = [{"spdxElementId": "SPDXRef-DOCUMENT", "relationshipType": "DESCRIBES",
             "relatedSpdxElement": "SPDXRef-sovereign-browser"}]
    for i, p in enumerate(pkgs):
        ref, loc = purl(p)
        sid = f"SPDXRef-crate-{i}"
        sbom_pkgs.append({
            "SPDXID": sid, "name": p["name"], "versionInfo": p["version"], "downloadLocation": loc,
            "licenseConcluded": p["license"].replace("/", " OR "), "licenseDeclared": p["license"].replace("/", " OR "),
            "copyrightText": "NOASSERTION", "filesAnalyzed": False,
            "externalRefs": [{"referenceCategory": "PACKAGE-MANAGER", "referenceType": "purl", "referenceLocator": ref}],
        })
        rels.append({"spdxElementId": "SPDXRef-sovereign-browser", "relationshipType": "CONTAINS", "relatedSpdxElement": sid})
    extra = [(f"{n} (in {c})", l, w) for c, n, l, w in native] + toolchain + [
        (f"DejaVu fonts {pins['DEJAVU_VERSION']}", "LicenseRef-DejaVu", "fonts shipped beside the binary")]
    for i, (name, lic, what) in enumerate(extra):
        sid = f"SPDXRef-native-{i}"
        sbom_pkgs.append({"SPDXID": sid, "name": name, "downloadLocation": "NOASSERTION", "licenseConcluded": lic,
                          "licenseDeclared": lic, "copyrightText": "NOASSERTION", "filesAnalyzed": False, "comment": what})
        rels.append({"spdxElementId": "SPDXRef-sovereign-browser", "relationshipType": "CONTAINS", "relatedSpdxElement": sid})
    files = []
    for i, (path, name) in enumerate(assets):
        files.append({"SPDXID": f"SPDXRef-file-{i}", "fileName": "./" + path,
                      "checksums": [{"algorithm": "SHA256", "checksumValue": sha256(os.path.join(out, name))}],
                      "licenseConcluded": "NOASSERTION", "copyrightText": "NOASSERTION"})
    sbom = {
        "spdxVersion": "SPDX-2.3", "dataLicense": "CC0-1.0", "SPDXID": "SPDXRef-DOCUMENT",
        "name": f"sovereign-browser-{version}",
        "documentNamespace": f"https://github.com/ZeroAetherion/sovereign-browser/spdx/{version}-{src[:16]}",
        "creationInfo": {"created": "2026-12-13T00:00:00Z", "creators": ["Tool: sovereign-browser tools/release.py"]},
        "hasExtractedLicensingInfos": [{"licenseId": "LicenseRef-DejaVu", "name": "DejaVu Fonts License",
                                        "extractedText": dejavu_licence}],
        "packages": sbom_pkgs, "files": files, "relationships": rels,
    }
    with open(os.path.join(out, "sbom.spdx.json"), "w", encoding="utf-8") as f:
        json.dump(sbom, f, indent=1, sort_keys=True)
        f.write("\n")
    assets.append((f"{SHARE}/sbom.spdx.json", "sbom.spdx.json"))

    manifest = [
        f"# Sovereign Browser {version} for {TARGET}",
        f"# sources: sovereign-browser tree {src}, servo {pins['SERVO_COMMIT']}, "
        f"mozjs_sys {pins['MOZJS_SYS_VERSION']}, dejavu {pins['DEJAVU_VERSION']}, zig {zig}{dev_note}",
        "# sha256  size  path (the asset is the path's last component)",
    ]
    for path, name in assets:
        p = os.path.join(out, name)
        manifest.append(f"{sha256(p)}  {os.path.getsize(p)}  {path}")
    with open(os.path.join(out, "MANIFEST"), "w", encoding="utf-8") as f:
        f.write("\n".join(manifest) + "\n")
    print(f"release: {out}: {len(assets)} assets, {len(pkgs)} Rust packages, {len(native)} native components")
    print(f"release: MANIFEST sha256 {sha256(os.path.join(out, 'MANIFEST'))}")


if __name__ == "__main__":
    main()
