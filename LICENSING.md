# Licensing

> **Copyright (c) 2026 Bobby "Zero" Spicer and The Sovereign Browser Project Developers.**
>
> Sovereign Browser is licensed under the **Mozilla Public License, version 2.0** (`MPL-2.0`),
> the same license as [Servo](https://servo.org), the engine it is built on.
> [`LICENSE`](LICENSE) holds the verbatim MPL-2.0 text. Third-party attributions are in
> [`NOTICE`](NOTICE), and the project's names and logo are covered by
> [`TRADEMARKS.md`](TRADEMARKS.md), not by the license.

| What | Where | License |
|------|-------|---------|
| The browser shell: the `WebEngine` and `EngineHost` traits, the window, tabs and panes, the request filter, the test engine, the net angel client | `shell/` | `MPL-2.0` |
| The Servo port (the `sovereign-browser` binary) | `port/` | `MPL-2.0` |
| Patches to the pinned Servo and `mozjs_sys` | `patches/` | `MPL-2.0`, like the files they patch |
| `sovereign:` pages, build and release tools, documentation, the feasibility spike | `pages/`, `tools/`, `docs/`, `spike/` | `MPL-2.0` |
| Future public SDK crates, WebDriver clients and starter templates | (none in this repository yet) | `MIT OR Apache-2.0`, at your option |
| Third-party material | see [below](#third-party-material) | its own license |

The permissive texts for `MIT OR Apache-2.0` material are in
[`licenses/LICENSE-MIT`](licenses/LICENSE-MIT) and
[`licenses/LICENSE-APACHE`](licenses/LICENSE-APACHE). Contributions are accepted under the
[Developer Certificate of Origin 1.1](DCO) (see [CONTRIBUTING.md](CONTRIBUTING.md)).

> This page is a plain-language summary. It is not legal advice. Where the summary and the
> license texts differ, the license texts govern.

## In plain language

**MPL-2.0 is a file-level copyleft.** You can use, modify and redistribute Sovereign Browser,
including commercially and inside larger proprietary products. If you distribute it, in source or
as a binary, the MPL-2.0 files you received, and your changes to them, stay available under
MPL-2.0. New files of your own that you add alongside them can be under any license you choose.

**If you ship a binary** (as Sovereign OS does), tell recipients where to get the source of the
MPL-2.0 files in it, and keep [`LICENSE`](LICENSE), [`NOTICE`](NOTICE) and the license texts of
the components inside it. Every release carries `LICENSES.txt` (every component's license text)
and `sbom.spdx.json` (an SPDX 2.3 list of everything compiled in). Releases after v0.2.0 also carry
`LICENSE`, `NOTICE`, `LICENSING.md` and `TRADEMARKS.md` beside them; see
[`docs/building.md`](docs/building.md).

**If you only talk to the browser** (for example over `sovereign-wire` or
`app.ai.browser.*` on the Aetherion bus), your program is not covered by the MPL at all.

**The license does not grant the names or the logo.** A modified version must ship under a
different name. See [`TRADEMARKS.md`](TRADEMARKS.md).

## No GPL in the binary

Releases fail on a native component whose license `tools/release.py` does not know. The licenses
allowed in the binary are permissive licenses plus `MPL-2.0`, `FTL`, `blessing`, `Unlicense` and
the DejaVu font license. GPL, LGPL and AGPL code is never compiled in. Where a dependency offers a
GPL option, the non-GPL option is the one taken (for example FreeType under `FTL`).

The ad and tracker blocklist (`sovereign_net::blocklist`, used by `shell/src/filter.rs`) is
Sovereign OS's own, hand-curated list under `MIT OR Apache-2.0`. No third-party filter list
(EasyList, EasyPrivacy and similar lists are GPL or CC BY-SA) is copied into it.

## Third-party material

| Material | How it is used | License |
|----------|----------------|---------|
| [Servo](https://github.com/servo/servo), pinned in `tools/pins.sh` | fetched and patched at build time by `tools/prepare.sh`; compiled into the binary | `MPL-2.0` |
| Mozilla SpiderMonkey, through the `mozjs_sys` crate | fetched at build time; compiled into the binary | `MPL-2.0` |
| Sovereign OS libraries: `sovereign-net`, `sovereign-sdk`, `sovereign-wire`, `sovereign-client`, `sovereign-bridge`, `sovereign-gfx`, from [ZeroAetherion/Sovereign-OS](https://github.com/ZeroAetherion/Sovereign-OS) | Cargo git dependencies, pinned to one commit | `sovereign-sdk`, `sovereign-net`: `MIT OR Apache-2.0`; `sovereign-wire`, `sovereign-client`, `sovereign-bridge`: `MPL-2.0`; `sovereign-gfx`: `MPL-2.0 AND BSD-2-Clause` (its Spleen fonts) |
| DejaVu fonts | shipped next to the binary in releases | the DejaVu font license (Bitstream Vera and Arev terms) |
| Other Rust crates and native components | compiled into the binary | their own licenses, listed per release in `sbom.spdx.json` and `LICENSES.txt` |

Upstream copyright and license headers in Servo, SpiderMonkey and every other third-party file are
kept exactly as they are; this project never rewrites them.

## Contributing

Every contribution is made under the license of the files it touches: `MPL-2.0` for this
repository today, `MIT OR Apache-2.0` for any crate that declares it. Signing off your commits
(`git commit -s`) certifies the [DCO](DCO). See [CONTRIBUTING.md](CONTRIBUTING.md).
