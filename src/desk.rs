//! Стол: чаты, настройки, модель и помощник. Окно, голос и телефон работают с ними только отсюда.
pub mod lessons;
pub mod models;
pub mod offers;
pub mod story;

use crate::{
    agenda::Agenda,
    agent::{Agent, Decision, Env, State},
    download::Asset,
    paths,
    plugins::{Plugin, Skill, own},
    projector,
    storage::{AppSettings, AppStore, ChatMessage, ChatThread, Planned, Project, Role},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const SAVE_EVERY: Duration = Duration::from_secs(3);

pub struct Desk {
    pub store: AppStore,
    pub settings: AppSettings,
    pub chats: Vec<ChatThread>,
    pub projects: Vec<Project>,
    /// Чат, открытый в окне. Среди `chats` его нет.
    pub current: ChatThread,
    pub agent: Agent,
    pub skills: Vec<Skill>,
    /// Навыки, которым помощника научил пользователь.
    pub own: Plugin,
    /// Навыки, какими их видят чаты, где с тех пор появились новые.
    before: HashMap<String, Vec<Skill>>,
    offers: offers::Offers,
    pub models: Vec<PathBuf>,
    pub missing_vision: Option<&'static Asset<'static>>,
    /// Прежние сообщения изменились, а не только добавились новые.
    pub reshaped: bool,
    dirty: Option<Instant>,
}

impl Desk {
    /// Второе число — сколько чатов не удалось прочитать.
    pub fn open(root: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) -> Result<(Self, usize)> {
        let mut agent = Agent::new(&root, wake);
        let mut store = AppStore::open(root)?;
        let settings = store.load_settings();
        store.keep_pictures_in(&settings.pictures);
        agent.agenda = Agenda::open(store.schedule_path());
        let (chats, broken) = store.load_chats();
        let projects = store.load_projects();
        let journal = store.journal.clone();
        std::thread::spawn(move || journal.tidy());
        let own = own::open(&store.skills());
        let desk = Self {
            store,
            settings,
            chats,
            projects,
            current: ChatThread::blank(),
            agent,
            skills: Vec::new(),
            own,
            before: HashMap::new(),
            offers: offers::Offers::default(),
            models: Vec::new(),
            missing_vision: None,
            reshaped: false,
            dirty: None,
        };
        Ok((desk, broken))
    }

    pub fn all(&self) -> impl Iterator<Item = &ChatThread> {
        std::iter::once(&self.current).chain(&self.chats)
    }

    pub fn chat(&self, id: &str) -> Option<&ChatThread> {
        self.all().find(|chat| chat.id == id)
    }

    fn chat_mut(&mut self, id: &str) -> Result<&mut ChatThread> {
        std::iter::once(&mut self.current)
            .chain(&mut self.chats)
            .find(|chat| chat.id == id)
            .context("Этого чата уже нет")
    }

    pub fn project_of(&self, chat: &ChatThread) -> Option<&Project> {
        self.projects.iter().find(|project| project.id == chat.project)
    }

    pub fn working_on(&self, id: &str) -> bool {
        !self.agent.idle() && self.agent.chat_id == id
    }

    pub fn working_here(&self) -> bool {
        self.working_on(&self.current.id)
    }

    fn with_agent<T>(
        &mut self,
        f: impl FnOnce(&mut Agent, &mut ChatThread, &Env) -> T,
    ) -> Option<T> {
        let (chat, others) = if self.agent.chat_id == self.current.id || self.agent.chat_id.is_empty() {
            (&mut self.current, [self.chats.as_slice(), &[], &[]])
        } else {
            let at = self.chats.iter().position(|c| c.id == self.agent.chat_id)?;
            let (before, rest) = self.chats.split_at_mut(at);
            let (chat, after) = rest.split_first_mut()?;
            (chat, [&*before, &*after, std::slice::from_ref(&self.current)])
        };
        let env = Env {
            settings: &self.settings,
            store: &self.store,
            skills: &self.skills,
            listed: self.before.get(&chat.id).unwrap_or(&self.skills),
            project: self.projects.iter().find(|project| project.id == chat.project),
            others,
        };
        let result = f(&mut self.agent, chat, &env);
        if std::mem::take(&mut self.agent.learned) {
            self.learned();
        }
        Some(result)
    }

    fn touch(&mut self) {
        self.dirty.get_or_insert_with(Instant::now);
    }

    /// `true` — в чатах появилось новое.
    pub fn tick(&mut self) -> Result<bool> {
        let mut changed = self.with_agent(|a, chat, env| a.tick(chat, env)) == Some(true);
        if changed {
            self.touch();
        }
        if self.agent.idle()
            && !self.agent.stopped
            && let Some(message) = self.agent.addition.take()
        {
            self.with_agent(|a, chat, env| {
                chat.push(message);
                a.begin(chat, env);
            });
            self.reshaped = true;
            changed = true;
            self.touch();
        }
        let late = self.dirty.is_some_and(|since| since.elapsed() > SAVE_EVERY);
        if late || self.dirty.is_some() && self.agent.idle() {
            self.save()?;
        }
        Ok(changed)
    }

    pub fn save(&mut self) -> Result<()> {
        self.dirty = None;
        std::iter::once(&self.current)
            .chain(self.chats.iter().filter(|c| c.id == self.agent.chat_id))
            .filter(|chat| !chat.messages.is_empty())
            .try_for_each(|chat| self.store.save_chat(chat))
    }

    /// Начинает чат, который не открыт в окне, и возвращает его номер.
    pub fn start(&mut self, project: &str, message: ChatMessage) -> Result<String> {
        self.free()?;
        let mut chat = ChatThread::blank();
        if self.projects.iter().any(|known| known.id == project) {
            chat.project = project.to_owned();
        }
        let id = chat.id.clone();
        self.chats.insert(0, chat);
        self.send(&id, message)?;
        Ok(id)
    }

    /// Начинает этот чат заново с одного сообщения.
    pub fn restart(&mut self, id: &str, message: ChatMessage) -> Result<()> {
        self.free()?;
        self.cut(id, 0)?;
        self.send(id, message)
    }

    /// Дописывает в чат от имени помощника то, о чём модель не спрашивали.
    pub fn note(&mut self, id: &str, text: String) -> Result<()> {
        if self.chat(id).is_none_or(|chat| chat.messages.is_empty()) {
            return Ok(());
        }
        self.reshaped = true;
        let mut message = ChatMessage::new(Role::Assistant, text);
        message.planned = Some(Planned::Note);
        self.change(id, |chat| chat.push(message))
    }

    /// Отправляет сообщение. Если помощник занят этим же чатом, дополняет задачу.
    pub fn send(&mut self, id: &str, mut message: ChatMessage) -> Result<()> {
        ensure!(!message.content.is_empty() || !message.images.is_empty(), "Пустое сообщение");
        if self.working_on(id) {
            let ChatMessage { content, images, .. } = message;
            self.with_agent(|a, chat, env| a.add(chat, env, &content, images));
            self.reshaped = true;
            self.touch();
            return Ok(());
        }
        self.free()?;
        let chat = self.chat_mut(id)?;
        message.amid = chat.goal.unmet() && message.planned.is_none() && !message.quick;
        chat.push(message);
        self.begin(id)
    }

    fn free(&self) -> Result<()> {
        ensure!(self.agent.idle(), "Помощник занят в другом чате");
        ensure!(!self.settings.model_path.is_empty(), "Сначала выберите модель");
        Ok(())
    }

    /// Заменяет отправленное сообщение. Всё, что шло после него, исчезает.
    pub fn rewrite(&mut self, id: &str, index: usize, mut message: ChatMessage) -> Result<()> {
        self.free()?;
        let chat = self.chat_mut(id)?;
        let old = chat.messages.get_mut(index).filter(|old| old.role == Role::User);
        let old = old.context("Этого сообщения уже нет")?;
        let mut images = std::mem::take(&mut old.images);
        images.append(&mut message.images);
        (message.images, message.added) = (images, old.added);
        if index == 0 {
            chat.title.clear();
        }
        self.cut(id, index)?;
        self.chat_mut(id)?.push(message);
        self.begin(id)
    }

    pub fn retry(&mut self, id: &str) -> Result<()> {
        self.free()?;
        let chat = self.chat_mut(id)?;
        let last = chat.messages.iter().rposition(|m| m.role == Role::User);
        self.cut(id, last.context("Повторять нечего")? + 1)?;
        self.begin(id)
    }

    /// Задача начата, не закончена, и сейчас ею никто не занят.
    pub fn interrupted(&self, id: &str) -> bool {
        !self.working_on(id) && self.chat(id).is_some_and(|chat| chat.goal.unmet())
    }

    /// Продолжает прерванную задачу с того места, где она остановилась.
    pub fn resume(&mut self, id: &str) -> Result<()> {
        self.free()?;
        ensure!(self.interrupted(id), "Продолжать нечего");
        self.begin(id)
    }

    fn cut(&mut self, id: &str, len: usize) -> Result<()> {
        let chat = self.chat_mut(id)?;
        let gone = chat.messages.split_off(len.min(chat.messages.len()));
        for name in gone.iter().flat_map(|message| &message.images) {
            self.forget_picture(name);
        }
        Ok(())
    }

    pub fn forget_picture(&self, name: &str) {
        if let Some(path) = self.store.image_path(name) {
            let _ = std::fs::remove_file(path);
        }
    }

    fn begin(&mut self, id: &str) -> Result<()> {
        self.reshaped = true;
        self.agent.chat_id = id.to_owned();
        self.with_agent(|a, chat, env| a.begin(chat, env));
        self.save()
    }

    pub fn decide(&mut self, decision: Decision) {
        self.with_agent(|a, chat, env| a.decide(chat, env, decision));
        self.touch();
    }

    pub fn stop(&mut self, why: &str) {
        self.with_agent(|a, chat, _| a.stop(chat, why));
        self.touch();
    }

    pub fn asking(&self) -> Option<&crate::agent::Question> {
        match &self.agent.state {
            State::Asking(question) => Some(question),
            _ => None,
        }
    }

    pub fn change(&mut self, id: &str, change: impl FnOnce(&mut ChatThread)) -> Result<()> {
        change(self.chat_mut(id)?);
        self.chat(id).map_or(Ok(()), |chat| self.store.save_chat(chat))
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        if self.working_on(id) {
            self.stop("Чат удалён");
        }
        self.reshaped = true;
        let chat = if self.current.id == id {
            Some(std::mem::replace(&mut self.current, ChatThread::blank()))
        } else {
            self.chats.iter().position(|c| c.id == id).map(|i| self.chats.remove(i))
        };
        chat.map_or(Ok(()), |chat| self.store.delete_chat(&chat))
    }

    /// Кладёт чат в проект. Пустой проект — общий список.
    pub fn file(&mut self, chat: &str, project: &str) -> Result<()> {
        self.change(chat, |chat| chat.project = project.to_owned())?;
        match self.projects.iter_mut().find(|p| p.id == project && !p.open) {
            Some(project) => {
                project.open = true;
                self.store.save_projects(&self.projects)
            }
            None => Ok(()),
        }
    }

    pub fn start_model(&mut self) {
        if !self.agent.host.running() && !self.settings.model_path.is_empty() {
            self.agent.host.start(crate::agent::config(&self.settings));
        }
    }

    pub fn stop_model(&mut self, why: &str) {
        self.stop(why);
        self.agent.host.stop();
    }

    pub fn refresh_models(&mut self) {
        self.models = models::known(&paths::models(), &self.settings.models);
    }

    /// Находит модель, выбранную в прошлый раз, даже если папку приложения перенесли.
    pub fn recall_model(&mut self) {
        let chosen = PathBuf::from(&self.settings.model_path);
        if chosen.is_file() {
            return self.keep_model(&chosen);
        }
        self.refresh_models();
        let moved = self.models.iter().find(|path| path.file_name() == chosen.file_name());
        let only = self.models.first().filter(|_| self.models.len() == 1);
        self.settings.model_path =
            moved.or(only).map_or(String::new(), |path| path.to_string_lossy().into_owned());
    }

    /// Свой файл остаётся в списке, даже когда выбрали другую модель.
    pub fn keep_model(&mut self, path: &Path) {
        let name = path.to_string_lossy();
        if !name.is_empty() && !path.starts_with(paths::models()) && !self.settings.models.iter().any(|own| *own == name) {
            self.settings.models.push(name.into_owned());
        }
        self.refresh_models();
    }

    /// Файл на диске не трогает.
    pub fn forget_model(&mut self, path: &str) {
        self.settings.models.retain(|own| own != path);
        self.refresh_models();
    }

    pub fn choose_model(&mut self, path: &Path) {
        self.keep_model(path);
        let path = path.to_string_lossy().into_owned();
        if self.settings.model_path != path {
            self.stop_model("Модель сменили");
            self.settings.model_path = path;
            self.settings.mmproj.clear();
            self.look_for_vision();
        }
        self.start_model();
    }

    pub fn look_for_vision(&mut self) {
        let model = Path::new(&self.settings.model_path);
        self.missing_vision = (model.is_file()
            && projector::choose(model, &self.settings.mmproj).is_none())
        .then(|| projector::downloadable(model))
        .flatten();
    }
}

#[cfg(test)]
pub mod bench;
#[cfg(test)]
mod tests;
