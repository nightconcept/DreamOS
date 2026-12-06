//! Listening sockets. By default for `localhost`: one on `127.0.0.1` and one
//! on `[::1]`. With `--host <addr>`: one on exactly that address.

use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use socket2::{Domain, Socket, Type};
use tokio::net::TcpListener;

// How a port is chosen
//
// Dream binds `127.0.0.1:<p>` first, then `[::1]:<p>`. Each bind is strict
// first: it fails if any other socket holds the port on that address or on a
// wildcard (see `listen_with`). A strict bind can also fail when the port is
// held only by TIME_WAIT leftovers of dream's own earlier connections, after
// a restart. Then dream probes, and if nothing listens it binds again in a
// way that may reuse the port. So a restarted `dream up` keeps its port.
//
// The probe connects only to the address whose strict bind failed:
// - It must not reach dream's own sockets. The `[::1]` bind runs after dream
//   already listens on `127.0.0.1:<p>`, so probing `127.0.0.1` there would
//   always say "taken", and a restart after a browser client on `localhost`
//   (macOS browsers use `[::1]`) would move to port+1.
// - It still finds every live listener that can share the port with us. A
//   listener on `127.0.0.1`, `0.0.0.0` or a dual-stack `[::]` blocks the
//   strict `127.0.0.1` bind and accepts on `127.0.0.1`. A listener on `[::1]`
//   or on `[::]` (dual-stack or v6-only) blocks the strict `[::1]` bind and
//   accepts on `[::1]`. A v6-only `[::]` or a `[::1]` listener does not
//   conflict with `127.0.0.1`, and the `[::1]` step catches it.
// - Windows breaks the "strict bind sees wildcards" rule above in one case.
//   Its bind table ("Using SO_REUSEADDR and SO_EXCLUSIVEADDRUSE",
//   https://learn.microsoft.com/en-us/windows/win32/winsock/using-so-reuseaddr-and-so-exclusiveaddruse)
//   says that when the first socket binds a wildcard with default options or
//   `SO_REUSEADDR`, a second bind of a specific address with
//   `SO_EXCLUSIVEADDRUSE` succeeds for the same user. So a strict
//   `127.0.0.1:<p>` bind succeeds next to another process's `0.0.0.0:<p>`
//   listener, and no probe runs. On Windows, before each strict bind, dream
//   therefore binds the wildcard of the same family (`0.0.0.0` or `[::]`,
//   v6-only) plainly and closes it at once (`wildcard_held`). The same table
//   says that plain wildcard bind fails with INUSE if any socket holds that
//   wildcard (default, `SO_REUSEADDR` or `SO_EXCLUSIVEADDRUSE`), for the same
//   user or another one, and succeeds next to sockets on specific addresses.
//   A dual-stack `[::]` socket holds the port on both stacks (same page), so
//   the `0.0.0.0` check catches it. If that bind fails with INUSE, a probe on
//   the family's loopback confirms a listener, so a failure for any other
//   reason does not cost the port. This check costs one bind, no probe.
//   TIME_WAIT leftovers of a restart sit on specific addresses (`127.0.0.1`,
//   `::1`). If they ever failed the wildcard bind, the probe finds no
//   listener, so the restart path (below) still keeps the port.
// We do not probe all addresses before binding anything: that would put a
// probe (about 2 s per address on Windows) on every start. Strict bind first
// keeps the common path free of probes.
//
// A successful connect, or a timeout, means "taken" (a full backlog times
// out). A refusal means "free".
//
// The timeout depends on how fast the OS refuses:
// - macOS and Linux refuse a loopback connect at once, so 500 ms is plenty.
// - Windows does not: with no listener, the stack retries the SYN after each
//   RST and reports a refusal only after about 2 s. A short timeout would
//   read a free port as taken and a restarted dream would move to port+1.
//   So Windows waits 3 s. That time is only spent when the strict bind has
//   already failed with AddrInUse (or the wildcard check above failed).
// - Windows: dream's own listener (after the plain fallback bind) has no
//   `SO_EXCLUSIVEADDRUSE`. Another process could share the port only if it
//   set `SO_REUSEADDR`, and any socket in LISTEN completes the probe
//   handshake, so a live listener is found first. Accepted for a dev tool.
//   The strict bind uses `SO_EXCLUSIVEADDRUSE`
//   (https://learn.microsoft.com/en-us/windows/win32/winsock/so-exclusiveaddruse),
//   which fails while dream's own earlier connections on the port are still
//   active (TIME_WAIT), as the bind-table page says. That is why the
//   restart path probes and then binds plainly.
#[cfg(windows)]
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
#[cfg(not(windows))]
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

/// The sockets Dream listens on, and the port they share.
pub struct Listeners {
    /// `127.0.0.1` by default, or the `--host` address.
    pub first: TcpListener,
    /// `[::1]` by default. `None` with `--host`, or when the host has no IPv6
    /// loopback.
    pub second: Option<TcpListener>,
    pub port: u16,
}

/// Listen on exactly `host:<port>` (the `--host` flag), or on the next free
/// port if it is taken. Port 0 lets the OS pick. The strict bind and the
/// probe work as for loopback (see the comment at the top); a wildcard
/// address is probed on the loopback address of its family.
pub async fn bind_host(host: IpAddr, port: u16) -> Result<Listeners, String> {
    let mut candidate = port;
    loop {
        let retry = candidate != 0 && candidate < u16::MAX;
        let addr = SocketAddr::new(host, candidate);
        let first = match listen(addr) {
            Ok(listener) => listener,
            Err(e) if retry && taken(&e) => {
                candidate += 1;
                continue;
            }
            Err(e) => return Err(format!("cannot listen on {addr} (asked for {port}): {e}")),
        };
        let port = first
            .local_addr()
            .map_err(|e| format!("cannot read the listening address: {e}"))?
            .port();
        return Ok(Listeners {
            first,
            second: None,
            port,
        });
    }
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
        return Ok(Listeners {
            first: v4,
            second: v6,
            port: got,
        });
    }
}

/// Windows reports ports reserved by the system as access denied.
fn taken(e: &io::Error) -> bool {
    matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied)
}

/// Bind strictly first. If the port is in use but nothing listens on `addr`
/// (only TIME_WAIT leftovers from a previous run), bind again in a way that
/// may reuse it. A restarted `dream up` then keeps its port.
fn listen(addr: SocketAddr) -> io::Result<TcpListener> {
    #[cfg(windows)]
    if let Some(wildcard) = wildcard_held(addr) {
        return Err(io::Error::new(
            ErrorKind::AddrInUse,
            format!("the port is held on {wildcard}"),
        ));
    }
    match listen_with(addr, true) {
        Err(e) if e.kind() == ErrorKind::AddrInUse && !has_listener(addr) => {
            listen_with(addr, false)
        }
        other => other,
    }
}

/// True if something accepts connections on `addr`. A listener on a wildcard
/// address of the same family accepts them too. A probe that times out
/// counts as a listener: the port stays taken. Only probe an address dream
/// itself does not listen on yet (see the comment at the top).
fn has_listener(addr: SocketAddr) -> bool {
    // A wildcard address cannot be connected to everywhere (Windows refuses
    // it): ask its family's loopback, which a wildcard listener accepts on.
    let addr = match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, addr.port()))
        }
        IpAddr::V6(ip) if ip.is_unspecified() => {
            SocketAddr::from((Ipv6Addr::LOCALHOST, addr.port()))
        }
        _ => addr,
    };
    match TcpStream::connect_timeout(&addr, PROBE_TIMEOUT) {
        Ok(_) => true,
        // Refused: nothing accepted.
        Err(e) => matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock),
    }
}

/// Windows only: if another socket holds the wildcard address of `addr`'s
/// family on its port, return that wildcard address. A strict bind of a
/// specific address does not see such a socket on Windows (see the comment at
/// the top), so ask with a plain bind of the wildcard itself. The test socket
/// is closed at once. A plain wildcard bind can also fail for reasons that are
/// not a listener; then only a listener that answers on loopback counts.
#[cfg(windows)]
fn wildcard_held(addr: SocketAddr) -> Option<SocketAddr> {
    if addr.port() == 0 || addr.ip().is_unspecified() {
        return None;
    }
    let ip = match addr {
        SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    let wildcard = SocketAddr::new(ip, addr.port());
    let socket = Socket::new(Domain::for_address(wildcard), Type::STREAM, None).ok()?;
    if wildcard.is_ipv6() {
        socket.set_only_v6(true).ok()?;
    }
    match socket.bind(&wildcard.into()) {
        Ok(()) => None,
        // WSAEACCES: the holder set `SO_EXCLUSIVEADDRUSE`, or the port is
        // reserved by the system.
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Some(wildcard),
        Err(e) if e.kind() == ErrorKind::AddrInUse && has_listener(wildcard) => Some(wildcard),
        // Free, or no stack for this family: the strict bind decides.
        Err(_) => None,
    }
}

/// `strict` binds so that a second socket cannot share a port with a wildcard
/// one: no `SO_REUSEADDR` on BSD and macOS, `SO_EXCLUSIVEADDRUSE` on Windows.
/// Otherwise `SO_REUSEADDR` goes on for Unix. Windows then binds plainly,
/// which it allows over TIME_WAIT. Only call that when nothing listens.
fn listen_with(addr: SocketAddr, strict: bool) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, None)?;
    if addr.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    // Linux checks for a listener, so it is safe there and avoids TIME_WAIT
    // failures after a quick restart.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let _ = strict;
        socket.set_reuse_address(true)?;
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
    if !strict {
        socket.set_reuse_address(true)?;
    }
    #[cfg(windows)]
    if strict {
        exclusive_addr_use(&socket)?;
    }
    #[cfg(not(any(unix, windows)))]
    let _ = strict;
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
