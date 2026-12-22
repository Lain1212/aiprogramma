//! Private, single-flight Qwen 0.33 MCP transport. The model never gets a
//! generic MCP endpoint. Each connection owns its input state and AX caches.
use super::{NotSent, runtime::VERSION};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{JobObjects::*, Threading::CREATE_NO_WINDOW};

const PROTOCOL: &str = "2025-06-18";
const MAX_REPLY: usize = 32 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(15);
// EXTRA_TOOLS also publishes browser, clipboard, process termination,
// recording and configuration methods. Never expose the entire catalogue.
const DESKTOP: &[&str] = &[
    "list_apps",
    "list_windows",
    "get_screen_size",
    "get_desktop_state",
    "get_cursor_position",
    "get_window_state",
    "launch_app",
    "bring_to_front",
    "set_window_frame",
    "click",
    "double_click",
    "right_click",
    "move_cursor",
    "scroll",
    "drag",
    "type_text",
    "press_key",
    "hotkey",
    "key_down",
    "key_up",
    "get_state",
    "get_screenshot",
    "get_accessibility_tree",
    "verify_state",
];

pub struct Driver {
    child: Child,
    job: OwnedHandle,
    tx: Option<SyncSender<Vec<u8>>>,
    rx: Receiver<Result<Value>>,
    cancel: Arc<AtomicBool>,
    id: u64,
    tools: HashSet<String>,
    held: Option<String>,
    dragging: bool,
}

impl Driver {
    pub fn connect(exe: &Path, cancel: Arc<AtomicBool>) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Acquire), "Управление остановлено");
        ensure!(exe.is_absolute(), "Нужен абсолютный путь к CUA Driver");
        let bin = exe.parent().context("Нет папки CUA Driver")?;
        let home = bin.parent().unwrap_or(bin).join("QwenState");
        // Открытые программы получают ту же текущую папку, и файл, сохранённый по
        // короткому имени, должен оказаться на виду, а не рядом с драйвером.
        let desktop = crate::agent::policy::desktop();
        let start = if desktop.is_dir() { desktop.as_path() } else { bin };
        // Avoid an existing Qwen daemon, autostart, UIAccess or a shared
        // ~/.cua-driver/config.json. Managed/user policy ceilings still apply.
        let job = new_job()?;
        let mut child = Command::new(exe)
            .args(["mcp", "--direct"])
            .current_dir(start)
            .env("HOME", &home)
            .env("CUA_DRIVER_RS_HOME", &home)
            .env("CUA_DRIVER_RS_TELEMETRY_ENABLED", "false")
            .env("CUA_DRIVER_RS_UPDATE_CHECK", "false")
            .env("CUA_DRIVER_EXTRA_TOOLS", "1")
            .env("CUA_DRIVER_RS_COORDINATE_SPACE", "0")
            .env("CUA_DRIVER_DISABLE_UNRESTRICTED", "1")
            .env_remove("CUA_DRIVER_DANGEROUSLY_BYPASS_APPROVALS")
            .env_remove("CUA_DRIVER_USE_UIACCESS")
            .env_remove("QWEN_CUA_UIACCESS_WORKER_PATH")
            .env_remove("MCP_MODEL_PAYLOAD_FILTER")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Не удалось запустить Qwen CUA Driver")?;
        // SAFETY: both owned handles are live for the duration of this call.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            let err = std::io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(err).context("Windows не разрешила контролировать процесс CUA");
        }
        let mut input = child.stdin.take().context("Нет канала ввода CUA")?;
        let mut output = BufReader::new(child.stdout.take().context("Нет канала вывода CUA")?);
        // Either pipe (including writes of long text) can block if the driver
        // hangs. Neither may block the deadline or Stop All checks.
        let (tx, requests) = mpsc::sync_channel::<Vec<u8>>(1);
        let (replies, rx) = mpsc::sync_channel(1);
        let stopped = cancel.clone();
        thread::Builder::new()
            .name("cua-send".into())
            .spawn(move || {
                while let Ok(bytes) = requests.recv() {
                    if stopped.load(Ordering::Acquire) || input.write_all(&bytes).is_err() {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("cua-recv".into())
            .spawn(move || {
                loop {
                    let result = read_frame(&mut output, MAX_REPLY);
                    let failed = result.is_err();
                    if replies.send(result).is_err() || failed {
                        break;
                    }
                }
            })?;
        let mut driver = Self {
            child,
            job,
            tx: Some(tx),
            rx,
            cancel,
            id: 0,
            tools: HashSet::new(),
            held: None,
            dragging: false,
        };
        let hello = driver.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": {"name": "local-pc-agent", "version": env!("CARGO_PKG_VERSION")}
            }),
            Duration::from_secs(12),
        )?;
        check_server(&hello)?;
        let catalogue = driver.request("tools/list", json!({}), Duration::from_secs(10))?;
        driver.tools = desktop_tools(&catalogue)?;
        Ok(driver)
    }

    pub fn alive(&mut self) -> bool {
        if self.tx.is_some()
            && !self.cancel.load(Ordering::Acquire)
            && matches!(self.child.try_wait(), Ok(None))
        {
            return true;
        }
        self.stop();
        false
    }

    /// Return the unmodified MCP result. Images stay in content[], UIA in
    /// structuredContent. No implicit retries, even for broken connections.
    pub fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        ensure!(self.alive(), "CUA остановлен или соединение потеряно");
        let key = args["key"].as_str().unwrap_or_default();
        if let Some(held) = &self.held {
            if name != "key_up" || key != held || !self.tools.contains("key_up") {
                self.stop();
                bail!("Закрыта сессия CUA с незавершённым удержанием клавиши");
            }
        }
        ensure!(
            self.tools.contains(name),
            "Инструмент Qwen CUA недоступен: {name}"
        );
        ensure!(args.is_object(), "Ожидался объект аргументов CUA");
        // A crash of the LocalPC host must not kill Qwen between physical
        // press and release. A closed pipe still ends its private SDK session.
        let gesture = matches!(
            name,
            "click" | "right_click" | "double_click" | "drag" | "press_key" | "hotkey"
        );
        if name == "key_down" {
            ensure!(!key.is_empty(), "Не указана клавиша");
            ensure!(
                self.tools.contains("key_up"),
                "Драйвер не поддерживает отпускание клавиши"
            );
            set_limits(&self.job, false)?;
            self.held = Some(key.to_owned());
        } else if gesture {
            set_limits(&self.job, false)?;
            self.dragging = name == "drag";
        }
        let timeout = match name {
            "key_down" | "key_up" => Duration::from_secs(2),
            "launch_app" | "list_apps" => Duration::from_secs(30),
            _ => Duration::from_secs(15),
        };
        let response = self
            .request(
                "tools/call",
                json!({"name":name, "arguments":args}),
                timeout,
            )
            .and_then(check_result);
        if self.held.is_some() && response.is_err() {
            self.stop();
        } else if name == "key_up" || gesture {
            self.held = None;
            self.dragging = false;
            if let Err(error) = set_limits(&self.job, true) {
                self.stop();
                return Err(error);
            }
        }
        response
    }

    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        self.id += 1;
        let mut frame = Vec::new();
        if method == "tools/list" {
            frame.extend_from_slice(
                b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            );
        }
        serde_json::to_writer(
            &mut frame,
            &json!({"jsonrpc":"2.0", "id":self.id, "method":method, "params":params}),
        )?;
        frame.push(b'\n');
        let reply = self
            .tx
            .as_ref()
            .context("CUA остановлен")?
            .try_send(frame)
            .map_err(|_| anyhow::anyhow!("Потерян канал отправки CUA"))
            .and_then(|_| wait_reply(&self.rx, self.id, &self.cancel, timeout));
        if reply.is_err() {
            // Late frames and stale state from failed sessions must never be
            // accepted as the result of a new action.
            self.stop();
        }
        reply
    }

    fn stop(&mut self) {
        if self.tx.take().is_none() {
            return;
        }
        // Closing the writer sends EOF: Qwen shuts down the SDK, releases
        // held keys and destroys its own overlay. Escalate only if hung.
        // A drag is a single native call lasting up to 800 ms. Its release
        // belongs to Qwen, so allow this one in-flight gesture time to unwind.
        let grace = if self.dragging { 1800 } else { 450 };
        let deadline = Instant::now() + Duration::from_millis(grace);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(POLL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.stop();
    }
}

fn new_job() -> Result<OwnedHandle> {
    // SAFETY: unnamed, non-inheritable Windows job with one owning handle.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    set_limits(&job, true)?;
    Ok(job)
}

fn set_limits(job: &OwnedHandle, kill_on_exit: bool) -> Result<()> {
    // Exclude user applications launched by the driver. Closing LocalPC must
    // not kill an editor, browser or unsaved document.
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    if kill_on_exit {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    }
    // SAFETY: job is owned, info and its exact buffer length match the class.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error()).context("Ошибка контроля процесса CUA");
    }
    Ok(())
}

fn read_frame(reader: &mut impl BufRead, limit: usize) -> Result<Value> {
    let mut line = Vec::new();
    let n = reader
        .take((limit + 1) as u64)
        .read_until(b'\n', &mut line)?;
    ensure!(
        n > 0,
        "CUA разорвал соединение. Проверьте интерактивный сеанс Windows и права"
    );
    ensure!(n <= limit, "Слишком большой ответ CUA");
    ensure!(line.last() == Some(&b'\n'), "Неполный ответ CUA");
    serde_json::from_slice(&line).context("Неверный JSON от Qwen CUA")
}

fn wait_reply(
    rx: &Receiver<Result<Value>>,
    id: u64,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<Value> {
    let deadline = Instant::now() + timeout;
    loop {
        ensure!(!cancel.load(Ordering::Acquire), "Управление остановлено");
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(
            !remaining.is_zero(),
            "Тайм-аут Qwen CUA. Проверьте состояние перед повтором"
        );
        let mut msg = match rx.recv_timeout(POLL.min(remaining)) {
            Ok(value) => value?,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("Соединение с CUA потеряно"),
        };
        ensure!(!cancel.load(Ordering::Acquire), "Управление остановлено");
        ensure!(msg["jsonrpc"] == "2.0", "Неверная версия JSON-RPC CUA");
        if msg.get("id").is_none() && msg["method"].is_string() {
            continue;
        }
        ensure!(
            msg["id"].as_u64() == Some(id),
            "Получен ответ на другой запрос CUA"
        );
        if let Some(error) = msg.get("error") {
            bail!(
                "Qwen MCP {}: {}",
                error["code"].as_i64().unwrap_or_default(),
                brief(&error["message"])
            );
        }
        ensure!(msg["result"].is_object(), "Отсутствует результат CUA");
        return Ok(msg["result"].take());
    }
}

fn brief(v: &Value) -> String {
    v.as_str()
        .unwrap_or("нет описания")
        .chars()
        .filter(|c| !c.is_control())
        .take(360)
        .collect()
}

fn check_result(result: Value) -> Result<Value> {
    let data = &result["structuredContent"];
    if result["isError"] == true || data["status"] == "refused" {
        let detail = [
            &data["refusal"]["code"],
            &data["code"],
            &result["content"][0]["text"],
        ]
        .into_iter()
        .find(|value| value.is_string())
        .map(brief)
        .unwrap_or_default();
        let retry = if data["retry"] == "safe" {
            "обновите состояние"
        } else {
            "не повторяйте без проверки"
        };
        let message = format!("Ошибка Qwen CUA: {detail} ({retry})");
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        let untouched = ["no input was sent", "no keyboard input was sent"];
        if data["sent"] == false || untouched.iter().any(|s| text.contains(s)) {
            return Err(NotSent(message).into());
        }
        bail!(message);
    }
    ensure!(
        result["content"].is_array() || data.is_object(),
        "Пустой результат Qwen CUA"
    );
    Ok(result)
}

fn check_server(hello: &Value) -> Result<()> {
    ensure!(
        hello["protocolVersion"] == PROTOCOL && hello["capabilities"]["tools"].is_object(),
        "Несовместимый протокол MCP"
    );
    let server = &hello["serverInfo"];
    ensure!(
        server["name"] == "cua-driver" && server["version"] == VERSION,
        "Требуется Qwen CUA Driver {VERSION}, получена версия {}",
        brief(&server["version"])
    );
    Ok(())
}

fn desktop_tools(catalogue: &Value) -> Result<HashSet<String>> {
    let tools: HashSet<_> = catalogue["tools"]
        .as_array()
        .context("Нет списка инструментов CUA")?
        .iter()
        .filter(|t| t["inputSchema"]["type"] == "object")
        .filter_map(|t| t["name"].as_str())
        .filter(|name| DESKTOP.contains(name))
        .map(str::to_owned)
        .collect();
    for required in [
        "list_windows",
        "get_window_state",
        "get_desktop_state",
        "launch_app",
        "click",
        "type_text",
        "press_key",
    ] {
        ensure!(tools.contains(required), "CUA не предоставил {required}");
    }
    Ok(tools)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_requires_expected_protocol_version_and_tools() {
        let mut hello = json!({
            "protocolVersion": PROTOCOL, "capabilities": {"tools":{}},
            "serverInfo":{"name":"cua-driver","version":VERSION}
        });
        check_server(&hello).unwrap();
        hello["serverInfo"]["version"] = json!("0.0.0");
        assert!(check_server(&hello).is_err());
        hello["serverInfo"]["version"] = json!(VERSION);
        hello["capabilities"] = json!({});
        assert!(check_server(&hello).is_err());
        assert!(desktop_tools(&json!({"tools":[]})).is_err());
        let entries = DESKTOP
            .iter()
            .copied()
            .chain(["kill_app", "browser_click", "run"])
            .map(|name| json!({"name":name,"inputSchema":{"type":"object"}}))
            .collect::<Vec<_>>();
        let tools = desktop_tools(&json!({"tools":entries})).unwrap();
        assert!(tools.contains("list_windows"));
        assert_eq!(tools.len(), DESKTOP.len());
        assert!(!tools.contains("kill_app"));
    }

    #[test]
    fn frames_require_complete_bounded_json() {
        let mut stream = &b"{}\r\n[]\n"[..];
        assert_eq!(read_frame(&mut stream, 4).unwrap(), json!({}));
        assert_eq!(read_frame(&mut stream, 4).unwrap(), json!([]));
        assert!(read_frame(&mut stream, 4).is_err());
        assert!(read_frame(&mut &b"{}\n"[..], 2).is_err());
        assert!(read_frame(&mut &b"{}"[..], 5).is_err());
        assert!(read_frame(&mut &b"bad\n"[..], 5).is_err());
    }

    #[test]
    fn reply_preserves_structured_state_and_images_but_rejects_late_frames() {
        let (tx, rx) = mpsc::channel();
        let cancel = AtomicBool::new(false);
        let state = json!({"structuredContent":{"windows":[]},
            "content":[{"type":"image","data":"AA==","mimeType":"image/png"}]});
        tx.send(Ok(
            json!({"jsonrpc":"2.0","method":"notifications/progress"}),
        ))
        .unwrap();
        tx.send(Ok(json!({"jsonrpc":"2.0","id":5,"result":state})))
            .unwrap();
        let reply = wait_reply(&rx, 5, &cancel, Duration::from_secs(1)).unwrap();
        assert_eq!(check_result(reply).unwrap(), state);
        tx.send(Ok(json!({"jsonrpc":"2.0","id":5,"result":state})))
            .unwrap();
        assert!(wait_reply(&rx, 6, &cancel, Duration::from_secs(1)).is_err());
        tx.send(Ok(json!({"jsonrpc":"2.0","id":7,"error":{"code":-32700}})))
            .unwrap();
        assert!(wait_reply(&rx, 7, &cancel, Duration::from_secs(1)).is_err());
    }

    #[test]
    fn refusal_and_uncertain_input_are_not_successes() {
        assert!(
            check_result(json!({"isError":true,"structuredContent":{
                "sent":true,"retry":"unsafe","code":"write_not_applied"}
            }))
            .unwrap_err()
            .to_string()
            .contains("write_not_applied")
        );
        assert!(
            check_result(json!({"structuredContent":{
                "status":"refused","refusal":{"code":"permission_denied"}
            }}))
            .is_err()
        );
        assert!(check_result(json!({})).is_err());
        // Повтор другим способом разрешён, только если ввода точно не было.
        let refused = |sent: Value, text: &str| {
            check_result(json!({"isError":true,"content":[{"type":"text","text":text}],
                "structuredContent":{"code":"background_unavailable","sent":sent}}))
            .unwrap_err()
            .is::<NotSent>()
        };
        assert!(refused(json!(false), "Retry"));
        assert!(refused(Value::Null, "foreground_unavailable: no input was sent"));
        assert!(!refused(json!(true), "Input may have been sent"));
        assert!(!refused(Value::Null, "timeout"));
    }

    #[test]
    fn timeout_stop_and_disconnect_are_distinct() {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let error = |timeout| {
            wait_reply(&rx, 1, &cancel, timeout)
                .unwrap_err()
                .to_string()
        };
        assert!(error(Duration::from_millis(5)).contains("Тайм-аут"));
        let signal = cancel.clone();
        let stopper = thread::spawn(move || {
            thread::sleep(POLL);
            signal.store(true, Ordering::Release);
        });
        assert!(error(Duration::from_secs(2)).contains("остановлено"));
        stopper.join().unwrap();
        cancel.store(false, Ordering::Release);
        drop(tx);
        assert!(error(Duration::from_secs(1)).contains("потеряно"));
    }

    #[test]
    #[ignore = "interactive Windows sandbox only, cancel during read-only verification"]
    fn stop_during_native_verification() -> Result<()> {
        let exe = std::env::var("TEST_CUA_DRIVER")?;
        let id = std::env::var("TEST_CUA_WINDOW")?.parse::<u64>()?;
        let cancel = Arc::new(AtomicBool::new(false));
        let mut driver = Driver::connect(Path::new(&exe), cancel.clone())?;
        let windows = driver.call("list_windows", json!({}))?;
        let window = windows["structuredContent"]["windows"]
            .as_array()
            .context("missing list")?
            .iter()
            .find(|w| w["window_id"] == id && w["title"] == "LocalPC QA Sandbox")
            .context("sandbox only")?;
        let signal = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            cancel.store(true, Ordering::Release);
        });
        let start = Instant::now();
        let result=driver.call("verify_state",json!({"pid":window["pid"],"window_id":id,
            "timeout_ms":8000,"stable_samples":2,
            "expect":[{"element":{"selector":{"role":"Button","label_contains":"NEVER_MATCH_QA"},"exists":true}}]}));
        signal.join().unwrap();
        ensure!(
            result.unwrap_err().to_string().contains("остановлено"),
            "unexpected stop result"
        );
        ensure!(
            !driver.alive() && driver.child.try_wait()?.is_some(),
            "driver still running"
        );
        ensure!(
            start.elapsed() < Duration::from_secs(2),
            "late cancellation"
        );
        eprintln!(
            "Native Qwen exited in {:?} including 150 ms before stop",
            start.elapsed()
        );
        Ok(())
    }

    #[test]
    #[ignore = "TEST_CUA_DRIVER: verified exe in an interactive Windows session, no desktop actions"]
    fn native_mcp_handshake() -> Result<()> {
        let exe = std::env::var_os("TEST_CUA_DRIVER").context("TEST_CUA_DRIVER")?;
        let stop = Arc::new(AtomicBool::new(false));
        let mut driver = Driver::connect(Path::new(&exe), stop.clone())?;
        assert!(driver.alive());
        for name in [
            "get_screen_size",
            "list_apps",
            "scroll",
            "key_down",
            "key_up",
        ] {
            assert!(driver.tools.contains(name));
        }
        assert!(!driver.tools.contains("kill_app"));
        set_limits(&driver.job, false)?;
        set_limits(&driver.job, true)?;
        stop.store(true, Ordering::Release);
        assert!(!driver.alive());
        assert!(
            driver
                .child
                .try_wait()?
                .context("CUA не остановился")?
                .success()
        );
        let mut second = Driver::connect(Path::new(&exe), Arc::default())?;
        second.child.kill()?;
        second.child.wait()?;
        assert!(!second.alive());
        assert!(second.call("list_windows", json!({})).is_err());
        Ok(())
    }
}
