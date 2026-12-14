/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! A stand-in for `sovereign-netd` on a development host (see
//! `sovereign_browser_shell::netd::host`): `cargo run --example netd-host
//! [SOCKET]`, then run the browser with `SOVEREIGN_NET_SOCKET=SOCKET`.

fn main() -> std::io::Result<()> {
    let name = std::env::args().nth(1).unwrap_or_else(|| "sovereign/net-host".into());
    println!("netd-host: serving @{name} with this host's TCP");
    sovereign_browser_shell::netd::host::serve(&name)
}
