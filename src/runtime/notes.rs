use crate::download;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const DIR: &str = "prompts";
pub const PART: &str = "new.part";
pub const PARKED: &str = "parked.bin";
const KEEP_FILES: usize = 3;
const SPARE_BYTES: u64 = 5_000_000_000;

pub struct Notes {
    dir: PathBuf,
    flags: PathBuf,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Pace {
    tokens: f32,
    seconds: f32,
}

const HOPELESS: Pace = Pace { tokens: 1000., seconds: 1e9 };

impl Pace {
    fn add(&mut self, tokens: f32, seconds: f32) {
        if self.tokens > 4000. {
            self.tokens /= 2.;
            self.seconds /= 2.;
        }
        self.tokens += tokens;
        self.seconds += seconds;
    }

    fn speed(self) -> Option<f32> {
        (self.tokens >= 300. && self.seconds > 0.).then(|| self.tokens / self.seconds)
    }
}

type Speeds = BTreeMap<String, Pace>;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Cost {
    load: f32,
    room: f32,
    read: Pace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rates {
    pub load: Option<f32>,
    pub room: f32,
    pub read: Option<f32>,
    pub write: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Way {
    pub draft: bool,
    pub fast_cores: bool,
}

impl Way {
    fn name(self) -> String {
        let draft = if self.draft { "draft" } else { "plain" };
        let cores = if self.fast_cores { " fast" } else { "" };
        format!("{draft}{cores}")
    }
}

fn store(path: &Path, value: &impl Serialize) {
    if let Ok(bytes) = serde_json::to_vec(value) {
        let _ = crate::platform::write_atomic(path, &bytes);
    }
}

fn short(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))[..24].to_owned()
}

pub fn name(place: &str, body: &Value) -> String {
    format!("{}.bin", short(&format!("{place}{}{}", body["messages"][0], body["tools"])))
}

impl Notes {
    pub fn open(exe: &Path) -> Option<Self> {
        let meta = fs::metadata(exe).ok()?;
        let built = meta.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?;
        let dir = exe.parent()?.join(DIR);
        fs::create_dir_all(&dir).ok()?;
        let flags = dir.join(format!("flags-{}-{}.txt", meta.len(), built.as_secs()));
        Some(Self { dir, flags })
    }

    pub fn flags(&self) -> Option<String> {
        fs::read_to_string(&self.flags).ok().filter(|text| text.contains("--fit-target"))
    }

    pub fn save_flags(&self, text: &str) {
        let _ = crate::platform::write_atomic(&self.flags, text.as_bytes());
    }

    pub fn forget_flags(&self) {
        let _ = fs::remove_file(&self.flags);
    }

    fn speeds(&self, model: &str) -> (PathBuf, Speeds) {
        let path = self.dir.join(format!("speed-{}.json", short(model)));
        let speeds = fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        (path, speeds.unwrap_or_default())
    }

    pub fn best(&self, model: &str, ways: &[Way]) -> Option<Way> {
        let speeds = self.speeds(model).1;
        let speed = |way: &Way| speeds.get(&way.name()).and_then(|pace| pace.speed());
        let untried = ways.iter().find(|way| speed(way).is_none());
        let fastest = ways.iter().max_by(|a, b| speed(a).partial_cmp(&speed(b)).unwrap_or(Ordering::Equal));
        untried.or(fastest).copied()
    }

    pub fn pace(&self, model: &str) -> Option<f32> {
        let measured = |speed: &f32| *speed > 1e-3;
        self.speeds(model).1.into_values().filter_map(Pace::speed).filter(measured).reduce(f32::max)
    }

    pub fn timed(&self, model: &str, way: Way, tokens: usize, per_second: f32) {
        if tokens < 30 || per_second <= 0. {
            return;
        }
        self.record(model, |speeds| {
            speeds.entry(way.name()).or_default().add(tokens as f32, tokens as f32 / per_second);
        });
    }

    pub fn give_up_draft(&self, model: &str) {
        self.record(model, |speeds| {
            for fast_cores in [false, true] {
                speeds.insert(Way { draft: true, fast_cores }.name(), HOPELESS);
            }
        });
    }

    fn record(&self, model: &str, change: impl FnOnce(&mut Speeds)) {
        let (path, mut speeds) = self.speeds(model);
        change(&mut speeds);
        store(&path, &speeds);
    }

    fn cost(&self, model: &str) -> (PathBuf, Cost) {
        let path = self.dir.join(format!("cost-{}.json", short(model)));
        let cost = fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        (path, cost.unwrap_or_default())
    }

    pub fn loaded(&self, model: &str, seconds: f32, room: f32) {
        let (path, cost) = self.cost(model);
        store(&path, &Cost { load: seconds, room, ..cost });
    }

    pub fn read(&self, model: &str, tokens: usize, seconds: f32) {
        if tokens < 200 || seconds <= 0. {
            return;
        }
        let (path, mut cost) = self.cost(model);
        cost.read.add(tokens as f32, seconds);
        store(&path, &cost);
    }

    pub fn rates(&self, model: &str) -> Rates {
        let Cost { load, room, read } = self.cost(model).1;
        Rates {
            load: Some(load).filter(|seconds| *seconds > 0.),
            room,
            read: read.speed(),
            write: self.pace(model),
        }
    }

    pub fn has(&self, file: &str) -> bool {
        self.dir.join(file).is_file()
    }

    pub fn remove(&self, file: &str) {
        let _ = fs::remove_file(self.dir.join(file));
    }

    pub fn touch(&self, file: &str) {
        if let Ok(file) = File::options().append(true).open(self.dir.join(file)) {
            let _ = file.set_modified(SystemTime::now());
        }
    }

    pub fn room(&self) -> bool {
        download::free_space(&self.dir).is_none_or(|free| free > SPARE_BYTES)
    }

    pub fn keep(&self, file: &str) {
        if fs::rename(self.dir.join(PART), self.dir.join(file)).is_err() {
            return self.remove(PART);
        }
        let mut files: Vec<_> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "bin"))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        files.sort_by(|a, b| b.cmp(a));
        for (_, old) in files.iter().skip(KEEP_FILES) {
            let _ = fs::remove_file(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn remembers_what_a_model_costs() {
        let root = std::env::temp_dir().join(format!("Цена {}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let exe = root.join("llama-server");
        fs::write(&exe, b"MZ").unwrap();
        let notes = Notes::open(&exe).unwrap();
        assert_eq!(notes.rates("a"), Rates::default());
        notes.loaded("a", 12., 7.5);
        notes.read("a", 100, 1.);
        assert_eq!(notes.rates("a"), Rates { load: Some(12.), room: 7.5, read: None, write: None });
        notes.read("a", 1000, 4.);
        notes.loaded("a", 6., 8.);
        notes.timed("a", Way { draft: false, fast_cores: false }, 400, 20.);
        assert_eq!(notes.rates("a"), Rates { load: Some(6.), room: 8., read: Some(250.), write: Some(20.) });
        assert_eq!(notes.rates("b"), Rates::default());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keeps_only_the_latest_files_and_remembers_flags() {
        let root = std::env::temp_dir().join(format!("Заметки {}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let exe = root.join("llama-server");
        fs::write(&exe, b"MZ").unwrap();
        let notes = Notes::open(&exe).unwrap();
        assert!(notes.flags().is_none());
        notes.save_flags("--fit-target N");
        assert_eq!(Notes::open(&exe).unwrap().flags().as_deref(), Some("--fit-target N"));
        fs::write(&exe, b"MZ2").unwrap();
        assert!(Notes::open(&exe).unwrap().flags().is_none());

        for i in 0..5u64 {
            fs::write(notes.dir.join(PART), b"x").unwrap();
            let file = format!("{i}.bin");
            fs::rename(notes.dir.join(PART), notes.dir.join(&file)).unwrap();
            let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i);
            File::options().append(true).open(notes.dir.join(&file)).unwrap().set_modified(time).unwrap();
        }
        notes.touch("0.bin");
        fs::write(notes.dir.join(PART), b"x").unwrap();
        notes.keep("new.bin");
        let left: Vec<_> = (0..5).filter(|i| notes.has(&format!("{i}.bin"))).collect();
        assert_eq!(left, [0, 4]);
        assert!(notes.has("new.bin") && !notes.has(PART));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn faster_way_wins_after_both_were_tried() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        fs::write(root.join("llama-server"), b"MZ").unwrap();
        let notes = Notes::open(&root.join("llama-server")).unwrap();
        let [draft, plain] = [true, false].map(|draft| Way { draft, fast_cores: false });
        let best = |model: &str| notes.best(model, &[draft, plain]);
        assert_eq!((best("m"), notes.pace("m")), (Some(draft), None));
        notes.timed("m", draft, 10, 5.);
        notes.timed("m", draft, 200, 30.);
        assert_eq!(best("m"), Some(draft));
        notes.timed("m", draft, 200, 30.);
        assert_eq!(best("m"), Some(plain));
        notes.timed("m", plain, 400, 20.);
        assert_eq!((best("m"), notes.pace("m")), (Some(draft), Some(30.)));
        for _ in 0..40 {
            notes.timed("m", draft, 400, 10.);
        }
        assert_eq!((best("m"), best("другая")), (Some(plain), Some(draft)));
        notes.give_up_draft("другая");
        assert_eq!((best("другая"), notes.pace("другая")), (Some(plain), None));
        notes.timed("другая", plain, 400, 5.);
        assert_eq!(best("другая"), Some(plain));
        let fast = Way { fast_cores: true, ..plain };
        assert_eq!(notes.best("другая", &[plain, fast]), Some(fast));
        assert_eq!(notes.best("m", &[]), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn name_follows_the_instructions_but_not_the_question() {
        let body = |system: &str, question: &str| {
            json!({"messages":[{"role":"system","content":system},{"role":"user","content":question}],"tools":[]})
        };
        assert_eq!(name("m", &body("a", "x")), name("m", &body("a", "y")));
        assert_ne!(name("m", &body("a", "x")), name("m", &body("b", "x")));
        assert_ne!(name("m", &body("a", "x")), name("n", &body("a", "x")));
    }
}
