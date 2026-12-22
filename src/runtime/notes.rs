//! Папка рядом с движком, где лежит то, что незачем узнавать при каждом запуске:
//! флаги движка и уже прочитанные моделью инструкции. Её можно удалить в любой момент.
use crate::download;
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

/// Имя зависит от всего, что прочитала модель, и от того, как она запущена.
pub fn name(place: &str, body: &Value) -> String {
    let mut hash = Sha256::new();
    hash.update(place);
    hash.update(body["messages"][0].to_string());
    hash.update(body["tools"].to_string());
    format!("{}.bin", &format!("{:x}", hash.finalize())[..24])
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
    fn name_follows_the_instructions_but_not_the_question() {
        let body = |system: &str, question: &str| {
            json!({"messages":[{"role":"system","content":system},{"role":"user","content":question}],"tools":[]})
        };
        assert_eq!(name("m", &body("a", "x")), name("m", &body("a", "y")));
        assert_ne!(name("m", &body("a", "x")), name("m", &body("b", "x")));
        assert_ne!(name("m", &body("a", "x")), name("n", &body("a", "x")));
    }
}
