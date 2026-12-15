// Copyright (c) 2026 Bobby "Zero" Spicer
// SPDX-License-Identifier: MPL-2.0

//! TCP for the engine, through `gabriel-net-angel`.
//!
//! Aetherion has no `AF_INET` sockets: `gabriel-net-angel` owns the network and
//! programs ask it for TCP connections over its private `AF_UNIX` socket
//! (`sovereign_net::proto`). [`connect`] is that request for an async
//! engine (Servo's network stack runs on tokio): it sends `Connect`, reads
//! the one reply, and returns the socket, which from then on carries the
//! TCP byte stream. TLS runs on top of it in the browser's own process, so
//! the net angel sees only ciphertext. The net angel resolves the name itself (its DNS goes
//! through the telemetry sinkhole and the deny list).

use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::SocketAddr;

use sovereign_net::proto::{Reply, Request, SOCKET};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

/// The environment variable that names another net angel socket (host tests).
pub const SOCKET_ENV: &str = "SOVEREIGN_NET_SOCKET";
/// The longest reply the net angel sends before the stream (a frame is at most
/// 1024 bytes after its 3-byte header).
const MAX_REPLY: usize = 1027;

/// The abstract socket name of the net angel.
pub fn socket_name() -> String {
    std::env::var(SOCKET_ENV).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| SOCKET.to_string())
}

/// A TCP connection to `host` (a name or dotted IPv4) on `port`, through
/// the net angel at the abstract socket `socket`.
pub async fn connect_at(socket: &str, host: &str, port: u16) -> io::Result<UnixStream> {
    let addr = SocketAddr::from_abstract_name(socket.as_bytes())?;
    // Connecting to a listening AF_UNIX socket does not block.
    let std_stream = std::os::unix::net::UnixStream::connect_addr(&addr)
        .map_err(|e| io::Error::new(e.kind(), format!("gabriel-net-angel (@{socket}): {e}")))?;
    std_stream.set_nonblocking(true)?;
    let mut s = UnixStream::from_std(std_stream)?;
    s.write_all(&Request::Connect { host: host.into(), port }.encode()).await?;
    // Byte by byte up to the end of the reply: what follows is the stream.
    let mut buf = Vec::with_capacity(64);
    loop {
        match Reply::decode(&buf) {
            Ok(Some((Reply::Connected { .. }, _))) => return Ok(s),
            Ok(Some((Reply::Error { kind, message }, _))) => {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    format!("{host}:{port}: {kind:?}: {message}"),
                ));
            }
            Ok(Some((other, _))) => {
                return Err(io::Error::new(io::ErrorKind::InvalidData, format!("the net angel answered {other:?}")));
            }
            Ok(None) if buf.len() < MAX_REPLY => {}
            Ok(None) => return Err(io::Error::new(io::ErrorKind::InvalidData, "the net angel's reply is too long")),
            Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, format!("the net angel's reply: {e}"))),
        }
        let b = s.read_u8().await.map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                io::Error::new(io::ErrorKind::ConnectionAborted, "the net angel closed the connection before replying")
            } else {
                e
            }
        })?;
        buf.push(b);
    }
}

/// A TCP connection to `host` on `port` through the net angel ([`socket_name`]).
pub async fn connect(host: String, port: u16) -> io::Result<UnixStream> {
    connect_at(&socket_name(), &host, port).await
}

/// A stand-in for the net angel on a development host: it answers `Connect` with a
/// real TCP connection of the host (std) and then pumps bytes both ways.
/// For trying the browser on a Linux host and for tests; never on
/// Sovereign OS, where the net angel is the network.
pub mod host {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, SocketAddr as Inet, TcpStream, ToSocketAddrs};
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
    use std::time::Duration;

    use sovereign_net::proto::{ErrorKind, Reply, Request};

    /// Serve `socket` (an abstract name) until the process ends.
    pub fn serve(socket: &str) -> std::io::Result<()> {
        let l = UnixListener::bind_addr(&SocketAddr::from_abstract_name(socket.as_bytes())?)?;
        for s in l.incoming() {
            let s = s?;
            std::thread::spawn(move || {
                let _ = session(s);
            });
        }
        Ok(())
    }

    /// Start serving `socket` on a thread.
    pub fn spawn(socket: &str) -> std::io::Result<()> {
        let l = UnixListener::bind_addr(&SocketAddr::from_abstract_name(socket.as_bytes())?)?;
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let _ = session(s);
                });
            }
        });
        Ok(())
    }

    fn session(mut s: UnixStream) -> std::io::Result<()> {
        let mut buf = Vec::new();
        let req = loop {
            let mut b = [0u8; 256];
            let n = s.read(&mut b)?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&b[..n]);
            match Request::decode(&buf) {
                Ok(Some((req, _))) => break req,
                Ok(None) => {}
                Err(_) => return Ok(()),
            }
        };
        let Request::Connect { host, port } = req else {
            let r = Reply::Error { kind: ErrorKind::BadRequest, message: "the host stand-in only connects".into() };
            return s.write_all(&r.encode());
        };
        let tcp = (host.as_str(), port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut a| a.find(Inet::is_ipv4))
            .and_then(|a| TcpStream::connect_timeout(&a, Duration::from_secs(10)).ok());
        let Some(tcp) = tcp else {
            let r = Reply::Error { kind: ErrorKind::Refused, message: format!("{host}:{port} unreachable") };
            return s.write_all(&r.encode());
        };
        let addr = match tcp.peer_addr()? {
            Inet::V4(a) => *a.ip(),
            Inet::V6(_) => Ipv4Addr::UNSPECIFIED,
        };
        s.write_all(&Reply::Connected { addr, port }.encode())?;
        let (mut up_from, mut up_to) = (s.try_clone()?, tcp.try_clone()?);
        let up = std::thread::spawn(move || {
            let _ = std::io::copy(&mut up_from, &mut up_to);
            let _ = up_to.shutdown(std::net::Shutdown::Write);
        });
        let (mut down_from, mut down_to) = (tcp, s);
        let _ = std::io::copy(&mut down_from, &mut down_to);
        let _ = down_to.shutdown(std::net::Shutdown::Write);
        let _ = up.join();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[tokio::test]
    async fn connects_through_a_net_angel() {
        let echo = std::net::TcpListener::bind("127.0.0.1:0").expect("listen");
        let port = echo.local_addr().expect("addr").port();
        std::thread::spawn(move || {
            let (mut c, _) = echo.accept().expect("accept");
            let mut b = [0u8; 5];
            c.read_exact(&mut b).expect("read");
            c.write_all(&b).expect("write");
        });
        let name = format!("sovereign-browser-test/net-angel-{}", std::process::id());
        host::spawn(&name).expect("net angel stand-in");
        let mut s = connect_at(&name, "127.0.0.1", port).await.expect("connect");
        s.write_all(b"hello").await.expect("send");
        let mut b = [0u8; 5];
        s.read_exact(&mut b).await.expect("echo");
        assert_eq!(&b, b"hello");
        let e = connect_at(&name, "127.0.0.1", 1).await.expect_err("refused");
        assert_eq!(e.kind(), io::ErrorKind::ConnectionRefused);
        let e = connect_at("sovereign-browser-test/nobody", "x", 1).await.expect_err("no net angel");
        assert!(e.to_string().contains("gabriel-net-angel"), "{e}");
    }
}
