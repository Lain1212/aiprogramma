use crate::{
    chat::{self, ApiMessage},
    engine,
    model::{Model, Plan},
};
use anyhow::{Context, Result, bail};
use std::os::windows::{
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::CommandExt,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};
use windows_sys::Win32::System::JobObjects::*;

#[derive(Debug)]
pub enum RuntimeEvent {
    Prepared(Result<(Model, Option<String>), String>),
    Started(u32, PathBuf, String),
    Ready(String),
    Token(String),
    Complete(Result<(), String>),
    Failed(String),
    EngineInstalled(Result<String, String>),
    Status(String),
}
type Request = (Vec<ApiMessage>, Arc<AtomicBool>, Option<Vec<u8>>);
pub struct Session {
    tx: Sender<Request>,
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Session {
    #[cfg(test)]
    pub(crate) fn test_channel() -> (Self, Receiver<Request>) {
        let (tx, rx) = mpsc::channel();
        (
            Self {
                tx,
                stop: Arc::default(),
                cancel: Arc::default(),
                worker: None,
            },
            rx,
        )
    }
    pub fn start(
        exe: PathBuf,
        model: Model,
        plans: Vec<Plan>,
        events: Sender<RuntimeEvent>,
        projector: Option<PathBuf>,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let worker = thread::Builder::new().name("llama".into()).spawn(move || {
            let result = std::panic::catch_unwind(|| -> Result<()> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                rt.block_on(supervise(
                    &exe,
                    model,
                    plans,
                    rx,
                    &events,
                    &flag,
                    projector.as_deref(),
                ))
            })
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Ошибка потока llama.cpp")));
            if let Err(e) = result {
                let _ = events.send(RuntimeEvent::Failed(format!("{e:#}")));
            }
        })?;
        Ok(Self {
            tx,
            stop,
            cancel: Arc::default(),
            worker: Some(worker),
        })
    }
    pub fn ask(&mut self, messages: Vec<ApiMessage>) -> Result<()> {
        self.ask_with_image(messages, None)
    }
    pub fn ask_with_image(
        &mut self,
        messages: Vec<ApiMessage>,
        image: Option<Vec<u8>>,
    ) -> Result<()> {
        self.cancel = Arc::default();
        self.tx
            .send((messages, self.cancel.clone(), image))
            .map_err(|_| anyhow::anyhow!("Сервер уже остановлен"))
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Process {
    child: Child,
    _job: Option<OwnedHandle>,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn launch(cmd: &mut Command) -> Result<Process> {
    let child = cmd
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .spawn()
        .context("Не удалось запустить llama-server.exe")?;
    let mut process = Process { child, _job: None };
    // The job handle belongs only to the parent. Windows closes it even on a GUI crash.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        process._job = Some(OwnedHandle::from_raw_handle(job));
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
        ) == 0
            || AssignProcessToJobObject(job, process.child.as_raw_handle()) == 0
        {
            return Err(std::io::Error::last_os_error())
                .context("Windows не разрешила контролировать процесс llama-server");
        }
    }
    Ok(process)
}
fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    cmd
}
async fn capabilities(exe: &Path, stop: &AtomicBool) -> Result<String> {
    let tmp = std::env::temp_dir().join(format!("llama-{}.txt", uuid::Uuid::new_v4()));
    let result = async {
        let f = File::create(&tmp)?;
        let mut p = launch(command(exe).arg("--help").stderr(f.try_clone()?).stdout(f))?;
        let start = Instant::now();
        while p.child.try_wait()?.is_none() {
            if stop.load(Ordering::Acquire) {
                bail!("Остановлено")
            }
            if start.elapsed().as_secs() > 20 {
                bail!(
                    "llama-server не отвечает на --help. Проверьте DLL или скачайте движок заново."
                )
            }
            sleep(Duration::from_millis(60)).await;
        }
        let text = String::from_utf8_lossy(&fs::read(&tmp)?).into_owned();
        if !text.contains("--model") || !text.contains("--port") {
            bail!(
                "Неверный сервер или отсутствуют DLL. Установите llama.cpp из настроек. {}",
                text.chars().take(250).collect::<String>()
            )
        }
        Ok(text)
    }
    .await;
    let _ = fs::remove_file(tmp);
    result
}
fn args(plan: &Plan, help: &str, port: u16) -> Vec<String> {
    let mut a = vec![
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
    ];
    for (flag, n) in [
        ("-c", plan.ctx),
        ("-b", plan.batch),
        ("-ub", plan.batch),
        ("-t", plan.threads),
        ("-np", 1),
    ] {
        a.extend([flag.into(), n.to_string()]);
    }
    let has = |name: &str| {
        help.split(|c: char| c.is_whitespace() || c == ',')
            .any(|word| word == name)
    };
    for (flag, value) in [
        ("--load-mode", "mmap"),
        ("--lazy-mode", "on"),
        ("--cache-ram", "0"),
        ("--no-cache-idle-slots", ""),
        ("--reasoning", "off"),
        ("--no-reasoning-preserve", ""),
        ("--reasoning-budget", "0"),
        ("--no-warmup", ""),
        ("--jinja", ""),
        ("--no-webui", ""),
        ("--no-mmproj", ""),
    ] {
        if has(flag) {
            a.push(flag.into());
            if !value.is_empty() {
                a.push(value.into())
            }
        }
    }
    if let Some(reserve) = plan.fit_mib {
        a.extend([
            "--fit".into(),
            "on".into(),
            "--fit-target".into(),
            reserve.to_string(),
        ]);
        if has("--mmproj-device") {
            a.extend(["--mmproj-device".into(), "none".into()]);
        }
        if has("--flash-attn") {
            a.extend(["--flash-attn".into(), "on".into()]);
        }
    } else {
        if has("--fit") {
            a.extend(["--fit".into(), "off".into()]);
        }
        a.extend(["-ngl".into(), plan.gpu.to_string()]);
        if plan.cpu_moe > 0 && has("--n-cpu-moe") {
            a.extend(["--n-cpu-moe".into(), plan.cpu_moe.to_string()])
        }
    }
    a
}
fn tail(path: &Path, start: u64) -> String {
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let mut b = Vec::new();
    if f.seek(SeekFrom::Start(start.max(len.saturating_sub(8192))))
        .is_ok()
    {
        let _ = f.take(8192).read_to_end(&mut b);
    }
    String::from_utf8_lossy(&b).into_owned()
}
fn fatal(text: &str) -> Option<&'static str> {
    let t = text.to_lowercase();
    if t.contains("unknown argument") || t.contains("invalid argument: --") {
        return Some("Движок не поддерживает параметр запуска");
    }
    if [
        "out of memory",
        "failed to allocate",
        "bad_alloc",
        "failed to fit params",
        "unable to fit model",
        "cudamalloc failed",
        "not enough memory",
        "cuda error: memory allocation",
    ]
    .iter()
    .any(|e| t.contains(e))
    {
        return Some("Недостаточно RAM или VRAM");
    }
    if t.contains("ggml_assert")
        || t.contains("abort()")
        || t.contains("aborted")
        || t.contains("fatal error")
    {
        return Some("Аварийное завершение llama.cpp");
    }
    None
}
fn detail(reason: &str, text: &str) -> String {
    let lines = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.contains("unused tensor"))
        .rev()
        .take(5)
        .collect::<Vec<_>>();
    format!(
        "{reason}\n{}",
        lines
            .into_iter()
            .rev()
            .map(|l| l.chars().take(210).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    )
}
fn open_log(exe: &Path) -> Result<(PathBuf, File)> {
    let path = exe.with_file_name("llama-server.log");
    let open = |p: &Path| OpenOptions::new().create(true).append(true).open(p);
    if let Ok(f) = open(&path) {
        return Ok((path, f));
    }
    let mut dirs = vec![engine::runtime_root()];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("LocalPC-Agent/Runtime"));
    }
    for dir in dirs {
        let path = dir.join("llama-server.log");
        if fs::create_dir_all(&dir).is_ok()
            && let Ok(f) = open(&path)
        {
            return Ok((path, f));
        }
    }
    bail!("Нет доступа к журналу. Проверьте права на папку Runtime.")
}
const TICK: Duration = Duration::from_millis(150);
async fn health(client: &reqwest::Client, base: &str) -> Result<()> {
    loop {
        if let Ok(res) = client
            .get(format!("{base}/health"))
            .timeout(Duration::from_secs(2))
            .send()
            .await
            && res.status().is_success()
            && res
                .json::<serde_json::Value>()
                .await
                .is_ok_and(|v| v["status"] == "ok")
        {
            return Ok(());
        }
        sleep(Duration::from_millis(400)).await;
    }
}
async fn supervise(
    exe: &Path,
    model: Model,
    mut plans: Vec<Plan>,
    rx: Receiver<Request>,
    events: &Sender<RuntimeEvent>,
    stop: &AtomicBool,
    projector: Option<&Path>,
) -> Result<()> {
    if !engine::valid(exe) {
        bail!("Нужен llama-server.exe с комплектом DLL, не ggml-rpc-server.exe")
    }
    if let Some(path) = projector {
        crate::projector::validate_pair(&model.path, path)?;
    }
    let (path, mut log) = open_log(exe)?;
    events.send(RuntimeEvent::Started(
        0,
        path.clone(),
        "Проверяю движок…".into(),
    ))?;
    let help = match capabilities(exe, stop).await {
        Ok(h) => h,
        Err(e) => {
            writeln!(log, "{e:#}")?;
            return Err(e);
        }
    };
    if !help.contains("--fit-target") || !help.contains("--fit ") {
        plans.retain(|p| p.fit_mib.is_none());
    }
    if !help.contains("--n-cpu-moe") {
        for p in &mut plans {
            if p.cpu_moe > 0 {
                p.gpu = p.gpu.min(model.layers.saturating_sub(p.cpu_moe));
                p.cpu_moe = 0
            }
        }
    }
    let key = uuid::Uuid::new_v4().to_string();
    let mut headers = reqwest::header::HeaderMap::new();
    if help.contains("LLAMA_API_KEY") {
        let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}"))?;
        auth.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, auth);
    }
    let client = reqwest::Client::builder()
        .default_headers(headers)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .build()?;
    let mut pending: Option<Request> = None;
    for (i, p) in plans.iter().enumerate() {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let base = format!("http://127.0.0.1:{port}");
        let mut args = args(p, &help, port);
        if let Some(path) = projector {
            if !help.contains("--mmproj ") || !path.is_absolute() || !path.is_file() {
                bail!(
                    "Нужны поддержка --mmproj и подходящий файл проектора GGUF. Для текстового режима очистите путь к mmproj."
                );
            }
            args.retain(|a| a != "--no-mmproj");
            args.extend(["--mmproj".to_owned(), path.to_string_lossy().into_owned()]);
        }
        let mut desc = format!("контекст {} · слоёв на GPU {}", p.ctx, p.gpu);
        if p.fit_mib.is_some() {
            desc = format!("контекст {} · автоподбор GPU для Vision", p.ctx);
        } else if p.cpu_moe > 0 {
            desc.push_str(&format!(" · эксперты на CPU в {} слоях", p.cpu_moe));
        }
        writeln!(
            log,
            "\n[LocalPC] попытка {}: {:?} {}",
            i + 1,
            model.path,
            args.join(" ")
        )?;
        let offset = log.metadata()?.len();
        let mut cmd = command(exe);
        if help.contains("LLAMA_API_KEY") {
            cmd.env("LLAMA_API_KEY", &key);
        }
        cmd.arg("--model")
            .arg(&model.path)
            .args(&args)
            .stdout(log.try_clone()?)
            .stderr(log.try_clone()?);
        drop(listener);
        let mut proc = launch(&mut cmd)?;
        let label = if i == 0 {
            "Загрузка"
        } else {
            "Повтор с меньшей нагрузкой"
        };
        events.send(RuntimeEvent::Started(
            proc.child.id(),
            path.clone(),
            format!("{label} {}/{} · {desc}", i + 1, plans.len()),
        ))?;
        let started = Instant::now();
        let mut ready = Box::pin(health(&client, &base));
        let mut loaded = false;
        let mut sent = false;
        let mut tick = Instant::now();
        let (reason, recoverable) = loop {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            if let Some(exit) = proc.child.try_wait()? {
                let logs = tail(&path, offset);
                let why = fatal(&logs).map(str::to_owned).unwrap_or_else(|| {
                    format!("llama-server завершился ({exit}). Проверьте DLL и свободную память.")
                });
                let recoverable = !why.contains("не поддерживает")
                    && !logs.contains("unknown model architecture")
                    && !logs.contains("invalid magic")
                    && !matches!(exit.code().map(|n| n as u32), Some(0xc0000135 | 0xc000007b));
                break (why, recoverable);
            }
            if !loaded {
                if let Some(e) = fatal(&tail(&path, offset)) {
                    break (e.to_owned(), !e.contains("не поддерживает"));
                }
                if tick.elapsed().as_secs() >= 5 {
                    events.send(RuntimeEvent::Status(format!(
                        "{label} · {} с · {desc}",
                        started.elapsed().as_secs()
                    )))?;
                    tick = Instant::now();
                }
                if started.elapsed() > Duration::from_secs(900) {
                    break (
                        "За 15 минут сервер не стал готов. Проверьте диск и память.".into(),
                        false,
                    );
                }
                if timeout(TICK, &mut ready).await.is_ok() {
                    loaded = true;
                    events.send(RuntimeEvent::Ready(desc.clone()))?;
                }
                continue;
            }
            if pending.is_none() {
                match rx.try_recv() {
                    Ok(req) => pending = Some(req),
                    Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                    Err(mpsc::TryRecvError::Empty) => {
                        sleep(TICK).await;
                        continue;
                    }
                }
            }
            let Some((messages, cancel, image)) = pending.as_ref() else {
                continue;
            };
            let mark = log.metadata()?.len();
            let last = std::cell::Cell::new(Instant::now());
            let visible = std::cell::Cell::new(false);
            events.send(RuntimeEvent::Status("Обрабатываю запрос…".into()))?;
            let mut progress = Instant::now();
            let request_start = progress;
            let result = {
                let mut stream = Box::pin(chat::stream(
                    &client,
                    &base,
                    p.ctx,
                    messages,
                    image.as_deref(),
                    |token| {
                        last.set(Instant::now());
                        visible.set(true);
                        let _ = events.send(RuntimeEvent::Token(token));
                    },
                ));
                loop {
                    if stop.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    if cancel.load(Ordering::Acquire) {
                        break Err(anyhow::anyhow!("Ответ остановлен пользователем"));
                    }
                    if let Ok(r) = timeout(TICK, &mut stream).await {
                        break r;
                    }
                    if proc.child.try_wait()?.is_some() {
                        break Err(anyhow::anyhow!("Процесс llama-server остановился"));
                    }
                    let logs = tail(&path, mark);
                    if let Some(e) = fatal(&logs) {
                        break Err(anyhow::anyhow!(e));
                    }
                    if !visible.get() && progress.elapsed().as_secs() >= 5 {
                        events.send(RuntimeEvent::Status(format!(
                            "Обработка запроса · {} с",
                            last.get().elapsed().as_secs()
                        )))?;
                        progress = Instant::now();
                    }
                    if logs.contains("stop: cancel task") {
                        break Err(anyhow::anyhow!("Сервер отменил запрос"));
                    }
                    if request_start.elapsed().as_secs() > 7200
                        || last.get().elapsed().as_secs() > if visible.get() { 300 } else { 1800 }
                    {
                        break Err(anyhow::anyhow!(if visible.get() {
                            "Модель не выдавала новых токенов 5 минут. Возможно, не хватает памяти или сервер завис."
                        } else {
                            "Модель не выдала первый токен за 30 минут. Проверьте llama-server.log, свободную RAM/VRAM и размер контекста."
                        }));
                    }
                }
            };
            sent = visible.get();
            let outcome = match result {
                Ok(()) => Ok(()),
                Err(e) if cancel.load(Ordering::Acquire) => Err(e.to_string()),
                Err(e) => {
                    let logs = tail(&path, mark);
                    let why = format!("{e:#}");
                    if let Some(reason) = fatal(&logs).or_else(|| fatal(&why)) {
                        break (format!("{reason}. {why}"), true);
                    }
                    if proc.child.try_wait()?.is_some() {
                        break (format!("llama-server остановился. {why}"), true);
                    }
                    let msg = detail(&why, &logs);
                    writeln!(log, "[LocalPC] {why}")?;
                    Err(msg)
                }
            };
            pending = None;
            sent = false;
            events.send(RuntimeEvent::Complete(outcome))?;
        };
        drop(proc);
        let logs = tail(&path, offset);
        let diagnosis = detail(&reason, &logs);
        writeln!(log, "[LocalPC] {reason}")?;
        if !recoverable {
            bail!("{diagnosis}")
        }
        if i + 1 == plans.len() {
            bail!(
                "{diagnosis}\nПопытки исчерпаны. Если памяти не хватает, выберите меньший GGUF (7–14B)."
            )
        }
        if sent {
            pending = None;
            events.send(RuntimeEvent::Complete(Err(diagnosis)))?
        }
    }
    bail!("Нет доступных параметров запуска")
}

#[cfg(test)]
static SERVER_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vision_fit_leaves_gpu_layers_to_llama_cpp() {
        let plan = Plan {
            ctx: 12288,
            gpu: 41,
            cpu_moe: 34,
            batch: 128,
            threads: 8,
            fit_mib: Some(2560),
        };
        let args = args(
            &plan,
            "--fit --fit-target --mmproj-device --flash-attn --n-cpu-moe",
            1234,
        );
        assert!(args.windows(2).any(|p| p == ["--fit", "on"]));
        assert!(args.windows(2).any(|p| p == ["--fit-target", "2560"]));
        assert!(args.windows(2).any(|p| p == ["--mmproj-device", "none"]));
        assert!(
            !args
                .iter()
                .any(|a| matches!(a.as_str(), "-ngl" | "--n-cpu-moe"))
        );
    }

    // No UIA, filename, alt text or prior observation is given to the model.
    // The requested colors and their order are available only in the PNG.
    #[test]
    #[ignore = "Requires TEST_SERVER, TEST_GGUF and a compatible TEST_MMPROJ"]
    fn real_vision_pixels() -> Result<()> {
        let _lock = SERVER_TEST.lock().unwrap();
        let model = crate::model::inspect(&std::env::var("TEST_GGUF")?)?;
        let projector = PathBuf::from(std::env::var("TEST_MMPROJ")?);
        let snapshot = crate::monitor::ResourceMonitor::new().sample(None);
        let plans = model.session_plans(
            snapshot.ram_total_gib - snapshot.ram_used_gib,
            snapshot.vram_total_gib.unwrap_or(0.) - snapshot.vram_used_gib.unwrap_or(0.),
            None,
            true,
        );
        let (tx, rx) = mpsc::channel();
        let mut session = Session::start(
            std::env::var("TEST_SERVER")?.into(),
            model,
            plans,
            tx,
            Some(projector),
        )?;
        let mut palette = [
            ("red", [255u8, 0, 0]),
            ("blue", [0, 0, 255]),
            ("green", [0, 200, 0]),
            ("yellow", [255, 255, 0]),
        ];
        let seed = uuid::Uuid::new_v4();
        for i in 0..3 {
            palette.swap(i, i + seed.as_bytes()[i] as usize % (4 - i));
        }
        let img =
            image::RgbImage::from_fn(768, 320, |x, _| image::Rgb(palette[x as usize / 256].1));
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png)?;
        let mut answer = String::new();
        let start = Instant::now();
        loop {
            if start.elapsed() > Duration::from_secs(300) {
                bail!("Vision test timeout")
            }
            match rx.recv_timeout(Duration::from_secs(60))? {
                RuntimeEvent::Ready(_)=>session.ask_with_image(vec![
                    ApiMessage{role:"system".into(),content:"Answer briefly in English.".into()},
                    ApiMessage{role:"user".into(),content:"Name the three vertical color bands in this image from left to right. Return only three basic color names separated by spaces.".into()}
                ],Some(png.get_ref().clone()))?,
                RuntimeEvent::Token(token)=>answer.push_str(&token),
                RuntimeEvent::Complete(Ok(()))=>break,
                RuntimeEvent::Complete(Err(e))|RuntimeEvent::Failed(e)=>bail!("{e}"),
                _=>()
            }
        }
        let expected = palette[..3]
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>();
        let answer = answer.to_lowercase();
        eprintln!("PNG expected {expected:?}; GGUF {answer:?}");
        let actual = answer
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        Ok(())
    }
    #[test]
    fn warnings_are_not_failures() {
        assert_eq!(
            fatal(
                "model has unused tensor blk.40 -- ignoring\nchat template supports preserving reasoning"
            ),
            None
        );
        assert!(fatal("CUDA error: out of memory").is_some());
        assert!(fatal("common_fit_params: failed to fit params to free device memory").is_some());
        assert!(fatal("error: unknown argument: --model").is_some());
    }
    #[test]
    #[ignore = "Set TEST_SERVER and TEST_GGUF"]
    fn real_server() -> Result<()> {
        let _lock = SERVER_TEST.lock().unwrap();
        let exe = PathBuf::from(std::env::var("TEST_SERVER")?);
        let m = crate::model::inspect(&std::env::var("TEST_GGUF")?)?;
        let plans = m.plans(8., 0., Some((512, 0)));
        let (tx, rx) = mpsc::channel();
        let mut session = Session::start(exe, m, plans, tx, None)?;
        let mut tokens = 0;
        let messages = vec![
            ApiMessage {
                role: "system".into(),
                content: "Tell stories.".into(),
            },
            ApiMessage {
                role: "user".into(),
                content: "Once upon a time".into(),
            },
        ];
        let mut stage = 0;
        let start = Instant::now();
        loop {
            if start.elapsed().as_secs() > 60 {
                bail!("Integration timeout")
            }
            match rx.recv_timeout(Duration::from_secs(30))? {
                RuntimeEvent::Ready(_) => session.ask(messages.clone())?,
                RuntimeEvent::Token(_) => {
                    tokens += 1;
                    if stage == 0 {
                        stage = 1;
                        session.cancel()
                    }
                }
                RuntimeEvent::Failed(e) => bail!("{e}"),
                RuntimeEvent::Complete(result) => {
                    if stage == 1 {
                        println!("first stream: {tokens} tokens {result:?}");
                        assert!(result.as_ref().is_err_and(|e| e.contains("остановлен")));
                        stage = 2;
                        tokens = 0;
                        // A second open-ended story legitimately hits a 512-token
                        // limit. Probe recovery with a bounded ordinary request.
                        session.ask(vec![
                            ApiMessage {
                                role: "system".into(),
                                content: "Answer briefly.".into(),
                            },
                            ApiMessage {
                                role: "user".into(),
                                content: "What is 2+2? Give only the number.".into(),
                            },
                        ])?;
                        continue;
                    }
                    if let Err(e) = result {
                        bail!("{e}")
                    }
                    assert!(tokens > 0);
                    println!("second stream: {tokens} tokens");
                    break;
                }
                _ => {}
            }
        }
        drop(session);
        Ok(())
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    #[test]
    #[ignore = "Use only an isolated test server, appends synthetic OOM to its log"]
    fn simulated_oom_restarts_once() -> Result<()> {
        let _lock = SERVER_TEST.lock().unwrap();
        let exe = PathBuf::from(std::env::var("TEST_SERVER")?);
        let m = crate::model::inspect(&std::env::var("TEST_GGUF")?)?;
        let plans = m.plans(8., 0., Some((1024, 0)));
        let (tx, rx) = mpsc::channel();
        let session = Session::start(exe, m, plans, tx, None)?;
        let mut ids = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(30))? {
                RuntimeEvent::Started(pid, path, _) if pid != 0 => {
                    ids.push(pid);
                    if ids.len() == 1 {
                        writeln!(
                            OpenOptions::new().append(true).open(path)?,
                            "[test] CUDA error: out of memory"
                        )?;
                    }
                }
                RuntimeEvent::Failed(e) => bail!("{e}"),
                RuntimeEvent::Ready(desc) => {
                    assert_eq!(ids.len(), 2);
                    assert_ne!(ids[0], ids[1]);
                    assert!(desc.contains("512"));
                    break;
                }
                _ => {}
            }
        }
        drop(session);
        Ok(())
    }
}
