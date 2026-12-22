use super::*;
use DesktopAction::*;
use image::GenericImageView;
use std::time::Instant;

/// Между проверками того, что изменилось после действия.
const PAUSE: u64 = 120;
/// Сколько всего ждать. Дольше этого думает уже сама программа.
const PATIENCE: Duration = Duration::from_millis(1800);
/// Сколько ждать окно выбора файла.
const DIALOG: Duration = Duration::from_secs(4);

pub(super) fn move_cursor(driver: &mut dyn Rpc, x: u32, y: u32) -> Result<Observation> {
    let size = driver.call("get_screen_size", json!({}))?;
    let s = &size["structuredContent"];
    ensure!(
        u64::from(x) < s["width"].as_u64().unwrap_or(0)
            && u64::from(y) < s["height"].as_u64().unwrap_or(0),
        "Координаты вне основного монитора"
    );
    driver.call("move_cursor", json!({"scope":"desktop","x":x,"y":y}))?;
    let result = driver.call("get_cursor_position", json!({}))?;
    let cursor = &result["structuredContent"];
    let mut obs = Observation::info(
        "Указатель",
        format!(
            "Координаты после запроса ({}, {})",
            cursor["x"], cursor["y"]
        ),
    );
    obs.verified = cursor["x"] == x && cursor["y"] == y;
    Ok(obs)
}

fn keys(key: &str) -> Result<Vec<String>> {
    let parts: Vec<String> = key
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let (main, modifiers) = parts.split_last().context("Нет клавиши")?;
    ensure!(
        modifiers.len() <= 3
            && modifiers
                .iter()
                .enumerate()
                .all(|(i, k)| matches!(k.as_str(), "ctrl" | "shift" | "alt")
                    && !modifiers[..i].contains(k)),
        "Неизвестный модификатор"
    );
    let valid = matches!(
        main.as_str(),
        "enter"
            | "return"
            | "tab"
            | "escape"
            | "backspace"
            | "delete"
            | "space"
            | "home"
            | "end"
            | "up"
            | "down"
            | "left"
            | "right"
            | "pageup"
            | "pagedown"
    ) || (main.len() == 1 && main.as_bytes()[0].is_ascii_alphanumeric())
        || main
            .strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=12).contains(&n));
    ensure!(valid, "Неизвестная клавиша");
    Ok(parts)
}

fn hold(driver: &mut dyn Rpc, window: &Window, key: &str, ms: u64) -> Result<Value> {
    ensure!(
        matches!(key, "up" | "down" | "left" | "right" | "ctrl" | "shift")
            && (1..=200).contains(&ms),
        "Удержание доступно только для стрелок, ctrl и shift на 1–200 мс"
    );
    window.focus(driver)?;
    let args = json!({"scope":"desktop","key":key});
    let down = driver.call("key_down", args.clone());
    if down.is_ok() {
        thread::sleep(Duration::from_millis(ms));
    }
    // On a timeout/cancellation the transport closes the owning Qwen session,
    // which is also responsible for releasing any remaining held keys.
    let up = driver.call("key_up", args);
    down?;
    up
}

fn recheck_element(before: &Snapshot, now: &Snapshot, index: u32, args: &mut Value) -> Result<()> {
    ensure!(
        !before.degraded && !now.degraded && before.driver_id.is_some() && now.driver_id.is_some(),
        "Нет надёжной привязки UIA. Вызови look"
    );
    let old = before
        .element(index)
        .context("Элемента нет в исходном дереве")?;
    let fresh = now
        .element(index)
        .context("Элемент исчез. Вызови look")?;
    ensure!(
        fresh == old && fresh["enabled"] != false,
        "Элемент изменился или недоступен. Вызови look"
    );
    let mut parent = old["parent_index"].as_u64();
    for _ in 0..32 {
        let Some(p) = parent else {
            break;
        };
        let p = u32::try_from(p)?;
        let ancestor = before
            .element(p)
            .context("Не удалось проверить родительский элемент")?;
        ensure!(
            Some(ancestor) == now.element(p),
            "Окружение элемента изменилось. Вызови look"
        );
        parent = ancestor["parent_index"].as_u64();
    }
    ensure!(parent.is_none(), "Не удалось проверить путь к элементу");
    args["element_index"] = json!(index);
    args["snapshot_id"] = json!(now.driver_id);
    Ok(())
}

fn recheck_pixels(before: &Snapshot, now: &Snapshot, points: &[(u32, u32)]) -> Result<()> {
    let load = |snapshot: &Snapshot| -> Result<_> {
        let bytes = snapshot
            .image
            .as_ref()
            .context("Нужен look с window_id, а не снимок всего экрана")?;
        Ok(image::load_from_memory_with_format(
            bytes,
            image::ImageFormat::Png,
        )?)
    };
    let previous = load(before)?;
    let current = load(now)?;
    let (w, h) = current.dimensions();
    ensure!(
        (w, h) == previous.dimensions(),
        "Изменился размер снимка. Вызови look ещё раз"
    );
    for &(x, y) in points {
        ensure!(x < w && y < h, "Точка вне снимка окна {w}×{h}");
        for row in y.saturating_sub(12)..h.min(y.saturating_add(13)) {
            for col in x.saturating_sub(12)..w.min(x.saturating_add(13)) {
                ensure!(
                    previous.get_pixel(col, row) == current.get_pixel(col, row),
                    "Область действия изменилась. Вызови look ещё раз"
                );
            }
        }
    }
    Ok(())
}

/// Отправляет ввод, а если драйвер отказался до отправки, пробует другой способ.
/// `front` — настоящее нажатие в переднем окне, иначе ввод без переключения.
/// Сочетание без переключения не отправляется никогда: многие программы не
/// видят в нём Ctrl и печатают букву.
fn deliver(driver: &mut dyn Rpc, tool: &str, mut args: Value, front: bool) -> Result<Value> {
    let modes = if front { ["foreground", "background"] } else { ["background", "foreground"] };
    args["delivery_mode"] = json!(modes[0]);
    let first = driver.call(tool, args.clone());
    if !first.as_ref().is_err_and(|e| e.is::<NotSent>()) {
        return first;
    }
    ensure!(
        args["modifiers"].is_null(),
        "Сочетание не нажато: Windows не вывела окно вперёд. Выбери тот же пункт в меню окна через click или попроси пользователя щёлкнуть по окну"
    );
    args["delivery_mode"] = json!(modes[1]);
    driver.call(tool, args)
}

/// Печатает. Если поле в окне одно, драйвер сначала ставит в него курсор и
/// проверяет это: окно, которое только что вышло вперёд, иногда теряет текст.
fn write(
    driver: &mut dyn Rpc,
    args: Value,
    front: bool,
    only: Option<u32>,
    now: &Snapshot,
) -> Result<Value> {
    if let Some(field) = only {
        let mut args = args.clone();
        args["element_index"] = json!(field);
        args["snapshot_id"] = json!(now.driver_id);
        args["delivery_mode"] = json!("foreground");
        let sent = driver.call("type_text", args);
        if !sent.as_ref().is_err_and(|e| e.is::<NotSent>()) {
            return sent;
        }
    }
    deliver(driver, "type_text", args, front)
}

/// Фоновые нажатия многие программы не слышат, а клавиатура и так одна. Меню
/// у окна без переключения часто не раскрывается. Уже открытому меню в своём
/// окошке переключение, наоборот, мешает: оно закроется.
fn needs_front(action: &DesktopAction, now: &Snapshot) -> bool {
    let role = |e: &Value, role: &str| e["role"] == role;
    match action {
        PressKey { .. } | TypeText { element_index: None, .. } => true,
        Click { element_index: Some(i), .. } if !action.advanced() => {
            now.element(*i).is_some_and(|e| role(e, "MenuItem"))
                && now.elements.iter().any(|e| role(e, "MenuBar"))
        }
        _ => action.advanced(),
    }
}

fn dispatch(
    driver: &mut dyn Rpc,
    before: &Snapshot,
    now: &Snapshot,
    action: &DesktopAction,
) -> Result<Value> {
    let mut args = now.window.args();
    let front = needs_front(action, now);
    let tool = match action {
        Click {
            element_index,
            x,
            y,
            count,
            button,
            ..
        } => {
            match (*element_index, *x, *y) {
                (Some(i), None, None) => recheck_element(before, now, i, &mut args)?,
                (None, Some(x), Some(y)) => {
                    recheck_pixels(before, now, &[(x, y)])?;
                    args["x"] = json!(x);
                    args["y"] = json!(y);
                }
                _ => bail!("Нужна ровно одна цель — element_index или обе координаты x и y"),
            }
            let count = count.unwrap_or(1);
            let button = button.unwrap_or_default();
            match (button, count) {
                (Button::Left, 2) => "double_click",
                (Button::Right, 1) => "right_click",
                (_, 1..=3) => {
                    args["count"] = json!(count);
                    args["button"] = json!(button);
                    "click"
                }
                _ => bail!("Допустимо от 1 до 3 кликов"),
            }
        }
        TypeText {
            text,
            element_index,
            enter,
            ..
        } => {
            ensure!(
                !text.is_empty()
                    && text.chars().count() <= 4096
                    && text
                        .chars()
                        .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')),
                "Нужны 1–4096 символов без служебных кодов"
            );
            if let Some(i) = *element_index {
                recheck_element(before, now, i, &mut args)?;
                ensure!(
                    now.element(i).is_some_and(state::is_field),
                    "В элемент {i} печатать нельзя. Поля ввода в этом окне: {:?}. Вызови look и выбери одно из них",
                    now.fields()
                );
            }
            let mut key = args.clone();
            args["text"] = json!(text);
            args["delay_ms"] = json!(1);
            let only = match now.fields()[..] {
                [field] if element_index.is_none() => Some(field),
                _ => None,
            };
            let typed = write(driver, args, front, only, now)?;
            if !enter {
                return Ok(typed);
            }
            driver.wait(PAUSE);
            key["key"] = json!("enter");
            return deliver(driver, "press_key", key, true)
                .context("Текст введён, а Enter нажать не удалось");
        }
        PressKey { key, .. } => {
            // Для сочетаний есть и отдельный hotkey, но в современных окнах он
            // не нажимает клавиши, а ищет подходящую кнопку, и Ctrl+S теряется.
            let mut parts = keys(key)?;
            args["key"] = json!(parts.pop());
            if !parts.is_empty() {
                args["modifiers"] = json!(parts);
            }
            "press_key"
        }
        HoldKey { key, ms, .. } => return hold(driver, &now.window, key, *ms),
        Scroll {
            direction,
            amount,
            element_index,
            x,
            y,
            foreground,
            ..
        } => {
            ensure!(
                x.is_some() == y.is_some(),
                "Для прокрутки в точке нужны x и y"
            );
            if let Some(index) = element_index {
                ensure!(
                    x.is_none(),
                    "Укажи либо element_index, либо точку прокрутки"
                );
                recheck_element(before, now, *index, &mut args)?;
            } else if let Some((x, y)) = x.zip(*y) {
                ensure!(*foreground, "Прокрутка в точке требует foreground:true");
                recheck_pixels(before, now, &[(x, y)])?;
                args["x"] = json!(x);
                args["y"] = json!(y);
            }
            let ticks = amount.unwrap_or(3);
            ensure!((1..=50).contains(&ticks), "От 1 до 50 шагов прокрутки");
            args["direction"] = json!(direction);
            args["amount"] = json!(ticks);
            "scroll"
        }
        Drag {
            from_x,
            from_y,
            to_x,
            to_y,
            duration_ms,
            ..
        } => {
            recheck_pixels(before, now, &[(*from_x, *from_y), (*to_x, *to_y)])?;
            let ms = duration_ms.unwrap_or(300);
            ensure!(ms <= 800, "Перетаскивание дольше 800 мс запрещено");
            args["from_x"] = json!(from_x);
            args["from_y"] = json!(from_y);
            args["to_x"] = json!(to_x);
            args["to_y"] = json!(to_y);
            args["duration_ms"] = json!(ms);
            "drag"
        }
        _ => bail!("Ожидалась операция ввода"),
    };
    deliver(driver, tool, args, front)
}

/// Сколько раз начало текста встречается в полях окна.
fn holds(snapshot: &Snapshot, text: &str) -> usize {
    let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else { return 0 };
    let start: String = line.chars().take(60).collect();
    snapshot
        .elements
        .iter()
        .filter(|e| ["value", "label"].iter().any(|k| e[*k].as_str().is_some_and(|s| s.contains(&start))))
        .count()
}

fn effect(before: &Snapshot, after: &Snapshot, action: &DesktopAction) -> (bool, &'static str) {
    if let TypeText {
        text,
        element_index,
        enter: false,
        ..
    } = action
    {
        let exact = element_index
            .and_then(|i| after.element(i))
            .is_some_and(|e| {
                e["value"].as_str() == Some(text.as_str())
                    || (!e["value"].is_string()
                        && e["label"].as_str() == Some(text.as_str())
                        && matches!(e["role"].as_str(), Some("Edit" | "Document")))
            });
        if exact || holds(after, text) > holds(before, text) {
            return (true, "Текст введён.");
        }
        return (
            false,
            "Не видно, появился ли текст. Проверь поле, не вводи его второй раз.",
        );
    }
    let changed = before.window.title != after.window.title
        || before.window.bounds != after.window.bounds
        || before.elements != after.elements;
    if changed && !after.degraded {
        return (
            true,
            "Окно изменилось.",
        );
    }
    if before.image != after.image {
        return (
            false,
            "Изображение изменилось, сверь его с целью.",
        );
    }
    (
        false,
        "В окне ничего не изменилось.",
    )
}

/// Окно, которого не было до действия: диалог, меню, другая программа.
/// Чужое окно могло появиться и само, поэтому оно должно быть ещё и активным.
fn newcomer(
    driver: &mut dyn Rpc,
    list: &[Window],
    seen: &[u64],
    from: &Window,
) -> Result<Option<Window>> {
    let new = list
        .iter()
        .filter(|w| w.visible() && !seen.contains(&w.id) && w.check_target().is_ok())
        .max_by_key(|w| (w.pid == from.pid, w.z));
    Ok(match new {
        Some(w) if w.pid == from.pid || state::active_pid(driver)? == Some(w.pid) => {
            Some(w.clone())
        }
        _ => None,
    })
}

/// Всплывающая подсказка — тоже окно, но делать в ней нечего.
fn hint(driver: &mut dyn Rpc, window: &Window) -> bool {
    window.bounds["height"].as_i64().unwrap_or(0) < 90
        && !Snapshot::capture(driver, window.clone(), false).is_ok_and(|s| s.actionable())
}

/// После этого обычно открывается окно выбора файла или печати. На медленном
/// компьютере ему нужно несколько секунд, а путь к файлу, введённый раньше
/// времени, попал бы прямо в документ.
fn calls_dialog(action: &DesktopAction, now: &Snapshot) -> bool {
    match action {
        PressKey { key, .. } => {
            let key = key.to_lowercase().replace(' ', "");
            matches!(key.as_str(), "ctrl+s" | "ctrl+shift+s" | "ctrl+o" | "ctrl+p" | "f12")
        }
        Click { element_index: Some(i), .. } => now.element(*i).is_some_and(|e| {
            let label = e["label"].as_str().unwrap_or_default().to_lowercase();
            let label = label.split('\t').next().unwrap_or_default().trim();
            e["role"] == "MenuItem"
                && (label.ends_with("...")
                    || label.ends_with('…')
                    || ["save as", "сохранить как", "open", "открыть", "print", "печать"].contains(&label))
        }),
        _ => false,
    }
}

/// Чем закончилось действие.
enum Outcome {
    Same(Snapshot),
    Opened(Snapshot),
    Closed(Option<Window>),
}

/// Ждёт, пока действие подействует. Ввод никогда не повторяется.
fn settle(
    driver: &mut dyn Rpc,
    action: &DesktopAction,
    now: &Snapshot,
    seen: &mut Vec<u64>,
    image: bool,
) -> Result<Outcome> {
    // Клавиши и клики открывают окна не сразу, а вот текст виден тут же.
    let opens = matches!(action, PressKey { .. } | Click { .. } | TypeText { enter: true, .. });
    let (first, last) = match action {
        _ if opens => (3, 9),
        TypeText { .. } => (1, 5),
        _ => (1, 2),
    };
    let dialog = calls_dialog(action, now);
    let started = Instant::now();
    let mut attempt = 0;
    let mut above = now.surface["owned_surfaces"].clone();
    let mut last_seen = now.elements.clone();
    loop {
        attempt += 1;
        driver.wait(PAUSE);
        let list = windows(driver).context("Ввод отправлен, проверить результат не удалось")?;
        if let Some(window) = newcomer(driver, &list, seen, &now.window)? {
            seen.push(window.id);
            if !hint(driver, &window)
                && let Ok(shot) = Snapshot::arrival(driver, window)
            {
                return Ok(Outcome::Opened(shot));
            }
        }
        let late = attempt >= last || started.elapsed() > PATIENCE;
        if attempt < first && !late {
            continue;
        }
        let Some(window) = list
            .iter()
            .find(|w| w.id == now.window.id && (w.is_on_screen || w.minimized))
        else {
            let next = list
                .iter()
                .filter(|w| w.visible() && w.pid == now.window.pid && w.check_target().is_ok())
                .max_by_key(|w| w.z);
            return Ok(Outcome::Closed(next.cloned()));
        };
        ensure!(window.same_owner(&now.window), "После ввода изменился владелец окна");
        let after = match Snapshot::capture(driver, window.clone(), image) {
            Ok(after) => after,
            // Окно могло закрыться прямо сейчас.
            Err(_) if !late => continue,
            Err(e) => {
                return Err(e)
                    .context("Ввод отправлен, проверить результат не удалось. Повтори наблюдение");
            }
        };
        // Диалог появился, пока читалось само окно. Модели нужен он.
        if above != after.surface["owned_surfaces"] {
            above = after.surface["owned_surfaces"].clone();
            if attempt <= last {
                continue;
            }
        }
        // Текст ещё печатается: в поле видна только его часть.
        let growing = matches!(action, TypeText { .. })
            && std::mem::replace(&mut last_seen, after.elements.clone()) != after.elements
            && started.elapsed() < PATIENCE * 2;
        // Звёздочка в заголовке пропала: сохранилось и без вопросов.
        let expected = dialog && window.title == now.window.title && attempt < 24 && started.elapsed() < DIALOG;
        let done = effect(now, &after, action).0 || after.image != now.image;
        if !expected && (done || late && !growing) {
            return Ok(Outcome::Same(after));
        }
    }
}

impl Desktop {
    pub(super) fn input(
        &mut self,
        driver: &mut dyn Rpc,
        action: &DesktopAction,
        before: Snapshot,
    ) -> Result<Observation> {
        let (id, token) = action.input_target().context("Ожидалась операция ввода")?;
        ensure!(
            before.window.id == id && before.id == *token,
            "Снимок устарел или это другое окно. Вызови look"
        );
        let list = windows(driver)?;
        let window = list
            .iter()
            .find(|w| w.id == id)
            .context("Окно закрыто или недоступно. Вызови list_windows")?
            .clone();
        window.check_target()?;
        // Клавишам хватает того же окна. Заголовок у редакторов меняется
        // от самого ввода, а мышь должна попасть туда, куда смотрела модель.
        let typing = matches!(action, TypeText { .. } | PressKey { .. } | HoldKey { .. });
        ensure!(
            !window.minimized
                && window.same_owner(&before.window)
                && (typing
                    || (window.name() == before.window.name()
                        && window.bounds == before.window.bounds)),
            "Окно изменилось или свёрнуто. Вызови look ещё раз"
        );
        let image = before.image.is_some() && (action.by_point() || before.poor());
        let now = Snapshot::capture(driver, window, image)?;
        ensure!(
            before.image.is_some()
                || (!before.degraded
                    && !now.degraded
                    && before.driver_id.is_some()
                    && now.driver_id.is_some()),
            "Нет надёжного наблюдения окна. Сначала вызови look с window_id"
        );
        ensure!(
            action.keyboard().is_none()
                || before.surface["owned_surfaces"] == now.surface["owned_surfaces"],
            "Поверх окна открылось другое. Вызови look"
        );
        if self.grant.is_some() {
            ensure!(
                self.same_window(&now.window) && now.allows_auto(action),
                "Окно или цель изменились. Авто приостановлено, обновите наблюдение"
            );
            let windows = driver.call(
                "list_windows",
                json!({"pid":now.window.pid,"app_context":true}),
            )?;
            let mut active = windows["structuredContent"]["windows"]
                .as_array()
                .context("Не удалось проверить активное окно приложения")?
                .iter()
                .filter(|w| w["is_app_target"] == true);
            ensure!(
                active.next().is_some_and(|w| w["window_id"] == id
                    && w["pid"] == now.window.pid
                    && w["title"] == now.window.title
                    && w["bounds"] == now.window.bounds
                    && w["minimized"] == false)
                    && active.next().is_none(),
                "Изменилось активное окно приложения. Сначала перепроверь цель"
            );
        }
        if (typing || needs_front(action, &now))
            && self.front != Some(id)
            && now.window.focus(driver).is_ok()
        {
            self.front = Some(id);
        }
        let mut seen: Vec<_> = list.iter().filter(|w| w.visible()).map(|w| w.id).collect();
        dispatch(driver, &before, &now, action)?;
        self.uncertain_input = None;
        let after = match settle(driver, action, &now, &mut seen, image)? {
            Outcome::Same(after) => after,
            Outcome::Opened(shot) => {
                self.front = Some(shot.window.id);
                let mut obs = self.observe(shot, None)?;
                obs.moved = true;
                obs.text = format!("Открылось новое окно.\n{}", obs.text);
                return Ok(obs);
            }
            Outcome::Closed(next) => {
                self.front = None;
                self.known = None;
                let mut obs = match next {
                    Some(window) => self.window_observation(driver, window)?,
                    None => Observation::info(&before.window.label(), String::new()),
                };
                obs.verified = true;
                obs.moved = true;
                obs.text = format!("Окно {:?} закрылось.\n{}", before.window.title, obs.text);
                return Ok(obs);
            }
        };
        let (verified, details) = effect(&now, &after, action);
        if let TypeText { text, .. } = action
            && !verified
        {
            self.uncertain_input = Some(text.clone());
        }
        // Заголовок изменился от разрешённого ввода, а окно осталось тем же.
        if self.grant.is_some() && after.window.same_owner(&now.window) && after.editor() {
            self.grant = Some(after.window.clone());
        }
        let mut obs = self.progress(after)?;
        obs.verified = verified;
        obs.text = format!("{details}\n{}", obs.text);
        Ok(obs)
    }
}
