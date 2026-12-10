// SLOOP's editor protocol (F0 7D 46 4C cmd args F7) from the command line: each stdin line is the hex of
// "cmd args..." (no header, no F7); the reply's "cmd args..." comes back as one hex line ("TIMEOUT" after 4 s).
use std::io::BufRead;
use std::sync::mpsc;
use std::time::Duration;

fn main() {
    let mut input = midir::MidiInput::new("sloopsx").unwrap();
    input.ignore(midir::Ignore::None);
    let output = midir::MidiOutput::new("sloopsx").unwrap();
    let is_fm1 = |n: String| n.contains("FM1") || n.contains("FM-1") || n.contains("Felucca");
    let ip = input.ports().into_iter().find(|p| is_fm1(input.port_name(p).unwrap())).expect("no FM-1 in");
    let op = output.ports().into_iter().find(|p| is_fm1(output.port_name(p).unwrap())).expect("no FM-1 out");
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let _c = input
        .connect(&ip, "in", move |_, m, _| {
            if m.len() >= 6 && m[0] == 0xf0 && m[1] == 0x7d && m[2] == 0x46 && m[3] == 0x4c {
                let _ = tx.send(m[4..m.len() - 1].to_vec());
            }
        }, ())
        .unwrap();
    let mut out = output.connect(&op, "out").unwrap();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let b: Vec<u8> = line.split_whitespace().map(|h| u8::from_str_radix(h, 16).unwrap()).collect();
        if b.is_empty() { continue; }
        while rx.try_recv().is_ok() {}
        let mut f = vec![0xf0, 0x7d, 0x46, 0x4c];
        f.extend(&b);
        f.push(0xf7);
        out.send(&f).unwrap();
        let mut answer = None;
        let until = std::time::Instant::now() + Duration::from_secs(4);
        while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(r) if r.first() == Some(&b[0]) => { answer = Some(r); break; }
                Ok(_) => continue, // a push frame
                Err(_) => break,
            }
        }
        match answer {
            Some(r) => println!("{}", r.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")),
            None => println!("TIMEOUT"),
        }
    }
}
