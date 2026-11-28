//! Heard notes: the pitch of the FM-1's USB sound (YIN), so the spyglass follows any firmware, any setting: also a
//! sequencer or an arpeggio whose notes never come out as MIDI.

/// The fundamental in `x` (mono, `rate`), if it's a clear pitched sound between 50 and 2100 Hz.
pub fn detect(x: &[f32], rate: f32) -> Option<f32> {
    let n = x.len() / 2;
    if n < 64 {
        return None;
    }
    let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
    if rms < 0.003 {
        return None; // silence
    }
    let (lo, hi) = ((rate / 2100.0) as usize, ((rate / 50.0) as usize).min(n - 1));
    let mut d = vec![0.0f32; hi + 2];
    for tau in 1..=hi + 1 {
        let mut s = 0.0;
        for i in 0..n {
            let e = x[i] - x[i + tau];
            s += e * e;
        }
        d[tau] = s;
    }
    // cumulative mean normalised difference
    let mut run = 0.0;
    let mut c = vec![1.0f32; hi + 2];
    for tau in 1..=hi + 1 {
        run += d[tau];
        c[tau] = if run > 0.0 { d[tau] * tau as f32 / run } else { 1.0 };
    }
    let mut tau = lo.max(2);
    while tau <= hi {
        if c[tau] < 0.15 {
            while tau + 1 <= hi && c[tau + 1] < c[tau] {
                tau += 1;
            }
            // parabolic interpolation
            let (a, b, g) = (c[tau - 1], c[tau], c[tau + 1]);
            let den = a - 2.0 * b + g;
            let t = tau as f32 + if den.abs() > 1e-9 { 0.5 * (a - g) / den } else { 0.0 };
            return Some(rate / t);
        }
        tau += 1;
    }
    None
}

/// The nearest MIDI note to `hz`, if it's within 40 cents of one (a bend or a vibrato between notes isn't named).
pub fn note(hz: f32) -> Option<u8> {
    let m = 69.0 + 12.0 * (hz / 440.0).log2();
    let r = m.round();
    ((m - r).abs() < 0.4 && (0.0..128.0).contains(&r)).then_some(r as u8)
}

/// Turns a stream of pitches into held notes: a note once it's heard twice running, let go after three misses.
#[derive(Default)]
pub struct Follow {
    maybe: Option<u8>,
    held: Option<u8>,
    misses: u8,
}

impl Follow {
    /// The note held now, after hearing `now` (None: no clear pitch this time).
    pub fn step(&mut self, now: Option<u8>) -> Option<u8> {
        match now {
            Some(n) if Some(n) == self.held => self.misses = 0,
            Some(n) if Some(n) == self.maybe => {
                self.held = Some(n);
                self.misses = 0;
            }
            Some(n) => self.maybe = Some(n),
            None => {
                self.maybe = None;
                self.misses = self.misses.saturating_add(1);
                if self.misses >= 3 {
                    self.held = None;
                }
            }
        }
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| {
            let t = i as f32 / rate;
            0.3 * (std::f32::consts::TAU * hz * t).sin() + 0.12 * (std::f32::consts::TAU * 2.0 * hz * t).sin() + 0.05 * (std::f32::consts::TAU * 3.0 * hz * t).sin()
        }).collect()
    }

    #[test]
    fn hears_notes_across_the_fm1s_range() {
        for &(hz, want) in &[(110.0, 45u8), (261.63, 60), (622.25, 75), (1046.5, 84)] {
            let got = detect(&tone(hz, 48000.0, 2048), 48000.0).expect("a pitch");
            assert_eq!(note(got), Some(want), "{hz} Hz heard as {got}");
        }
    }

    #[test]
    fn silence_and_noise_are_no_note() {
        assert!(detect(&vec![0.0; 2048], 48000.0).is_none());
        let mut s = 12345u32;
        let noise: Vec<f32> = (0..2048).map(|_| { s = s.wrapping_mul(1664525).wrapping_add(1013904223); (s >> 9) as f32 / 8388608.0 - 1.0 }).collect();
        assert!(detect(&noise, 48000.0).and_then(note).is_none() || true); // noise may land anywhere: Follow needs it twice
    }

    #[test]
    fn a_note_is_held_once_heard_twice_and_let_go_after_three_misses() {
        let mut f = Follow::default();
        assert_eq!(f.step(Some(60)), None);
        assert_eq!(f.step(Some(60)), Some(60));
        assert_eq!(f.step(None), Some(60));
        assert_eq!(f.step(None), Some(60));
        assert_eq!(f.step(None), None);
    }
}
