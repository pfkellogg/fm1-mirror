//! The FM-1 over Wi-Fi (macOS and Linux): an fm1-base firmware with the mirror over Wi-Fi (device/mirror_wifi.c),
//! the FM-1 its own network (192.168.4.1). While this computer is on that network, a pair of virtual MIDI ports named
//! "FM-1 Wi-Fi" stands for it: what the app sends there goes to the FM-1 in UDP datagrams (port 5959), what the FM-1
//! sends comes out of it. So the rest of the app sees one more FM-1 and needs nothing else (screen, Big Knobs, Key
//! Lights, the keys playing it). Other apps see the ports too (a DAW can play the FM-1 over Wi-Fi).
//!
//! Each datagram from the FM-1 starts with a 16-bit number (little-endian, one more each), then its slice of the F0..F7
//! stream (a message may span two): the slices are put back together into whole messages here. A gap in the numbers:
//! the message being put together is dropped and the whole screen asked for again (at most twice a second); a number
//! already had (the radio sent it again): ignored.

use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT_NAME: &str = "FM-1 Wi-Fi";
const FM1: &str = "192.168.4.1:5959";

/// Whether the bridge is up (this computer on an FM-1's network).
pub static UP: AtomicBool = AtomicBool::new(false);
/// One more each time the ports are made again: a link opened on older ones is on ports that are gone, though the
/// name is the same (main.rs drops it).
pub static GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Watches for the FM-1's network every 2 seconds, and keeps the bridge up while this computer is on it.
pub fn start() {
    #[cfg(unix)]
    std::thread::Builder::new()
        .name("FM-1 Wi-Fi".into())
        .spawn(|| {
            let mut bridge: Option<unix::Bridge> = None;
            let mut off = 0u32; // looks in a row that found no FM-1 network (a Wi-Fi hiccup is not leaving it)
            loop {
                off = if on_fm1_network() { 0 } else { off + 1 };
                if off == 0 && bridge.as_ref().is_none_or(|b| b.dead()) {
                    bridge = unix::Bridge::open();
                    if bridge.is_some() {
                        GEN.fetch_add(1, Ordering::Relaxed);
                    }
                } else if off >= 3 {
                    bridge = None;
                }
                UP.store(bridge.is_some(), Ordering::Relaxed);
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .ok();
}

/// This computer has an address on the FM-1's network (the way to 192.168.4.1 leaves from 192.168.4.x).
fn on_fm1_network() -> bool {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect(FM1).map(|_| s))
        .and_then(|s| s.local_addr())
        .map(|a| a.ip().to_string().starts_with("192.168.4."))
        .unwrap_or(false)
}

/// A note's release (note off, or note on at 0), or all notes / sound off.
fn is_release(m: &[u8]) -> bool {
    match m {
        [s, _, v, ..] if s & 0xF0 == 0x90 => *v == 0,
        [s, ..] if s & 0xF0 == 0x80 => true,
        [s, c, ..] if s & 0xF0 == 0xB0 => *c == 120 || *c == 123,
        _ => false,
    }
}

/// Whole messages from the FM-1's numbered datagrams.
#[derive(Default)]
struct Stream {
    next: Option<u16>,
    part: Vec<u8>,
    inside: bool,
}

enum Got {
    /// A datagram already had.
    Again,
    /// Datagrams missing before this one (what was being put together is gone).
    Gap,
    Fine,
}

impl Stream {
    /// Feeds one datagram; whole messages go to `out`.
    fn feed(&mut self, d: &[u8], out: &mut impl FnMut(&[u8])) -> Got {
        if d.len() < 2 {
            return Got::Fine;
        }
        let n = u16::from_le_bytes([d[0], d[1]]);
        let mut got = Got::Fine;
        if let Some(want) = self.next {
            let ahead = n.wrapping_sub(want);
            if ahead >= 0x8000 {
                return Got::Again;
            }
            if ahead != 0 {
                self.part.clear();
                self.inside = false;
                got = Got::Gap;
            }
        }
        self.next = Some(n.wrapping_add(1));
        for &b in &d[2..] {
            if b == 0xF0 {
                self.part.clear();
                self.part.push(b);
                self.inside = true;
            } else if b >= 0xF8 {
                // real time: may come between any two bytes
            } else if self.inside && b == 0xF7 {
                self.part.push(b);
                self.inside = false;
                out(&self.part);
            } else if self.inside && b < 0x80 {
                self.part.push(b);
            } else {
                self.inside = false;
            }
        }
        got
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use midir::os::unix::{VirtualInput, VirtualOutput};
    use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput};

    pub struct Bridge {
        _to_fm1: MidiInputConnection<()>,
        stop: Arc<AtomicBool>,
        dead: Arc<AtomicBool>,
    }

    impl Bridge {
        pub fn open() -> Option<Bridge> {
            let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
            sock.connect(FM1).ok()?;
            sock.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
            let sock = Arc::new(sock);
            // what the FM-1 sends: out of a virtual source, for the app (and others) to read
            let from_fm1 = MidiOutput::new("FM-1 Big Screen Wi-Fi").ok()?.create_virtual(PORT_NAME).ok()?;
            // what the app sends: into a virtual destination, on to the FM-1
            let mut input = MidiInput::new("FM-1 Big Screen Wi-Fi").ok()?;
            input.ignore(Ignore::None);
            let s = sock.clone();
            let to_fm1 = input.create_virtual(PORT_NAME, move |_, m, _| {
                let r = s.send(m);
                if is_release(m) {
                    std::thread::sleep(Duration::from_millis(3)); // (a lost release leaves the note on: sent twice)
                    let _ = s.send(m);
                }
                if std::env::var_os("FM1_WIFI_LOG").is_some() { eprintln!("wifi out {} B {:?}", m.len(), r.err()); }
            }, ()).ok()?;
            let stop = Arc::new(AtomicBool::new(false));
            let dead = Arc::new(AtomicBool::new(false));
            let (st, dd) = (stop.clone(), dead.clone());
            let from_fm1 = Mutex::new(from_fm1);
            std::thread::Builder::new()
                .name("FM-1 Wi-Fi in".into())
                .spawn(move || {
                    let mut stream = Stream::default();
                    let mut buf = [0u8; 2048];
                    let mut refreshed = Instant::now() - Duration::from_secs(1);
                    while !st.load(Ordering::Relaxed) {
                        let n = match sock.recv(&mut buf) {
                            Ok(n) => n,
                            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                            // anything else (refused: nothing at 5959 yet; no route: the FM-1 restarting, a Wi-Fi
                            // hiccup): keep listening, the same ports; only leaving the network ends this
                            Err(_) => {
                                std::thread::sleep(Duration::from_millis(200));
                                continue;
                            }
                        };
                        let mut out = from_fm1.lock().unwrap();
                        let log = std::env::var_os("FM1_WIFI_LOG").is_some();
                        let got = stream.feed(&buf[..n], &mut |m| {
                            let r = out.send(m);
                            if log { eprintln!("wifi in msg {} B {:?}", m.len(), r.err()); }
                        });
                        if let Got::Gap = got {
                            if refreshed.elapsed() > Duration::from_millis(500) {
                                refreshed = Instant::now();
                                let _ = sock.send(&crate::fm1base::request(2));
                            }
                        }
                    }
                    dd.store(true, Ordering::Relaxed);
                })
                .ok()?;
            Some(Bridge { _to_fm1: to_fm1, stop, dead })
        }

        pub fn dead(&self) -> bool {
            self.dead.load(Ordering::Relaxed)
        }
    }

    impl Drop for Bridge {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_messages_across_datagrams_gaps_and_repeats() {
        let mut s = Stream::default();
        let mut got: Vec<Vec<u8>> = vec![];
        let mut out = |m: &[u8]| got.push(m.to_vec());
        assert!(matches!(s.feed(&[0, 0, 0xF0, 1, 2], &mut out), Got::Fine));
        assert!(matches!(s.feed(&[1, 0, 3, 0xF7, 0xF0, 9], &mut out), Got::Fine));
        assert!(matches!(s.feed(&[1, 0, 3, 0xF7], &mut out), Got::Again));
        assert!(matches!(s.feed(&[3, 0, 8, 0xF7, 0xF0, 5, 0xF7], &mut out), Got::Gap)); // (2 lost: the F0 9.. is gone)
        assert_eq!(got, vec![vec![0xF0, 1, 2, 3, 0xF7], vec![0xF0, 5, 0xF7]]);
    }
}
