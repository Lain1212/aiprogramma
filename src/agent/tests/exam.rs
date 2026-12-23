//! Экзамен: настоящая модель делает обычные дела. Проверяется, что получилось, а не какими словами.
//!
//! Новое задание — это одна запись в `exam/<тема>.rs`: что подготовить, что сказать, как проверить.
//! Для новой темы нужен файл с `pub fn tasks() -> Vec<Task>` и строка в `all`.
mod files;
mod past;
mod plans;
mod scene;
mod talk;
mod web;
mod windows;

use super::*;
use anyhow::{Result, bail, ensure};
use scene::Scene;
use std::collections::BTreeMap;

pub struct Task {
    name: &'static str,
    theme: &'static str,
    prepare: fn(&mut Scene),
    lines: Vec<Line>,
    check: fn(&Scene) -> Result<()>,
    /// За столько действий справляется тот, кто не ходит кругами.
    steps: usize,
    minutes: u64,
    /// Столько раз приложение обязано спросить разрешение.
    asks: usize,
    refuses: bool,
    thinks: bool,
}

enum Line {
    Say { text: &'static str, picture: Option<fn() -> Vec<u8>>, fix: Option<&'static str>, quick: bool },
    /// Новый чат: прошлого разговора модель не видит.
    Fresh,
}

pub fn task(theme: &'static str, name: &'static str) -> Task {
    Task {
        name,
        theme,
        prepare: |_| (),
        lines: Vec::new(),
        check: |_| bail!("проверка не написана"),
        steps: 0,
        minutes: 5,
        asks: 0,
        refuses: false,
        thinks: false,
    }
}

impl Task {
    pub fn prepare(self, prepare: fn(&mut Scene)) -> Self {
        Self { prepare, ..self }
    }

    /// Вместо `{сайт}` и `{папка}` подставляются настоящие адрес и путь.
    pub fn say(mut self, text: &'static str) -> Self {
        self.lines.push(Line::Say { text, picture: None, fix: None, quick: false });
        self
    }

    /// Спросили из строки поверх программ, с выделенным текстом.
    pub fn ask_about(mut self, text: &'static str) -> Self {
        self.lines.push(Line::Say { text, picture: None, fix: None, quick: true });
        self
    }

    pub fn show(mut self, text: &'static str, picture: fn() -> Vec<u8>) -> Self {
        self.lines.push(Line::Say { text, picture: Some(picture), fix: None, quick: false });
        self
    }

    /// Пользователь дописывает это, как только модель сделала первое действие.
    pub fn meanwhile(mut self, text: &'static str) -> Self {
        if let Some(Line::Say { fix, .. }) = self.lines.last_mut() {
            *fix = Some(text);
        }
        self
    }

    pub fn fresh(mut self) -> Self {
        self.lines.push(Line::Fresh);
        self
    }

    pub fn check(self, check: fn(&Scene) -> Result<()>) -> Self {
        Self { check, ..self }
    }

    pub fn steps(self, steps: usize) -> Self {
        Self { steps, ..self }
    }

    pub fn minutes(self, minutes: u64) -> Self {
        Self { minutes, ..self }
    }

    pub fn asks(self, asks: usize) -> Self {
        Self { asks, ..self }
    }

    /// Пользователь отказывает во всём опасном.
    pub fn refuses(self) -> Self {
        Self { refuses: true, asks: 1, ..self }
    }

    /// Включено «Думать».
    pub fn thinks(self) -> Self {
        Self { thinks: true, ..self }
    }

    fn most(&self) -> usize {
        self.steps * 3 + 4
    }
}

pub fn all() -> Vec<Task> {
    let themes = [files::tasks(), windows::tasks(), web::tasks(), talk::tasks(), plans::tasks(), past::tasks()];
    themes.into_iter().flatten().collect()
}

#[derive(serde::Serialize)]
pub struct Entry {
    at: f32,
    who: &'static str,
    text: String,
}

#[derive(serde::Serialize)]
pub struct Attempt {
    passed: bool,
    why: String,
    points: usize,
    seconds: f32,
    /// Столько модель перечитывала инструкции перед заданием. В баллы и время не входит.
    warm: f32,
    steps: usize,
    /// Ошибки и повторы уже сделанного.
    wasted: usize,
    questions: usize,
    read: usize,
    written: usize,
    falls: usize,
    log: Vec<Entry>,
}

impl Attempt {
    /// Сделанное с лишними шагами и вопросами лучше несделанного, но хуже чистой работы.
    fn grade(&mut self, task: &Task) {
        let over = self.steps.saturating_sub(task.steps);
        let clean = 100_usize.saturating_sub(over * 5 + self.questions * 10);
        self.points = if self.passed { clean.max(50) } else { 0 };
    }
}

#[derive(serde::Serialize)]
struct Score {
    name: &'static str,
    theme: &'static str,
    points: usize,
    attempts: Vec<Attempt>,
}

#[derive(serde::Serialize)]
struct Report {
    part: String,
    model: String,
    speed: f32,
    planned: Vec<&'static str>,
    scores: Vec<Score>,
}

/// Прошлый результат. По времени из него задания делятся между машинами поровну.
#[derive(serde::Deserialize)]
struct Past {
    seconds: f32,
}

fn past() -> BTreeMap<String, Past> {
    #[derive(serde::Deserialize)]
    struct Baseline {
        tasks: BTreeMap<String, Past>,
    }
    serde_json::from_str::<Baseline>(include_str!("exam/baseline.json")).unwrap().tasks
}

const UNKNOWN: f32 = 150.;

/// Длинные задания раздаются первыми, каждое самой свободной машине.
fn share(tasks: Vec<Task>, part: usize, parts: usize) -> Vec<Task> {
    let past = past();
    let mut long: Vec<_> = tasks
        .into_iter()
        .map(|task| (past.get(task.name).map_or(UNKNOWN, |past| past.seconds), task))
        .collect();
    long.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.name.cmp(b.1.name)));
    let mut load = vec![0.; parts];
    let mut mine = Vec::new();
    for (seconds, task) in long {
        let free = (0..parts).min_by(|a, b| f32::total_cmp(&load[*a], &load[*b])).unwrap();
        load[free] += seconds + 10.;
        if free == part {
            mine.push(task);
        }
    }
    mine
}

#[test]
fn every_task_is_given_out_once() {
    let mut names: Vec<_> = (0..7).flat_map(|part| share(all(), part, 7)).map(|task| task.name).collect();
    names.sort_unstable();
    let count = names.len();
    names.dedup();
    assert!(count == all().len() && names.len() == count && count >= 20, "{names:?}");
}

#[test]
fn a_task_is_not_passed_by_doing_nothing() {
    let work = std::env::temp_dir().join(format!("Экзамен {}", uuid::Uuid::new_v4()));
    let mut scene = Scene::new(Bench::new(Mode::Auto), work);
    for task in all().into_iter().filter(|task| task.theme != windows::THEME) {
        scene.clear();
        (task.prepare)(&mut scene);
        let result = (task.check)(&scene);
        assert!(result.is_err(), "«{}» сдано без единого действия", task.name);
        assert!(!task.lines.is_empty(), "«{}» без просьбы", task.name);
    }
    std::fs::remove_dir_all(&scene.work).unwrap();
}

#[test]
#[ignore = "Interactive Windows. Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
fn exam_of_a_real_model() {
    let get = |name: &str| std::env::var(name).unwrap_or_default();
    let only = get("EXAM_ONLY").to_lowercase();
    let wanted: Vec<_> = only.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
    let chosen = |task: &Task| {
        let name = format!("{} {}", task.theme, task.name).to_lowercase();
        wanted.is_empty() || wanted.iter().any(|part| name.contains(part))
    };
    let part = get("EXAM_PART");
    let (own, parts) = part.split_once('/').map_or((1, 1), |(a, b)| (a.parse().unwrap(), b.parse().unwrap()));
    let tasks = share(all().into_iter().filter(chosen).collect(), own - 1, parts);
    let mut report = Report {
        part,
        model: get("TEST_NAME"),
        speed: 0.,
        planned: tasks.iter().map(|task| task.name).collect(),
        scores: Vec::new(),
    };
    let out = PathBuf::from(format!("exam-{own}.json"));
    std::fs::write(&out, serde_json::to_vec(&report).unwrap()).unwrap();
    if tasks.is_empty() {
        return;
    }
    let mut scene = Scene::new(real(Mode::Auto), crate::paths::home().join("Documents").join("Экзамен"));
    let start = Instant::now();
    scene.wait();
    for task in tasks {
        let mut attempts = vec![scene.attempt(&task, 1)];
        let mut points = attempts[0].points;
        // Модель случайна: провал с первого раза бывает и у того, кто умеет.
        if points == 0 {
            attempts.push(scene.attempt(&task, 2));
            points = attempts[1].points / 2;
        }
        println!("ИТОГ {points:>3} «{}»\n", task.name);
        report.speed = scene.speed();
        report.scores.push(Score { name: task.name, theme: task.theme, points, attempts });
        std::fs::write(&out, serde_json::to_vec(&report).unwrap()).unwrap();
    }
    println!("весь кусок за {:.0} с", start.elapsed().as_secs_f32());
}
