//! Журнал правок: какими были файлы до каждой задачи и как это вернуть.
//!
//! Лежит в `Data/undo/<чат>/<задача>`: строки `steps.jsonl` и рядом копии прежних файлов. Сначала на диск
//! ложится копия, потом строка о том, что будет сделано, и только потом меняется сам файл. Поэтому сбой
//! в любом месте ничего не теряет.
mod bin;

use crate::platform::relocate;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

const STEPS: &str = "steps.jsonl";
/// Файл больше этого не копируется, и о замене такого файла спрашивают в любом режиме.
const LARGEST: u64 = 100 * 1024 * 1024;
/// Удалённое и так лежит в корзине. Своя копия надёжнее, но только пока файл небольшой.
const SMALL: u64 = 20 * 1024 * 1024;
const ROOM: u64 = 1024 * 1024 * 1024;
const LIVES: Duration = Duration::from_secs(30 * 24 * 3600);
const CHANGED: &str = "после этой задачи его меняли, чужую правку не трогаю";
const TAKEN: &str = "на прежнем месте уже есть другой файл";

pub fn too_large(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > LARGEST)
}

/// По отпечатку видно, что с тех пор файл никто не менял.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Print {
    size: u64,
    hash: String,
}

impl Print {
    fn of(bytes: &[u8]) -> Self {
        Self { size: bytes.len() as u64, hash: format!("{:x}", Sha256::digest(bytes)) }
    }

    /// `None` — такого файла нет.
    fn read(path: &Path) -> Result<Option<Self>> {
        let meta = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context("к нему нет доступа"),
        };
        ensure!(meta.is_file(), "теперь здесь папка с таким именем");
        let mut digest = Sha256::new();
        let mut file = File::open(path).context("его не удалось открыть")?;
        io::copy(&mut file, &mut digest).context("его не удалось прочитать")?;
        Ok(Some(Self { size: meta.len(), hash: format!("{:x}", digest.finalize()) }))
    }
}

/// Что было на этом месте раньше.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Old {
    Nothing,
    Copy(Print),
    Bin,
    Lost,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Deed {
    Put { path: PathBuf, old: Old, new: Print },
    Moved { from: PathBuf, to: PathBuf },
    Gone { path: PathBuf, old: Old, at: i64 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Step {
    id: usize,
    deed: Deed,
    /// Папки, которых до этого не было. Самая глубокая первой.
    dirs: Vec<PathBuf>,
    #[serde(skip)]
    back: bool,
}

impl Step {
    fn old(&self) -> &Old {
        match &self.deed {
            Deed::Put { old, .. } | Deed::Gone { old, .. } => old,
            Deed::Moved { .. } => &Old::Nothing,
        }
    }

    fn waits(&self) -> bool {
        !self.back && *self.old() != Old::Lost
    }

    /// Где файл окажется, когда всё вернётся.
    fn home(&self) -> &Path {
        match &self.deed {
            Deed::Put { path, .. } | Deed::Gone { path, .. } => path,
            Deed::Moved { from, .. } => from,
        }
    }

    fn touches(&self, path: &Path) -> bool {
        let near = |own: &Path| own.starts_with(path) || path.starts_with(own);
        near(self.home()) || matches!(&self.deed, Deed::Moved { to, .. } if near(to))
    }

    fn fate(&self) -> Fate {
        match &self.deed {
            Deed::Put { old: Old::Nothing, .. } => Fate::Binned,
            Deed::Put { .. } => Fate::Rewritten,
            Deed::Moved { .. } => Fate::Moved,
            Deed::Gone { .. } => Fate::Returned,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Line {
    /// Просьба, с которой началась задача.
    About(String),
    Step(Step),
    /// Шаг возвращён.
    Back(usize),
    /// Шаг так и не выполнился.
    Void(usize),
}

#[derive(Clone, Default)]
struct Task {
    about: String,
    steps: Vec<Step>,
}

impl Task {
    fn load(dir: &Path) -> Self {
        let mut task = Self::default();
        let text = fs::read_to_string(dir.join(STEPS)).unwrap_or_default();
        let lines = text.lines().filter_map(|line| serde_json::from_str(line).ok());
        lines.for_each(|line| task.apply(line));
        task
    }

    fn apply(&mut self, line: Line) {
        match line {
            Line::About(text) => self.about = text,
            Line::Step(step) => self.steps.push(step),
            Line::Back(id) => {
                self.steps.iter_mut().filter(|step| step.id == id).for_each(|step| step.back = true)
            }
            Line::Void(id) => self.steps.retain(|step| step.id != id),
        }
    }
}

/// Что станет с файлом, когда всё вернётся.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Снова прежнее содержимое.
    Rewritten,
    /// Удалённый снова на месте.
    Returned,
    /// Снова на прежнем месте или с прежним именем.
    Moved,
    /// Его создал помощник: теперь в корзине.
    Binned,
}

type Files = Vec<(PathBuf, Fate)>;

fn settle(files: &mut Files, step: &Step) {
    files.retain(|(path, _)| path != step.home());
    files.push((step.home().to_owned(), step.fate()));
}

/// Что можно вернуть в одной задаче.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outlook {
    pub about: String,
    pub files: Files,
    /// Прежнее содержимое не сохранилось.
    pub lost: Vec<PathBuf>,
    /// Стёрто мимо корзины, как и просили.
    pub erased: Vec<PathBuf>,
    /// Что-то уже возвращали.
    pub done: bool,
}

#[derive(Debug, Default)]
pub struct Report {
    pub files: Files,
    /// Что не вернулось и почему.
    pub kept: Vec<(PathBuf, String)>,
}

type Tasks = BTreeMap<i64, Task>;

#[derive(Clone)]
pub struct Journal {
    root: PathBuf,
    /// Прочитанное с диска.
    book: Arc<Mutex<HashMap<String, Tasks>>>,
    edition: Arc<AtomicU64>,
}

fn folders(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path())
}

fn named(dir: &Path) -> Option<String> {
    Some(dir.file_name()?.to_str()?.to_owned())
}

impl Journal {
    pub fn new(root: PathBuf) -> Self {
        Self { root, book: Arc::default(), edition: Arc::default() }
    }

    /// Растёт с каждой записью: пока число прежнее, и ответы журнала прежние.
    pub fn edition(&self) -> u64 {
        self.edition.load(Ordering::Acquire)
    }

    fn renew(&self) {
        self.edition.fetch_add(1, Ordering::Release);
    }

    fn with<T>(&self, chat: &str, f: impl FnOnce(&mut Tasks) -> T) -> T {
        let mut book = self.book.lock().unwrap_or_else(PoisonError::into_inner);
        let tasks = book.entry(chat.to_owned()).or_insert_with(|| {
            let dirs = folders(&self.root.join(chat));
            dirs.filter_map(|dir| Some((named(&dir)?.parse().ok()?, Task::load(&dir)))).collect()
        });
        f(tasks)
    }

    pub fn trail(&self, chat: &str, task: i64, about: &str) -> Trail {
        let (chat, about) = (chat.to_owned(), about.to_owned());
        Trail(Some(Place { journal: self.clone(), chat, task, about }))
    }

    /// Последняя задача чата, в которой ещё есть что вернуть.
    pub fn latest(&self, chat: &str) -> Option<i64> {
        self.with(chat, |tasks| {
            let mut fresh = tasks.iter().rev();
            fresh.find(|(_, task)| task.steps.iter().any(Step::waits)).map(|(id, _)| *id)
        })
    }

    /// Последняя задача, в которой что-то стёрли насовсем.
    pub fn erased(&self, chat: &str) -> Option<i64> {
        let forever = |step: &Step| matches!(&step.deed, Deed::Gone { old: Old::Lost, .. });
        self.with(chat, |tasks| {
            tasks.iter().rev().find(|(_, task)| task.steps.iter().any(forever)).map(|(id, _)| *id)
        })
    }

    pub fn outlook(&self, chat: &str, task: i64) -> Option<Outlook> {
        self.with(chat, |tasks| {
            let task = tasks.get(&task)?;
            let mut files = Files::new();
            let waiting = task.steps.iter().rev().filter(|step| step.waits());
            waiting.for_each(|step| settle(&mut files, step));
            let lost = |gone: bool| -> Vec<_> {
                let steps = task.steps.iter().filter(|step| *step.old() == Old::Lost);
                let steps = steps.filter(|step| matches!(step.deed, Deed::Gone { .. }) == gone);
                steps.map(|step| step.home().to_owned()).collect()
            };
            Some(Outlook {
                about: task.about.clone(),
                files,
                lost: lost(false),
                erased: lost(true),
                done: task.steps.iter().any(|step| step.back),
            })
        })
    }

    /// Возвращает файлы, начиная с последней правки. Что изменилось без помощника, остаётся как есть.
    pub fn revert(&self, chat: &str, task: i64) -> Result<Report> {
        let place = Place { journal: self.clone(), chat: chat.to_owned(), task, about: String::new() };
        let steps = self.with(chat, |tasks| tasks.get(&task).map(|task| task.steps.clone()));
        let steps = steps.context("Этой задачи в журнале уже нет")?;
        let mut report = Report::default();
        for step in steps.iter().rev().filter(|step| step.waits()) {
            if report.kept.iter().any(|(path, _)| step.touches(path)) {
                continue;
            }
            match undo(&place.copy(step.id), step) {
                Ok(moved) => {
                    place.write(Line::Back(step.id))?;
                    clear(&step.dirs);
                    let _ = fs::remove_file(place.copy(step.id));
                    if moved {
                        settle(&mut report.files, step);
                    }
                }
                Err(why) => report.kept.push((step.home().to_owned(), format!("{why:#}"))),
            }
        }
        Ok(report)
    }

    pub fn forget(&self, chat: &str) {
        self.book.lock().unwrap_or_else(PoisonError::into_inner).remove(chat);
        self.renew();
        let _ = fs::remove_dir_all(self.root.join(chat));
    }

    /// Убирает старое и то, что не помещается. Последняя задача остаётся всегда.
    pub fn tidy(&self) {
        let mut all: Vec<_> = folders(&self.root)
            .flat_map(|chat| folders(&chat))
            .filter_map(|dir| Some((fs::metadata(dir.join(STEPS)).ok()?.modified().ok()?, dir)))
            .collect();
        all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut taken = 0;
        for (index, (at, dir)) in all.iter().enumerate() {
            let files = fs::read_dir(dir).into_iter().flatten().flatten();
            taken += files.filter_map(|file| Some(file.metadata().ok()?.len())).sum::<u64>();
            let old = SystemTime::now().duration_since(*at).is_ok_and(|age| age > LIVES);
            if index > 0
                && (old || taken > ROOM)
                && fs::remove_dir_all(dir).is_ok()
                && let Some(chat) = dir.parent()
                && let (Some(name), Some(Ok(task))) = (named(chat), named(dir).map(|task| task.parse()))
            {
                self.with(&name, |tasks| tasks.remove(&task));
                self.renew();
                let _ = fs::remove_dir(chat);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum Change<'a> {
    /// Записать файл с таким содержимым.
    Put(&'a Path, &'a [u8]),
    Move(&'a Path, &'a Path),
    /// Отправить в корзину.
    Delete(&'a Path),
    /// Стереть мимо корзины. Копия не нужна: просили, чтобы не осталось ничего.
    Erase(&'a Path),
}

/// Куда записывает правки одна задача. Пустой ничего не записывает.
#[derive(Clone, Default)]
pub struct Trail(Option<Place>);

#[derive(Clone)]
struct Place {
    journal: Journal,
    chat: String,
    task: i64,
    about: String,
}

impl Trail {
    /// Запоминает прежнее состояние и только потом меняет. Не вышло запомнить — ничего не меняет.
    /// `false` значит, что прежнее содержимое не сохранилось: файл слишком большой.
    pub fn change(&self, change: Change, act: impl FnOnce() -> Result<()>) -> Result<bool> {
        let Some(place) = &self.0 else { return act().map(|()| true) };
        let step = place
            .note(change)
            .context("Не удалось сохранить прежнее состояние, поэтому ничего не изменено")?;
        if let Err(e) = act() {
            let _ = place.write(Line::Void(step.id));
            let _ = fs::remove_file(place.copy(step.id));
            return Err(e);
        }
        if let Change::Erase(path) = change {
            place.purge(path);
        }
        Ok(*step.old() != Old::Lost)
    }
}

impl Place {
    fn dir(&self) -> PathBuf {
        self.journal.root.join(&self.chat).join(self.task.to_string())
    }

    fn copy(&self, id: usize) -> PathBuf {
        self.dir().join(id.to_string())
    }

    fn write(&self, line: Line) -> Result<()> {
        let mut file = File::options().create(true).append(true).open(self.dir().join(STEPS))?;
        // Перенос строки впереди: оборванная сбоем запись не испортит следующую.
        file.write_all(format!("\n{}", serde_json::to_string(&line)?).as_bytes())?;
        file.sync_all()?;
        self.journal.with(&self.chat, |tasks| tasks.entry(self.task).or_default().apply(line));
        self.journal.renew();
        Ok(())
    }

    /// Убирает прежние копии стёртого насовсем, иначе «верни как было» достало бы их.
    fn purge(&self, path: &Path) {
        let copied = |step: &&Step| matches!(step.old(), Old::Copy(_)) && step.home().starts_with(path);
        let stale: Vec<_> = self.journal.with(&self.chat, |tasks| {
            let steps = tasks.iter().flat_map(|(task, own)| own.steps.iter().map(move |step| (*task, step)));
            steps.filter(|(_, step)| copied(step)).map(|(task, step)| (task, step.id)).collect()
        });
        for (task, id) in stale {
            let place = Self { task, ..self.clone() };
            let _ = place.write(Line::Void(id));
            let _ = fs::remove_file(place.copy(id));
        }
    }

    fn note(&self, change: Change) -> Result<Step> {
        let known = self.journal.with(&self.chat, |tasks| tasks.get(&self.task).cloned());
        if known.is_none() {
            self.journal.tidy();
            fs::create_dir_all(self.dir())?;
            self.write(Line::About(self.about.clone()))?;
        }
        let steps = known.unwrap_or_default().steps;
        let id = steps.last().map_or(1, |step| step.id + 1);
        let held: u64 = steps
            .iter()
            .filter(|step| !step.back)
            .map(|step| if let Old::Copy(print) = step.old() { print.size } else { 0 })
            .sum();
        let keep = |path: &Path, most: u64| -> Result<Option<Print>> {
            let size = fs::metadata(path)?.len();
            if size > most || held + size > ROOM / 2 {
                return Ok(None);
            }
            let copy = self.copy(id);
            fs::copy(path, &copy)?;
            // Копию файла «только для чтения» открыть на запись нельзя, её допишет сама система.
            if let Ok(file) = File::options().write(true).open(&copy) {
                file.sync_all()?;
            }
            Print::read(&copy)
        };
        let (deed, dirs) = match change {
            Change::Put(path, bytes) => {
                let old = match path.exists() {
                    true => keep(path, LARGEST)?.map_or(Old::Lost, Old::Copy),
                    false => Old::Nothing,
                };
                (Deed::Put { path: path.to_owned(), old, new: Print::of(bytes) }, missing(path))
            }
            Change::Move(from, to) => {
                (Deed::Moved { from: from.to_owned(), to: to.to_owned() }, missing(to))
            }
            Change::Delete(path) => {
                let file = path.symlink_metadata().is_ok_and(|meta| meta.is_file());
                let copied = if file { keep(path, SMALL).ok().flatten() } else { None };
                let at = chrono::Utc::now().timestamp();
                let old = copied.map_or(Old::Bin, Old::Copy);
                (Deed::Gone { path: path.to_owned(), old, at }, Vec::new())
            }
            Change::Erase(path) => {
                let at = chrono::Utc::now().timestamp();
                (Deed::Gone { path: path.to_owned(), old: Old::Lost, at }, Vec::new())
            }
        };
        let step = Step { id, deed, dirs, back: false };
        self.write(Line::Step(step.clone()))?;
        Ok(step)
    }
}

/// Папки, которые придётся создать, чтобы положить сюда файл.
fn missing(path: &Path) -> Vec<PathBuf> {
    path.ancestors().skip(1).take_while(|dir| !dir.exists()).map(Path::to_owned).collect()
}

fn clear(dirs: &[PathBuf]) {
    // Непустую папку система удалить не даст.
    dirs.iter().for_each(|dir| _ = fs::remove_dir(dir));
}

/// Возвращает файл на место. Если прежней папки уже нет, создаёт её.
fn settled(path: &Path, act: impl FnOnce() -> Result<()>) -> Result<bool> {
    let dirs = missing(path);
    let made = path.parent().map_or(Ok(()), fs::create_dir_all).context("не удалось создать папку");
    made.and_then(|()| act()).inspect_err(|_| clear(&dirs)).map(|()| true)
}

fn restore(copy: &Path, path: &Path) -> Result<()> {
    let near = path.with_file_name(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let done = fs::copy(copy, &near).and_then(|_| fs::rename(&near, path));
    if done.is_err() {
        let _ = fs::remove_file(&near);
    }
    done.context("файл занят другой программой или закрыт для записи")
}

/// `false` — всё уже было как раньше.
fn undo(copy: &Path, step: &Step) -> Result<bool> {
    match &step.deed {
        Deed::Put { path, old: Old::Nothing, new } => match Print::read(path)? {
            None => Ok(false),
            Some(now) if now == *new => {
                let gone = trash::delete(path).map(|()| true);
                gone.map_err(|e| anyhow::anyhow!("не удалось отправить в корзину: {e}"))
            }
            Some(_) => bail!(CHANGED),
        },
        Deed::Put { path, old: Old::Copy(was), new } => match Print::read(path)? {
            Some(now) if now == *was => Ok(false),
            Some(now) if now != *new => bail!(CHANGED),
            _ => settled(path, || restore(copy, path)),
        },
        Deed::Put { .. } => bail!("прежнее содержимое не сохранилось"),
        Deed::Moved { from, to } => {
            if !to.exists() {
                ensure!(from.exists(), "на новом месте его уже нет");
                return Ok(false);
            }
            ensure!(!from.exists(), TAKEN);
            settled(from, || relocate(to, from))
        }
        Deed::Gone { path, old: Old::Copy(was), .. } => match Print::read(path)? {
            Some(now) if now == *was => Ok(false),
            Some(_) => bail!(TAKEN),
            None => settled(path, || restore(copy, path)),
        },
        Deed::Gone { path, at, .. } => {
            ensure!(!path.exists(), TAKEN);
            settled(path, || bin::restore(path, *at))
        }
    }
}

#[cfg(test)]
mod tests;
