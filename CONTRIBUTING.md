# Contributing to Sovereign Browser

Thanks for your interest! Bug reports, documentation fixes, tests and design discussions are all
welcome. If you are unsure whether something is wanted, open an issue first and ask; we would
rather talk early than have you spend time on a change we can't take.

## Before you start

- Read [README.md](README.md) for the layout and [docs/building.md](docs/building.md) for the
  build and release process.
- Security issues: please **don't** open a public issue. See [SECURITY.md](SECURITY.md).

## Ground rules

- **The shell is safe Rust.** The `shell/` workspace has `unsafe_code = "forbid"`; please don't
  add exceptions.
- **No GPL code in the binary.** New dependencies, native libraries, fonts and data (including
  filter lists) must use a license the release allows (see [LICENSING.md](LICENSING.md)). Never
  copy EasyList or similar GPL or CC BY-SA lists into the source.
- **Upstream code stays upstream.** Changes to Servo or SpiderMonkey go in `patches/`. Never
  rewrite upstream copyright or license headers.
- **Pins are deliberate.** Changing the Servo commit, `mozjs_sys`, the Sovereign OS revision or the
  toolchain means re-checking the patches and building a new release; keep it in its own pull
  request.

## Before opening a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets   # no warnings
cargo test --workspace
```

If you changed `port/`, also build the binary (`tools/prepare.sh`, then `tools/build.sh`) and
check a headless render. In the pull request, describe **what** changed and **why**, and how you
tested it.

## Signing off your commits (DCO)

Sovereign Browser uses the [Developer Certificate of Origin 1.1](DCO) instead of a contributor
license agreement. By adding a `Signed-off-by` line to each commit, you certify that you wrote the
change or otherwise have the right to submit it under the project's licenses. Git adds it for you:

```sh
git commit -s -m "shell: test the filter on IPv6 hosts"
```

This appends `Signed-off-by: Your Name <you@example.com>` using your `user.name` and
`user.email`. Use your real name (or the name you are known by in the community). Forgot it? Run
`git commit --amend -s` for the last commit, or `git rebase --signoff main` for a branch.

## Licensing of contributions

Contributions are accepted under the license of the files they touch: **MPL-2.0** for this
repository, or **MIT OR Apache-2.0** for any crate that declares it. New Rust source files start
with:

```rust
// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0
```

See [LICENSING.md](LICENSING.md) for what that means, and [TRADEMARKS.md](TRADEMARKS.md) for the
project's names.
