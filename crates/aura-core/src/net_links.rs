//! Who a peer-to-peer service is connected with right now, by the system's
//! own TCP table: the connections other people opened to its listen port
//! (they reach us, so that port is open from outside) and the ones it opened
//! to them. Read on demand; nothing is kept.

/// The service's live connections to other people.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Links {
    /// Opened by others to the listen port.
    pub incoming: usize,
    /// Opened by the service to others.
    pub outgoing: usize,
}

/// One row of the TCP table, as counted here.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub listening: bool,
    pub established: bool,
    pub local_port: u16,
    /// The far end is this machine itself.
    pub remote_loopback: bool,
    pub remote_port: u16,
    pub pid: u32,
}

/// Counts the links of whoever listens on `listen_port` (IPv4, TCP), not
/// those to the ports in `skip_remote` (a network's own server) or to this
/// machine. `None`: nobody listens there, or the table cannot be read here.
pub fn links(listen_port: u16, skip_remote: &[u16]) -> Option<Links> {
    count(&table()?, listen_port, skip_remote)
}

/// The counting itself, on a table already read.
pub fn count(rows: &[Row], listen_port: u16, skip_remote: &[u16]) -> Option<Links> {
    let pid = rows.iter().find(|r| r.listening && r.local_port == listen_port)?.pid;
    let mut l = Links::default();
    for r in rows.iter().filter(|r| r.established && r.pid == pid && !r.remote_loopback) {
        if r.local_port == listen_port {
            l.incoming += 1;
        } else if !skip_remote.contains(&r.remote_port) {
            l.outgoing += 1;
        }
    }
    Some(l)
}

#[cfg(windows)]
fn table() -> Option<Vec<Row>> {
    use winapi::shared::iprtrmib::TCP_TABLE_OWNER_PID_ALL;
    use winapi::shared::tcpmib::{MIB_TCPROW_OWNER_PID, MIB_TCP_STATE_ESTAB, MIB_TCP_STATE_LISTEN};
    use winapi::shared::ws2def::AF_INET;
    use winapi::um::iphlpapi::GetExtendedTcpTable;
    const NO_ERROR: u32 = 0;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    let mut size: u32 = 0;
    // The first call says how big the table is; it may grow before the
    // second, so a few tries with room to spare.
    for _ in 0..4 {
        let mut buf = vec![0u32; (size as usize / 4) + 256];
        let mut have = (buf.len() * 4) as u32;
        // SAFETY: `buf` is `have` bytes, u32-aligned; the call writes a
        // MIB_TCPTABLE_OWNER_PID (a u32 count, then rows of six u32) into it.
        let r = unsafe { GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut have, 0, AF_INET as u32, TCP_TABLE_OWNER_PID_ALL, 0) };
        if r == ERROR_INSUFFICIENT_BUFFER {
            size = have + 4096;
            continue;
        }
        if r != NO_ERROR {
            return None;
        }
        let n = buf[0] as usize;
        let words = std::mem::size_of::<MIB_TCPROW_OWNER_PID>() / 4;
        if buf.len() < 1 + n * words {
            return None;
        }
        let port = |w: u32| u16::from_be(w as u16);
        return Some(
            (0..n)
                .map(|i| {
                    let w = &buf[1 + i * words..1 + (i + 1) * words];
                    Row {
                        listening: w[0] == MIB_TCP_STATE_LISTEN,
                        established: w[0] == MIB_TCP_STATE_ESTAB,
                        local_port: port(w[2]),
                        // The address is in network order: its first byte is lowest.
                        remote_loopback: w[3] & 0xff == 127,
                        remote_port: port(w[4]),
                        pid: w[5],
                    }
                })
                .collect(),
        );
    }
    None
}

#[cfg(not(windows))]
fn table() -> Option<Vec<Row>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: &str, local: u16, remote: u16, loopback: bool, pid: u32) -> Row {
        Row { listening: state == "L", established: state == "E", local_port: local, remote_loopback: loopback, remote_port: remote, pid }
    }

    #[test]
    fn others_to_our_port_are_incoming_ours_to_them_outgoing_the_server_and_this_machine_neither() {
        let rows = [
            row("L", 50300, 0, false, 7),
            row("E", 50300, 61001, false, 7),
            row("E", 50300, 61002, false, 7),
            row("E", 60001, 50300, false, 7),
            row("E", 60002, 2271, false, 7),   // the network's server
            row("E", 5130, 60500, true, 7),    // its own web page, from here
            row("E", 60003, 443, false, 9),    // another program
            row("W", 60004, 50300, false, 7),  // closing
        ];
        assert_eq!(count(&rows, 50300, &[2242, 2271]), Some(Links { incoming: 2, outgoing: 1 }));
        assert_eq!(count(&rows, 50400, &[]), None, "nobody listens there");
    }

    #[cfg(windows)]
    #[test]
    fn the_table_reads() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let _c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let rows = table().expect("the TCP table");
        let me = std::process::id();
        assert!(rows.iter().any(|r| r.listening && r.local_port == port && r.pid == me));
        // A link from this machine is not counted.
        assert_eq!(links(port, &[]), Some(Links::default()));
    }
}
