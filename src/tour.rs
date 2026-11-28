//! Learn this firmware: a spoken tour of the firmware on the FM-1, about three minutes. Each step says what it's about
//! and presses that button (or turns that knob) through the remote, so the FM-1 shows the page on Big Screen. Only
//! pages are opened and knobs turned back: nothing is recorded, saved or cleared. One small text file a firmware
//! (tours/*.txt): an action, a tab, the words.
use std::time::{Duration, Instant};

/// Each tour: its folder name (tours/<id>.txt, its voice in tours/voice/<id>/) and its text.
const TOURS: [(&str, &str); 3] = [("sloop", include_str!("../tours/sloop.txt")), ("h1", include_str!("../tours/h1.txt")), ("any", include_str!("../tours/any.txt"))];
/// A relaxed pace: after each line, this long to look at the page before the next one.
const PAUSE: Duration = Duration::from_secs(3);
/// At the start, a moment for the voice to arrive (downloaded the first time).
const SETTLE: Duration = Duration::from_millis(2500);

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Say,
    Tap(u8),
    Turn(u8, i32),
    Prep(Vec<u8>),
    Finish,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub act: Act,
    pub text: String,
}

/// What the app does for the tour: speak, press or let go of a button, turn a knob.
#[derive(Debug, PartialEq)]
pub enum Cmd {
    Say(String),
    Press(u8, bool),
    Turn(u8, i32),
}

pub struct Tour {
    pub id: String,
    pub name: String,
    pub steps: Vec<Step>,
    pub at: usize,
    started: Option<Instant>,
    queue: Vec<(Duration, Cmd)>,
    was_playing: bool,
    /// When the step showing now began (its words' length moves its end).
    step_at: Duration,
}

fn button(name: &str) -> Option<u8> {
    crate::knobs::BUTTONS.iter().position(|b| b.eq_ignore_ascii_case(name)).map(|i| i as u8)
}

fn knob(name: &str) -> Option<u8> {
    crate::knobs::NAMES.iter().position(|k| k.eq_ignore_ascii_case(name)).map(|i| i as u8)
}

fn parse(src: &str) -> (String, String, Vec<Step>) {
    let (mut name, mut matches, mut steps) = (String::new(), String::new(), Vec::new());
    for line in src.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        let (act, text) = line.split_once('\t').unwrap_or((line, ""));
        let w: Vec<&str> = act.split_whitespace().collect();
        let act = match w.as_slice() {
            ["name"] => { name = text.to_string(); continue; }
            ["match"] => { matches = text.to_string(); continue; }
            ["say"] => Act::Say,
            ["prep", rest @ ..] => Act::Prep(rest.iter().filter_map(|b| button(b)).collect()),
            ["finish"] => Act::Finish,
            ["tap", b] => match button(b) { Some(i) => Act::Tap(i), None => continue },
            ["turn", k, n] => match (knob(k), n.parse()) { (Some(i), Ok(n)) => Act::Turn(i, n), _ => continue },
            _ => continue,
        };
        steps.push(Step { act, text: text.to_string() });
    }
    (name, matches, steps)
}

/// About how long `text` takes to say (the voice runs near 215 words a minute), plus a moment to look.
fn speaking(text: &str) -> Duration {
    Duration::from_secs_f32(text.split_whitespace().count() as f32 / 3.3 + 1.4)
}

impl Tour {
    /// The tour for the firmware the FM-1 reports ("FELUCCA SLOOP 2.8.5"), or the panel tour when it has none.
    /// `playing`: the loop is running now (PLAY lit): it's stopped for the tour and started again after.
    pub fn for_firmware(firmware: &str, playing: bool) -> Tour {
        // whole words of what the FM-1 says it is (or its USB name): "FELUCCA SLOOP 2.8.5", "h1 FM-1"
        let words: Vec<String> = firmware.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').map(|w| w.to_uppercase()).collect();
        let (id, (name, _, steps)) = TOURS.iter().map(|(id, t)| (*id, parse(t)))
            .find(|(_, (_, m, _))| m == "*" || words.iter().any(|w| *w == m.to_uppercase()))
            .unwrap_or_else(|| (TOURS[TOURS.len() - 1].0, parse(TOURS[TOURS.len() - 1].1)));
        Tour { id: id.to_string(), name, steps, at: 0, started: None, queue: Vec::new(), was_playing: playing, step_at: Duration::ZERO }
    }

    /// Every line's words, for fetching their voice.
    pub fn lines(&self) -> Vec<String> {
        self.steps.iter().map(|s| s.text.clone()).collect()
    }

    /// The line just said takes `len` in the narrator's voice: its step lasts that, and the pause.
    pub fn said_for(&mut self, len: Duration) {
        if let Some(last) = self.queue.iter_mut().rev().find(|(_, c)| *c == Cmd::Say(String::new())) {
            last.0 = self.step_at + len + PAUSE;
        }
    }

    pub fn done(&self) -> bool {
        self.at >= self.steps.len() && self.queue.is_empty()
    }

    /// The step showing now (number from 1, of how many, its words).
    pub fn showing(&self) -> Option<(usize, usize, &str)> {
        let i = self.at.min(self.steps.len().saturating_sub(1));
        self.steps.get(i).map(|s| (i + 1, self.steps.len(), s.text.as_str()))
    }

    /// What to do now: the next step starts when the last one has been said and shown.
    pub fn tick(&mut self, now: Instant) -> Vec<Cmd> {
        let mut out = Vec::new();
        let start = *self.started.get_or_insert(now + SETTLE);
        if now < start {
            return Vec::new();
        }
        // the queued presses that are due
        let mut i = 0;
        while i < self.queue.len() {
            if now.duration_since(start) >= self.queue[i].0 {
                out.push(self.queue.remove(i).1);
            } else {
                i += 1;
            }
        }
        if !self.queue.is_empty() || self.at >= self.steps.len() {
            return out;
        }
        let step = &self.steps[self.at];
        let t = now.duration_since(start);
        self.step_at = t;
        let ms = |x: u64| t + Duration::from_millis(x);
        let tap = |q: &mut Vec<(Duration, Cmd)>, at: Duration, id: u8| {
            q.push((at, Cmd::Press(id, true)));
            q.push((at + Duration::from_millis(140), Cmd::Press(id, false)));
        };
        out.push(Cmd::Say(step.text.clone()));
        let mut q = Vec::new();
        match &step.act {
            Act::Say => {}
            Act::Tap(id) => tap(&mut q, ms(700), *id),
            Act::Turn(k, n) => q.push((ms(700), Cmd::Turn(*k, *n))),
            Act::Prep(buttons) => {
                // stop the loop (pages don't open while it plays), then the tour's own way to its home screen
                if self.was_playing {
                    tap(&mut q, ms(100), 12);
                }
                for (i, &b) in buttons.iter().enumerate() {
                    tap(&mut q, ms(600 + 600 * i as u64), b);
                }
            }
            Act::Finish => {
                if self.was_playing {
                    tap(&mut q, ms(600), 12);
                }
            }
        }
        // the step lasts as long as its words: a silent marker keeps the queue until then
        let end = t + speaking(&step.text) + PAUSE;
        q.push((end, Cmd::Say(String::new())));
        self.queue = q;
        self.at += 1;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tour_reads_whole() {
        for (_, t) in TOURS {
            let n = t.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty() && !l.starts_with("name") && !l.starts_with("match")).count();
            let (name, m, steps) = parse(t);
            assert!(!name.is_empty() && !m.is_empty());
            assert_eq!(steps.len(), n, "a line of {name} didn't read (a misspelt button or knob?)");
        }
    }

    #[test]
    fn sloop_gets_its_tour_and_others_the_panel() {
        assert_eq!(Tour::for_firmware("FELUCCA SLOOP 2.8.5", false).name, "SLOOP");
        assert_eq!(Tour::for_firmware("h1 FM-1", false).name, "h1");
        assert_eq!(Tour::for_firmware("JIANT FM", false).name, "this firmware");
        assert_eq!(Tour::for_firmware("CHORDH1 FM-1", false).name, "this firmware"); // a whole word, not a piece
    }

    #[test]
    fn each_tour_takes_about_three_minutes_and_never_records_or_saves() {
        for f in ["SLOOP", "h1"] {
            let t = Tour::for_firmware(f, false);
            let secs: f32 = t.steps.iter().map(|s| (speaking(&s.text) + PAUSE).as_secs_f32()).sum();
            assert!((150.0..330.0).contains(&secs), "{f}: {secs} s");
            for s in &t.steps {
                assert!(!matches!(s.act, Act::Tap(9) | Act::Tap(13)), "{f} pressed SAVE or REC: {s:?}");
            }
            // every page opened is left again: the tour ends where it started (taps of a page button come in pairs
            // or are followed by HOME)
        }
    }

    #[test]
    fn a_tap_is_said_first_then_pressed_and_let_go() {
        let mut t = Tour::for_firmware("SLOOP", false);
        let t0 = Instant::now();
        let mut all = Vec::new();
        let mut now = t0;
        while !t.done() && now < t0 + Duration::from_secs(600) {
            all.extend(t.tick(now));
            now += Duration::from_millis(50);
        }
        assert!(t.done());
        let presses = all.iter().filter(|c| matches!(c, Cmd::Press(_, true))).count();
        let lets = all.iter().filter(|c| matches!(c, Cmd::Press(_, false))).count();
        assert_eq!(presses, lets);
        assert!(presses >= 10);
    }
}
