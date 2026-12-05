//! Listening sockets for `localhost`: one on `127.0.0.1` and one on `[::1]`.

use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

use socket2::{Domain, Socket, Type};
use tokio::net::TcpListener;

/// The sockets Dream listens on, and the port they share.
pub struct Listeners {
    pub v4: TcpListener,
    /// `None` when the host has no IPv6 loopback.
    pub v6: Option<TcpListener>,
    pub port: u16,
}

/// Listen on `localhost:<port>`, or on the next free port if it is taken.
/// A port is taken if either `127.0.0.1:<p>` or `[::1]:<p>` is in use, and
/// so is a port held on a wildcard address. Port 0 lets the OS pick.
pub async fn bind(port: u16) -> Result<Listeners, String> {
    let mut candidate = port;
    loop {
        let retry = candidate != 0 && candidate < u16::MAX;
        let v4 = match listen(SocketAddr::from((Ipv4Addr::LOCALHOST, candidate))) {
            Ok(listener) => listener,
            Err(e) if retry && taken(&e) => {
                candidate += 1;
                continue;
            }
            Err(e) => {
                return Err(format!(
                    "cannot listen on 127.0.0.1:{candidate} (asked for {port}): {e}"
                ));
            }
        };
        let got = v4
            .local_addr()
            .map_err(|e| format!("cannot read the listening address: {e}"))?
            .port();
        let v6 = match listen(SocketAddr::from((Ipv6Addr::LOCALHOST, got))) {
            Ok(listener) => Some(listener),
            // Another server has the port on IPv6: take the next one.
            Err(e) if retry && taken(&e) => {
                candidate += 1;
                continue;
            }
            // No IPv6 on this host (or the OS gave us port 0 and IPv6 has it
            // taken): serve on IPv4 only.
            Err(_) => None,
        };
        return Ok(Listeners { v4, v6, port: got });
    }
}

/// Windows reports ports reserved by the system as access denied.
fn taken(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied)
}

/// Bind without `SO_REUSEADDR` where it lets a second socket share a port with
/// a wildcard one (BSD and macOS), and with `SO_EXCLUSIVEADDRUSE` on Windows.
fn listen(addr: SocketAddr) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, None)?;
    if addr.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    // Linux checks for a listener, so it is safe there and avoids TIME_WAIT
    // failures after a quick restart.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    socket.set_reuse_address(true)?;
    #[cfg(windows)]
    exclusive_addr_use(&socket)?;
    socket.bind(&addr.into())?;
    socket.listen(1024)?;
    socket.set_nonblocking(true)?;
    TcpListener::from_std(socket.into())
}

#[cfg(windows)]
fn exclusive_addr_use(socket: &Socket) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOL_SOCKET, setsockopt};
    let on: i32 = 1;
    // SAFETY: the socket is open, and `on` outlives the call.
    let rc = unsafe {
        setsockopt(
            socket.as_raw_socket() as usize,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&raw const on).cast::<u8>(),
            size_of::<i32>() as i32,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
