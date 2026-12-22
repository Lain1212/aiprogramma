//! Qwen's native Windows MCP tools only. No shell, Javascript or model-supplied
//! tool names. Each Desktop owns at most one actionable observation.
use super::{Approval, Consent, NotSent, driver::Driver};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, thread, time::Duration};

mod input;
mod state;
use state::{Snapshot, Window, apps, windows};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum DesktopAction {
    Displays,
    ListWindows,
    FindApplication {
        query: String,
    },
    Launch {
        app: String,
    },
    Focus {
        window_id: u64,
    },
    SetWindowFrame {
        window_id: u64,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    Inspect {
        window_id: Option<u64>,
    },
    FindElement {
        window_id: u64,
        query: String,
    },
    VerifyElement {
        window_id: u64,
        role: String,
        label_contains: Option<String>,
        value_equals: Option<String>,
        selected: Option<bool>,
    },
    Screenshot {
        window_id: Option<u64>,
    },
    Click {
        window_id: u64,
        #[serde(default)]
        snapshot_id: String,
        element_index: Option<u32>,
        x: Option<u32>,
        y: Option<u32>,
        count: Option<u8>,
        button: Option<Button>,
        #[serde(default)]
        foreground: bool,
    },
    TypeText {
        window_id: u64,
        #[serde(default)]
        snapshot_id: String,
        text: String,
        element_index: Option<u32>,
        #[serde(default)]
        enter: bool,
        #[serde(default)]
        foreground: bool,
    },
    PressKey {
        window_id: u64,
        #[serde(default)]
        snapshot_id: String,
        key: String,
        #[serde(default)]
        foreground: bool,
    },
    HoldKey {
        window_id: u64,
        #[serde(default)]
        snapshot_id: String,
        key: String,
        ms: u64,
    },
    Scroll {
        window_id: u64,
        #[serde(default)]
        snapshot_id: String,
        direction: Direction,
        amount: Option<u8>,
        element_index: Option<u32>,
        x: Option<u32>,
        y: Option<u32>,
        #[serde(default)]
        foreground: bool,
    },
    MoveCursor {
        x: u32,
        y: u32,
    },
    Drag {
        window_id: u64,
        #[serde(default)]
        snapshot_id: String,
        from_x: u32,
        from_y: u32,
        to_x: u32,
        to_y: u32,
        duration_ms: Option<u64>,
        #[serde(default)]
        foreground: bool,
    },
}

impl DesktopAction {
    fn input_target(&self) -> Option<(u64, &str)> {
        use DesktopAction::*;
        match self {
            Click {
                window_id,
                snapshot_id,
                ..
            }
            | TypeText {
                window_id,
                snapshot_id,
                ..
            }
            | PressKey {
                window_id,
                snapshot_id,
                ..
            }
            | HoldKey {
                window_id,
                snapshot_id,
                ..
            }
            | Scroll {
                window_id,
                snapshot_id,
                ..
            }
            | Drag {
                window_id,
                snapshot_id,
                ..
            } => Some((*window_id, snapshot_id)),
            _ => None,
        }
    }

    /// Окно, если клавиши или прокрутка идут в него целиком, без номера элемента.
    pub fn keyboard(&self) -> Option<u64> {
        use DesktopAction::*;
        match self {
            PressKey { window_id, .. }
            | HoldKey { window_id, .. }
            | TypeText { window_id, element_index: None, .. }
            | Scroll { window_id, element_index: None, x: None, .. } => Some(*window_id),
            _ => None,
        }
    }

    /// Цель задана точкой снимка.
    fn by_point(&self) -> bool {
        matches!(self, Self::Click { x: Some(_), .. } | Self::Scroll { x: Some(_), .. })
            || matches!(self, Self::Drag { .. })
    }

    /// Сочетание, после которого обычно открывается другое окно. Что делать
    /// дальше, можно решить, только увидев его.
    pub fn leads_elsewhere(&self) -> bool {
        let Self::PressKey { key, .. } = self else { return false };
        let key = key.to_lowercase().replace(' ', "");
        let Some((modifiers, main)) = key.rsplit_once('+') else { return false };
        let editing = matches!(
            main,
            "a" | "b" | "c" | "e" | "f" | "i" | "l" | "t" | "u" | "v" | "x" | "y" | "z"
        );
        let moving = matches!(
            main,
            "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" | "tab"
                | "backspace" | "delete"
        );
        !(modifiers == "shift" || (modifiers.starts_with("ctrl") && (editing || moving)))
    }

    /// Действие без номера окна относится к текущему.
    pub fn aim(&mut self, current: Option<u64>) -> Result<()> {
        use DesktopAction::*;
        match self {
            Inspect { window_id: Some(id) } | Screenshot { window_id: Some(id) } if *id == 0 => {
                *id = current.unwrap_or(0);
            }
            Focus { window_id }
            | FindElement { window_id, .. }
            | Click { window_id, .. }
            | TypeText { window_id, .. }
            | PressKey { window_id, .. }
            | Scroll { window_id, .. }
            | Drag { window_id, .. }
                if *window_id == 0 =>
            {
                *window_id =
                    current.context("Окно не выбрано. Сначала open_app или look с window_id")?;
            }
            _ => (),
        }
        Ok(())
    }

    // VCL can drop characters when receiving background WM_CHAR messages.
    // Select delivery before the user sees the action and before authorization.
    pub fn prefer_foreground_for_calc(&mut self) {
        match self {
            Self::TypeText {
                foreground,
                element_index: None,
                ..
            }
            | Self::Click { foreground, .. }
            | Self::PressKey { foreground, .. } => *foreground = true,
            _ => (),
        }
    }

    fn unbind(&mut self) {
        match self {
            Self::TypeText { snapshot_id, .. }
            | Self::PressKey { snapshot_id, .. }
            | Self::HoldKey { snapshot_id, .. }
            | Self::Scroll { snapshot_id, .. } => snapshot_id.clear(),
            _ => (),
        }
    }

    /// Missing model tokens can only be bound by the host to the observation
    /// shown in the immediately preceding turn. Never replace an explicit ID.
    pub fn bind_observation(&mut self, last: Option<&str>) {
        use DesktopAction::*;
        if let Some(last) = last {
            match self {
                Click { snapshot_id, .. }
                | TypeText { snapshot_id, .. }
                | PressKey { snapshot_id, .. }
                | HoldKey { snapshot_id, .. }
                | Scroll { snapshot_id, .. }
                | Drag { snapshot_id, .. }
                    if snapshot_id.is_empty() =>
                {
                    *snapshot_id = last.to_owned()
                }
                _ => (),
            }
        }
    }

    pub fn read_only(&self) -> bool {
        matches!(
            self,
            Self::Displays
                | Self::ListWindows
                | Self::FindApplication { .. }
                | Self::Inspect { .. }
                | Self::FindElement { .. }
                | Self::VerifyElement { .. }
                | Self::Screenshot { .. }
        )
    }

    // The effect of Enter, a click or even scrolling a numeric control cannot
    // be inferred safely from a model-supplied reason or a localized label.
    pub fn needs_confirmation(&self) -> bool {
        !self.read_only() && !matches!(self, Self::Launch { .. } | Self::Focus { .. })
    }

    pub fn advanced(&self) -> bool {
        matches!(
            self,
            Self::MoveCursor { .. }
                | Self::HoldKey { .. }
                | Self::SetWindowFrame { .. }
                | Self::Click {
                    foreground: true,
                    ..
                }
                | Self::TypeText {
                    foreground: true,
                    ..
                }
                | Self::PressKey {
                    foreground: true,
                    ..
                }
                | Self::Scroll {
                    foreground: true,
                    ..
                }
                | Self::Drag {
                    foreground: true,
                    ..
                }
        )
    }

    pub fn summary(&self) -> String {
        use DesktopAction::*;
        let target =
            |id: &Option<u64>| id.map_or_else(|| "активного окна".into(), |w| format!("окна {w}"));
        let point = |element: Option<u32>, x: Option<u32>, y: Option<u32>| {
            if let Some(i) = element {
                format!("элемент {i}")
            } else if let Some((x, y)) = x.zip(y) {
                format!("({x}, {y})")
            } else {
                "текущий фокус".into()
            }
        };
        let mut description = match self {
            Displays => "Разрешение и масштаб экрана".into(),
            ListWindows => "Список окон и активное приложение".into(),
            FindApplication { query } => format!("Найти приложение {query:?}"),
            Launch { app } => format!("Открыть {app:?}"),
            Focus { window_id } => format!("Активировать окно {window_id}"),
            SetWindowFrame {
                window_id,
                x,
                y,
                width,
                height,
            } => format!("Окно {window_id}, позиция ({x}, {y}), размер {width}×{height}"),
            Inspect { window_id: None | Some(0) } => "Элементы переднего окна".into(),
            Inspect { window_id } => format!("Элементы {}", target(window_id)),
            FindElement { window_id, query } => format!("Найти {query:?} в окне {window_id}"),
            VerifyElement {
                window_id, role, ..
            } => format!("Проверить состояние {role:?} в окне {window_id}"),
            Screenshot { window_id: None } => "Снимок основного экрана".into(),
            Screenshot { window_id } => format!("Снимок {}", target(window_id)),
            Click {
                window_id,
                element_index,
                x,
                y,
                count,
                button,
                ..
            } => format!(
                "Окно {window_id}, клик {:?} ×{} по цели {}",
                button.unwrap_or_default(),
                count.unwrap_or(1),
                point(*element_index, *x, *y)
            ),
            TypeText {
                window_id,
                text,
                element_index,
                enter,
                ..
            } => format!(
                "Окно {window_id}, {}. Ввести{} (возможно замещение текста)\n{text:?}",
                point(*element_index, None, None),
                if *enter { " и нажать Enter" } else { "" }
            ),
            PressKey { window_id, key, .. } => format!("Окно {window_id}, нажать {key:?}"),
            HoldKey {
                window_id, key, ms, ..
            } => format!("Активировать окно {window_id}, удерживать {key:?} {ms} мс и отпустить"),
            Scroll {
                window_id,
                direction,
                amount,
                element_index,
                x,
                y,
                ..
            } => format!(
                "Окно {window_id}, прокрутка {direction:?} ×{} ({})",
                amount.unwrap_or(3),
                point(*element_index, *x, *y)
            ),
            MoveCursor { x, y } => format!("Переместить указатель Windows в ({x}, {y})"),
            Drag {
                window_id,
                from_x,
                from_y,
                to_x,
                to_y,
                duration_ms,
                ..
            } => format!(
                "Окно {window_id}, перетащить ({from_x}, {from_y}) → ({to_x}, {to_y}) за {} мс",
                duration_ms.unwrap_or(300)
            ),
        };
        if self.advanced() {
            description.push_str(" · прямое управление Windows");
        }
        description
    }
}

pub struct Observation {
    pub target: String,
    /// Ephemeral confirmation labels, never an action token or log field.
    #[cfg(test)]
    pub element_labels: Vec<(u32, String)>,
    pub text: String,
    pub image: Option<Vec<u8>>,
    pub verified: bool,
    pub snapshot_id: Option<String>,
    /// Окно, к которому относится наблюдение.
    pub window: Option<u64>,
    /// Окно показано целиком, а не только изменения в нём.
    pub full: bool,
    /// После действия впереди оказалось другое окно.
    pub moved: bool,
    /// Это окно сохранения или открытия файла.
    pub files: bool,
}

impl Observation {
    fn info(target: &str, text: String) -> Self {
        Self {
            target: target.to_owned(),
            #[cfg(test)]
            element_labels: Vec::new(),
            text,
            image: None,
            verified: true,
            snapshot_id: None,
            window: None,
            full: false,
            moved: false,
            files: false,
        }
    }
}

trait Rpc {
    fn call(&mut self, name: &str, args: Value) -> Result<Value>;
    fn wait(&mut self, ms: u64) {
        thread::sleep(Duration::from_millis(ms));
    }
}

impl Rpc for Driver {
    fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        Driver::call(self, name, args)
    }
}

#[derive(Default)]
pub struct Desktop {
    last: Option<Snapshot>,
    // The worker replaces the whole Desktop when task or connection changes.
    grant: Option<Window>,
    uncertain_input: Option<String>,
    /// Окно и его элементы, которые модель уже видела.
    known: Option<(u64, BTreeMap<u64, String>)>,
    /// Окно, которое приложение уже вывело вперёд.
    front: Option<u64>,
}

impl Desktop {
    fn same_window(&self, window: &Window) -> bool {
        self.grant.as_ref().is_some_and(|w| {
            w.id == window.id
                && w.pid == window.pid
                && w.app == window.app
                && w.name() == window.name()
                && w.bounds == window.bounds
        })
    }

    pub(super) fn prepare(
        &mut self,
        action: &DesktopAction,
        approval: Approval,
    ) -> Result<Option<Consent>> {
        match approval {
            Approval::Once => {
                self.grant = None;
                return Ok(None);
            }
            Approval::Ordinary => {
                if !matches!(
                    action,
                    DesktopAction::Inspect { .. }
                        | DesktopAction::Screenshot { window_id: Some(_) }
                        | DesktopAction::FindElement { .. }
                ) {
                    self.grant = None;
                }
                return Ok(None);
            }
            Approval::Check | Approval::GrantWindow => (),
        }
        let target = match action.input_target() {
            Some((id, token)) => {
                let before = self
                    .last
                    .as_ref()
                    .context("Нужно свежее наблюдение окна для Авто")?;
                ensure!(
                    id == before.window.id && token == before.id,
                    "Снимок устарел. Повторите наблюдение"
                );
                ensure!(
                    before.image.is_some() || (!before.degraded && before.driver_id.is_some()),
                    "Перед вводом вызови look с window_id: список элементов неполон"
                );
                let duplicate = matches!(action,DesktopAction::TypeText{text,..} if self.uncertain_input.as_ref()==Some(text));
                (!duplicate && before.allows_auto(action)).then(|| before.window.clone())
            }
            None => None,
        };
        let Some(window) = target else {
            self.grant = None;
            ensure!(
                approval != Approval::GrantWindow,
                "Это действие требует отдельного согласия"
            );
            return Ok(Some(Consent::Once));
        };
        if approval == Approval::GrantWindow {
            self.grant = Some(window);
        } else if !self.same_window(&window) {
            self.grant = None;
            return Ok(Some(Consent::OfferWindow));
        }
        Ok(None)
    }

    pub fn execute(&mut self, driver: &mut Driver, action: &DesktopAction) -> Result<Observation> {
        self.run(driver, action)
    }

    /// Клавишам не нужны номера элементов, поэтому незнакомое окно приложение
    /// осматривает само и не тратит на это ответ модели.
    pub(super) fn glance(&mut self, driver: &mut Driver, action: &mut DesktopAction) -> Result<()> {
        self.prelook(driver, action)
    }

    fn prelook(&mut self, driver: &mut dyn Rpc, action: &mut DesktopAction) -> Result<()> {
        if let (Some(last), DesktopAction::TypeText { window_id, element_index: Some(i), .. }) =
            (&self.last, &mut *action)
            && last.window.id == *window_id
        {
            // Модель указала на подпись рядом, а поле ввода в окне одно.
            let aside = last.element(*i).is_some_and(|e| !state::is_field(e));
            if let (true, [field]) = (aside, last.fields().as_slice()) {
                *i = *field;
            }
        }
        let Some(id) = action.keyboard() else { return Ok(()) };
        if self.last.as_ref().is_none_or(|s| s.window.id != id) {
            let window = state::resolve(driver, Some(id))?;
            let snapshot = Snapshot::look(driver, window, false)?;
            if !self.same_window(&snapshot.window) {
                self.grant = None;
            }
            self.known = None;
            self.last = Some(snapshot);
        }
        action.unbind();
        action.bind_observation(self.last.as_ref().map(|s| s.id.as_str()));
        Ok(())
    }

    fn run(&mut self, driver: &mut dyn Rpc, action: &DesktopAction) -> Result<Observation> {
        use DesktopAction::*;
        // Эти наблюдения ничего не меняют в окне, прошлый снимок остаётся верным.
        match action {
            Displays => return state::display(driver, false),
            Screenshot { window_id: None } => return state::display(driver, true),
            ListWindows => return state::list(driver),
            FindApplication { query } => return state::find_application(driver, query),
            _ => (),
        }
        // Even a failed command invalidates the previously issued capability.
        let previous = self.last.take();
        match action {
            Inspect { window_id } | Screenshot { window_id } => {
                let window = state::resolve(driver, window_id.filter(|id| *id != 0))?;
                let shot = matches!(action, Screenshot { .. });
                let snapshot = Snapshot::look(driver, window, shot)?;
                self.observe(snapshot, None)
            }
            FindElement { window_id, query } => {
                ensure!(!query.trim().is_empty(), "Нужна строка поиска");
                let window = state::resolve(driver, Some(*window_id))?;
                let snapshot = Snapshot::capture(driver, window, false)?;
                self.observe(snapshot, Some(query))
            }
            VerifyElement {
                window_id,
                role,
                label_contains,
                value_equals,
                selected,
            } => {
                let window = state::resolve(driver, Some(*window_id))?;
                let mut args = window.args();
                ensure!(
                    !role.trim().is_empty()
                        && (label_contains
                            .as_ref()
                            .is_some_and(|s| !s.trim().is_empty())
                            || value_equals.is_some()
                            || selected.is_some()),
                    "Укажи роль UIA и ожидаемое свойство"
                );
                let mut test = json!({"selector":{"role":role},"exists":true});
                if let Some(label) = label_contains {
                    test["selector"]["label_contains"] = json!(label);
                }
                if let Some(value) = value_equals {
                    test["value_equals"] = json!(value);
                }
                if let Some(expected) = selected {
                    test["selected"] = json!(expected);
                }
                args["expect"] = json!([{"element":test}]);
                args["stable_samples"] = json!(2);
                args["timeout_ms"] = json!(3500);
                let result = driver.call("verify_state", args)?;
                let s = &result["structuredContent"];
                let mut obs = Observation::info(
                    &window.label(),
                    format!(
                        "Qwen verify_state · {} · статус {} · наблюдений {}. Для дальнейшего ввода вызови look.",
                        window.label(),
                        s["status"],
                        s["samples"]
                    ),
                );
                obs.verified = s["status"] == "satisfied"
                    && s["stable"] == true
                    && s["samples"].as_u64().unwrap_or(0) >= 2;
                Ok(obs)
            }
            Launch { app } => self.launch(driver, app),
            Focus { window_id } | SetWindowFrame { window_id, .. } => {
                let window = state::resolve(driver, Some(*window_id))?;
                window.check_target()?;
                let expected = if let SetWindowFrame {
                    x,
                    y,
                    width,
                    height,
                    ..
                } = action
                {
                    ensure!(
                        (100..=16384).contains(width)
                            && (80..=16384).contains(height)
                            && x.unsigned_abs() < 32768
                            && y.unsigned_abs() < 32768,
                        "Недопустимый размер или положение окна"
                    );
                    driver.call("set_window_frame", json!({"pid":window.pid,"window_id":window.id,"x":x,"y":y,"width":width,"height":height}))?;
                    Some(json!({"x":x,"y":y,"width":width,"height":height}))
                } else {
                    window.focus(driver)?;
                    self.front = Some(window.id);
                    None
                };
                let now = state::resolve(driver, Some(*window_id))?;
                ensure!(now.pid == window.pid, "Владелец окна изменился");
                let mut obs = self.window_observation(driver, now.clone())?;
                obs.verified = expected.map_or(!now.minimized, |b| b == now.bounds);
                Ok(obs)
            }
            MoveCursor { x, y } => input::move_cursor(driver, *x, *y),
            _ => self.input(
                driver,
                action,
                previous.context("Сначала вызови look с window_id нужного окна")?,
            ),
        }
    }

    fn observe(&mut self, snapshot: Snapshot, query: Option<&str>) -> Result<Observation> {
        self.keep_grant(&snapshot);
        let observation = snapshot.render(query);
        self.known =
            query.is_none().then(|| (snapshot.window.id, snapshot.lines()));
        self.last = Some(snapshot);
        Ok(observation)
    }

    fn keep_grant(&mut self, snapshot: &Snapshot) {
        if !self.same_window(&snapshot.window)
            || snapshot.surface["owned_surfaces"]
                .as_array()
                .is_none_or(|a| !a.is_empty())
        {
            self.grant = None;
        }
    }

    /// Окно после действия. Если модель его уже видела, хватит изменений.
    fn progress(&mut self, snapshot: Snapshot) -> Result<Observation> {
        let id = snapshot.window.id;
        let brief = match &self.known {
            Some((window, lines)) if *window == id && snapshot.image.is_none() => {
                snapshot.changes(lines)
            }
            _ => None,
        };
        let mut observation = self.observe(snapshot, None)?;
        if let Some(text) = brief {
            observation.text = text;
            observation.full = false;
        }
        Ok(observation)
    }

    fn window_observation(&mut self, driver: &mut dyn Rpc, window: Window) -> Result<Observation> {
        match Snapshot::arrival(driver, window.clone()) {
            Ok(snapshot) => self.observe(snapshot, None),
            Err(error) => {
                let label = window.label();
                Ok(Observation::info(
                    &label,
                    format!(
                        "{label}. Окно найдено, но прочитать его не удалось ({error:#}). Вызови look с window_id."
                    ),
                ))
            }
        }
    }

    fn launch(&mut self, driver: &mut dyn Rpc, app: &str) -> Result<Observation> {
        let (args, names) = launch_target(driver, app)?;
        let before = windows(driver)?;
        let result = driver.call("launch_app", args)?;
        let pid = result["structuredContent"]["pid"].as_u64().unwrap_or(0);
        // Cold starts (Office in particular) can take a few seconds. Poll
        // the actual window list without repeating the launch request.
        for attempt in 0..25 {
            if attempt != 0 {
                driver.wait(180);
            }
            let current = windows(driver)?;
            // Some packaged apps relaunch into a different process. Do not
            // mistake an unrelated pre-existing window for a successful launch.
            if let Some(window) = current
                .iter()
                .filter(|w| {
                    names.iter().any(|name| w.app.eq_ignore_ascii_case(name))
                        && !w.title.is_empty()
                        && w.is_on_screen
                        && (!app.starts_with("libreoffice_") || w.title.contains("LibreOffice"))
                        && (w.pid == pid
                            || !before.iter().any(|old| old.id == w.id && old.pid == w.pid))
                })
                .max_by_key(|w| (!before.iter().any(|old| old.id == w.id), w.z))
            {
                // Драйвер возвращает вперёд прежнее окно, а открытое просили увидеть.
                if window.focus(driver).is_ok() {
                    self.front = Some(window.id);
                }
                return self.window_observation(driver, window.clone());
            }
        }
        bail!(
            "Запуск {app:?} отправлен, окно не подтверждено. Проверь list_windows перед повторным запуском"
        )
    }
}

// Only known install locations or a fixed package identity. Never pass a
// model string, app shortcut command line, URL or unqualified name to Windows.
fn launch_target(driver: &mut dyn Rpc, app: &str) -> Result<(Value, &'static [&'static str])> {
    let app = app.trim().to_ascii_lowercase();
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .context("Нет SystemRoot")?;
    let path = |p: PathBuf, names: &'static [&'static str]| -> Result<_> {
        ensure!(
            p.is_absolute() && p.is_file(),
            "Не найдено приложение {app}"
        );
        Ok((json!({"path":p}), names))
    };
    let package: Option<(&str, &[&str])> = match app.as_str() {
        "notepad" => Some((
            "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
            &["notepad.exe"],
        )),
        "calc" => Some((
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            &[
                "calculatorapp.exe",
                "calculator.exe",
                "applicationframehost.exe",
            ],
        )),
        "paint" => Some(("Microsoft.Paint_8wekyb3d8bbwe!App", &["mspaint.exe"])),
        "settings" => Some((
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            &["systemsettings.exe", "applicationframehost.exe"],
        )),
        _ => None,
    };
    if let Some((id, names)) = package {
        if app == "settings"
            || apps(driver, false)?.iter().any(|a| {
                a["launch_path"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&format!(r"shell:appsFolder\{id}")))
            })
        {
            return Ok((json!({"aumid":id}), names));
        }
        let exe = match app.as_str() {
            "calc" => "calc.exe",
            "paint" => "mspaint.exe",
            _ => "notepad.exe",
        };
        return path(system.join("System32").join(exe), names);
    }
    if app == "explorer" {
        return path(system.join("explorer.exe"), &["explorer.exe"]);
    }
    let (candidates, names): (&[&str], &[&str]) = match app.as_str() {
        "excel" => (
            &[
                r"Microsoft Office\root\Office16\EXCEL.EXE",
                r"Microsoft Office\Office16\EXCEL.EXE",
            ],
            &["excel.exe"],
        ),
        "word" => (
            &[
                r"Microsoft Office\root\Office16\WINWORD.EXE",
                r"Microsoft Office\Office16\WINWORD.EXE",
            ],
            &["winword.exe"],
        ),
        "libreoffice_calc" => (
            &[r"LibreOffice\program\scalc.exe"],
            &["soffice.bin", "scalc.exe"],
        ),
        "libreoffice_writer" => (
            &[r"LibreOffice\program\swriter.exe"],
            &["soffice.bin", "swriter.exe"],
        ),
        "edge" => (&[r"Microsoft\Edge\Application\msedge.exe"], &["msedge.exe"]),
        "chrome" => (&[r"Google\Chrome\Application\chrome.exe"], &["chrome.exe"]),
        "firefox" => (&[r"Mozilla Firefox\firefox.exe"], &["firefox.exe"]),
        "zen" => (&[r"Zen Browser\zen.exe"], &["zen.exe"]),
        _ => bail!("Приложение не входит в список разрешённых для запуска"),
    };
    for root in ["ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
    {
        for sub in candidates {
            let exe = PathBuf::from(&root).join(sub);
            if exe.is_file() {
                return path(exe, names);
            }
        }
    }
    bail!(
        "Приложение {app} не найдено в штатной папке. Проверь уже открытые окна через list_windows"
    )
}

#[cfg(test)]
mod tests;
