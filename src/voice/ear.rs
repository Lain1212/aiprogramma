use earshot::{Detector, FRAME_SIZE};
use std::collections::VecDeque;

pub const RATE: u32 = 16_000;

const LEAD: usize = frames(0.4);
const RECENT: usize = 8;
const STARTS: usize = 5;
const TAIL: usize = frames(0.25);
const LEAST: usize = frames(0.15);

const fn frames(seconds: f32) -> usize {
    (seconds * RATE as f32) as usize / FRAME_SIZE
}

#[derive(Clone, Copy, Debug)]
pub struct Patience {
    pub start: Option<f32>,
    pub pause: f32,
    pub longest: f32,
}

#[derive(Debug, PartialEq)]
pub enum Caught {
    Phrase(Vec<i16>),
    Silence,
}

pub struct Ear {
    detector: Box<Detector>,
    patience: Patience,
    rest: Vec<i16>,
    heard: VecDeque<Vec<i16>>,
    recent: VecDeque<bool>,
    speaking: bool,
    voiced: usize,
    quiet: usize,
    waited: usize,
}

impl Ear {
    pub fn new(patience: Patience) -> Self {
        Self {
            detector: Detector::default_boxed(),
            patience,
            rest: Vec::new(),
            heard: VecDeque::new(),
            recent: VecDeque::new(),
            speaking: false,
            voiced: 0,
            quiet: 0,
            waited: 0,
        }
    }

    pub fn push(&mut self, samples: &[i16]) -> Option<Caught> {
        self.rest.extend_from_slice(samples);
        while self.rest.len() >= FRAME_SIZE {
            let frame: Vec<i16> = self.rest.drain(..FRAME_SIZE).collect();
            let voice = self.detector.predict(&frame[..]).is_voice();
            let caught = self.step(frame, voice);
            if caught.is_some() {
                return caught;
            }
        }
        None
    }

    pub fn finish(&mut self) -> Caught {
        let enough = self.voiced >= LEAST;
        let mut frames = std::mem::take(&mut self.heard);
        frames.truncate(frames.len().saturating_sub(self.quiet.saturating_sub(TAIL)));
        self.recent.clear();
        (self.speaking, self.voiced, self.quiet, self.waited) = (false, 0, 0, 0);
        if enough { Caught::Phrase(frames.into_iter().flatten().collect()) } else { Caught::Silence }
    }

    fn step(&mut self, frame: Vec<i16>, voice: bool) -> Option<Caught> {
        self.heard.push_back(frame);
        self.recent.push_back(voice);
        if self.recent.len() > RECENT {
            self.recent.pop_front();
        }
        if !self.speaking {
            self.waited += 1;
            let voiced = self.recent.iter().filter(|v| **v).count();
            if voiced >= STARTS {
                (self.speaking, self.voiced, self.quiet) = (true, voiced, 0);
                return None;
            }
            if self.heard.len() > LEAD {
                self.heard.pop_front();
            }
            let bored = self.patience.start.is_some_and(|wait| self.waited >= frames(wait));
            return bored.then(|| self.finish());
        }
        if voice {
            self.voiced += 1;
            self.quiet = 0;
        } else {
            self.quiet += 1;
        }
        let ended = self.quiet >= frames(self.patience.pause)
            || self.heard.len() >= frames(self.patience.longest);
        if !ended {
            return None;
        }
        match self.finish() {
            Caught::Silence => None,
            phrase => Some(phrase),
        }
    }
}

/// Делит запись на фразы: длинную движок целиком не разберёт.
pub fn phrases(samples: &[i16], patience: Patience) -> Vec<Vec<i16>> {
    let mut ear = Ear::new(patience);
    let mut found = Vec::new();
    let mut next = ear.push(samples);
    while let Some(caught) = next {
        if let Caught::Phrase(phrase) = caught {
            found.push(phrase);
        }
        next = ear.push(&[]);
    }
    if let Caught::Phrase(phrase) = ear.finish() {
        found.push(phrase);
    }
    found
}

pub fn loudness(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.;
    }
    let sum: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum();
    let level = 20. * ((sum / samples.len() as f64).sqrt().max(1.) / 32_768.).log10();
    ((level as f32 + 55.) / 40.).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATIENCE: Patience = Patience { start: Some(2.), pause: 0.8, longest: 6. };

    fn feed(ear: &mut Ear, voice: bool, seconds: f32) -> Option<Caught> {
        (0..frames(seconds)).find_map(|_| ear.step(vec![i16::from(voice); FRAME_SIZE], voice))
    }

    fn seconds(caught: Option<Caught>) -> f32 {
        let Some(Caught::Phrase(samples)) = caught else { panic!("нет фразы: {caught:?}") };
        samples.len() as f32 / RATE as f32
    }

    #[test]
    fn a_phrase_ends_with_a_pause_and_keeps_its_edges() {
        let mut ear = Ear::new(PATIENCE);
        assert_eq!(feed(&mut ear, false, 1.), None);
        assert_eq!(feed(&mut ear, true, 1.5), None);
        assert_eq!(feed(&mut ear, false, 0.5), None);
        assert_eq!(feed(&mut ear, true, 1.), None);
        let length = seconds(feed(&mut ear, false, 1.));
        assert!((3.4..3.8).contains(&length), "{length}");
    }

    #[test]
    fn silence_and_clicks_are_not_speech() {
        let mut ear = Ear::new(PATIENCE);
        assert_eq!(feed(&mut ear, false, 3.), Some(Caught::Silence));
        let mut ear = Ear::new(PATIENCE);
        assert_eq!(feed(&mut ear, true, 0.05), None);
        assert_eq!(feed(&mut ear, false, 1.5), None);
        assert_eq!(ear.finish(), Caught::Silence);
    }

    #[test]
    fn endless_noise_is_cut_and_a_key_ends_the_phrase_at_once() {
        let mut ear = Ear::new(PATIENCE);
        let length = seconds(feed(&mut ear, true, 9.));
        assert!((5.9..6.1).contains(&length), "{length}");
        assert_eq!(feed(&mut ear, true, 1.), None);
        assert!(seconds(Some(ear.finish())) > 0.9);
    }

    #[test]
    fn the_detector_ignores_silence_and_a_tone() {
        let mut ear = Ear::new(Patience { start: None, ..PATIENCE });
        assert_eq!(ear.push(&[0; RATE as usize]), None);
        let tone = |i: usize| ((i as f32 * 0.35).sin() * 6000.) as i16;
        ear.push(&(0..RATE as usize).map(tone).collect::<Vec<_>>());
        assert!(!ear.speaking);
        assert_eq!(loudness(&[0; 100]), 0.);
        assert!(loudness(&[20_000; 100]) > 0.9);
    }
}
