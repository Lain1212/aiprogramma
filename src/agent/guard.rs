//! Команда на пути к выполнению: сначала судья говорит, что она сделает, потом решается, спросить ли и с какими правами.
use super::{
    Agent, Decision, Env, Output, State,
    act::{LOGINS, PRIVATE},
    files,
    judge::{self, Closed, Level, Verdict},
    policy::{self, Places},
    recall,
    shell::{self, How},
    tools::Tool,
};
use crate::storage::{AppSettings, ChatThread, Mode};
use std::{collections::HashSet, fmt, path::PathBuf, time::SystemTime};

/// Столько раз за задачу модель может толкнуться в закрытую дверь.
const PUSHES: usize = 3;
const AGAIN: &str = "С урезанными правами эта команда уже не вышла";
const TIGHT: &str = "\n[Команда шла с урезанными правами: менять можно только рабочую и временную папку. Если она меняет что-то в другом месте, повтори её без изменений, и пользователя спросят про обычные права.]";
const SPENT: &str = "Не выполнялось: эта команда не вышла и с обычными правами, и с тех пор ничего не изменилось. Сделай то же другой командой или скажи пользователю, что мешает";

/// Ответ команды, который агент разбирает сам, а не показывает модели.
#[derive(Debug)]
pub enum Aside {
    Verdict(Box<Verdict>),
    /// С урезанными правами не вышло. Внутри то, что помешало.
    Barred(String),
    /// Не вышло, а права тому виной или сама команда, не видно.
    Unclear,
}

/// Туда модели нельзя никаким способом.
#[derive(Debug)]
pub(super) struct Shut(pub String);

impl fmt::Display for Shut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Shut {}

/// Что известно о командах этой задачи.
#[derive(Default)]
pub(super) struct Guard {
    /// Команда, о которой сейчас решается.
    tool: Option<Tool>,
    verdict: Verdict,
    /// Что успела вывести команда, которой помешала клетка.
    partial: Option<String>,
    /// Программы, которым пользователь поверил до конца задачи.
    trusted: HashSet<String>,
    /// Команды, у которых с урезанными правами не вышло.
    barred: HashSet<String>,
    /// Последняя команда, которая не вышла непонятно почему. С тех пор ничего не менялось.
    failed: Option<String>,
    usual: bool,
    spent: Option<String>,
    unclear: bool,
    told: bool,
    pushes: usize,
}

enum Rights {
    Usual,
    Tight(Vec<PathBuf>),
    Ask,
}

impl Guard {
    /// До конца задачи остаётся только то, что разрешил пользователь.
    pub fn kept(self) -> Self {
        Self { trusted: self.trusted, barred: self.barred, ..Self::default() }
    }

    /// Ещё одна попытка попасть в закрытое место. Истина — их уже слишком много.
    pub fn pushed(&mut self) -> bool {
        self.pushes += 1;
        self.pushes >= PUSHES
    }

    /// Что-то поменялось, и та же команда теперь может выйти: в скрипте исправили ошибку.
    pub fn moved_on(&mut self) {
        self.failed = None;
        self.spent = None;
    }

    pub fn ended(&mut self, failed: bool) -> &'static str {
        if std::mem::take(&mut self.usual) && failed {
            self.spent = self.tool.as_ref().and_then(Tool::command).map(str::to_owned);
        }
        let news = std::mem::take(&mut self.unclear) && !std::mem::replace(&mut self.told, true);
        if news { TIGHT } else { "" }
    }

    fn refused(&self, command: &str) -> bool {
        self.barred.contains(command) || self.failed.as_deref() == Some(command)
    }

    fn rights(&self, command: &str, free: bool) -> Rights {
        let verdict = &self.verdict;
        let trusted = verdict.clear && verdict.runs && verdict.programs.iter().all(|name| self.trusted.contains(name));
        match verdict.level {
            Level::Free if !verdict.runs || trusted => Rights::Usual,
            Level::Free if !self.refused(command) => Rights::Tight(Vec::new()),
            Level::Known if free => Rights::Usual,
            Level::Caged | Level::Outside if free && trusted => Rights::Usual,
            Level::Caged if free && !self.refused(command) => Rights::Tight(verdict.folders.clone()),
            _ => Rights::Ask,
        }
    }
}

impl Agent {
    /// Разбор идёт в стороне: окно его не ждёт.
    pub(super) fn examine(&mut self, env: &Env, tool: Tool) {
        let Tool::Command { command, dir, .. } = tool.clone() else { return };
        let places = Places::new(env.workspace(), env.settings.picture_folder());
        self.state = State::Working(tool.title());
        self.turn.guard.tool = Some(tool);
        self.work(move |_| {
            shell::fits(&command, &dir)?;
            let verdict = judge::weigh(&command, &dir, &places)?;
            Ok(Output { aside: Some(Aside::Verdict(Box::new(verdict))), ..Output::default() })
        });
    }

    pub(super) fn guarded(&mut self, chat: &mut ChatThread, env: &Env, aside: Aside, output: Output) {
        let Some(tool) = self.turn.guard.tool.clone() else { return self.completed(chat, env, output) };
        match aside {
            Aside::Verdict(verdict) => {
                self.turn.guard.verdict = *verdict;
                self.judged(chat, env, tool);
            }
            // Ошибку увидит модель. Повторит команду слово в слово — тогда и спросим про обычные права.
            Aside::Unclear => {
                self.turn.guard.failed = tool.command().map(str::to_owned);
                self.turn.guard.unclear = true;
                self.completed(chat, env, output);
            }
            Aside::Barred(why) => {
                self.turn.guard.barred.extend(tool.command().map(str::to_owned));
                self.turn.guard.partial = Some(output.text);
                let note = format!("С урезанными правами не вышло: {why}");
                self.inquire(tool, None, "Выполнить команду с обычными правами", &note);
            }
        }
    }

    fn judged(&mut self, chat: &mut ChatThread, env: &Env, tool: Tool) {
        if self.heed(chat, env) {
            return;
        }
        let verdict = &self.turn.guard.verdict;
        let refusal = match verdict.closed {
            Some(Closed::Logins) => Some(format!("{LOGINS}. {}", instead(env.settings))),
            Some(Closed::Own) if !policy::invited(&chat.messages) => Some(PRIVATE.to_owned()),
            _ => None,
        };
        if let Some(why) = refusal {
            if !self.rejected(chat, env, &tool.title(), &Shut(why).into()) {
                self.next(chat, env);
            }
            return;
        }
        if let Some(why) = recall::guard(&tool, &chat.messages).filter(|_| verdict.level < Level::Danger) {
            let story = verdict.story.clone();
            return self.inquire(tool, Some(why), &story, "");
        }
        let Tool::Command { command, .. } = &tool else { return };
        let free = env.settings.mode == Mode::Auto || self.turn.granted;
        let guard = &self.turn.guard;
        if verdict.level < Level::Hidden && guard.refused(command) && guard.spent.as_ref() == Some(command) {
            if !self.rejected(chat, env, &tool.title(), &anyhow::anyhow!(SPENT)) {
                self.next(chat, env);
            }
            return;
        }
        match guard.rights(command, free) {
            Rights::Usual => self.perform(tool, None),
            Rights::Tight(folders) => self.perform(tool, Some(folders)),
            Rights::Ask => {
                let (level, why, story) = (verdict.level, verdict.why, verdict.story.clone());
                let danger = (level >= Level::Hidden).then_some(why);
                let note = match level {
                    _ if danger.is_some() => "",
                    _ if self.turn.guard.refused(command) => AGAIN,
                    _ => why,
                };
                self.inquire(tool, danger, &story, note);
            }
        }
    }

    pub(super) fn inquire(&mut self, tool: Tool, danger: Option<&'static str>, story: &str, note: &str) {
        self.ask(tool, danger, false);
        let State::Asking(question) = &mut self.state else { return };
        if !story.is_empty() {
            question.title = crate::text::clip(story, 200);
            question.told = true;
        }
        if !note.is_empty() {
            question.detail.push_str(&format!("\n\n{note}"));
        }
    }

    /// Разрешённая команда идёт с обычными правами.
    pub(super) fn allowed(&mut self, tool: Tool, decision: Decision, danger: bool) {
        self.turn.guard.partial = None;
        if decision == Decision::More && !danger {
            self.turn.granted = true;
            if self.turn.guard.verdict.clear {
                let programs = self.turn.guard.verdict.programs.clone();
                self.turn.guard.trusted.extend(programs);
            }
        }
        self.perform(tool, None);
    }

    /// Что ответить модели, если пользователь не разрешил.
    pub(super) fn declined(&mut self) -> Output {
        Output::text(match self.turn.guard.partial.take() {
            Some(text) => format!("{text}\n[Пользователь не разрешил выполнить это с обычными правами.]"),
            None => "Пользователь отклонил это действие.".into(),
        })
    }

    fn perform(&mut self, tool: Tool, cage: Option<Vec<PathBuf>>) {
        self.turn.smooth = false;
        self.turn.guard.usual = cage.is_none();
        self.state = State::Working(tool.title());
        let verdict = &self.turn.guard.verdict;
        let looked = verdict.level == Level::Free;
        let how = How { cage, opens: verdict.opens, own: verdict.closed == Some(Closed::Own) };
        let alters = verdict.alters;
        if let Tool::Command { command, dir, seconds } = tool {
            self.work(move |cancel| {
                let since = SystemTime::now();
                let done = shell::run(&command, &dir, seconds, cancel, &how)?;
                let changed = !looked && (alters && !done.failed || files::touched(&dir, since));
                Ok(Output { looked, changed, ..done })
            });
        }
    }
}

/// Чем заменить закрытый профиль браузера.
pub(super) fn instead(settings: &AppSettings) -> &'static str {
    if settings.browser {
        "Страницы, где нужен вход, открывай через browser"
    } else {
        "Открой страницу в обычном браузере через open_site и работай в его окне через look, click и type_text"
    }
}
