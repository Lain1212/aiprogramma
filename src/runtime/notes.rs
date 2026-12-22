//! Папка рядом с движком, где лежит то, что незачем узнавать при каждом запуске:
//! флаги движка, скорость ответов и уже прочитанные моделью инструкции.
//! Её можно удалить в любой момент.
use crate::download;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const DIR: &str = "prompts";
/// Сюда движок пишет файл, пока он не готов целиком.
pub const PART: &str = "new.part";
/// По файлу на набор настроек: обычно хватает пары.
const KEEP: usize = 3;
const SPARE: u64 = 5_000_000_000;

pub struct Notes {
    dir: PathBuf,
    flags: PathBuf,
}

/// Средняя скорость ответов. Старые замеры постепенно теряют вес.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Pace {
    tokens: f32,
    seconds: f32,
}

impl Pace {
    fn add(&mut self, tokens: f32, seconds: f32) {
        if self.tokens > 4000. {
            self.tokens /= 2.;
            self.seconds /= 2.;
        }
        self.tokens += tokens;
        self.seconds += seconds;
    }

    /// None — замеров ещё мало.
    fn speed(self) -> Option<f32> {
        (self.tokens >= 300. && self.seconds > 0.).then(|| self.tokens / self.seconds)
    }
}

/// Угадывание слов наперёд ускоряет одни компьютеры и замедляет другие. Заранее
/// это не посчитать, поэтому пробуем оба способа и дальше берём более быстрый.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Speeds {
    draft: Pace,
    plain: Pace,
}

impl Speeds {
    fn draft_is_better(&self) -> bool {
        match (self.draft.speed(), self.plain.speed()) {
            (Some(draft), Some(plain)) => draft > plain,
            (draft, _) => draft.is_none(),
        }
    }
}

fn short(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))[..24].to_owned()
}

/// Имя зависит от всего, что прочитала модель, и от того, как она запущена.
pub fn name(place: &str, body: &Value) -> String {
    format!("{}.bin", short(&format!("{place}{}{}", body["messages"][0], body["tools"])))
}

impl Notes {
    /// None — папка движка закрыта для записи, тогда обойдёмся без неё.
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

    /// Стоит ли в этот раз запускать модель с угадыванием слов.
    pub fn draft(&self, model: &str) -> bool {
        self.speeds(model).1.draft_is_better()
    }

    pub fn timed(&self, model: &str, draft: bool, tokens: usize, per_second: f32) {
        // Короткие ответы слишком неточны.
        if tokens < 30 || per_second <= 0. {
            return;
        }
        self.record(model, |speeds| {
            let pace = if draft { &mut speeds.draft } else { &mut speeds.plain };
            pace.add(tokens as f32, tokens as f32 / per_second);
        });
    }

    pub fn give_up_draft(&self, model: &str) {
        self.record(model, |speeds| speeds.draft = Pace { tokens: 1000., seconds: 1e9 });
    }

    fn record(&self, model: &str, change: impl FnOnce(&mut Speeds)) {
        let (path, mut speeds) = self.speeds(model);
        change(&mut speeds);
        if let Ok(bytes) = serde_json::to_vec(&speeds) {
            let _ = crate::platform::write_atomic(&path, &bytes);
        }
    }

    pub fn has(&self, file: &str) -> bool {
        self.dir.join(file).is_file()
    }

    pub fn remove(&self, file: &str) {
        let _ = fs::remove_file(self.dir.join(file));
    }

    /// Отмечает, что файл ещё нужен.
    pub fn touch(&self, file: &str) {
        if let Ok(file) = File::options().append(true).open(self.dir.join(file)) {
            let _ = file.set_modified(SystemTime::now());
        }
    }

    pub fn room(&self) -> bool {
        download::free_space(&self.dir).is_none_or(|free| free > SPARE)
    }

    /// Готовый файл получает своё имя, самые старые удаляются.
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
        for (_, old) in files.iter().skip(KEEP) {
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
    fn keeps_only_the_latest_files_and_remembers_flags() {
        let root = std::env::temp_dir().join(format!("Заметки {}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let exe = root.join("llama-server");
        fs::write(&exe, b"MZ").unwrap();
        let notes = Notes::open(&exe).unwrap();
        assert!(notes.flags().is_none());
        notes.save_flags("--fit-target N");
        assert_eq!(Notes::open(&exe).unwrap().flags().as_deref(), Some("--fit-target N"));
        // Другой размер движка — другая версия.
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
        assert!(notes.draft("m"));
        notes.timed("m", true, 10, 5.);
        notes.timed("m", true, 200, 30.);
        assert!(notes.draft("m"));
        notes.timed("m", true, 200, 30.);
        assert!(!notes.draft("m"));
        notes.timed("m", false, 400, 20.);
        assert!(notes.draft("m"));
        // Условия изменились, новые замеры перевешивают старые.
        for _ in 0..40 {
            notes.timed("m", true, 400, 10.);
        }
        assert!(!notes.draft("m") && notes.draft("другая"));
        notes.give_up_draft("другая");
        assert!(!notes.draft("другая"));
        notes.timed("другая", false, 400, 5.);
        assert!(!notes.draft("другая"));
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
