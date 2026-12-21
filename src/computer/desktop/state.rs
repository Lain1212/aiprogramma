use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::fmt::Write;

const TEXT_LIMIT: usize = 6_000;

fn clip(text: &str, chars: usize) -> String {
    let mut out: String = text.chars().take(chars).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

fn short(value: &Value, limit: usize) -> String {
    clip(value.as_str().unwrap_or_default(), limit)
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Window {
    #[serde(rename = "window_id")]
    pub id: u64,
    pub pid: u64,
    #[serde(rename = "app_name")]
    pub app: String,
    pub title: String,
    pub bounds: Value,
    pub minimized: bool,
    #[serde(rename = "z_index")]
    pub z: Option<i64>,
    pub(super) is_on_screen: bool,
}

impl Window {
    pub fn label(&self) -> String {
        format!(
            "{} · {:?} · window_id={} pid={}",
            self.app,
            clip(&self.title, 120),
            self.id,
            self.pid
        )
    }

    pub fn check_target(&self) -> Result<()> {
        let exe = self.app.to_lowercase();
        ensure!(
            self.pid != 0 && self.id != 0 && !exe.is_empty(),
            "Неизвестный владелец окна"
        );
        ensure!(
            self.pid != u64::from(std::process::id())
                && !matches!(
                    exe.as_str(),
                    "localpc-agent.exe"
                        | "local-pc-agent.exe"
                        | "qwen-cua-driver.exe"
                        | "cmd.exe"
                        | "powershell.exe"
                        | "powershell_ise.exe"
                        | "pwsh.exe"
                        | "windowsterminal.exe"
                        | "conhost.exe"
                        | "mintty.exe"
                        | "wsl.exe"
                        | "consent.exe"
                        | "credentialuibroker.exe"
                        | "logonui.exe"
                        | "runas.exe"
                ),
            "Управление этим процессом запрещено"
        );
        Ok(())
    }

    pub fn args(&self) -> Value {
        json!({"pid":self.pid,"window_id":self.id})
    }

    pub fn focus(&self, driver: &mut dyn Rpc) -> Result<()> {
        let response = driver.call("bring_to_front", self.args())?;
        ensure!(
            response["structuredContent"]["landed_on_target"] == true,
            "Windows не передала фокус окну"
        );
        Ok(())
    }
}

pub(super) fn windows(driver: &mut dyn Rpc) -> Result<Vec<Window>> {
    let mut result = driver.call("list_windows", json!({}))?;
    serde_json::from_value(result["structuredContent"]["windows"].take())
        .context("Qwen не вернул список окон")
}

pub(super) fn apps(driver: &mut dyn Rpc, running: bool) -> Result<Vec<Value>> {
    let mut result = driver.call("list_apps", json!({"running_only":running}))?;
    serde_json::from_value(result["structuredContent"]["apps"].take())
        .context("Qwen не вернул список приложений")
}

fn active_pid(driver: &mut dyn Rpc) -> Result<Option<u64>> {
    Ok(apps(driver, true)?
        .iter()
        .find(|app| app["active"] == true)
        .and_then(|a| a["pid"].as_u64()))
}

pub(super) fn resolve(driver: &mut dyn Rpc, window_id: Option<u64>) -> Result<Window> {
    let entries = windows(driver)?;
    if let Some(id) = window_id {
        return entries
            .into_iter()
            .find(|w| w.id == id)
            .context("Окно закрыто или недоступно. Запроси list_windows");
    }
    let pid = active_pid(driver)?.context("Активное приложение не определено. Укажи window_id")?;
    entries
        .into_iter()
        .filter(|w| w.pid == pid && w.is_on_screen && !w.minimized && w.z.is_some())
        .max_by_key(|w| w.z)
        .context("Активное окно не определено. Укажи window_id")
}

pub(super) fn list(driver: &mut dyn Rpc) -> Result<Observation> {
    let mut entries = windows(driver)?;
    let active = active_pid(driver)?;
    entries.sort_by_key(|w| std::cmp::Reverse((Some(w.pid) == active, w.is_on_screen, w.z)));
    let mut out = format!(
        "Окон {}. Активный процесс {}. Порядок внутри процесса — спереди назад.\n",
        entries.len(),
        active.map_or_else(|| "неизвестен".to_owned(), |p| p.to_string())
    );
    for w in &entries {
        if out.len() >= TEXT_LIMIT {
            out.push_str("Список сокращён.");
            break;
        }
        let b = &w.bounds;
        let state = if w.minimized {
            "свёрнуто"
        } else if !w.is_on_screen {
            "скрыто"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "{} {} × {} @ ({}, {}) {state}",
            w.label(),
            b["width"],
            b["height"],
            b["x"],
            b["y"]
        );
    }
    let label = entries
        .iter()
        .find(|w| Some(w.pid) == active)
        .map(Window::label)
        .unwrap_or_else(|| "Окна".into());
    Ok(Observation::info(&label, out))
}

pub(super) fn find_application(driver: &mut dyn Rpc, query: &str) -> Result<Observation> {
    let filter = query.trim().to_lowercase();
    let mut out = String::new();
    for a in apps(driver, false)? {
        if !["name", "bundle_id", "launch_path"].iter().any(|k| {
            a[*k]
                .as_str()
                .is_some_and(|s| s.to_lowercase().contains(&filter))
        }) {
            continue;
        }
        let _ = writeln!(
            out,
            "{:?} running={} active={} pid={}",
            short(&a["name"], 100),
            a["running"],
            a["active"],
            a["pid"]
        );
        if out.len() >= TEXT_LIMIT {
            out.push_str("Уточни запрос.");
            break;
        }
    }
    if out.is_empty() {
        out.push_str("Совпадений в list_apps нет.");
    }
    Ok(Observation::info("Приложения", out))
}

fn png(result: &Value) -> Result<Vec<u8>> {
    let bytes = result["content"]
        .as_array()
        .and_then(|parts| {
            parts
                .iter()
                .find(|v| v["type"] == "image" && v["mimeType"] == "image/png")
        })
        .and_then(|image| image["data"].as_str())
        .with_context(|| {
            format!(
                "Снимок недоступен. {}",
                short(&result["structuredContent"]["screenshot_error"], 250)
            )
        })?;
    let decoded = STANDARD
        .decode(bytes)
        .context("Повреждён ответ с изображением")?;
    let dimensions =
        image::ImageReader::with_format(std::io::Cursor::new(&decoded), image::ImageFormat::Png)
            .into_dimensions()?;
    let s = &result["structuredContent"];
    ensure!(
        dimensions.0 > 0
            && dimensions.1 > 0
            && s["screenshot_width"] == dimensions.0
            && s["screenshot_height"] == dimensions.1
            && s["screenshot_frame_valid"] != false,
        "Размер снимка расходится с ответом Qwen"
    );
    Ok(decoded)
}

pub(super) fn display(driver: &mut dyn Rpc, image: bool) -> Result<Observation> {
    let result = driver.call(
        if image {
            "get_desktop_state"
        } else {
            "get_screen_size"
        },
        json!({}),
    )?;
    let s = &result["structuredContent"];
    let (width, height) = if image {
        (&s["screenshot_width"], &s["screenshot_height"])
    } else {
        (&s["width"], &s["height"])
    };
    ensure!(
        width.as_u64().unwrap_or(0) > 0 && height.as_u64().unwrap_or(0) > 0,
        "Qwen не определил разрешение экрана"
    );
    let mut obs = Observation::info(
        "Основной монитор",
        format!(
            "Основной монитор {width}×{height} px, масштаб {}×. На других мониторах используй screenshot с window_id.",
            s["scale_factor"]
        ),
    );
    if image {
        obs.image = Some(png(&result)?);
    }
    Ok(obs)
}

pub(super) struct Snapshot {
    pub window: Window,
    pub surface: Value,
    pub elements: Vec<Value>,
    pub id: String,
    pub driver_id: Option<String>,
    pub image: Option<Vec<u8>>,
    pub degraded: bool,
    partial: bool,
}

impl Snapshot {
    pub fn capture(driver: &mut dyn Rpc, window: Window, image: bool) -> Result<Self> {
        let mut args = window.args();
        args["include_screenshot"] = json!(image);
        args["max_elements"] = json!(1500);
        let mut result = match driver.call("get_window_state", args.clone()) {
            Ok(result) => result,
            Err(error)
                if image && {
                    let cause = format!("{error:#}").to_lowercase();
                    ["uia", "accessibility", "element tree"]
                        .iter()
                        .any(|key| cause.contains(key))
                        && !["user_input_detected", "refused", "denied", "permission"]
                            .iter()
                            .any(|key| cause.contains(key))
                } =>
            {
                // Qwen can capture pixels independently of a failing UIA provider.
                // This is a new observation, never replay a failed input.
                args["include_accessibility"] = json!(false);
                driver.call("get_window_state", args).context(error)?
            }
            Err(error) => return Err(error),
        };
        let picture = if image { Some(png(&result)?) } else { None };
        let s = &mut result["structuredContent"];
        ensure!(
            s["pid"] == window.pid && s["window_id"] == window.id,
            "Драйвер вернул состояние другого окна"
        );
        let mut elements: Vec<Value> = if s["elements"].is_array() {
            serde_json::from_value(s["elements"].take())?
        } else {
            Vec::new()
        };
        // Tokens intentionally change at every observation. Index + snapshot_id
        // is the official alternative, supplied from the new snapshot at dispatch.
        for element in &mut elements {
            if let Some(obj) = element.as_object_mut() {
                obj.remove("element_token");
            }
        }
        let degraded =
            elements.is_empty() || s["degraded"] == true || s["element_bindings_retained"] == false;
        let partial = s["capture_truncated"] == true || s["capture_complete"] == false;
        // Qwen restarts its sequence at s00000001 on each connection. A
        // saved model transcript must never alias the next session's IDs.
        let driver_id = s["snapshot_id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let id = format!("{}-{}", driver_id.as_deref().unwrap_or("px"), &nonce[..12]);
        let surface = json!({
            "window_surface":s["window_surface"].take(),
            "owned_surfaces":s["owned_surfaces"].take(),
            "window_bounds":s.get("window_bounds").unwrap_or(&window.bounds),
            "screenshot_width":s["screenshot_width"],
            "screenshot_height":s["screenshot_height"],
        });
        Ok(Self {
            surface,
            window,
            elements,
            id,
            driver_id,
            image: picture,
            degraded,
            partial,
        })
    }

    pub fn element(&self, index: u32) -> Option<&Value> {
        self.elements.iter().find(|e| e["element_index"] == index)
    }

    pub fn allows_auto(&self, action: &DesktopAction) -> bool {
        let w = &self.window;
        w.check_target().is_ok()
            && !w.minimized
            && w.is_on_screen
            && (self.image.is_some() || (!self.degraded && self.driver_id.is_some()))
            && crate::computer::auto::permits(
                action,
                &w.app,
                &w.title,
                &self.elements,
                &self.surface,
            )
    }

    pub fn render(&self, query: Option<&str>) -> Observation {
        let target = self.window.label();
        let mut out = format!(
            "{target} snapshot_id={:?} · UIA {}\n",
            self.id,
            self.elements.len()
        );
        if self.degraded {
            out.push_str(
                "UIA неполно или недоступно. Запроси screenshot окна для визуальной проверки.\n",
            );
        } else if self.partial {
            out.push_str("Дерево получено частично.\n");
        }
        if let Some(png) = &self.image {
            if let Ok((w, h)) =
                image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png)
                    .into_dimensions()
            {
                let _ = writeln!(
                    out,
                    "Снимок окна {w}×{h} px, отсчёт от его верхнего левого угла."
                );
            }
        }
        let query = query.map(str::to_lowercase);
        let mut count = 0;
        for e in &self.elements {
            if let Some(q) = &query {
                if !["role", "label", "value", "automation_id"]
                    .iter()
                    .any(|k| e[*k].as_str().is_some_and(|s| s.to_lowercase().contains(q)))
                {
                    continue;
                }
            }
            let _ = write!(
                out,
                "{} element_index={} {:?}",
                short(&e["role"], 40),
                e["element_index"],
                short(&e["label"], 160)
            );
            if e["value"].is_string() && e["label"] != e["value"] {
                let _ = write!(out, " value={:?}", short(&e["value"], 260));
            }
            if e["parent_index"].is_number() {
                let _ = write!(out, " parent={}", e["parent_index"]);
            }
            if e["enabled"] == false {
                out.push_str(" disabled");
            }
            if e["selected"] == true {
                out.push_str(" selected");
            }
            out.push('\n');
            count += 1;
            if out.len() >= TEXT_LIMIT {
                out.push_str("Показана часть UIA. Уточни через find_element.");
                break;
            }
        }
        if count == 0 && query.is_some() {
            out.push_str("В доступной части UIA совпадений нет.");
        }
        Observation {
            target,
            element_labels: self
                .elements
                .iter()
                .filter_map(|e| {
                    let i = u32::try_from(e["element_index"].as_u64()?).ok()?;
                    let label = if e["label"].is_string() {
                        &e["label"]
                    } else {
                        &e["automation_id"]
                    };
                    Some((
                        i,
                        format!("{} {:?}", short(&e["role"], 40), short(label, 150)),
                    ))
                })
                .collect(),
            text: out,
            image: self.image.clone(),
            verified: self.image.is_some() || (!self.degraded && count > 0),
            snapshot_id: Some(self.id.clone()),
        }
    }
}
