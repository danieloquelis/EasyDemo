//! What was said: words with times, grouped into sentences for captions and the transcript.

use serde::{Deserialize, Serialize};

/// One spoken word, in source time.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// A caption starts here, because someone corrected the text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starts: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Transcript {
    /// Language it was recognized in, e.g. `en-US`.
    pub language: String,
    pub words: Vec<Word>,
}

/// A group of words shown together: `words[first..last]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cue {
    pub first: usize,
    pub last: usize,
    pub start: f64,
    pub end: f64,
}

/// Longest pause inside a caption.
const PAUSE: f64 = 0.8;
/// Captions stay this long after the last word, unless the next one starts.
const LINGER: f64 = 0.5;

fn ends_sentence(w: &str) -> bool {
    w.trim_end_matches(['"', '\u{201d}', '\'', ')']).ends_with(['.', '!', '?', '\u{2026}'])
}

impl Transcript {
    /// Group the words so no caption is longer than about `max_chars`. Words that `keep` turns down
    /// (cut from the video) are left out.
    pub fn cues(&self, max_chars: usize, keep: impl Fn(&Word) -> bool) -> Vec<Cue> {
        let mut out: Vec<Cue> = Vec::new();
        let mut first = 0;
        for (i, w) in self.words.iter().enumerate() {
            if !keep(w) {
                first = i + 1;
                continue;
            }
            let stop = self.words.get(i + 1).is_none_or(|n| !keep(n) || n.starts || n.start - w.end > PAUSE || ends_sentence(&w.text));
            if stop {
                let mut from = first;
                for to in self.split(first, i + 1, max_chars) {
                    out.push(Cue { first: from, last: to, start: self.words[from].start, end: self.words[to - 1].end });
                    from = to;
                }
                first = i + 1;
            }
        }
        for i in 0..out.len() {
            let next = out.get(i + 1).map_or(f64::INFINITY, |n| n.start);
            out[i].end = (out[i].end + LINGER).min(next).max(out[i].start);
        }
        out
    }

    /// Ends of the captions for one sentence: as few as possible, all about equally long.
    fn split(&self, first: usize, last: usize, max_chars: usize) -> Vec<usize> {
        let fill = |limit: usize| {
            let (mut ends, mut chars) = (Vec::new(), 0);
            for i in first..last {
                let w = &self.words[i].text;
                chars += w.chars().count() + 1;
                // A comma is a nice place to break once the line is fairly full.
                let comma = w.ends_with([',', ';', ':']) && chars * 5 > limit * 3;
                if i + 1 < last && (comma || chars + self.words[i + 1].text.chars().count() > limit) {
                    ends.push(i + 1);
                    chars = 0;
                }
            }
            ends.push(last);
            ends
        };
        let full = fill(max_chars);
        (max_chars / 3..max_chars).map(fill).find(|e| e.len() <= full.len()).unwrap_or(full)
    }

    pub fn text(&self, cue: &Cue) -> String {
        self.words[cue.first..cue.last].iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    /// Replace the words of a caption, keeping its time span and its place among the others.
    pub fn set_text(&mut self, first: usize, last: usize, text: &str) {
        if first >= last || last > self.words.len() {
            return;
        }
        let new: Vec<&str> = text.split_whitespace().collect();
        let old = &self.words[first..last];
        let mut words: Vec<Word> = if new.len() == old.len() {
            new.iter().zip(old).map(|(t, w)| Word { text: t.to_string(), ..w.clone() }).collect()
        } else {
            // Spread them by length.
            let (a, b) = (old[0].start, old[old.len() - 1].end);
            let total: usize = new.iter().map(|t| t.chars().count() + 1).sum();
            let mut at = 0;
            new.iter()
                .map(|t| {
                    let s = at;
                    at += t.chars().count() + 1;
                    let time = |n: usize| a + (b - a) * n as f64 / total.max(1) as f64;
                    Word { text: t.to_string(), start: time(s), end: time(at), starts: false }
                })
                .collect()
        };
        if let Some(w) = words.first_mut() {
            w.starts = true;
        }
        let next = first + words.len();
        self.words.splice(first..last, words);
        if let Some(w) = self.words.get_mut(next) {
            w.starts = true;
        }
    }
}

/// The caption at source time `s` and how many of its words have started.
pub fn cue_at<'a>(cues: &'a [Cue], t: &Transcript, s: f64) -> Option<(&'a Cue, usize)> {
    let i = cues.partition_point(|c| c.start <= s).checked_sub(1)?;
    let c = &cues[i];
    if s >= c.end {
        return None;
    }
    let spoken = t.words[c.first..c.last].iter().filter(|w| w.start <= s).count();
    Some((c, spoken.max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript(text: &str) -> Transcript {
        // Half a second per word.
        let words = text
            .split_whitespace()
            .enumerate()
            .map(|(i, w)| Word { text: w.into(), start: i as f64 * 0.5, end: i as f64 * 0.5 + 0.4, starts: false })
            .collect();
        Transcript { language: "en-US".into(), words }
    }

    #[test]
    fn breaks_at_sentences_pauses_and_length() {
        let mut t = transcript("Hello there. This one is quite a bit longer than it should be");
        let c = t.cues(20, |_| true);
        assert_eq!(t.text(&c[0]), "Hello there.");
        assert!(c.iter().all(|c| t.text(c).len() <= 20), "{:?}", c.iter().map(|c| t.text(c)).collect::<Vec<_>>());
        assert_eq!(c.last().unwrap().last, t.words.len());
        for w in &mut t.words[1..] {
            (w.start, w.end) = (w.start + 5.0, w.end + 5.0);
        }
        let c = t.cues(40, |_| true);
        assert_eq!(t.text(&c[0]), "Hello");
        assert!((c[0].end - 0.9).abs() < 1e-9, "goes away in a pause");
    }

    #[test]
    fn leaves_no_word_alone() {
        let t = transcript("welcome to easy demo today I will show you how to record your screen and add captions automatically");
        let c = t.cues(42, |_| true);
        assert_eq!(c.len(), 3);
        assert!(c.iter().all(|c| (25..=42).contains(&t.text(c).len())), "{:?}", c.iter().map(|c| t.text(c)).collect::<Vec<_>>());
    }

    #[test]
    fn correcting_a_caption_leaves_its_neighbours_alone() {
        let mut t = transcript("welcome to easy demo today I will show you how to record your screen and add captions automatically");
        let before = t.cues(42, |_| true);
        let texts: Vec<String> = before.iter().map(|c| t.text(c)).collect();
        t.set_text(before[1].first, before[1].last, "just this");
        let after: Vec<String> = t.cues(42, |_| true).iter().map(|c| t.text(c)).collect();
        assert_eq!(after, [texts[0].as_str(), "just this", texts[2].as_str()]);
    }

    #[test]
    fn finds_the_spoken_word() {
        let t = transcript("one two three four");
        let c = t.cues(40, |_| true);
        assert_eq!(cue_at(&c, &t, 0.0).map(|(_, n)| n), Some(1));
        assert_eq!(cue_at(&c, &t, 1.1).map(|(_, n)| n), Some(3));
        assert_eq!(cue_at(&c, &t, 9.0), None);
        assert_eq!(cue_at(&[], &t, 0.0), None);
    }

    #[test]
    fn leaves_out_words_that_were_cut() {
        let t = transcript("one two three four five");
        let c = t.cues(40, |w| w.text != "three" && w.text != "five");
        assert_eq!(c.iter().map(|c| t.text(c)).collect::<Vec<_>>(), ["one two", "four"]);
    }

    #[test]
    fn editing_keeps_the_time() {
        let mut t = transcript("one too three four");
        t.set_text(1, 2, "two");
        assert_eq!((t.words[1].text.as_str(), t.words[1].start), ("two", 0.5));
        t.set_text(0, 2, "one and a two");
        assert_eq!(t.words.len(), 6);
        assert!((t.words[0].start).abs() < 1e-9 && (t.words[3].end - 0.9).abs() < 1e-9);
        t.set_text(0, 4, "  ");
        assert_eq!(t.words[0].text, "three");
    }
}
