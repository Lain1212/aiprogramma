mod ear;
mod engine;
mod sound;
mod words;

pub use engine::{folder, install, installed, megabytes};
pub use words::{Reader, Reply, firm, reply, stop};

use anyhow::{Result, ensure};
use ear::{Caught, Ear, Patience};
use engine::{Engine, Sound};
use sound::{Microphone, Speaker};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError},
    },
    thread,
    time::Duration,
};

const ORDER: Patience = Patience { start: Some(7.), pause: 1.1, longest: 40. };
const CALL: Patience = Patience { start: None, pause: 0.7, longest: 12. };
const LETTER: Patience = Patience { start: None, pause: 0.8, longest: 20. };
const AGAIN: Duration = Duration::from_secs(5);
const RELEASE: Duration = Duration::from_millis(1500);
const TONE: u32 = 24_000;

type Tune = &'static [(f32, f32)];
const HELLO: Tune = &[(660., 0.07), (990., 0.1)];
const THANKS: Tune = &[(990., 0.06), (660., 0.09)];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Idle,
    Listening,
    Recognising,
}

#[derive(Debug)]
pub enum News {
    Heard(String),
    Silence,
    Said,
    Failed(String),
}

enum Order {
    Listen,
    Finish,
    Cancel,
    Name(Option<String>),
}

enum Line {
    Text(String, &'static str),
    Tone(Tune),
    Over,
}

type Queue = Sender<(u64, Line)>;

enum Clip {
    Sound(Sound),
    Over,
}

struct Shared {
    dir: PathBuf,
    threads: usize,
    engine: Mutex<Option<Arc<Engine>>>,
    stage: AtomicU32,
    level: AtomicU32,
    lines: AtomicUsize,
    turn: AtomicU64,
    news: Sender<News>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn send(&self, news: News) {
        let _ = self.news.send(news);
        (self.wake)();
    }

    fn enter(&self, stage: Stage) {
        self.stage.store(stage as u32, Ordering::Release);
        self.level.store(0, Ordering::Release);
        (self.wake)();
    }

    fn engine(&self) -> Result<Arc<Engine>> {
        let mut slot = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(engine) = slot.as_mut() {
            // Живость видна только владельцу, а пока идёт запрос, движок точно жив.
            if Arc::get_mut(engine).is_none_or(Engine::alive) {
                return Ok(engine.clone());
            }
        }
        let engine = Arc::new(Engine::start(&self.dir, self.threads)?);
        *slot = Some(engine.clone());
        Ok(engine)
    }

    fn current(&self, turn: u64) -> bool {
        self.turn.load(Ordering::Acquire) == turn
    }

    fn speaking(&self) -> bool {
        self.lines.load(Ordering::Acquire) > 0
    }

    fn spoken(&self) {
        self.lines.fetch_sub(1, Ordering::AcqRel);
        (self.wake)();
    }

    fn queue(&self, lines: &Queue, line: Line) {
        self.lines.fetch_add(1, Ordering::AcqRel);
        let _ = lines.send((self.turn.load(Ordering::Acquire), line));
    }
}

pub struct Voice {
    shared: Arc<Shared>,
    orders: Sender<Order>,
    lines: Queue,
    news: Receiver<News>,
}

impl Voice {
    pub fn new(dir: PathBuf, gentle: bool, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, news) = mpsc::channel();
        let cores = sysinfo::System::physical_core_count().unwrap_or(4);
        let shared = Arc::new(Shared {
            dir,
            threads: cores.min(if gentle { 2 } else { 4 }),
            engine: Mutex::default(),
            stage: AtomicU32::default(),
            level: AtomicU32::default(),
            lines: AtomicUsize::default(),
            turn: AtomicU64::default(),
            news: tx,
            wake: Box::new(wake),
        });
        let (orders, requests) = mpsc::channel();
        let (lines, script) = mpsc::channel();
        let (clips, reel) = mpsc::sync_channel(1);
        let (ears, throat, mouth) = (shared.clone(), shared.clone(), shared.clone());
        let cues = lines.clone();
        thread::spawn(move || Listener::new(ears, cues).run(&requests));
        thread::spawn(move || voice(&throat, &script, &clips));
        thread::spawn(move || play(&mouth, &reel));
        Self { shared, orders, lines, news }
    }

    pub fn stage(&self) -> Stage {
        match self.shared.stage.load(Ordering::Acquire) {
            1 => Stage::Listening,
            2 => Stage::Recognising,
            _ => Stage::Idle,
        }
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.shared.level.load(Ordering::Acquire))
    }

    pub fn speaking(&self) -> bool {
        self.shared.speaking()
    }

    pub fn poll(&self) -> Option<News> {
        self.news.try_recv().ok()
    }

    pub fn listen(&self) {
        self.hush();
        self.shared.enter(Stage::Listening);
        let _ = self.orders.send(Order::Listen);
        self.warm(|engine| engine.hear(&[0; ear::RATE as usize / 4]).map(drop));
    }

    pub fn prepare(&self, voice: &'static str) {
        self.warm(move |engine| engine.say("Да.", voice).map(drop));
    }

    fn warm(&self, work: impl FnOnce(&Engine) -> Result<()> + Send + 'static) {
        let shared = self.shared.clone();
        thread::spawn(move || shared.engine().and_then(|engine| work(&engine)));
    }

    pub fn finish(&self) {
        let _ = self.orders.send(Order::Finish);
    }

    pub fn cancel(&self) {
        let _ = self.orders.send(Order::Cancel);
    }

    pub fn answer_to(&self, name: Option<String>) {
        let _ = self.orders.send(Order::Name(name));
    }

    pub fn say(&self, text: impl Into<String>, voice: &'static str) {
        self.shared.queue(&self.lines, Line::Text(text.into(), voice));
    }

    pub fn over(&self) {
        self.shared.queue(&self.lines, Line::Over);
    }

    /// Разбирает готовую запись: например, сделанную на телефоне.
    pub fn ears(&self) -> impl Fn(&[i16]) -> Result<String> + Send + Sync + 'static {
        let shared = self.shared.clone();
        move |samples| {
            ensure!(installed(&shared.dir), "Сначала нужно скачать голос на компьютер");
            let phrases = ear::phrases(samples, LETTER);
            ensure!(!phrases.is_empty(), "Ничего не слышно, скажите ещё раз");
            let engine = shared.engine()?;
            let texts: Result<Vec<_>> = phrases.iter().map(|phrase| engine.hear(phrase)).collect();
            Ok(texts?.join(" ").trim().to_owned())
        }
    }

    #[cfg(all(test, feature = "preview"))]
    pub fn preview(&self, stage: Stage, level: f32) {
        self.shared.enter(stage);
        self.shared.level.store(level.to_bits(), Ordering::Release);
    }

    pub fn hush(&self) {
        self.shared.turn.fetch_add(1, Ordering::AcqRel);
    }
}

struct Listener {
    shared: Arc<Shared>,
    lines: Queue,
    name: Option<String>,
    asked: bool,
    mic: Option<Microphone>,
    ear: Ear,
}

impl Listener {
    fn new(shared: Arc<Shared>, lines: Queue) -> Self {
        Self { shared, lines, name: None, asked: false, mic: None, ear: Ear::new(CALL) }
    }

    fn run(&mut self, requests: &Receiver<Order>) {
        let mut told = false;
        loop {
            let order = if self.asked || self.name.is_some() {
                match requests.try_recv() {
                    Err(TryRecvError::Disconnected) => return,
                    order => order.ok(),
                }
            } else {
                self.mic = None;
                match requests.recv() {
                    Err(_) => return,
                    order => order.ok(),
                }
            };
            match order {
                Some(Order::Listen) => self.ask(),
                Some(Order::Finish) if self.asked => {
                    let caught = self.ear.finish();
                    self.caught(caught);
                }
                Some(Order::Cancel) if self.asked => self.done(),
                Some(Order::Name(name)) => self.name = name,
                Some(Order::Finish | Order::Cancel) => (),
                None => match self.hear() {
                    Ok(()) => told = false,
                    Err(e) => {
                        self.mic = None;
                        if self.asked || !told {
                            self.shared.send(News::Failed(format!("{e:#}")));
                        }
                        told = true;
                        if self.asked {
                            self.done();
                        } else {
                            thread::sleep(AGAIN);
                        }
                    }
                },
            }
        }
    }

    fn ask(&mut self) {
        self.asked = true;
        self.ear = Ear::new(ORDER);
        self.shared.enter(Stage::Listening);
        self.shared.queue(&self.lines, Line::Tone(HELLO));
    }

    fn done(&mut self) {
        self.asked = false;
        self.ear = Ear::new(CALL);
        self.shared.enter(Stage::Idle);
    }

    fn hear(&mut self) -> Result<()> {
        let mic = match &mut self.mic {
            Some(mic) => mic,
            empty => empty.insert(Microphone::open(ear::RATE)?),
        };
        let samples = mic.read()?;
        if self.asked {
            self.shared.level.store(ear::loudness(&samples).to_bits(), Ordering::Release);
            (self.shared.wake)();
        } else if self.shared.speaking() {
            self.ear = Ear::new(CALL);
            return Ok(());
        }
        if let Some(caught) = self.ear.push(&samples) {
            self.caught(caught);
        }
        Ok(())
    }

    fn caught(&mut self, caught: Caught) {
        let asked = self.asked;
        let text = match caught {
            Caught::Silence => Ok(String::new()),
            Caught::Phrase(samples) => {
                if asked {
                    self.shared.queue(&self.lines, Line::Tone(THANKS));
                    self.shared.enter(Stage::Recognising);
                }
                self.shared.engine().and_then(|engine| engine.hear(&samples))
            }
        };
        if asked {
            self.done();
        }
        let news = match (text, asked, self.name.clone()) {
            (Err(e), ..) => News::Failed(format!("{e:#}")),
            (Ok(text), true, _) if text.is_empty() => News::Silence,
            (Ok(text), true, _) => News::Heard(text),
            (Ok(text), false, Some(name)) => match words::addressed(&text, &name) {
                Some(task) if task.is_empty() => return self.ask(),
                Some(task) => News::Heard(task),
                None => return,
            },
            (Ok(_), false, None) => return,
        };
        self.shared.send(news);
    }
}

fn voice(shared: &Shared, script: &Receiver<(u64, Line)>, clips: &SyncSender<(u64, Clip)>) {
    while let Ok((turn, line)) = script.recv() {
        let clip = match line {
            _ if !shared.current(turn) => None,
            Line::Over => Some(Clip::Over),
            Line::Tone(tune) => Some(Clip::Sound(tone(tune))),
            Line::Text(text, voice) => {
                match shared.engine().and_then(|engine| engine.say(&text, voice)) {
                    Ok(sound) => Some(Clip::Sound(sound)),
                    Err(e) => {
                        shared.send(News::Failed(format!("{e:#}")));
                        None
                    }
                }
            }
        };
        let Some(clip) = clip else {
            shared.spoken();
            continue;
        };
        if clips.send((turn, clip)).is_err() {
            return;
        }
    }
}

fn play(shared: &Shared, reel: &Receiver<(u64, Clip)>) {
    let mut speaker: Option<Speaker> = None;
    loop {
        let next = match &speaker {
            Some(_) => reel.recv_timeout(RELEASE),
            None => reel.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let (turn, clip) = match next {
            Ok(next) => next,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                speaker = None;
                continue;
            }
        };
        let go = || shared.current(turn);
        let last = shared.lines.load(Ordering::Acquire) == 1;
        let over = matches!(clip, Clip::Over);
        let result = match clip {
            Clip::Sound(sound) => sing(&mut speaker, &sound, &go),
            Clip::Over => Ok(()),
        };
        if let Some(speaker) = speaker.as_mut().filter(|_| last || over) {
            speaker.drain(go);
        }
        let said = over && go();
        shared.spoken();
        if let Err(e) = result {
            speaker = None;
            shared.send(News::Failed(format!("{e:#}")));
        } else if said {
            shared.send(News::Said);
        }
    }
}

fn sing(speaker: &mut Option<Speaker>, sound: &Sound, go: &impl Fn() -> bool) -> Result<()> {
    let speaker = match speaker {
        Some(open) if open.rate() == sound.rate => open,
        other => other.insert(Speaker::open(sound.rate)?),
    };
    speaker.play(&sound.samples, go)
}

fn tone(tune: Tune) -> Sound {
    let rate = TONE as f32;
    let mut samples = Vec::new();
    for (pitch, length) in tune {
        let count = (rate * length) as usize;
        samples.extend((0..count).map(|i| {
            let fade = (i.min(count - i) as f32 / (rate * 0.012)).min(1.);
            let wave = (i as f32 / rate * pitch * std::f32::consts::TAU).sin();
            (wave * fade * 5_000.) as i16
        }));
    }
    Sound { samples, rate: TONE }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn slower(sound: &Sound) -> Vec<i16> {
        let step = sound.rate as f32 / ear::RATE as f32;
        let count = (sound.samples.len() as f32 / step) as usize;
        (0..count).map(|i| sound.samples[(i as f32 * step) as usize]).collect()
    }

    #[test]
    fn tones_are_short_and_end_softly() {
        let sound = tone(HELLO);
        assert!(sound.samples.len() < TONE as usize / 4);
        assert!(sound.samples.last().unwrap().abs() < 200);
    }

    #[test]
    fn nothing_is_said_after_hush() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let voice = Voice::new(dir, false, || ());
        for _ in 0..5 {
            voice.say("Раз.", "voice_1");
        }
        voice.hush();
        voice.over();
        let start = Instant::now();
        while voice.speaking() && start.elapsed() < Duration::from_secs(20) {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!voice.speaking());
        let news: Vec<_> = std::iter::from_fn(|| voice.poll()).collect();
        assert!(matches!(news.last(), Some(News::Said)), "{news:?}");
    }

    /// Нужна сеть, а для второй половины ещё и виртуальная звуковая карта.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn live_voice() {
        let dir = std::env::temp_dir().join("Голос тест");
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (out, _progress) = crate::progress::Progress::channel(|| ());
        let start = Instant::now();
        install(&dir, &out, &stop).unwrap();
        println!("ИТОГ установка {:.1} с", start.elapsed().as_secs_f32());

        let voice = Voice::new(dir, false, || ());
        let engine = voice.shared.engine().unwrap();
        for text in ["Джарвис, открой блокнот и напиши привет.", "Да.", "Нет, не надо."] {
            let start = Instant::now();
            let sound = engine.say(text, "voice_1").unwrap();
            let said = start.elapsed().as_secs_f32();
            let mut ear = Ear::new(CALL);
            let mut samples = slower(&sound);
            samples.resize(samples.len() + ear::RATE as usize, 0);
            let Some(Caught::Phrase(phrase)) = ear.push(&samples) else { panic!("не речь: {text}") };
            let start = Instant::now();
            let heard = engine.hear(&phrase).unwrap();
            let took = start.elapsed().as_secs_f32();
            println!("ИТОГ озвучка {said:.2} с, слух {took:.2} с: {text} => {heard}");
        }

        let wait = |what: &str| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(25) {
                if let Some(news) = voice.poll() {
                    println!("ИТОГ {what}: {news:?} через {:.2} с", start.elapsed().as_secs_f32());
                    return news;
                }
                thread::sleep(Duration::from_millis(10));
            }
            panic!("{what}: тишина");
        };
        let task = engine.say("Открой блокнот и напиши привет.", "voice_1").unwrap();
        let call = engine.say("Джарвис, какая сегодня погода?", "voice_1").unwrap();
        let mut speaker = Speaker::open(task.rate).unwrap();
        let mut play = |sound: &Sound| {
            speaker.play(&sound.samples, || true).unwrap();
            speaker.drain(|| true);
        };

        voice.listen();
        thread::sleep(Duration::from_millis(900));
        assert_eq!(voice.stage(), Stage::Listening, "{:?}", voice.poll());
        play(&task);
        let News::Heard(text) = wait("задача") else { panic!() };
        assert!(text.to_lowercase().contains("открой блокнот"), "{text}");

        voice.answer_to(Some("Джарвис".into()));
        thread::sleep(Duration::from_millis(1500));
        play(&task);
        thread::sleep(Duration::from_millis(1500));
        assert!(voice.poll().is_none(), "отозвался без имени");
        play(&call);
        let News::Heard(text) = wait("по имени") else { panic!() };
        assert!(text.to_lowercase().starts_with("какая сегодня погода"), "{text}");

        let start = Instant::now();
        voice.say("Готово, блокнот открыт.", "voice_2");
        voice.over();
        assert!(matches!(wait("ответ"), News::Said));
        println!("ИТОГ ответ {:.1} с", start.elapsed().as_secs_f32());
        voice.listen();
        thread::sleep(Duration::from_millis(700));
        voice.cancel();
        thread::sleep(Duration::from_millis(400));
        assert_eq!(voice.stage(), Stage::Idle);
    }
}
