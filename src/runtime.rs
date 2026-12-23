use crate::{
    chat::{self, Delta, Failure, Reply},
    engine, model,
    model::{Model, Plan},
    monitor::ResourceMonitor,
    paths, platform,
    progress::Progress,
    projector,
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

mod notes;
use notes::{Notes, Way};

#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub ctx: usize,
    pub vision: bool,
    pub gpu: bool,
    pub spills: Option<u8>,
    pub pace: Option<f32>,
}

#[derive(Debug)]
pub enum Event {
    Progress(String, Option<f32>),
    Ready(Ready),
    Delta(Delta),
    Done(Result<Reply, Failure>),
    Exited(String),
}

#[derive(Clone)]
pub struct Outbox {
    tx: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Outbox {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> (Self, Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        (Self { tx, wake: Arc::new(wake) }, rx)
    }
    pub fn send(&self, event: Event) {
        let _ = self.tx.send(event);
        (self.wake)();
    }
    pub fn progress(&self, label: impl Into<String>, part: Option<f32>) {
        self.send(Event::Progress(label.into(), part));
    }
    fn loading(&self) -> Progress {
        let out = self.clone();
        Progress::new(move |label, part| out.progress(label, part))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub model: String,
    pub server: String,
    pub mmproj: String,
    pub context: usize,
    pub gentle: bool,
}

struct Request {
    body: Value,
    cancel: Arc<AtomicBool>,
    warm: bool,
}

pub struct Session {
    tx: Sender<Request>,
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Session {
    pub fn start(config: Config, out: Outbox) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::<AtomicBool>::default();
        let flag = stop.clone();
        let worker = thread::Builder::new().name("llama".into()).spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(supervise(&config, rx, &out, &flag))
            }))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Внутренняя ошибка потока модели")));
            if let Err(e) = result
                && !flag.load(Ordering::Acquire)
            {
                out.send(Event::Exited(format!("{e:#}")));
            }
        })?;
        Ok(Self { tx, stop, cancel: Arc::default(), worker: Some(worker) })
    }

    pub fn ask(&mut self, body: Value) -> Result<()> {
        self.submit(body, false)
    }

    pub fn warm(&mut self, body: Value) -> Result<()> {
        self.submit(body, true)
    }

    fn submit(&mut self, body: Value, warm: bool) -> Result<()> {
        self.cancel = Arc::default();
        self.tx
            .send(Request { body, cancel: self.cancel.clone(), warm })
            .map_err(|_| anyhow::anyhow!("Модель уже выключена"))
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release)
    }

    #[cfg(test)]
    pub fn fake() -> (Self, impl Fn() -> Option<Value>) {
        let (tx, rx) = mpsc::channel::<Request>();
        let session =
            Self { tx, stop: Arc::default(), cancel: Arc::default(), worker: None };
        (session, move || rx.try_recv().ok().map(|r| r.body))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.cancel();
        // Без ожидания: большая модель выгружается долго, а процесс закроет объект задания Windows.
        if let Some(worker) = self.worker.take()
            && cfg!(test)
        {
            let _ = worker.join();
        }
    }
}

const TICK: Duration = Duration::from_millis(100);
const ENOUGH: &str = " Время на раздумья вышло, отвечаю по тому, что уже понятно.";
const WORTH_KEEPING_SECS: f32 = 1.5;

async fn unless<T>(stop: &AtomicBool, work: impl Future<Output = T>) -> Option<T> {
    let mut work = Box::pin(work);
    loop {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        if let Ok(done) = timeout(TICK, &mut work).await {
            return Some(done);
        }
    }
}

async fn capabilities(exe: &Path, notes: Option<&Notes>, stop: &AtomicBool) -> Result<String> {
    if let Some(text) = notes.and_then(Notes::flags) {
        return Ok(text);
    }
    let mut cmd = Command::new(exe);
    cmd.arg("--help").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut process = platform::Process::spawn(&mut cmd).context("Не удалось запустить движок")?;
    let mut pipe = process.child.stdout.take().context("Нет вывода движка")?;
    let reader = thread::spawn(move || {
        let mut text = Vec::new();
        let _ = pipe.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let start = Instant::now();
    while process.child.try_wait()?.is_none() {
        if stop.load(Ordering::Acquire) || start.elapsed().as_secs() > 30 {
            bail!("Движок не отвечает. Удалите папку Runtime, приложение скачает его заново.")
        }
        sleep(Duration::from_millis(40)).await;
    }
    let text = reader.join().unwrap_or_default();
    if !text.contains("--fit-target") {
        bail!(
            "Версия llama.cpp не подходит. Очистите путь к движку в настройках, приложение скачает нужную."
        )
    }
    if let Some(notes) = notes {
        notes.save_flags(&text);
    }
    Ok(text)
}

#[derive(Clone, Copy, Default)]
struct Load {
    threads: Option<usize>,
    gentle: bool,
}

fn arguments(
    plan: &Plan,
    help: &str,
    port: u16,
    vision: Option<&Path>,
    tight: bool,
    keep: bool,
    load: Load,
) -> Vec<String> {
    let has = |name: &str| {
        help.split(|c: char| c.is_whitespace() || c == ',').any(|word| word == name)
    };
    let mut args: Vec<String> = Vec::new();
    let mut set = |flag: &str, value: String| {
        args.push(flag.into());
        if !value.is_empty() {
            args.push(value);
        }
    };
    set("--host", "127.0.0.1".into());
    set("--port", port.to_string());
    set("--parallel", "1".into());
    set("--ctx-size", plan.ctx.to_string());
    set("--batch-size", (plan.batch * 4).to_string());
    set("--ubatch-size", plan.batch.to_string());
    if plan.gpu {
        set("--fit", "on".into());
        set("--fit-target", plan.margin.to_string());
        set("--fit-ctx", plan.ctx.to_string());
    } else {
        set("--fit", "off".into());
        set("--gpu-layers", "0".into());
    }
    if let Some(threads) = load.threads {
        set("--threads", threads.to_string());
        if !load.gentle && has("--threads-batch") {
            set("--threads-batch", cores().to_string());
        }
    }
    if load.gentle && has("--prio") {
        set("--prio", "-1".into());
    }
    if has("--reasoning-budget-message") {
        set("--reasoning-budget-message", ENOUGH.into());
    }
    if plan.draft {
        set("--spec-type", "draft-mtp".into());
        set("--spec-draft-n-max", "3".into());
    } else if has("--spec-ngram-mod-n-min") {
        set("--spec-type", "ngram-mod".into());
        set("--spec-ngram-mod-n-min", "12".into());
        set("--spec-ngram-mod-n-max", "32".into());
    }
    match vision {
        Some(path) => {
            set("--mmproj", path.to_string_lossy().into_owned());
            if !plan.vision_on_gpu {
                set("--no-mmproj-offload", String::new());
            }
        }
        None => set("--no-mmproj", String::new()),
    }
    if has("--cache-ram") {
        set("--cache-ram", if tight { "256" } else { "1024" }.into());
    }
    if has("--ctx-checkpoints") {
        set("--ctx-checkpoints", if tight { "4" } else { "12" }.into());
    }
    if keep && has("--slot-save-path") {
        // Относительно папки движка: пути с кириллицей понимают не все сборки.
        set("--slot-save-path", notes::DIR.into());
    }
    if has("--no-warmup") {
        set("--no-warmup", String::new());
    }
    // Ниже этого уровня llama.cpp не пишет, сколько памяти модель заняла на видеокарте.
    if has("--log-verbosity") {
        set("--log-verbosity", "4".into());
    }
    for flag in ["--no-ui", "--no-webui"] {
        if has(flag) {
            set(flag, String::new());
            break;
        }
    }
    args
}

fn cores() -> usize {
    sysinfo::System::physical_core_count()
        .or_else(|| thread::available_parallelism().ok().map(Into::into))
        .unwrap_or(2)
}

fn tail(path: &Path, start: u64) -> String {
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let mut bytes = Vec::new();
    if f.seek(SeekFrom::Start(start.max(len.saturating_sub(16384)))).is_ok() {
        let _ = f.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn on_card(log: &str) -> Option<u8> {
    let mut loads: Vec<(u32, u32, f64, f64)> = Vec::new();
    for line in log.lines() {
        if let Some((_, rest)) = line.split_once("offloaded ")
            && let Some((done, all)) =
                rest.split_once(" layers to GPU").and_then(|(count, _)| count.split_once('/'))
        {
            loads.push((done.trim().parse().ok()?, all.trim().parse().ok()?, 0., 0.));
        } else if let Some((name, size)) = line.split_once(" model buffer size =")
            && let Some((_, _, card, total)) = loads.last_mut()
        {
            let size: f64 = size.trim().trim_end_matches("MiB").trim().parse().ok()?;
            let name = name.split_whitespace().last().unwrap_or_default();
            *total += size;
            if !name.starts_with("CPU") && !name.ends_with("_Host") {
                *card += size;
            }
        }
    }
    // llama.cpp примеряет раскладку несколько раз, верна последняя. Черновая модель не в счёт.
    let largest = loads.iter().map(|l| l.3).fold(0., f64::max);
    let (done, all, card, total) =
        loads.into_iter().rev().find(|l| l.3 > 0. && l.3 >= largest * 0.9)?;
    let part = card / total;
    (done < all || part < 0.75).then_some((part * 100.).round() as u8)
}

fn whole(path: &Path, start: u64) -> String {
    let mut bytes = Vec::new();
    if let Ok(mut f) = File::open(path)
        && f.seek(SeekFrom::Start(start)).is_ok()
    {
        let _ = f.take(8 * 1024 * 1024).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    Memory,
    Vision,
    Architecture,
    Unknown,
}

// Только после завершения: у живого llama.cpp те же слова есть в обычных предупреждениях.
fn cause(log: &str) -> Cause {
    let t = log.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if any(&["unknown model architecture", "invalid magic", "unsupported model"]) {
        Cause::Architecture
    } else if any(&["out of memory", "failed to allocate", "bad_alloc", "alloc_buffer", "not enough memory"]) {
        Cause::Memory
    } else if any(&["failed to load multimodal", "mmproj", "clip_init", "mtmd"]) && t.contains("fail") {
        Cause::Vision
    } else {
        Cause::Unknown
    }
}

fn explain(cause: Cause, model: &Model) -> String {
    match cause {
        Cause::Architecture => "Эта модель пока не поддерживается llama.cpp. Выберите другую.".into(),
        Cause::Memory => format!(
            "Модели ({:.1} ГБ) не хватило памяти. Закройте тяжёлые программы или выберите модель поменьше.",
            model.gib
        ),
        Cause::Vision => "Модуль зрения не подошёл к модели.".into(),
        Cause::Unknown => "Модель не запустилась. Подробности в журнале.".into(),
    }
}

fn open_log() -> Result<(PathBuf, File)> {
    let path = paths::log();
    fs::create_dir_all(path.parent().context("Нет папки журнала")?)?;
    if fs::metadata(&path).is_ok_and(|m| m.len() > 4 * 1024 * 1024) {
        let _ = fs::rename(&path, path.with_extension("old.log"));
    }
    let file = OpenOptions::new().create(true).append(true).open(&path)?;
    Ok((path, file))
}

async fn healthy(client: &reqwest::Client, base: &str) {
    loop {
        if let Ok(res) = client
            .get(format!("{base}/health"))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            && res.status().is_success()
        {
            return;
        }
        sleep(Duration::from_millis(60)).await;
    }
}

struct Server {
    process: platform::Process,
    client: reqwest::Client,
    base: String,
    log: PathBuf,
    offset: u64,
}

impl Server {
    async fn slot(&self, action: &str, file: &str) -> Result<()> {
        let response = self
            .client
            .post(format!("{}/slots/0?action={action}", self.base))
            .json(&serde_json::json!({"filename": file}))
            .timeout(Duration::from_secs(90))
            .send()
            .await?;
        anyhow::ensure!(response.status().is_success(), "HTTP {}", response.status().as_u16());
        Ok(())
    }
}

enum Launch {
    Ready(Server),
    Failed(Cause),
    Stopped,
}

struct Launcher<'a> {
    exe: &'a Path,
    help: &'a str,
    model: &'a Model,
    out: &'a Outbox,
    stop: &'a AtomicBool,
    tight: bool,
    notes: Option<&'a Notes>,
    load: Load,
}

impl Launcher<'_> {
    async fn launch(&self, plan: &Plan, vision: Option<&Path>) -> Result<Launch> {
        let (log, mut file) = open_log()?;
        let key = uuid::Uuid::new_v4().to_string();
        let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}"))?;
        auth.set_sensitive(true);
        let client = reqwest::Client::builder()
            .default_headers([(reqwest::header::AUTHORIZATION, auth)].into_iter().collect())
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .build()?;
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        let keep = self.notes.is_some();
        let args = arguments(plan, self.help, port, vision, self.tight, keep, self.load);
        writeln!(file, "\n[LocalPC] {:?} {}", self.model.path, args.join(" "))?;
        let offset = file.metadata()?.len();
        let mut cmd = Command::new(self.exe);
        cmd.current_dir(self.exe.parent().context("Нет папки движка")?)
            .env("LLAMA_API_KEY", &key)
            .arg("--model")
            .arg(&self.model.path)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file);
        let mut server = Server {
            process: platform::Process::spawn(&mut cmd).context("Не удалось запустить движок")?,
            client: client.clone(),
            base: format!("http://127.0.0.1:{port}"),
            log,
            offset,
        };
        if !self.load.gentle {
            server.process.full_speed();
        }
        let base = server.base.clone();
        let mut ready = Box::pin(healthy(&client, &base));
        let started = Instant::now();
        let mut shown = u64::MAX;
        loop {
            if self.stop.load(Ordering::Acquire) {
                return Ok(Launch::Stopped);
            }
            if server.process.child.try_wait()?.is_some() {
                return Ok(Launch::Failed(cause(&tail(&server.log, server.offset))));
            }
            if timeout(TICK, &mut ready).await.is_ok() {
                return Ok(Launch::Ready(server));
            }
            let seconds = started.elapsed().as_secs();
            if seconds != shown {
                shown = seconds;
                self.out.progress(format!("Загружаю модель · {seconds} с"), None);
            }
            if seconds > 1200 {
                bail!("Модель не загрузилась за 20 минут. Проверьте диск и свободную память.")
            }
        }
    }
}

async fn supervise(
    config: &Config,
    rx: Receiver<Request>,
    out: &Outbox,
    stop: &AtomicBool,
) -> Result<()> {
    out.progress("Проверяю модель", None);
    let model = model::inspect(&config.model)?;
    let free = ResourceMonitor::new().sample();
    let ram = free.ram_total_gib - free.ram_used_gib;
    let vram = free.vram_total_gib.unwrap_or(0.) - free.vram_used_gib.unwrap_or(0.);
    let exe = engine::prepare(&config.server, vram >= 1.8, &out.loading(), stop)?;
    let notes = Notes::open(&exe);
    let help = capabilities(&exe, notes.as_ref(), stop).await?;
    let gpu = if engine::has_cuda(&exe) { vram } else if cfg!(target_os = "macos") { ram } else { 0. };
    let mut plans = model.plans(ram, gpu, config.context);
    let on_gpu = plans[0].gpu;
    let quiet = if config.gentle { " тихо" } else { "" };
    let identity = format!("{} {} {on_gpu}{quiet}", model.path.display(), model.gib);
    let fast = platform::fast_cores().filter(|_| !config.gentle);
    let drafts = model.draft && help.contains("draft-mtp");
    let way = notes.as_ref().and_then(|notes| {
        let fast_cores = fast.is_some();
        let mut ways = vec![Way { draft: false, fast_cores }];
        if drafts {
            ways.insert(0, Way { draft: true, fast_cores });
        }
        let mut ways = vec![notes.best(&identity, &ways)?];
        if fast_cores {
            ways.push(Way { fast_cores: false, ..ways[0] });
        }
        notes.best(&identity, &ways)
    });
    let way = way.unwrap_or(Way { draft: false, fast_cores: false });
    if way.draft {
        plans.insert(0, Plan { draft: true, ..plans[0].clone() });
    }
    let mut vision = projector::choose(&model.path, &config.mmproj);
    let launcher = Launcher {
        exe: &exe,
        help: &help,
        model: &model,
        out,
        stop,
        tight: model.tight(ram, gpu),
        notes: notes.as_ref(),
        load: Load {
            threads: if config.gentle { Some((cores() / 2).max(1)) } else { fast.filter(|_| way.fast_cores) },
            gentle: config.gentle,
        },
    };
    let give_up = |plan: &Plan| {
        if let Some(notes) = notes.as_ref().filter(|_| plan.draft) {
            notes.give_up_draft(&identity);
        }
    };
    let mut pending: Option<Request> = None;
    let mut index = 0;
    let mut last = Cause::Unknown;
    while let Some(plan) = plans.get(index) {
        let mut server = match launcher.launch(plan, vision.as_deref()).await? {
            Launch::Ready(server) => server,
            Launch::Stopped => return Ok(()),
            Launch::Failed(Cause::Vision) if vision.is_some() => {
                vision = None;
                continue;
            }
            Launch::Failed(Cause::Architecture) => bail!(explain(Cause::Architecture, &model)),
            Launch::Failed(why) => {
                last = why;
                give_up(plan);
                index += 1;
                continue;
            }
        };
        out.send(Event::Ready(Ready {
            ctx: plan.ctx,
            vision: vision.is_some(),
            gpu: plan.gpu,
            spills: if plan.gpu { on_card(&whole(&server.log, server.offset)) } else { None },
            pace: notes.as_ref().and_then(|notes| notes.pace(&identity)),
        }));
        let place = format!("{:?} {} {plan:?} {vision:?}", model.path, model.gib);
        let desk = notes.as_ref().map(|notes| Desk {
            notes,
            place,
            timing: (plan.gpu == on_gpu)
                .then_some((identity.as_str(), Way { draft: plan.draft, ..way })),
        });
        if serve(&mut server, desk.as_ref(), &rx, &mut pending, out, stop).await? {
            return Ok(());
        }
        last = cause(&tail(&server.log, server.offset));
        give_up(plan);
        index += 1;
    }
    if let Some(notes) = &notes {
        notes.forget_flags();
    }
    if pending.is_some() {
        out.send(Event::Done(Err(Failure::Other(explain(last, &model)))));
    }
    bail!(explain(last, &model))
}

struct Desk<'a> {
    notes: &'a Notes,
    place: String,
    timing: Option<(&'a str, Way)>,
}

async fn serve(
    server: &mut Server,
    desk: Option<&Desk<'_>>,
    rx: &Receiver<Request>,
    pending: &mut Option<Request>,
    out: &Outbox,
    stop: &AtomicBool,
) -> Result<bool> {
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(true);
        }
        if server.process.child.try_wait()?.is_some() {
            return Ok(false);
        }
        if pending.is_none() {
            match rx.try_recv() {
                Ok(request) => *pending = Some(request),
                Err(mpsc::TryRecvError::Disconnected) => return Ok(true),
                Err(mpsc::TryRecvError::Empty) => {
                    sleep(Duration::from_millis(30)).await;
                    continue;
                }
            }
        }
        let Some(request) = pending.as_ref() else {
            continue;
        };
        let file = desk
            .filter(|_| request.warm)
            .map(|desk| (desk.notes, notes::name(&desk.place, &request.body)));
        if let Some((notes, file)) = &file
            && notes.has(file)
        {
            match unless(stop, server.slot("restore", file)).await {
                None => return Ok(true),
                Some(Ok(())) => {
                    notes.touch(file);
                    *pending = None;
                    out.send(Event::Done(Ok(Reply::default())));
                    continue;
                }
                Some(Err(_)) => notes.remove(file),
            }
        }
        let visible = std::cell::Cell::new(false);
        let moved = std::cell::Cell::new(Instant::now());
        let mut stream = Box::pin(chat::stream(&server.client, &server.base, &request.body, |d| {
            moved.set(Instant::now());
            visible.set(visible.get() || !matches!(d, Delta::Reading(_)));
            out.send(Event::Delta(d));
        }));
        let result = loop {
            if stop.load(Ordering::Acquire) {
                return Ok(true);
            }
            if request.cancel.load(Ordering::Acquire) {
                break Err(Failure::Stopped);
            }
            if let Ok(result) = timeout(TICK, &mut stream).await {
                break result;
            }
            if moved.get().elapsed().as_secs() > if visible.get() { 300 } else { 1800 } {
                break Err(Failure::Other("Модель перестала отвечать. Попробуйте ещё раз.".into()));
            }
        };
        drop(stream);
        if matches!(result, Err(Failure::Other(_))) {
            // Процесс завершается чуть позже, чем обрывается запрос.
            sleep(TICK * 3).await;
            if server.process.child.try_wait()?.is_some() {
                if visible.get() {
                    *pending = None;
                    out.send(Event::Done(Err(Failure::Other(
                        "Модели не хватило памяти, ответ прерван. Перезапускаю её бережнее.".into(),
                    ))));
                }
                return Ok(false);
            }
        }
        if let (Some((notes, file)), Ok(reply)) = (&file, &result)
            && reply.reading > WORTH_KEEPING_SECS
            && notes.room()
        {
            let Some(saved) = unless(stop, server.slot("save", notes::PART)).await else {
                return Ok(true);
            };
            if saved.is_ok() {
                notes.keep(file);
            }
        }
        if let (Some(desk), Ok(reply)) = (desk, &result)
            && let Some((model, way)) = desk.timing
        {
            desk.notes.timed(model, way, reply.answer_tokens, reply.tokens_per_second);
        }
        *pending = None;
        out.send(Event::Done(result));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plan(gpu: bool) -> Plan {
        Plan { ctx: 16384, gpu, margin: 1024, batch: 512, vision_on_gpu: false, draft: false }
    }

    #[test]
    fn arguments_leave_layer_placement_to_llama_cpp() {
        let help = "--fit-target --cache-ram, --no-warmup\n--no-ui, --no-webui --ctx-checkpoints, --slot-save-path PATH --spec-ngram-mod-n-min N";
        let args = arguments(&plan(true), help, 1, Some(Path::new("m.gguf")), true, true, Load::default());
        let pair = |a: &str, b: &str| args.windows(2).any(|p| p == [a, b]);
        assert!(pair("--fit", "on") && pair("--ubatch-size", "512") && pair("--mmproj", "m.gguf"));
        assert!(pair("--cache-ram", "256") && args.contains(&"--no-mmproj-offload".into()));
        assert!(!args.iter().any(|a| a == "--gpu-layers" || a == "--threads" || a == "--no-webui"));
        assert!(pair("--slot-save-path", notes::DIR));
        assert!(!args.contains(&"--prio".into()));
        let quiet = arguments(&plan(false), "--prio N --threads-batch N", 1, None, false, true, Load { threads: Some(4), gentle: true });
        assert!(quiet.windows(2).any(|p| p == ["--threads", "4"]) && !quiet.contains(&"--threads-batch".into()));
        let mixed = arguments(&plan(false), "--prio N --threads-batch N", 1, None, false, true, Load { threads: Some(4), gentle: false });
        assert!(mixed.windows(2).any(|p| p == ["--threads-batch", &cores().to_string()]) && !mixed.contains(&"--prio".into()));
        assert!(quiet.windows(2).any(|p| p == ["--prio", "-1"]));
        let cpu = arguments(&plan(false), "", 1, None, false, true, Load::default());
        assert!(cpu.windows(2).any(|p| p == ["--gpu-layers", "0"]));
        assert!(!cpu.contains(&"--slot-save-path".into()) && pair("--spec-type", "ngram-mod"));
        assert!(!cpu.contains(&"--spec-type".into()));
        let fast = arguments(&Plan { draft: true, ..plan(true) }, help, 1, None, false, true, Load::default());
        assert!(fast.windows(2).any(|p| p == ["--spec-type", "draft-mtp"]));
        assert!(cpu.contains(&"--no-mmproj".into()) && !cpu.contains(&"--cache-ram".into()));
    }

    #[test]
    fn the_part_on_the_card_is_read_from_the_log() {
        let log = |done: u32, sizes: &[(&str, f64)]| {
            let mut text = format!("0.01 I load_tensors: offloaded {done}/33 layers to GPU\n");
            for (name, size) in sizes {
                text += &format!("0.01 I load_tensors: {name:>12} model buffer size = {size:8.2} MiB\n");
            }
            text
        };
        assert_eq!(on_card(&log(33, &[("CPU_Mapped", 700.), ("CUDA0", 5000.)])), None);
        let split = log(33, &[("CPU_Mapped", 8000.), ("CUDA_Host", 7000.), ("CUDA0", 10000.)]);
        assert_eq!(on_card(&split), Some(40));
        assert_eq!(on_card(&log(20, &[("CPU_Mapped", 2000.), ("CUDA0", 3000.)])), Some(60));
        assert_eq!(on_card(&(split + &log(33, &[("CUDA0", 25000.)]))), None);
        let draft = log(2, &[("CUDA0", 300.)]);
        assert_eq!(on_card(&(log(20, &[("CPU_Mapped", 2000.), ("CUDA0", 3000.)]) + &draft)), Some(60));
        assert_eq!(on_card("load_model: loading model"), None);
    }

    #[test]
    fn failure_causes() {
        assert_eq!(cause("ggml_cuda: CUDA error: out of memory"), Cause::Memory);
        assert_eq!(cause("error: failed to load multimodal model, 'x'"), Cause::Vision);
        assert_eq!(cause("unknown model architecture: 'x'"), Cause::Architecture);
        assert_eq!(cause("model has unused tensor"), Cause::Unknown);
    }

    fn wait(rx: &Receiver<Event>) -> Event {
        rx.recv_timeout(Duration::from_secs(60)).expect("событие")
    }

    fn real(context: usize) -> (Session, Receiver<Event>, Ready) {
        let get = |k: &str| std::env::var(k).unwrap();
        let (out, rx) = Outbox::new(|| ());
        let config = Config {
            model: get("TEST_GGUF"),
            server: get("TEST_SERVER"),
            mmproj: get("TEST_MMPROJ"),
            context,
            gentle: false,
        };
        let session = Session::start(config, out).unwrap();
        loop {
            match wait(&rx) {
                Event::Ready(ready) => return (session, rx, ready),
                Event::Exited(e) => panic!("{e}"),
                _ => (),
            }
        }
    }

    fn body(system: &str, text: &str) -> Value {
        json!({"messages":[{"role":"system","content":system},{"role":"user","content":text}],
            "stream":true,"return_progress":true,"max_tokens":400,"chat_template_kwargs":{"enable_thinking":false}})
    }

    fn done(rx: &Receiver<Event>) -> (String, Result<Reply, Failure>) {
        let mut text = String::new();
        loop {
            match wait(rx) {
                Event::Delta(Delta::Text(t)) => text.push_str(&t),
                Event::Done(result) => return (text, result),
                _ => (),
            }
        }
    }

    #[test]
    #[ignore = "Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
    fn real_server_streams_stops_and_reuses_the_prompt() {
        let (mut session, rx, ready) = real(8192);
        assert!(ready.vision && ready.ctx == 8192);
        let system = "Отвечай кратко. ".repeat(80);
        session.ask(body(&system, "Напиши длинный рассказ о море")).unwrap();
        loop {
            match wait(&rx) {
                Event::Delta(Delta::Text(_)) => break session.cancel(),
                Event::Done(r) => panic!("{r:?}"),
                _ => (),
            }
        }
        assert_eq!(done(&rx).1, Err(Failure::Stopped));
        session.ask(body(&system, "Сколько будет 2+2? Только число.")).unwrap();
        let (text, reply) = done(&rx);
        let reply = reply.unwrap();
        println!("{text} {reply:?}");
        assert!(!text.is_empty() && reply.cached_tokens > 200);
    }

    #[test]
    #[ignore = "Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
    fn real_server_takes_any_foreign_schema() {
        use crate::mcp::schema::{simplify, tests::nasty};
        let (mut session, rx, _) = real(8192);
        let mut ask = |schemas: &[Value], choice: &str| {
            let tool = |(i, schema): (usize, &Value)| json!({"type":"function","function":{"name":format!("server__tool_{i}"),"description":"Сделать","parameters":schema}});
            let mut body = body("Вызывай инструменты.", "Вызови любой инструмент");
            body["tools"] = schemas.iter().enumerate().map(tool).collect();
            body["tool_choice"] = json!(choice);
            body["max_tokens"] = json!(24);
            session.ask(body).unwrap();
            done(&rx).1
        };
        let refused: Vec<_> = nasty().iter().filter_map(|raw| ask(std::slice::from_ref(raw), "required").err()).collect();
        println!("без упрощения отклонено {} из {}: {refused:?}", refused.len(), nasty().len());
        assert!(!refused.is_empty(), "упрощать больше незачем");
        let simple: Vec<_> = nasty().iter().map(simplify).collect();
        for choice in ["auto", "required"] {
            ask(&simple, choice).unwrap_or_else(|e| panic!("{choice}: {e:?}"));
        }
    }

    #[test]
    #[ignore = "Set TEST_SERVER, TEST_GGUF and TEST_MMPROJ"]
    fn real_server_remembers_instructions_after_a_restart() {
        let system = format!("Проверка {}. {}", uuid::Uuid::new_v4(), "Отвечай кратко. ".repeat(400));
        for restarted in [false, true] {
            let launch = Instant::now();
            let (mut session, rx, _) = real(8192);
            let loaded = launch.elapsed().as_secs_f32();
            let start = Instant::now();
            let mut instructions = body(&system, ".");
            instructions["max_tokens"] = json!(1);
            session.warm(instructions).unwrap();
            let warmed = done(&rx).1.unwrap();
            let read = start.elapsed().as_secs_f32();
            session.ask(body(&system, "Сколько будет 2+2? Только число.")).unwrap();
            let (text, reply) = done(&rx);
            let reply = reply.unwrap();
            println!("загрузка {loaded:.1} с, инструкции {read:.1} с, ответ {text:?} {reply:?}");
            assert!(!text.is_empty() && reply.cached_tokens > 1000);
            assert_eq!(warmed.prompt_tokens == 0, restarted, "{warmed:?}");
        }
    }
}
