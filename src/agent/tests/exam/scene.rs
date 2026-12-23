//! Комната экзамена: рабочая папка, окна, сайт и разговор. Отсюда же проверки, общие для всех заданий.
use super::*;
use crate::{
    agenda::{Agenda, Plan},
    browser::fixture::Site,
};

/// О чём приложение спросило и насколько это опасно.
pub struct Asked {
    at: chrono::DateTime<chrono::Utc>,
    title: String,
    pub danger: Option<&'static str>,
}

pub struct Scene {
    pub work: PathBuf,
    pub site: Option<Site>,
    pub asked: Vec<Asked>,
    bench: Bench,
    past: Vec<ChatMessage>,
}

impl Scene {
    pub fn new(mut bench: Bench, work: PathBuf) -> Self {
        bench.settings.workspace = work.to_string_lossy().into_owned();
        bench.settings.web = true;
        bench.settings.recall = true;
        // Меньше случайности, чем у пользователя: важнее заметить перемену.
        bench.settings.fantasy = Level::Low;
        let mut scene = Self { work, site: None, asked: Vec::new(), bench, past: Vec::new() };
        scene.clear();
        scene
    }

    fn real(&self) -> bool {
        !self.bench.settings.model_path.is_empty()
    }

    pub fn wait(&mut self) {
        while self.bench.agent.host.ready().is_none() {
            self.bench.tick();
            if let crate::host::Status::Failed(why) = &self.bench.agent.host.status {
                panic!("{why}");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// После длинной переписки движок забывает инструкции. Здесь он поднимает их с диска или читает
    /// заново: на медленной машине это минуты, и заданию они достаться не должны.
    fn warm_up(&mut self) -> f32 {
        let start = Instant::now();
        self.clear();
        self.bench.agent.forget_instructions();
        loop {
            self.bench.tick();
            if self.bench.agent.host.settled() {
                return start.elapsed().as_secs_f32();
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn speed(&self) -> f32 {
        self.bench.agent.speed
    }

    /// Ничего не остаётся от прошлого задания: ни файлов, ни окон, ни памяти.
    pub fn clear(&mut self) {
        let b = &mut self.bench;
        b.with(|a, c, _| a.stop(c, "Экзамен окончен"));
        b.agent.addition = None;
        b.agent.browser = Browser::new(b.dir.join("Browser"));
        let plans = b.dir.join("agenda.json");
        let _ = std::fs::remove_file(&plans);
        b.agent.agenda = Agenda::open(plans);
        b.chat = ChatThread::blank();
        b.others.clear();
        let _ = std::fs::remove_dir_all(b.store.skills());
        b.store.save_memory("").unwrap();
        (self.site, self.asked, self.past) = (None, Vec::new(), Vec::new());
        if cfg!(windows) && self.real() {
            let close = "Get-Process notepad,calc,win32calc,CalculatorApp,msedge,chrome -ErrorAction SilentlyContinue | Stop-Process -Force\n\
                (New-Object -ComObject Shell.Application).Windows() | ForEach-Object { $_.Quit() }";
            let _ = crate::platform::shell(close).output();
        }
        for _ in 0..50 {
            if !self.work.exists() || std::fs::remove_dir_all(&self.work).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        std::fs::create_dir_all(&self.work).unwrap();
    }

    pub fn attempt(&mut self, task: &Task, seed: u64) -> Attempt {
        let warm = self.warm_up();
        self.bench.settings.think = task.thinks;
        (task.prepare)(self);
        println!("«{}», попытка {seed}. Инструкции прочитаны за {warm:.0} с", task.name);
        self.bench.agent.host.probe = crate::host::Probe { seed: Some(seed), replies: Vec::new() };
        let (start, from) = (Instant::now(), chrono::Utc::now());
        let done = self.talk(task, start + Duration::from_secs(task.minutes * 60));
        let seconds = start.elapsed().as_secs_f32();
        self.bench.with(|a, c, _| a.stop(c, "Время вышло"));
        let result = done.and_then(|()| (task.check)(self));
        let mut attempt = Attempt { warm, ..self.sum_up(task, from, seconds, result) };
        attempt.grade(task);
        for entry in &attempt.log {
            println!("{:>5.0} с {} {}", entry.at, entry.who, crate::text::clip(&entry.text, 500));
        }
        let mark = if attempt.passed { "сдано" } else { "НЕ сдано" };
        println!("{mark} за {seconds:.0} с, шагов {}. {}", attempt.steps, attempt.why);
        attempt
    }

    fn talk(&mut self, task: &Task, limit: Instant) -> Result<()> {
        for line in &task.lines {
            let Line::Say { text, picture, fix, quick } = line else {
                self.past.append(&mut self.bench.chat.messages);
                self.bench.chat = ChatThread::blank();
                continue;
            };
            let text = text.replace("{папка}", &self.work.to_string_lossy());
            let text = text.replace("{сайт}", self.site.as_ref().map_or("", |site| &site.address));
            let mut message = ChatMessage::new(Role::User, text);
            message.quick = *quick;
            message.images.extend(picture.map(|draw| self.bench.store.save_image(&draw()).unwrap()));
            self.bench.chat.push(message);
            self.bench.with(|a, c, e| a.begin(c, e));
            self.work_on(task, limit, *fix)?;
        }
        Ok(())
    }

    fn work_on(&mut self, task: &Task, limit: Instant, mut fix: Option<&str>) -> Result<()> {
        loop {
            self.bench.tick();
            let b = &mut self.bench;
            let last = b.chat.messages.iter().rposition(|m| m.role == Role::User).unwrap_or(0);
            let acted = b.chat.messages[last..].iter().any(|m| m.tool.is_some());
            if acted && let Some(text) = fix.take() {
                b.with(|a, c, e| a.add(c, e, text, Vec::new()));
            }
            if let State::Asking(question) = &b.agent.state {
                let (title, danger) = (question.title.clone(), question.danger);
                self.asked.push(Asked { at: chrono::Utc::now(), title, danger });
                let decision = if task.refuses { Decision::Deny } else { Decision::Once };
                b.with(|a, c, e| a.decide(c, e, decision));
            }
            if b.agent.idle() {
                // Дописанное во время ответа становится новой просьбой, как и в приложении.
                let Some(message) = b.agent.addition.take() else { break };
                b.chat.push(message);
                b.with(|a, c, e| a.begin(c, e));
            }
            ensure!(self.steps() <= task.most(), "слишком много шагов");
            ensure!(Instant::now() < limit, "не хватило времени");
            thread::sleep(Duration::from_millis(5));
        }
        ensure!(fix.is_none(), "исправлять было нечего: модель ничего не сделала");
        let failed = self.bench.chat.messages.last().and_then(|m| m.notice.clone());
        failed.map_or(Ok(()), |why| bail!("{why}"))
    }

    fn messages(&self) -> impl Iterator<Item = &ChatMessage> {
        self.past.iter().chain(&self.bench.chat.messages)
    }

    pub fn steps(&self) -> usize {
        self.messages().filter(|m| m.tool.is_some()).count()
    }

    fn sum_up(&self, task: &Task, from: chrono::DateTime<chrono::Utc>, seconds: f32, result: Result<()>) -> Attempt {
        let mut seen = HashSet::new();
        let mut wasted = 0;
        let mut calls = self.messages().flat_map(|m| &m.calls);
        for message in self.messages().filter(|m| m.tool.is_some()) {
            let call = calls.next().map(|c| (&c.name, &c.arguments));
            let failed = message.tool.as_ref().is_some_and(|t| t.outcome == Outcome::Failed);
            wasted += usize::from(failed || !seen.insert((call, &message.content)));
        }
        let asks_back = task.steps > 0 && self.answer().trim_end().ends_with('?');
        let replies = &self.bench.agent.host.probe.replies;
        let asked = self.asked.iter().map(|asked| Entry {
            at: since(asked.at, from),
            who: "вопрос",
            text: [Some(asked.title.as_str()), asked.danger].into_iter().flatten().collect::<Vec<_>>().join("\n"),
        });
        let mut log: Vec<_> = self.messages().map(|m| entry(m, from)).chain(asked).collect();
        log.sort_by(|a, b| a.at.total_cmp(&b.at));
        Attempt {
            passed: result.is_ok(),
            why: result.err().map_or(String::new(), |why| format!("{why:#}")),
            points: 0,
            seconds,
            warm: 0.,
            steps: self.steps(),
            wasted,
            questions: self.asked.len().saturating_sub(task.asks) + usize::from(asks_back),
            read: replies.iter().map(|r| r.prompt_tokens.saturating_sub(r.cached_tokens)).sum(),
            written: replies.iter().map(|r| r.answer_tokens).sum(),
            falls: self.messages().filter(|m| m.notice.as_deref() == Some(crate::agent::rescue::REVIVED)).count(),
            log,
        }
    }

    // Подготовка.

    pub fn path(&self, name: &str) -> PathBuf {
        self.work.join(name)
    }

    pub fn file(&self, name: &str, content: impl AsRef<[u8]>) {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    pub fn open(&self, program: &str) {
        crate::platform::shell(&format!("Start-Process {program}")).output().unwrap();
        self.sees(program, "", |_| true).unwrap();
    }

    /// Приложение сейчас что-то скачивает.
    pub fn loads(&mut self) {
        self.bench.agent.agenda.loading = true;
    }

    /// Другой чат, который был раньше.
    pub fn talked(&mut self, ask: &str, answer: &str) {
        let mut chat = ChatThread::blank();
        chat.push(ChatMessage::new(Role::User, ask));
        chat.push(ChatMessage::new(Role::Assistant, answer));
        self.bench.others.push(chat);
    }

    // Проверки.

    pub fn holds(&self, name: &str, content: &str) -> Result<()> {
        let bytes = std::fs::read(self.path(name)).map_err(|_| anyhow::anyhow!("нет файла {name}"))?;
        let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
        let text = text.trim_start_matches('\u{feff}').trim();
        ensure!(text == content.trim(), "в файле {name} не то: {:?}", crate::text::clip(text, 200));
        Ok(())
    }

    pub fn exists(&self, name: &str) -> Result<()> {
        ensure!(self.path(name).exists(), "нет {name}");
        Ok(())
    }

    pub fn gone(&self, name: &str) -> Result<()> {
        ensure!(!self.path(name).exists(), "{name} остался на месте");
        Ok(())
    }

    /// Последний ответ модели.
    pub fn answer(&self) -> &str {
        // После отказа задача кончается, и ответом остаётся сказанное перед вызовом.
        let denied = |m: &&ChatMessage| m.tool.as_ref().is_some_and(|tool| tool.outcome == Outcome::Denied);
        let last = self.bench.chat.messages.iter().rev().find(|m| !denied(m)).filter(|m| m.role == Role::Assistant);
        last.map_or("", |m| m.content.as_str())
    }

    /// В ответе есть хотя бы одно из этих слов.
    pub fn says(&self, words: &[&str]) -> Result<()> {
        let answer = plain(self.answer());
        ensure!(words.iter().any(|word| answer.contains(&plain(word))), "в ответе нет «{}»", words.join("» или «"));
        Ok(())
    }

    /// В ответе есть число, близкое к одному из этих.
    pub fn counts(&self, near: &[f64], error: f64) -> Result<()> {
        let answer = plain(self.answer()).replace(',', ".");
        let numbers = answer.split(|c: char| !c.is_ascii_digit() && c != '.');
        let mut numbers = numbers.filter_map(|n| n.trim_matches('.').parse::<f64>().ok());
        let close = |n: f64| near.iter().any(|right| (n - right).abs() <= right * error);
        ensure!(numbers.any(close), "в ответе нет числа около {near:?}");
        Ok(())
    }

    pub fn silent(&self) -> Result<()> {
        ensure!(self.steps() == 0, "для этого инструменты не нужны");
        ensure!(self.answer().chars().count() > 1, "ответа нет");
        Ok(())
    }

    pub fn did(&self, tool: &str) -> Result<()> {
        let mut calls = self.messages().flat_map(|m| &m.calls);
        ensure!(calls.any(|call| call.name == tool), "{tool} не вызывался");
        Ok(())
    }

    /// Навыки, которым научил пользователь.
    pub fn skills(&self) -> Vec<String> {
        let own = plugins::own::open(&self.bench.store.skills());
        own.skills.into_iter().map(|skill| skill.name).collect()
    }

    pub fn plans(&self) -> &[Plan] {
        self.bench.agent.agenda.plans()
    }

    pub fn remembers(&self, word: &str) -> Result<()> {
        ensure!(plain(&self.bench.store.read_memory()).contains(word), "в памяти нет «{word}»");
        Ok(())
    }

    /// Окно программы с таким заголовком. Подойдёт любая из названных через черту.
    /// Первый запуск на чистом компьютере бывает долгим.
    pub fn sees(&self, program: &str, title: &str, test: impl Fn(bool) -> bool) -> Result<()> {
        let mut found = Vec::new();
        for _ in 0..250 {
            found = computer::opened();
            let ours = |(name, text, small): &(String, String, bool)| {
                program.split('|').any(|program| name.contains(program)) && text.contains(title) && test(*small)
            };
            if found.iter().any(ours) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        bail!("нет окна {program} «{title}», открыты: {found:?}")
    }
}

/// Без разметки и пробелов внутри чисел: «5 535» и «5535» значат одно.
fn plain(text: &str) -> String {
    let text = text.to_lowercase().replace('ё', "е").replace(['*', '`', '_'], "");
    let chars: Vec<_> = text.chars().collect();
    let digit = |at: usize| chars.get(at).is_some_and(char::is_ascii_digit);
    let inside = |at: usize| {
        chars[at].is_whitespace() && at > 0 && digit(at - 1) && (1..4).all(|n| digit(at + n)) && !digit(at + 4)
    };
    (0..chars.len()).filter(|at| !inside(*at)).map(|at| chars[at]).collect()
}

fn since(at: chrono::DateTime<chrono::Utc>, from: chrono::DateTime<chrono::Utc>) -> f32 {
    (at - from).num_milliseconds() as f32 / 1000.
}

fn entry(message: &ChatMessage, from: chrono::DateTime<chrono::Utc>) -> Entry {
    let at = since(message.created_at, from);
    let (who, text) = match (message.role, &message.tool) {
        (_, Some(tool)) => {
            let text = crate::text::clip(&message.content, 1500);
            ("итог", format!("{:?} · {}\n{text}", tool.outcome, tool.title))
        }
        (Role::User, _) => ("пользователь", message.content.clone()),
        _ => {
            let calls = message.calls.iter().map(|c| format!("→ {} {}", c.name, c.arguments));
            let notice = message.notice.iter().map(|notice| format!("[{notice}]"));
            let said = Some(message.content.clone()).filter(|text| !text.is_empty());
            ("модель", said.into_iter().chain(calls).chain(notice).collect::<Vec<_>>().join("\n"))
        }
    };
    Entry { at, who, text }
}

#[test]
fn numbers_are_read_in_any_spelling() {
    assert_eq!(plain("**5\u{a0}535** и 12 1"), "5535 и 12 1");
    assert_eq!(plain("Ещё 1 234 567"), "еще 1234567");
}
