//! Reachability probing of registered game servers.
//!
//! The meta sends an XPilot "contact" datagram to each registered server's
//! advertised address; a server that replies is reachable and is listed, one
//! that does not is hidden. This keeps unreachable servers (behind NAT or a
//! firewall) out of the list clients see.
//!
//! The probe packet and the ping/reply loop are ported from Piotr Kamisiński's
//! Python XPilot meta server (bloodspilot/metaserver, GPL-2.0), specifically
//! its `pinger.py`. See the Credits section of README.md.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;

/// Build the XPilot contact probe packet.
///
/// Ported from `pinger.py::create_ping_packet`. Layout (9 bytes):
///   magic (0x0000F4ED, big-endian) | 'p' | 0x00 | source port (big-endian) | 0x01
///
/// The low 16 bits of the XPilot contact magic are 0xF4ED (see
/// `src/common/pack.h` in the game source). A live server recognises the magic
/// and replies — with a real contact reply or, because the version bits are
/// zero here, a version-mismatch reply — either of which proves reachability.
pub fn contact_packet(source_port: u16) -> [u8; 9] {
    [
        0x00,
        0x00,
        0xF4,
        0xED,
        b'p',
        0x00,
        (source_port >> 8) as u8,
        (source_port & 0xFF) as u8,
        0x01,
    ]
}

/// Send one contact probe to `target` and wait up to `timeout` for any reply.
/// Returns the round-trip time if a datagram came back, else `None` (timeout).
pub async fn probe_once(target: SocketAddr, timeout: Duration) -> Option<Duration> {
    let bind: SocketAddr = match target {
        SocketAddr::V4(_) => "0.0.0.0:0".parse().unwrap(),
        SocketAddr::V6(_) => "[::]:0".parse().unwrap(),
    };
    let sock = UdpSocket::bind(bind).await.ok()?;
    let source_port = sock.local_addr().ok()?.port();
    let packet = contact_packet(source_port);

    let started = Instant::now();
    sock.send_to(&packet, target).await.ok()?;

    let mut buf = [0u8; 256];
    match tokio::time::timeout(timeout, sock.recv_from(&mut buf)).await {
        Ok(Ok(_)) => Some(started.elapsed()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_layout_matches_reference() {
        // source port 0x1234 -> big-endian 0x12, 0x34
        let p = contact_packet(0x1234);
        assert_eq!(
            p,
            [0x00, 0x00, 0xF4, 0xED, b'p', 0x00, 0x12, 0x34, 0x01]
        );
    }

    #[test]
    fn magic_low_16_bits_are_f4ed() {
        let p = contact_packet(0);
        let magic = u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
        assert_eq!(magic & 0xFFFF, 0xF4ED);
    }
}
