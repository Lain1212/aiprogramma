//! Файлы, которые помощник предложил телефону. Сам он их не отправляет: телефон спросит владельца.
use super::Output;
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LIVES: Duration = Duration::from_secs(600);
const MOST: usize = 5;

#[derive(Clone, Debug)]
pub struct Parcel {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    pub path: PathBuf,
    since: Instant,
}

#[derive(Default)]
pub struct Parcels {
    /// Приложение на телефоне сейчас на экране.
    pub open: bool,
    list: Vec<Parcel>,
}

impl Parcels {
    pub fn offer(&mut self, path: &Path) -> Result<Output> {
        ensure!(
            self.open,
            "Приложение на телефоне сейчас закрыто, а без него файл не отправить. Попроси пользователя открыть его и написать тебе"
        );
        let meta = fs::metadata(path).with_context(|| format!("Нет файла {}", path.display()))?;
        ensure!(meta.is_file(), "Это папка. Собери её в zip через run_command и отправь архив");
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        self.list.retain(|parcel| parcel.path != path && parcel.since.elapsed() < LIVES);
        if self.list.len() >= MOST {
            self.list.remove(0);
        }
        let text = format!("Телефон спросил пользователя, сохранить ли {name}. Дальше решает он сам");
        self.list.push(Parcel {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            bytes: meta.len(),
            path: path.to_owned(),
            since: Instant::now(),
        });
        Ok(Output::done(text))
    }

    pub fn waiting(&self) -> impl Iterator<Item = &Parcel> {
        self.list.iter().filter(|parcel| parcel.since.elapsed() < LIVES)
    }

    /// Телефон забрал файл или отказался от него.
    pub fn settle(&mut self, id: &str) {
        self.list.retain(|parcel| parcel.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_offered_only_to_an_open_phone() {
        let dir = std::env::temp_dir().join(format!("Посылка {}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("отчёт.txt");
        fs::write(&file, "итог").unwrap();
        let mut parcels = Parcels::default();
        assert!(parcels.offer(&file).unwrap_err().to_string().contains("закрыто"));
        parcels.open = true;
        assert!(parcels.offer(&dir).is_err() && parcels.offer(&dir.join("нет")).is_err());
        assert!(parcels.offer(&file).unwrap().settled);
        parcels.offer(&file).unwrap();
        let waiting: Vec<_> = parcels.waiting().cloned().collect();
        assert_eq!((waiting.len(), waiting[0].name.as_str(), waiting[0].bytes), (1, "отчёт.txt", 8));
        parcels.settle(&waiting[0].id);
        assert_eq!(parcels.waiting().count(), 0);
    }
}
