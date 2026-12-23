use super::{
    Action, Aim, Event, Kind, Press, Request, Seen, launch,
    page::{Change, Page, plain},
    pipe::Pipe,
};
use crate::{platform::Program, pointer, text::clip};
use anyhow::{Context, Error, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    mem::take,
    ops::Range,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const SCRIPT: &str = include_str!("page.js");
const START: Duration = Duration::from_secs(25);
const ANSWER: Duration = Duration::from_secs(10);
const LOADING: Duration = Duration::from_secs(15);
const WORKING: Duration = Duration::from_secs(5);
const FILES: Duration = Duration::from_secs(8);
const PATIENCE: Duration = Duration::from_secs(4);
const EMPTY: Duration = Duration::from_secs(3);
const QUIET: Duration = Duration::from_millis(250);
const TICK: Duration = Duration::from_millis(40);
const SILENT: &str = "Страница не отвечает. Открой её заново через open";
const BLANK: &str = "about:blank";

struct Dialog {
    kind: String,
    text: String,
}

struct Tab {
    id: String,
    target: String,
    opener: String,
    frame: String,
    fresh: bool,
    arrived: bool,
    world: Option<i64>,
    loading: bool,
    ready: Option<Instant>,
    busy: HashMap<String, Instant>,
    touched: Instant,
    dialog: Option<Dialog>,
    page: Page,
    view: Range<usize>,
}

struct Download {
    id: String,
    name: String,
    state: String,
    path: String,
    told: bool,
}

pub struct Session {
    pipe: Pipe,
    program: Program,
    tabs: Vec<Tab>,
    current: String,
    downloads: Vec<Download>,
    news: Vec<String>,
    numbers: u32,
    began: Instant,
    pub stop: Arc<AtomicBool>,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn outside(url: &str) -> bool {
    ["http", "about:", "blob:"].iter().any(|start| url.starts_with(start))
}

fn internal(url: &str) -> bool {
    let waiting = ["newtab", "new-tab", "chrome-error:"].iter().any(|part| url.contains(part));
    !url.is_empty() && !waiting && !outside(url)
}

fn done(text: String, moved: bool) -> Event {
    Event::Done(Seen { text, full: false, changed: moved, moved })
}

impl Tab {
    fn new(id: String, target: String) -> Self {
        Self {
            id,
            frame: target.clone(),
            target,
            opener: String::new(),
            fresh: true,
            arrived: false,
            world: None,
            loading: false,
            ready: None,
            busy: HashMap::new(),
            touched: Instant::now(),
            dialog: None,
            page: Page::default(),
            view: 0..0,
        }
    }

    fn notice(&mut self, method: &str, params: &Value) {
        let request = text(&params["requestId"]);
        match method {
            "Page.frameStartedLoading" if params["frameId"] == self.frame => {
                self.loading = true;
                self.ready = None;
            }
            "Page.frameStoppedLoading" if params["frameId"] == self.frame => self.loading = false,
            "Page.frameNavigated" if params["frame"]["parentId"].is_null() => {
                self.frame = text(&params["frame"]["id"]);
                self.arrived = text(&params["frame"]["url"]).starts_with("http");
                self.world = None;
                self.ready = None;
                self.busy.clear();
            }
            "Page.domContentEventFired" => self.ready = Some(Instant::now()),
            "Page.javascriptDialogOpening" => {
                let message = clip(&plain(&text(&params["message"])), 500);
                self.dialog = Some(Dialog { kind: text(&params["type"]), text: message });
            }
            "Page.javascriptDialogClosed" => self.dialog = None,
            "Network.requestWillBeSent" => {
                const NEEDED: [&str; 5] = ["Document", "XHR", "Fetch", "Script", "Stylesheet"];
                if !NEEDED.iter().any(|kind| params["type"] == *kind) {
                    return;
                }
                self.busy.insert(request, Instant::now());
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                if self.busy.remove(&request).is_none() {
                    return;
                }
            }
            _ => return,
        }
        self.touched = Instant::now();
    }

    fn calm(&self) -> bool {
        let waiting = self.busy.values().any(|sent| sent.elapsed() < PATIENCE);
        !self.loading && !waiting && self.touched.elapsed() >= QUIET
    }

    fn question(&self) -> Option<&Dialog> {
        self.dialog.as_ref().filter(|dialog| dialog.kind != "alert")
    }
}

impl Session {
    pub fn start(exe: &Path, profile: &Path, numbers: u32, stop: Arc<AtomicBool>) -> Result<Self> {
        let (program, input, output) =
            Program::start(exe, |read, write| launch::arguments(profile, read, write))?;
        let mut session = Self {
            pipe: Pipe::new(input, output)?,
            program,
            tabs: Vec::new(),
            current: String::new(),
            downloads: Vec::new(),
            news: Vec::new(),
            numbers,
            began: Instant::now(),
            stop,
        };
        session.call("", "Browser.getVersion", json!({}), START)?;
        // Обычное поведение браузера: папка «Загрузки», проверка файла, новое имя, если такое занято.
        let files = json!({"behavior":"default","eventsEnabled":true});
        session.call("", "Browser.setDownloadBehavior", files, ANSWER)?;
        let pages = json!({"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true,
            "filter":[{"type":"page"}]});
        session.call("", "Target.setAutoAttach", pages, ANSWER)?;
        let start = Instant::now();
        while session.tabs.is_empty() && start.elapsed() < WORKING {
            session.pump(TICK)?;
        }
        Ok(session)
    }

    pub fn close(mut self) {
        self.stop = Arc::default();
        // Без этого пропали бы куки, записанные за последние полминуты.
        let _ = self.call("", "Browser.close", json!({}), Duration::from_secs(2));
        self.program.ended(Duration::from_secs(5));
    }

    pub fn next_number(&self) -> u32 {
        self.numbers
    }

    pub fn idle(&mut self) -> Result<()> {
        ensure!(!self.program.ended(Duration::ZERO), "Браузер закрыт");
        while let Some(message) = self.pipe.next(Duration::ZERO)? {
            self.notice(&message)?;
        }
        Ok(())
    }

    fn pump(&mut self, wait: Duration) -> Result<()> {
        ensure!(!self.stop.load(Ordering::Acquire), "Остановлено");
        let mut next = self.pipe.next(wait)?;
        while let Some(message) = next {
            self.notice(&message)?;
            next = self.pipe.next(Duration::ZERO)?;
        }
        Ok(())
    }

    fn notice(&mut self, message: &Value) -> Result<()> {
        let params = &message["params"];
        match message["method"].as_str().unwrap_or_default() {
            "Target.attachedToTarget" => {
                self.attach(text(&params["sessionId"]), &params["targetInfo"])?;
            }
            "Target.detachedFromTarget" => self.tabs.retain(|tab| params["sessionId"] != tab.id),
            "Browser.downloadWillBegin" => self.downloads.push(Download {
                id: text(&params["guid"]),
                name: clip(&plain(&text(&params["suggestedFilename"])), 150),
                state: "inProgress".into(),
                path: String::new(),
                told: false,
            }),
            "Browser.downloadProgress" => {
                let file = self.downloads.iter_mut().find(|file| params["guid"] == file.id);
                if let Some(file) = file.filter(|file| params["state"] != file.state) {
                    file.state = text(&params["state"]);
                    file.path = text(&params["filePath"]);
                    file.told = false;
                }
            }
            method => {
                let tab = self.tabs.iter_mut().find(|tab| message["sessionId"] == tab.id);
                let Some(tab) = tab else { return Ok(()) };
                tab.notice(method, params);
                let frame = &params["frame"];
                if frame["parentId"].is_null() && internal(&text(&frame["url"])) {
                    let (id, opener) = (tab.id.clone(), tab.opener.clone());
                    if self.current == id {
                        self.current = opener;
                    }
                    self.tabs.retain(|tab| tab.id != id);
                    self.pipe.send("", "Target.detachFromTarget", json!({"sessionId":id}))?;
                }
            }
        }
        Ok(())
    }

    fn attach(&mut self, id: String, target: &Value) -> Result<()> {
        if target["subtype"] == "prerender" || internal(&text(&target["url"])) {
            self.pipe.send(&id, "Runtime.runIfWaitingForDebugger", json!({}))?;
            self.pipe.send("", "Target.detachFromTarget", json!({"sessionId":id}))?;
            return Ok(());
        }
        for (method, params) in [
            ("Page.enable", json!({})),
            // Страница, загруженная заранее, подменила бы вкладку вместе с её связью.
            ("Page.setPrerenderingAllowed", json!({"isAllowed":false})),
            ("Network.enable", json!({"maxTotalBufferSize":0,"maxResourceBufferSize":0})),
            ("Emulation.setFocusEmulationEnabled", json!({"enabled":true})),
            ("Runtime.runIfWaitingForDebugger", json!({})),
        ] {
            self.pipe.send(&id, method, params)?;
        }
        self.tabs.push(Tab::new(id, text(&target["targetId"])));
        Ok(())
    }

    fn call(&mut self, tab: &str, method: &str, params: Value, limit: Duration) -> Result<Value> {
        let id = self.pipe.send(tab, method, params)?;
        let start = Instant::now();
        loop {
            ensure!(!self.stop.load(Ordering::Acquire), "Остановлено");
            if let Some(mut message) = self.pipe.next(TICK)? {
                if message["id"] == id {
                    if let Some(error) = message["error"]["message"].as_str() {
                        bail!("{error}");
                    }
                    return Ok(message["result"].take());
                }
                self.notice(&message)?;
            }
            if !tab.is_empty() {
                let tab = self.tabs.iter().find(|open| open.id == tab);
                let tab = tab.context("Вкладка закрылась. Посмотри, что открыто, через look")?;
                // Пока сайт ждёт ответа на вопрос, страница стоит и на команды не отвечает.
                let paused = tab.dialog.is_some() && method != "Page.handleJavaScriptDialog";
                ensure!(!paused, "Сайт задал вопрос. Прочитай его через look");
            }
            ensure!(start.elapsed() < limit, SILENT);
        }
    }

    fn command(&mut self, method: &str, params: Value) -> Result<Value> {
        let tab = self.current.clone();
        self.call(&tab, method, params, ANSWER)
    }

    fn input(&mut self, method: &str, params: Value) -> Result<()> {
        match self.command(method, params) {
            Err(e) if self.tab().is_ok_and(|tab| tab.dialog.is_none()) => Err(e),
            _ => Ok(()),
        }
    }

    fn tab(&mut self) -> Result<&mut Tab> {
        let tab = self.tabs.iter_mut().find(|tab| tab.id == self.current);
        tab.context("Вкладку закрыли. Открой страницу заново через open")
    }

    fn here(&mut self) -> Result<()> {
        if self.tab().is_ok() {
            return Ok(());
        }
        if self.tabs.is_empty() {
            self.call("", "Target.createTarget", json!({"url":BLANK}), ANSWER)?;
            let start = Instant::now();
            while self.tabs.is_empty() {
                ensure!(start.elapsed() < ANSWER, "Браузер не открыл новую вкладку");
                self.pump(TICK)?;
            }
        }
        self.current = self.tabs.last().map(|tab| tab.id.clone()).unwrap_or_default();
        Ok(())
    }

    fn ask(&mut self, expression: &str) -> Result<Value> {
        let mut problem = anyhow!(SILENT);
        for _ in 0..3 {
            match self.evaluate(expression) {
                Ok(value) => return Ok(value),
                Err(e) => problem = e,
            }
            let cause = problem.to_string();
            if !["context", "navigated", "frame"].iter().any(|word| cause.contains(word)) {
                break;
            }
            self.tab()?.world = None;
            self.settle(LOADING)?;
        }
        Err(problem)
    }

    fn evaluate(&mut self, expression: &str) -> Result<Value> {
        let tab = self.tab()?;
        if let Some(world) = tab.world {
            return self.run(world, expression);
        }
        // Своё пространство: скрипты страницы не видят и не могут подменить то, что мы читаем.
        let place = json!({"frameId":tab.frame,"worldName":"assistant"});
        let made = self.command("Page.createIsolatedWorld", place)?;
        let world = made["executionContextId"].as_i64().context(SILENT)?;
        self.run(world, &format!("({SCRIPT})({})", self.numbers))?;
        self.tab()?.world = Some(world);
        self.run(world, expression)
    }

    fn run(&mut self, world: i64, expression: &str) -> Result<Value> {
        let params = json!({"expression":expression,"contextId":world,"returnByValue":true});
        let mut answer = self.command("Runtime.evaluate", params)?;
        if let Some(error) = answer["exceptionDetails"]["exception"]["description"].as_str() {
            bail!("Не удалось разобрать страницу: {}", clip(error, 300));
        }
        Ok(answer["result"]["value"].take())
    }

    fn read(&mut self, whole: bool) -> Result<Page> {
        let page = self.ask(&format!("page.look({whole})"))?;
        let mut page: Page = serde_json::from_value(page).context("Не удалось прочитать страницу")?;
        self.numbers = self.numbers.max(page.next);
        page.document = self.tab()?.world.unwrap_or_default();
        if page.url.starts_with("chrome-error:") {
            page.lines = vec!["Страница не открылась".into()];
        } else if !outside(&page.url) {
            page.lines = vec!["Пустая вкладка. Открой адрес через open".into()];
        }
        if page.hidden {
            self.command("Page.bringToFront", json!({}))?;
        }
        Ok(page)
    }

    fn settle(&mut self, limit: Duration) -> Result<()> {
        let (start, began) = (Instant::now(), self.began);
        loop {
            self.pump(TICK)?;
            for tab in &mut self.tabs {
                tab.fresh &= tab.id != self.current;
                // Edge открывает так и свои окошки, например список загрузок: их видно не сразу.
                if tab.fresh && (tab.arrived || tab.calm()) {
                    tab.fresh = false;
                    tab.opener = std::mem::replace(&mut self.current, tab.id.clone());
                    self.news.push("Открылась новая вкладка.".into());
                }
            }
            self.here()?;
            let coming = self.tabs.iter().any(|tab| tab.fresh);
            let tab = self.tab()?;
            if tab.question().is_some() {
                return Ok(());
            }
            if let Some(alert) = tab.dialog.take() {
                self.news.push(format!("Сайт показал сообщение: «{}».", alert.text));
                self.command("Page.handleJavaScriptDialog", json!({"accept":true}))?;
                ensure!(self.news.len() < 10, "Сайт без остановки показывает сообщения. Открой другой адрес");
                continue;
            }
            let limit = if tab.loading { LOADING.max(limit) } else { limit };
            // Реклама и счётчики догружаются ещё долго после того, как страницу уже можно читать.
            let readable = |at: Instant| at > began && at.elapsed() > PATIENCE;
            let calm = start.elapsed() >= QUIET && tab.calm() || tab.ready.is_some_and(readable);
            let calm = calm && !coming;
            if calm || start.elapsed() > limit {
                break;
            }
        }
        let coming = |file: &Download| !file.told && file.state == "inProgress";
        while self.downloads.iter().any(coming) && start.elapsed() < FILES {
            self.pump(TICK)?;
        }
        Ok(())
    }

    pub fn perform(&mut self, request: &Request) -> Result<Event> {
        self.news.clear();
        self.began = Instant::now();
        for tab in &mut self.tabs {
            tab.fresh = false;
        }
        self.here()?;
        let mut action = request.action.clone();
        if self.tab()?.dialog.is_some() {
            self.settle(WORKING)?;
        }
        if let Some(asked) = self.asked()? {
            let answers = match &action {
                Action::Key(press) => press.enter() || press.escape(),
                Action::Type { .. } => self.tab()?.question().is_some_and(|d| d.kind == "prompt"),
                Action::Look { .. } => return Ok(done(asked, false)),
                _ => false,
            };
            ensure!(answers, "{asked}");
        } else {
            self.choose(&mut action)?;
        }
        let action = &action;
        if action.touches() {
            let aim = self.aim(action)?;
            match &request.aim {
                None => return Ok(Event::Aimed(Box::new(aim))),
                Some(allowed) => ensure!(
                    allowed.same(&aim),
                    "Пока ждали разрешения, на странице всё поменялось. Посмотри на неё через look"
                ),
            }
        }
        if !matches!(action, Action::Look { .. })
            && let Some((window, _)) = pointer::page(self.program.id)
        {
            pointer::present(window);
        }
        let (mut before, tab) = (self.tab()?.page.clone(), self.current.clone());
        let label = request.aim.as_ref().map_or("", |aim| aim.label.as_str());
        let mut limit = WORKING;
        match action {
            Action::Look { find } => {
                self.settle(WORKING)?;
                if find.trim().is_empty() {
                    return self.whole(false);
                }
                let page = self.read(true)?;
                let text = match page.find(find) {
                    Some(text) => text,
                    None => self.missing(&page, find)?,
                };
                return Ok(Event::Done(Seen { text, full: true, ..Seen::default() }));
            }
            Action::Open { url } => {
                (before, limit) = (Page::default(), LOADING);
                if let Err(e) = self.open(url)
                    && self.tab()?.dialog.is_none()
                {
                    return Err(e);
                }
            }
            Action::Click { n, .. } => self.click(n.unwrap_or(0), label)?,
            Action::Type { n, text, enter } => self.enter(*n, text, *enter, label)?,
            Action::Key(press) => self.press(press)?,
            Action::Scroll { up } => return self.scroll(*up),
            Action::Back => {
                (before, limit) = (Page::default(), LOADING);
                self.back()?;
            }
            Action::Tab { n } => return self.switch(*n),
        }
        self.settle(limit)?;
        let mut outcome = self.outcome(&before, &tab)?;
        if let (Action::Click { n: Some(n), .. }, Event::Done(seen)) = (action, &mut outcome)
            && !seen.changed
            && let Some(hint) = request.aim.as_ref().and_then(|aim| match aim.kind {
                Kind::Field => Some("Поле выбрано, click только ставит в него курсор. Впиши текст так"),
                Kind::List => Some("Это список, от click ничего не выбралось. Выбери вариант так"),
                _ => None,
            })
        {
            let call = json!({"do":"type","element_index":n,"text":"…"});
            seen.text = format!("{hint}: {call}");
        }
        Ok(outcome)
    }

    fn missing(&mut self, page: &Page, wanted: &str) -> Result<String> {
        let (heading, lines) = (page.heading(), page.lines.len());
        let mut text = format!("{heading}\nТакого текста на странице нет. Всего строк: {lines}.");
        if let Some(n) = self.ask("page.hunter()")?.as_u64().filter(|n| *n > 0) {
            let call = json!({"do":"type","element_index":n,"text":clip(wanted.trim(), 100),"then_enter":true});
            text.push_str(&format!(" Это только текст страницы. Искать на всём сайте: {call}"));
        }
        Ok(text)
    }

    fn asked(&mut self) -> Result<Option<String>> {
        let Some(dialog) = self.tab()?.question() else { return Ok(None) };
        let how = match dialog.kind.as_str() {
            "beforeunload" => "Уйти со страницы — key enter, остаться — key escape.",
            "prompt" => "Ввести ответ — type, отказаться — key escape.",
            _ => "Согласиться — key enter, отказаться — key escape.",
        };
        let text = match dialog.text.as_str() {
            "" => "Уйти со страницы? Введённое на ней пропадёт",
            text => text,
        };
        Ok(Some(format!("Сайт спрашивает: «{text}». {how}")))
    }

    /// Находит элемент, если вместо номера модель назвала его словами или не указала ничего.
    fn choose(&mut self, action: &mut Action) -> Result<()> {
        let (n, name, example) = match action {
            Action::Click { n: n @ None, label } => (n, Some(label.clone()), json!({"do":"click"})),
            Action::Type { n: n @ None, text, .. } => (n, None, json!({"do":"type","text":text})),
            _ => return Ok(()),
        };
        let call = format!("page.seek({}, {})", json!(name.as_deref().unwrap_or_default()), name.is_none());
        let found = self.ask(&call)?;
        if let Some(found) = found["n"].as_u64() {
            *n = Some(u32::try_from(found)?);
            return Ok(());
        }
        let many = plain(found["many"].as_str().unwrap_or_default());
        let first = many.trim_start_matches('[').split(']').next().and_then(|n| n.parse::<u32>().ok());
        let Some(first) = first else {
            let what = match name.filter(|name| !name.trim().is_empty()) {
                Some(name) => format!("«{}» на странице нет.", clip(&name, 100)),
                None => "Не указан номер element_index.".into(),
            };
            return Err(match self.whole(false) {
                Ok(Event::Done(seen)) => anyhow!("{what} Вот страница, номера в [скобках]:\n{}", seen.text),
                _ => anyhow!("{what} Посмотри на страницу через look"),
            });
        };
        let mut example = example;
        example["element_index"] = json!(first);
        bail!("Нужен номер element_index. Подходят: {many}. Повтори с нужным номером, например {example}")
    }

    fn aim(&mut self, action: &Action) -> Result<Aim> {
        let site = |url: &str| {
            let url = reqwest::Url::parse(url).ok();
            url.and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default()
        };
        let tab = self.tab()?;
        if let Some(dialog) = tab.question() {
            let (label, site) = (dialog.text.clone(), site(&tab.page.url));
            return Ok(Aim { kind: Kind::Question, label, site, ..Aim::default() });
        }
        let n = match action {
            Action::Click { n, .. } | Action::Type { n, .. } => *n,
            _ => None,
        };
        let found = self.ask(&format!("page.aim({})", n.unwrap_or(0)))?;
        if found.is_null() {
            return Err(self.lost(n));
        }
        let mut aim: Aim = serde_json::from_value(found).context("Не удалось разобрать элемент")?;
        aim.site = site(&text(&self.ask("location.href")?));
        aim.label = plain(&aim.label);
        Ok(aim)
    }

    fn lost(&mut self, n: Option<u32>) -> Error {
        let what = n.map_or_else(
            || "Поле не выбрано: укажи его номер element_index.".to_owned(),
            |n| format!("Элемента [{n}] на странице уже нет."),
        );
        match self.whole(false) {
            Ok(Event::Done(seen)) => anyhow!("{what} Вот она сейчас:\n{}", seen.text),
            _ => anyhow!("{what} Посмотри на неё через look"),
        }
    }

    fn open(&mut self, url: &str) -> Result<()> {
        let tab = self.current.clone();
        let before = self.downloads.len();
        let answer = self.call(&tab, "Page.navigate", json!({"url":url}), LOADING * 2)?;
        let Some(error) = answer["errorText"].as_str() else { return Ok(()) };
        let start = Instant::now();
        while error == "net::ERR_ABORTED" && start.elapsed() < Duration::from_secs(2) {
            if self.downloads.len() > before {
                return Ok(());
            }
            self.pump(TICK)?;
        }
        let why = match error {
            "net::ERR_NAME_NOT_RESOLVED" => "такого сайта нет, проверь адрес",
            "net::ERR_INTERNET_DISCONNECTED" => "нет интернета",
            "net::ERR_CONNECTION_REFUSED" | "net::ERR_CONNECTION_TIMED_OUT" => "сайт не отвечает",
            _ if error.starts_with("net::ERR_CERT") => "сертификат сайта не прошёл проверку",
            _ => error,
        };
        bail!("Страница не открылась: {why}")
    }

    fn click(&mut self, n: u32, label: &str) -> Result<()> {
        let spot = self.ask(&format!("page.point({n})"))?;
        if spot.is_null() {
            return Err(self.lost(Some(n)));
        }
        ensure!(spot["off"] != true, "«{label}» сейчас недоступно. Сначала сделай то, чего ждёт сайт");
        if let Some(cover) = spot["cover"].as_str() {
            bail!("«{label}» закрыто другим: «{}». Сначала закрой то, что сверху", plain(cover));
        }
        // За время полёта страница могла сдвинуться.
        let spot = if self.guide(&spot)? { self.ask(&format!("page.point({n})"))? } else { spot };
        ensure!(spot["x"].is_number(), "«{label}» только что закрылось другим. Посмотри на страницу через look");
        for (kind, button, held, count) in
            [("mouseMoved", "none", 0, 0), ("mousePressed", "left", 1, 1), ("mouseReleased", "left", 0, 1)]
        {
            let event = json!({"type":kind,"x":spot["x"],"y":spot["y"],"button":button,
                "buttons":held,"clickCount":count});
            self.input("Input.dispatchMouseEvent", event)?;
        }
        Ok(())
    }

    fn guide(&mut self, spot: &Value) -> Result<bool> {
        if !pointer::wanted() {
            return Ok(false);
        }
        let Some((window, corner)) = pointer::page(self.program.id) else { return Ok(false) };
        let scale = self.ask("devicePixelRatio")?.as_f64().unwrap_or(1.);
        let at = |key: &str| (spot[key].as_f64().unwrap_or_default() * scale) as i32;
        pointer::glide((corner.0 + at("x"), corner.1 + at("y")), window);
        pointer::tap();
        Ok(true)
    }

    fn enter(&mut self, n: Option<u32>, text: &str, enter: bool, label: &str) -> Result<()> {
        if self.tab()?.question().is_some() {
            let answer = json!({"accept":true,"promptText":text});
            self.command("Page.handleJavaScriptDialog", answer)?;
            return Ok(());
        }
        let field = self.ask(&format!("page.fill({}, {})", n.unwrap_or(0), json!(text)))?;
        if field.is_null() {
            return Err(self.lost(n));
        }
        if let Some(no) = field["no"].as_str() {
            bail!("{}", plain(no));
        }
        if let Some(n) = field["n"].as_u64() {
            // Щелчок включает подсказки и маски. Если поле чем-то закрыто, хватит и курсора в нём.
            let _ = self.click(u32::try_from(n)?, label);
            self.ask(&format!("page.pick({n})"))?;
            if text.is_empty() {
                self.press(&Press::parse("backspace")?)?;
            } else {
                self.input("Input.insertText", json!({"text":text}))?;
            }
        }
        if enter {
            self.settle(WORKING)?;
            self.press(&Press::parse("enter")?)?;
        }
        Ok(())
    }

    fn press(&mut self, press: &Press) -> Result<()> {
        if self.tab()?.question().is_some() {
            self.command("Page.handleJavaScriptDialog", json!({"accept":press.enter()}))?;
            return Ok(());
        }
        for event in press.events() {
            self.input("Input.dispatchKeyEvent", event)?;
        }
        Ok(())
    }

    fn back(&mut self) -> Result<()> {
        let mut history = self.command("Page.getNavigationHistory", json!({}))?;
        let at = history["currentIndex"].as_u64().unwrap_or_default() as usize;
        let entry = at.checked_sub(1).map(|at| history["entries"][at].take()).unwrap_or_default();
        if entry["url"].as_str().is_some_and(|url| url != BLANK) {
            self.command("Page.navigateToHistoryEntry", json!({"entryId":entry["id"]}))?;
            return Ok(());
        }
        let tab = self.tab()?;
        let (id, opener, target) = (tab.id.clone(), tab.opener.clone(), tab.target.clone());
        ensure!(!opener.is_empty(), "Назад некуда: это первая страница");
        self.call("", "Target.closeTarget", json!({"targetId":target}), ANSWER)?;
        let start = Instant::now();
        while self.tabs.iter().any(|tab| tab.id == id && tab.dialog.is_none()) && start.elapsed() < WORKING {
            self.pump(TICK)?;
        }
        if self.tab().is_err() {
            self.current = opener;
            self.news.push("Вкладка закрыта.".into());
        }
        Ok(())
    }

    fn switch(&mut self, n: Option<usize>) -> Result<Event> {
        let Some(n) = n else {
            let tabs = self.listed()?;
            return Ok(done(tabs.unwrap_or_else(|| "Открыта одна вкладка.".into()), false));
        };
        let count = self.tabs.len();
        let tab = n.checked_sub(1).and_then(|at| self.tabs.get(at));
        let tab = tab.with_context(|| format!("Вкладки {n} нет. Всего вкладок: {count}"))?;
        let target = json!({"targetId":tab.target});
        self.current = tab.id.clone();
        self.call("", "Target.activateTarget", target, ANSWER)?;
        self.settle(WORKING)?;
        self.whole(true)
    }

    fn scroll(&mut self, up: bool) -> Result<Event> {
        let tab = self.tab()?;
        let (old, view) = (tab.page.clone(), tab.view.clone());
        let Some(last) = old.lines.len().checked_sub(1) else { return self.whole(false) };
        ensure!(!up || view.start > 0, "Это начало страницы");
        let target = if up { old.before(view.start) } else { view.end.min(last) };
        self.ask(&format!("page.show({target})"))?;
        self.settle(WORKING)?;
        let page = self.read(false)?;
        if page.document != old.document {
            return self.shown(page, 0, true);
        }
        let near = target.saturating_sub(20);
        let mut rest = page.lines.iter().skip(near);
        let from = if up {
            target
        } else if view.end > last {
            let new = rest.position(|line| !old.lines.contains(line));
            new.map_or(page.lines.len(), |at| near + at)
        } else {
            let same = rest.position(|line| *line == old.lines[target]);
            same.map_or(target, |at| near + at)
        };
        ensure!(from < page.lines.len(), "Это конец страницы");
        self.shown(page, from, false)
    }

    fn whole(&mut self, moved: bool) -> Result<Event> {
        let page = self.read(false)?;
        self.shown(page, 0, moved)
    }

    fn shown(&mut self, page: Page, from: usize, moved: bool) -> Result<Event> {
        let (mut text, view) = page.part(from);
        if page.url == BLANK {
            text = "В браузере ещё ничего не открыто. Открой адрес через open.".into();
        }
        let tab = self.tab()?;
        (tab.page, tab.view) = (page, view);
        self.report();
        let mut parts = take(&mut self.news);
        parts.push(text);
        parts.extend(self.listed()?);
        Ok(Event::Done(Seen { text: parts.join("\n"), full: true, changed: moved, moved }))
    }

    fn outcome(&mut self, before: &Page, tab: &str) -> Result<Event> {
        let mut page = Page::default();
        for last in [false, true] {
            if let Some(asked) = self.asked()? {
                self.news.push(asked);
                return Ok(done(take(&mut self.news).join(" "), true));
            }
            let reading = Instant::now();
            page = self.read(false)?;
            // Сайт мог отправить запрос, пока страницу читали: ответ на него важнее.
            if last || !self.tab()?.busy.values().any(|sent| *sent > reading) {
                break;
            }
            self.settle(WORKING)?;
        }
        let start = Instant::now();
        while page.lines.is_empty() && page.url != BLANK && start.elapsed() < EMPTY {
            self.pump(QUIET)?;
            self.settle(WORKING)?;
            page = self.read(false)?;
        }
        if before.lines.is_empty() || page.document != before.document || self.current != tab {
            return self.shown(page, 0, true);
        }
        let text = match page.changes(before) {
            Change::Many(first) => return self.shown(page, first, true),
            Change::Few(text) => Some(format!("На странице изменилось:\n{text}\nОстальное и номера прежние.")),
            Change::Nothing => None,
        };
        self.tab()?.page = page;
        self.report();
        let changed = text.is_some() || !self.news.is_empty();
        self.news.push(text.unwrap_or_else(|| "На странице ничего не изменилось.".into()));
        let text = take(&mut self.news).join(" ");
        Ok(Event::Done(Seen { text, full: false, changed, moved: false }))
    }

    fn report(&mut self) {
        for file in self.downloads.iter_mut().filter(|file| !file.told) {
            file.told = true;
            self.news.push(match file.state.as_str() {
                "completed" if file.path.is_empty() => format!("Файл {} скачан в папку «Загрузки».", file.name),
                "completed" => format!("Файл скачан: {}.", file.path),
                "canceled" => format!("Файл {} не скачался.", file.name),
                _ => format!("Файл {} скачивается.", file.name),
            });
        }
        self.downloads.retain(|file| file.state == "inProgress");
    }

    fn listed(&mut self) -> Result<Option<String>> {
        if self.tabs.len() < 2 {
            return Ok(None);
        }
        let targets = self.call("", "Target.getTargets", json!({}), ANSWER)?;
        let known = targets["targetInfos"].as_array().map(Vec::as_slice).unwrap_or_default();
        let name = |(i, tab): (usize, &Tab)| {
            let title = known.iter().find(|target| target["targetId"] == tab.target);
            let title = title.map(|target| text(&target["title"])).unwrap_or_default();
            let mark = if tab.id == self.current { " (эта)" } else { "" };
            format!("{}. {}{mark}", i + 1, clip(&plain(&title), 60))
        };
        let names: Vec<_> = self.tabs.iter().enumerate().map(name).collect();
        Ok(Some(format!("Вкладки: {}", names.join("; "))))
    }
}
