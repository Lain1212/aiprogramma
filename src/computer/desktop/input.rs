use super::*;
use DesktopAction::*;
use image::GenericImageView;
use std::time::Instant;

const PAUSE_MS: u64 = 120;
const HINT: i64 = 90;
const PATIENCE: Duration = Duration::from_millis(1800);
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
    args["element_index"] = json!(now.place(index));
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

fn pixel(before: &Snapshot, x: u32, y: u32) -> Option<(i32, i32)> {
    let place = |at: u32, key: &str, side: &str, whole: &str| {
        let bounds = &before.window.bounds;
        let scale = bounds[side].as_f64()? / before.surface[whole].as_f64()?;
        Some((bounds[key].as_f64()? + f64::from(at) * scale) as i32)
    };
    Some((place(x, "x", "width", "screenshot_width")?, place(y, "y", "height", "screenshot_height")?))
}

/// Точка экрана, к которой ведёт действие.
pub(super) fn spot(before: &Snapshot, action: &DesktopAction) -> Option<(i32, i32)> {
    let element = |index: u32, long: f64| {
        let frame = &before.element(index)?["frame"];
        let [x, y, w, h] = ["x", "y", "w", "h"].map(|key| frame[key].as_f64().unwrap_or(0.));
        (w > 0. && h > 0.).then(|| ((x + w.min(long) / 2.) as i32, (y + h / 2.) as i32))
    };
    match action {
        Click { element_index: Some(index), .. } | Scroll { element_index: Some(index), .. } => {
            element(*index, f64::MAX)
        }
        Click { x: Some(x), y: Some(y), .. } | Scroll { x: Some(x), y: Some(y), .. } => {
            pixel(before, *x, *y)
        }
        // Пишут с начала поля, а не с его середины.
        TypeText { element_index: Some(index), .. } => element(*index, 80.),
        Drag { from_x, from_y, .. } => pixel(before, *from_x, *from_y),
        _ => None,
    }
}

/// Подпись элемента, на который попадёт клик. По точке это самый маленький из подписанных под ней.
pub(super) fn label<'a>(before: &'a Snapshot, action: &DesktopAction) -> Option<&'a str> {
    let said = |e: &'a Value| e["label"].as_str().map(str::trim).filter(|label| !label.is_empty());
    if let Click { element_index: Some(index), .. } = action {
        return said(before.element(*index)?);
    }
    let (x, y) = spot(before, action)?;
    let size = |e: &Value| {
        let [left, top, w, h] = ["x", "y", "w", "h"].map(|key| e["frame"][key].as_f64().unwrap_or(0.));
        let inside = |at: i32, from: f64, long: f64| (from..from + long).contains(&f64::from(at));
        (inside(x, left, w) && inside(y, top, h)).then_some(w * h)
    };
    let under = before.elements.iter().filter_map(|e| Some((size(e)?, said(e)?)));
    under.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, label)| label)
}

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

// Окно, которое только что вышло вперёд, иногда теряет текст, если не поставить курсор в поле.
fn write(
    driver: &mut dyn Rpc,
    args: Value,
    front: bool,
    only: Option<u32>,
    now: &Snapshot,
) -> Result<Value> {
    if let Some(field) = only {
        let mut args = args.clone();
        args["element_index"] = json!(now.place(field));
        args["snapshot_id"] = json!(now.driver_id);
        args["delivery_mode"] = json!("foreground");
        let sent = driver.call("type_text", args);
        if !sent.as_ref().is_err_and(|e| e.is::<NotSent>()) {
            return sent;
        }
    }
    deliver(driver, "type_text", args, front)
}

// Фоновые нажатия слышат не все программы, а меню в своём окошке от переключения закроется.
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

fn pressed(action: &DesktopAction, now: &Snapshot) -> Option<(u64, Value)> {
    let Click { element_index: Some(i), .. } = action else { return None };
    Some((now.window.id, now.element(*i)?.clone()))
}

fn dispatch(
    driver: &mut dyn Rpc,
    before: &Snapshot,
    now: &Snapshot,
    action: &DesktopAction,
    front: bool,
) -> Result<Value> {
    let mut args = now.window.args();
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
            driver.wait(PAUSE_MS);
            key["key"] = json!("enter");
            return deliver(driver, "press_key", key, true)
                .context("Текст введён, а Enter нажать не удалось");
        }
        PressKey { key, .. } => {
            // hotkey в современных окнах ищет подходящую кнопку вместо нажатия, и Ctrl+S теряется.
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

fn holds(snapshot: &Snapshot, text: &str) -> usize {
    let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else { return 0 };
    let start: String = line.chars().take(60).collect();
    snapshot
        .elements
        .iter()
        .filter(|e| ["value", "label"].iter().any(|k| e[*k].as_str().is_some_and(|s| s.contains(&start))))
        .count()
}

/// В поле пока только начало текста: медленная программа ещё принимает буквы.
fn unfinished(before: &Snapshot, after: &Snapshot, action: &DesktopAction) -> bool {
    let TypeText { text, .. } = action else { return false };
    let starts: Vec<&str> = text.char_indices().skip(1).map(|(end, _)| &text[..end]).collect();
    after.elements.iter().filter(|e| !before.elements.contains(e)).any(|e| {
        e["value"].as_str().is_some_and(|value| starts.iter().any(|start| value.ends_with(start)))
    })
}

fn closes(action: &DesktopAction) -> bool {
    matches!(action, PressKey { key, .. } if key.replace(' ', "").eq_ignore_ascii_case("alt+f4"))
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
    if closes(action) {
        return (false, "Окно не закрылось. Нажми в нём кнопку закрытия.");
    }
    (
        false,
        "В окне ничего не изменилось.",
    )
}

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

fn hint(driver: &mut dyn Rpc, window: &Window) -> bool {
    window.bounds["height"].as_i64().unwrap_or(0) < HINT
        && !Snapshot::capture(driver, window.clone(), false).is_ok_and(|s| s.actionable())
}

// Окно файла появляется через несколько секунд, а путь, введённый раньше, попал бы в документ.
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

enum Outcome {
    Same(Snapshot),
    Opened(Snapshot),
    Closed(Option<Window>),
}

fn settle(
    driver: &mut dyn Rpc,
    action: &DesktopAction,
    now: &Snapshot,
    seen: &mut Vec<u64>,
    image: bool,
) -> Result<Outcome> {
    let opens = matches!(action, PressKey { .. } | Click { .. } | TypeText { enter: true, .. });
    let (first, last) = match action {
        _ if opens => (3, 9),
        TypeText { .. } => (1, 5),
        _ => (1, 2),
    };
    let dialog = calls_dialog(action, now);
    let closing = closes(action);
    let started = Instant::now();
    let mut attempt = 0;
    let mut above = now.surface["owned_surfaces"].clone();
    let mut last_seen = now.elements.clone();
    loop {
        attempt += 1;
        driver.wait(PAUSE_MS);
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
            Ok(after) => after.follow(&now.numbers),
            Err(_) if !late => continue,
            Err(e) => {
                return Err(e)
                    .context("Ввод отправлен, проверить результат не удалось. Повтори наблюдение");
            }
        };
        if above != after.surface["owned_surfaces"] {
            above = after.surface["owned_surfaces"].clone();
            if attempt <= last {
                continue;
            }
        }
        let moving = std::mem::replace(&mut last_seen, after.elements.clone()) != after.elements;
        let growing = matches!(action, TypeText { .. })
            && (moving || unfinished(now, &after, action))
            && started.elapsed() < PATIENCE * 2;
        let done = effect(now, &after, action).0 || after.image != now.image;
        let expected = (dialog && window.title == now.window.title || closing && !done)
            && attempt < 24
            && started.elapsed() < DIALOG;
        if !expected && (done || late && !growing) {
            return Ok(Outcome::Same(after));
        }
    }
}

const PASSIVE: [&str; 4] = ["tooltips_class32", "Auto-Suggest Dropdown", "SysShadow", "IME"];

fn cover<'a>(before: &Snapshot, now: &'a Snapshot) -> Option<&'a Value> {
    let known = before.surface["owned_surfaces"].as_array();
    let same = |a: &Value, b: &Value| {
        a["window_id"] == b["window_id"] && a["class"] == b["class"] && a["title"] == b["title"]
    };
    now.surface["owned_surfaces"].as_array()?.iter().find(|new| {
        let thin = new["frame"]["h"].as_i64().is_some_and(|height| height < HINT);
        let passive = PASSIVE.iter().any(|class| new["class"] == *class)
            || (thin && new["title"].as_str().is_some_and(str::is_empty));
        !passive && known.is_none_or(|old| !old.iter().any(|old| same(old, new)))
    })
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
        let typing = matches!(action, TypeText { .. } | PressKey { .. } | HoldKey { .. });
        ensure!(
            !window.minimized
                && window.same_owner(&before.window)
                && (typing
                    || (window.name() == before.window.name()
                        && window.bounds == before.window.bounds)),
            "Окно изменилось или свёрнуто. Вызови look ещё раз"
        );
        // Открытое меню закрылось бы, если вывести окно вперёд.
        if before.surface["owned_surfaces"].as_array().is_none_or(Vec::is_empty) {
            pointer::present(id as isize);
        }
        if let Some(at) = spot(&before, action) {
            pointer::glide(at, id as isize);
        }
        let image = before.image.is_some() && (action.by_point() || before.poor());
        let mut now = Snapshot::capture(driver, window.clone(), image)?.follow(&before.numbers);
        for _ in 0..4 {
            if action.keyboard().is_none() || cover(&before, &now).is_none() {
                break;
            }
            driver.wait(PAUSE_MS * 2);
            now = Snapshot::capture(driver, window.clone(), image)?.follow(&before.numbers);
        }
        ensure!(
            before.image.is_some()
                || (!before.degraded
                    && !now.degraded
                    && before.driver_id.is_some()
                    && now.driver_id.is_some()),
            "Нет надёжного наблюдения окна. Сначала вызови look с window_id"
        );
        if action.keyboard().is_some()
            && let Some(other) = cover(&before, &now)
        {
            let named = ["title", "class"].iter().filter_map(|key| other[*key].as_str());
            let name = named.filter(|name| !name.is_empty()).collect::<Vec<_>>().join(", ");
            bail!("Поверх окна открылось другое ({name}). Вызови look");
        }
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
        // После нажатия драйвер возвращает вперёд прежнее окно, и раскрытое меню от этого закрылось бы.
        let button = pressed(action, &now);
        let again = button.is_some() && self.unheard == button;
        let front = again || needs_front(action, &now);
        if (typing || front) && !driver.front(id) {
            let _ = now.window.focus(driver);
        }
        let mut seen: Vec<_> = list.iter().filter(|w| w.visible()).map(|w| w.id).collect();
        match action {
            Click { .. } | PressKey { .. } => pointer::tap(),
            Drag { to_x, to_y, .. } => {
                pixel(&before, *to_x, *to_y).and_then(|at| pointer::follow(at, id as isize));
            }
            _ => (),
        }
        dispatch(driver, &before, &now, action, front)?;
        self.uncertain_input = None;
        self.unheard = None;
        let after = match settle(driver, action, &now, &mut seen, image)? {
            Outcome::Same(after) => after,
            Outcome::Opened(shot) => {
                let shot = self.recognize(shot);
                let mut obs = self.observe(shot, None)?;
                obs.moved = true;
                obs.text = format!("Открылось новое окно.\n{}", obs.text);
                return Ok(obs);
            }
            Outcome::Closed(next) => {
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
        if !verified && after.image == now.image {
            self.unheard = button;
        }
        if self.grant.is_some() && after.window.same_owner(&now.window) && after.editor() {
            self.grant = Some(after.window.clone());
        }
        let mut obs = self.progress(after)?;
        obs.verified = verified;
        obs.text = format!("{details}\n{}", obs.text);
        Ok(obs)
    }
}
