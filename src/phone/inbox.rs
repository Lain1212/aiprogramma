//! Файлы с телефона. Они ждут в «Загрузках» под временным именем, пока сообщение с ними не отправлено.
use crate::{download::free_space, platform::publish_new};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LIVES: Duration = Duration::from_secs(3600);
const SPARE: u64 = 500_000_000;
const LONGEST: usize = 120;

struct Letter {
    id: String,
    name: String,
    path: PathBuf,
    /// Уже лежит под своим именем: убирать его больше нельзя.
    landed: bool,
    since: Instant,
}

pub struct Inbox {
    dir: PathBuf,
    letters: Vec<Letter>,
}

/// Файл, который ещё идёт. Если не дошёл, следа не остаётся.
pub struct Coming {
    pub file: File,
    path: PathBuf,
    name: String,
    whole: bool,
}

impl Drop for Coming {
    fn drop(&mut self) {
        if !self.whole {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Inbox {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, letters: Vec::new() }
    }

    pub fn expect(&self, name: &str, size: u64) -> Result<Coming> {
        fs::create_dir_all(&self.dir)
            .with_context(|| format!("Нет доступа к {}", self.dir.display()))?;
        let room = free_space(&self.dir).is_none_or(|free| free > size.saturating_add(SPARE));
        ensure!(room, "На компьютере не хватает места для этого файла");
        let path = self.dir.join(format!("{}.part", uuid::Uuid::new_v4()));
        let file = File::create_new(&path).context("Не удалось создать файл на компьютере")?;
        Ok(Coming { file, path, name: tidy(name), whole: false })
    }

    pub fn keep(&mut self, mut coming: Coming) -> String {
        self.sweep(|letter| letter.since.elapsed() > LIVES);
        coming.whole = true;
        let id = uuid::Uuid::new_v4().to_string();
        self.letters.push(Letter {
            id: id.clone(),
            name: std::mem::take(&mut coming.name),
            path: coming.path.clone(),
            landed: false,
            since: Instant::now(),
        });
        id
    }

    /// Даёт файлам настоящие имена. Чужие файлы с тем же именем остаются на месте.
    pub fn land(&mut self, ids: &[String]) -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        for id in ids {
            let letter = self.letters.iter_mut().find(|letter| letter.id == *id);
            let letter = letter.context("Файл не дошёл, отправьте его ещё раз")?;
            if !letter.landed {
                letter.path = publish(&letter.path, &self.dir, &letter.name)?;
                letter.landed = true;
            }
            paths.push(letter.path.clone());
        }
        Ok(paths)
    }

    /// Файлы больше не нужны телефону: те, что так и не отправили, исчезают.
    pub fn forget(&mut self, ids: &[String]) {
        self.sweep(|letter| ids.contains(&letter.id));
    }

    fn sweep(&mut self, stale: impl Fn(&Letter) -> bool) {
        self.letters.retain(|letter| {
            let stale = stale(letter);
            if stale && !letter.landed {
                let _ = fs::remove_file(&letter.path);
            }
            !stale
        });
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.sweep(|_| true);
    }
}

fn publish(from: &Path, dir: &Path, name: &str) -> Result<PathBuf> {
    let (stem, end) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    for count in 1..1000 {
        let name = if count == 1 { name.to_owned() } else { format!("{stem} ({count}){end}") };
        let target = dir.join(name);
        match publish_new(from, &target) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e).context("Не удалось сохранить файл с телефона"),
        }
    }
    anyhow::bail!("В «Загрузках» слишком много файлов с именем {name}")
}

/// Имя придумал телефон: оно не должно увести файл в другую папку или занять имя устройства Windows.
fn tidy(name: &str) -> String {
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    let (stem, end) = clean.rsplit_once('.').unwrap_or((clean, ""));
    let end: String = end.chars().take(12).collect();
    let stem: String = stem.chars().take(LONGEST).collect();
    let first = stem.split('.').next().unwrap_or_default().trim().to_lowercase();
    let port = ["com", "lpt"].iter().any(|port| {
        first.strip_prefix(port).is_some_and(|rest| rest.chars().count() == 1)
    });
    let device = DEVICES.contains(&first.as_str()) || port;
    let stem = if stem.is_empty() || device { format!("Файл {stem}").trim().to_owned() } else { stem };
    if end.is_empty() { stem } else { format!("{stem}.{end}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn inbox() -> Inbox {
        Inbox::new(std::env::temp_dir().join(format!("Загрузки {}", uuid::Uuid::new_v4())))
    }

    fn names(inbox: &Inbox) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&inbox.dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_file_gets_its_name_only_when_the_message_is_sent() {
        let mut inbox = inbox();
        let send = |inbox: &mut Inbox, text: &str| {
            let mut coming = inbox.expect("отчёт.txt", 4).unwrap();
            coming.file.write_all(text.as_bytes()).unwrap();
            inbox.keep(coming)
        };
        drop(inbox.expect("оборвался.zip", 9).unwrap());
        assert!(names(&inbox).is_empty());
        let first = [send(&mut inbox, "раз")];
        assert!(names(&inbox)[0].ends_with(".part"));
        let path = inbox.land(&first).unwrap();
        assert_eq!(inbox.land(&first).unwrap(), path, "повторная отправка находит тот же файл");
        let second = [send(&mut inbox, "два")];
        inbox.land(&second).unwrap();
        assert_eq!(names(&inbox), ["отчёт (2).txt", "отчёт.txt"]);
        assert_eq!(fs::read_to_string(&path[0]).unwrap(), "раз");
        let unwanted = [send(&mut inbox, "три")];
        inbox.forget(&unwanted);
        inbox.forget(&first);
        assert!(inbox.land(&unwanted).is_err());
        send(&mut inbox, "четыре");
        let dir = inbox.dir.clone();
        drop(inbox);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2, "остались только отправленные");
    }

    #[test]
    fn a_strange_name_cannot_lead_the_file_away() {
        for (name, tidied) in [
            ("../../a.txt", ".._.._a.txt"),
            (r"C:\Windows\a.dll", "C__Windows_a.dll"),
            ("фото: чай?.jpg", "фото_ чай_.jpg"),
            ("nul.txt", "Файл nul.txt"),
            ("COM1", "Файл COM1"),
            ("компот.txt", "компот.txt"),
            ("...", "Файл"),
            ("", "Файл"),
            ("архив.tar.gz. ", "архив.tar.gz"),
        ] {
            assert_eq!(tidy(name), tidied, "{name}");
        }
        assert!(tidy(&"я".repeat(500)).chars().count() <= LONGEST);
    }
}
