use super::*;
use DesktopAction::*;
use image::GenericImageView;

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
        "Нет надёжной привязки UIA. Запроси screenshot окна"
    );
    let old = before
        .element(index)
        .context("Элемента нет в исходном дереве")?;
    let fresh = now
        .element(index)
        .context("Элемент исчез. Обнови inspect")?;
    ensure!(
        fresh == old && fresh["enabled"] != false,
        "Элемент изменился или недоступен. Обнови inspect"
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
            "Окружение элемента изменилось. Обнови inspect"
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
            .context("Нужен screenshot этого окна, не всего экрана")?;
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
        "Изменился размер снимка. Повтори screenshot"
    );
    for &(x, y) in points {
        ensure!(x < w && y < h, "Точка вне снимка окна {w}×{h}");
        for row in y.saturating_sub(12)..h.min(y.saturating_add(13)) {
            for col in x.saturating_sub(12)..w.min(x.saturating_add(13)) {
                ensure!(
                    previous.get_pixel(col, row) == current.get_pixel(col, row),
                    "Область действия изменилась. Повтори screenshot"
                );
            }
        }
    }
    Ok(())
}

fn dispatch(
    driver: &mut dyn Rpc,
    before: &Snapshot,
    now: &Snapshot,
    action: &DesktopAction,
) -> Result<Value> {
    let mut args = now.window.args();
    if action.advanced() {
        args["delivery_mode"] = json!("foreground");
    }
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
                let role = now
                    .element(i)
                    .and_then(|e| e["role"].as_str())
                    .unwrap_or("");
                ensure!(
                    matches!(
                        role,
                        "Edit" | "Document" | "ComboBox" | "Spinner" | "TextBox" | "DataItem"
                    ),
                    "Элемент {i} с ролью {role} не является полем ввода. Обнови inspect и найди Edit"
                );
            }
            args["text"] = json!(text);
            args["delay_ms"] = json!(1);
            "type_text"
        }
        PressKey { key, .. } => {
            let parts = keys(key)?;
            if parts.len() == 1 {
                args["key"] = json!(parts[0]);
                "press_key"
            } else {
                args["keys"] = json!(parts);
                "hotkey"
            }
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
    driver.call(tool, args)
}

fn effect(before: &Snapshot, after: &Snapshot, action: &DesktopAction) -> (bool, &'static str) {
    if let TypeText {
        text,
        element_index,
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
        if exact {
            return (true, "Содержимое поля подтверждено чтением.");
        }
        return (
            false,
            "Ввод не подтверждён. Проверь поле или снимок, не дублируй ввод.",
        );
    }
    let changed = before.window.title != after.window.title
        || before.window.bounds != after.window.bounds
        || before.elements != after.elements;
    if changed && !after.degraded {
        return (
            true,
            "Зафиксировано изменение UI. Сверь его с целью, отдельно проверь сохранение или отправку.",
        );
    }
    if before.image != after.image {
        return (
            false,
            "Изображение изменилось, требуется визуальная проверка.",
        );
    }
    (
        false,
        "Изменение не подтверждено. Проверь окна, UIA или снимок перед другим действием.",
    )
}

impl Desktop {
    pub(super) fn input(
        &mut self,
        driver: &mut dyn Rpc,
        action: &DesktopAction,
        before: Snapshot,
    ) -> Result<Observation> {
        let (id, token) = match action {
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
            | Scroll {
                window_id,
                snapshot_id,
                ..
            }
            | Drag {
                window_id,
                snapshot_id,
                ..
            }
            | HoldKey {
                window_id,
                snapshot_id,
                ..
            } => (*window_id, snapshot_id),
            _ => bail!("Ожидалась операция ввода"),
        };
        ensure!(
            before.window.id == id && before.id == *token,
            "Устаревший snapshot_id или другое окно. Повтори inspect"
        );
        let window = state::resolve(driver, Some(id))?;
        window.check_target()?;
        ensure!(
            !window.minimized
                && window.pid == before.window.pid
                && window.app == before.window.app
                && window.title == before.window.title
                && window.bounds == before.window.bounds,
            "Окно изменилось или свёрнуто. Перепроверь list_windows и inspect"
        );
        let image = before.image.is_some();
        let now = Snapshot::capture(driver, window, image)?;
        ensure!(
            image
                || (!before.degraded
                    && !now.degraded
                    && before.driver_id.is_some()
                    && now.driver_id.is_some()),
            "Нет надёжного наблюдения окна. Сначала запроси screenshot окна"
        );
        if matches!(
            action,
            PressKey { .. }
                | TypeText {
                    element_index: None,
                    ..
                }
                | HoldKey { .. }
                | Scroll {
                    x: None,
                    element_index: None,
                    ..
                }
        ) {
            ensure!(
                before.elements == now.elements,
                "Состояние ввода изменилось. Обнови inspect"
            );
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
        dispatch(driver, &before, &now, action)?;
        // Never repeat input to compensate for delayed UIA or an uncertain
        // delivery. Always read back from the same HWND and owning process.
        thread::sleep(Duration::from_millis(120));
        let window = state::resolve(driver, Some(id))
            .context("После ввода окно недоступно. Запроси list_windows")?;
        ensure!(
            window.pid == before.window.pid && window.app == before.window.app,
            "После ввода изменился владелец окна"
        );
        let after = Snapshot::capture(driver, window, image)
            .context("Ввод отправлен, проверить результат не удалось. Повтори наблюдение")?;
        let (verified, details) = effect(&now, &after, action);
        self.uncertain_input = match action {
            TypeText { text, .. } if !verified => Some(text.clone()),
            _ => None,
        };
        let mut obs = self.observe(after, None)?;
        obs.verified = verified;
        obs.text = format!("{details}\n{}", obs.text);
        Ok(obs)
    }
}
