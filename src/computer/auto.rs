//! A task/window grant can skip prompts for a small set of editor gestures.
//! HWND, PID, task, freshness and actual dispatch remain the desktop adapter's
//! responsibility. This policy sees only the typed action and Qwen observations.
use super::{DesktopAction, desktop::Button};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Editor {
    Calc,
    Writer,
    Excel,
    Word,
    Notepad,
    Sandbox,
}

impl Editor {
    fn identify(app: &str, title: &str, surface: &Value) -> Option<Self> {
        let w = &surface["window_surface"];
        if title.trim().is_empty()
            || w["title"] != title
            || w["is_on_screen"] != true
            || w["minimized"] != false
            || w.get("owner_window_id") != Some(&Value::Null)
            || !surface["owned_surfaces"].as_array()?.is_empty()
        {
            return None;
        }
        let class = w["class"].as_str()?;
        if matches!(
            app.to_ascii_lowercase().as_str(),
            "qa-field.exe" | "qa-window.exe"
        ) && title == "LocalPC QA Sandbox"
            && class.starts_with("WindowsForms10.Window.")
        {
            return Some(Self::Sandbox);
        }
        let suffix = title
            .rsplit_once(" — ")
            .or_else(|| title.rsplit_once(" - "))
            .map(|(_, s)| s)?;
        match (app.to_ascii_lowercase().as_str(), class, suffix) {
            ("soffice.bin" | "scalc.exe", "SALFRAME", "LibreOffice Calc") => Some(Self::Calc),
            ("soffice.bin" | "swriter.exe", "SALFRAME", "LibreOffice Writer") => Some(Self::Writer),
            ("excel.exe", "XLMAIN", "Excel" | "Microsoft Excel") => Some(Self::Excel),
            ("winword.exe", "OpusApp", "Word" | "Microsoft Word") => Some(Self::Word),
            ("notepad.exe", "Notepad", "Notepad" | "Блокнот") => Some(Self::Notepad),
            _ => None,
        }
    }

    fn editable(self, e: &Value) -> bool {
        if e["enabled"] == false || e["read_only"] == true {
            return false;
        }
        match (self, e["role"].as_str().unwrap_or("")) {
            (Self::Sandbox, "Edit") => e["label"] == "QA Text",
            (Self::Notepad | Self::Word | Self::Writer, "Document") => true,
            (Self::Notepad, "Edit") => {
                matches!(e["automation_id"].as_str(), Some("15" | "TextEditor"))
                    || matches!(
                        e["label"].as_str(),
                        Some("Text editor" | "Текстовый редактор")
                    )
            }
            (Self::Excel | Self::Calc, "DataItem") => {
                let label = e["label"].as_str().unwrap_or("");
                let col = label.bytes().take_while(u8::is_ascii_uppercase).count();
                (1..=3).contains(&col)
                    && label[col..].bytes().all(|c| c.is_ascii_digit())
                    && label[col..]
                        .parse::<u32>()
                        .is_ok_and(|v| (1..=1048576).contains(&v))
            }
            _ => false,
        }
    }

    fn navigation(self, key: &str) -> bool {
        let key = key.trim().to_ascii_lowercase();
        match key.as_str() {
            "enter" | "return" | "tab" | "shift+tab" | "ctrl+b" | "ctrl+i" | "ctrl+u" => true,
            "f7" => self == Self::Sandbox,
            // In spreadsheets Ctrl+Shift+PageUp/PageDown extends the
            // selection across sheets rather than cells of one document.
            "pageup" | "pagedown" | "shift+pageup" | "shift+pagedown" => true,
            _ => {
                let movement = key.strip_prefix("ctrl+").unwrap_or(&key);
                let movement = movement.strip_prefix("shift+").unwrap_or(movement);
                matches!(movement, "up" | "down" | "left" | "right" | "home" | "end")
            }
        }
    }
}

fn plain_text(text: &str) -> bool {
    // Test every line and every tab-delimited cell. Restrict signs at the
    // start rather than assuming a localized formula uses '=' exclusively.
    !text.trim().is_empty()
        && text.chars().count() <= 4096
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || " \t\r\n.,_!?%()-".contains(c))
        && text
            .split(['\r', '\n', '\t'])
            .all(|cell| !cell.trim_start().starts_with('-'))
}

#[derive(Clone, Copy)]
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}
impl Rect {
    fn from_element(element: &Value) -> Option<Self> {
        let f = &element["frame"];
        let rect = Self {
            x: f["x"].as_i64()?,
            y: f["y"].as_i64()?,
            w: f["w"].as_i64()?,
            h: f["h"].as_i64()?,
        };
        (rect.x.unsigned_abs() <= 131072
            && rect.y.unsigned_abs() <= 131072
            && (1..=65536).contains(&rect.w)
            && (1..=65536).contains(&rect.h))
        .then_some(rect)
    }

    fn contains(self, x: i64, y: i64, padding: i64) -> bool {
        x >= self.x - padding
            && x < self.x + self.w + padding
            && y >= self.y - padding
            && y < self.y + self.h + padding
    }

    fn encloses(self, other: Self) -> bool {
        self.contains(other.x, other.y, 0)
            && self.contains(other.x + other.w - 1, other.y + other.h - 1, 0)
    }
}

/// Calc's SALFRAME uses a partial MSAA fallback in Qwen 0.33.1. It exposes
/// scrollbars in screen coordinates, not cells. A single pair of adjacent
/// bars and the sheet tabs bound an ordinary unsplit sheet. No guessed
/// absolute pixels or reliance on localized names. Refuse ambiguous layouts.
fn calc_cell(elements: &[Value], surface: &Value, x: u32, y: u32) -> Option<()> {
    let bounds = &surface["window_bounds"];
    let frame = Rect::from_element(&surface["window_surface"])?;
    let sw = surface["screenshot_width"].as_i64()?;
    let sh = surface["screenshot_height"].as_i64()?;
    if !(1..=65536).contains(&sw)
        || !(1..=65536).contains(&sh)
        || i64::from(x) >= sw
        || i64::from(y) >= sh
        || bounds["x"] != frame.x
        || bounds["y"] != frame.y
        || bounds["width"] != frame.w
        || bounds["height"] != frame.h
        || (sw * frame.h - sh * frame.w).abs() > 2 * (frame.w + frame.h)
    {
        return None;
    }
    // Qwen scales both axes by the original bitmap width ratio. Its DWM
    // capture can crop a pixel per edge before scaling. Stay clear of
    // neighboring controls for both possible origins and rounding.
    let x = frame.x + (i64::from(x) * frame.w + sw / 2) / sw;
    let y = frame.y + (i64::from(y) * frame.w + sw / 2) / sw;
    let mut bars = elements
        .iter()
        .filter(|e| e["role"] == "ScrollBar")
        .filter_map(Rect::from_element);
    let (a, b) = (bars.next()?, bars.next()?);
    let (v, h) = if a.h > a.w { (a, b) } else { (b, a) };
    if bars.next().is_some()
        || !frame.encloses(v)
        || !frame.encloses(h)
        || v.w < 8
        || h.h < 8
        || v.h < v.w * 5
        || h.w < h.h * 5
        || (h.y - v.y - v.h).abs() > h.h
        || (v.x - h.x - h.w).abs() > v.w
        || !elements.iter().any(|e| {
            e["role"] == "TabItem"
                && Rect::from_element(e)
                    .is_some_and(|t| frame.encloses(t) && t.y >= h.y && t.y < h.y + h.h * 4)
        })
        || elements
            .iter()
            .filter_map(Rect::from_element)
            .any(|r| r.contains(x, y, 2))
    {
        return None;
    }
    let unit = v.w.max(h.h);
    (frame.contains(x, y, 0)
        && x >= h.x + 3 * unit
        && x < v.x - unit
        && y >= v.y + unit
        && y < h.y - unit)
        .then_some(())
}

/// Главное окно знакомого редактора без открытых поверх него диалогов.
pub fn editor(app: &str, title: &str, surface: &Value) -> bool {
    Editor::identify(app, title, surface).is_some()
}

pub fn permits(
    action: &DesktopAction,
    app: &str,
    title: &str,
    elements: &[Value],
    surface: &Value,
) -> bool {
    use DesktopAction::*;
    let Some(editor) = Editor::identify(app, title, surface) else {
        return false;
    };
    if elements.is_empty()
        || elements.iter().any(|e| {
            e["modal"] == true
                || e["in_web_content"] == true
                || e["is_password"] == true
                || e["password"] == true
                || e["role"] == "Dialog"
        })
    {
        return false;
    }
    let target = |idx: u32| {
        let mut matches = elements.iter().filter(|e| e["element_index"] == idx);
        let e = matches.next()?;
        (matches.next().is_none() && e["enabled"] != false).then_some(e)
    };
    let body = elements.iter().any(|e| {
        editor.editable(e)
            || matches!(
                (editor, e["role"].as_str()),
                (
                    Editor::Calc | Editor::Excel,
                    Some("DataGrid" | "Table" | "TabItem")
                ) | (Editor::Writer, Some("ScrollBar"))
            )
    });
    let cell = |x, y| editor == Editor::Calc && calc_cell(elements, surface, x, y).is_some();
    match action {
        TypeText {
            text,
            element_index,
            ..
        } => {
            plain_text(text)
                && element_index.map_or(body, |idx| target(idx).is_some_and(|e| editor.editable(e)))
        }
        PressKey { key, .. } => body && editor.navigation(key),
        Click {
            element_index,
            x,
            y,
            count,
            button,
            ..
        } if matches!(count, None | Some(1)) && matches!(button, None | Some(Button::Left)) => {
            match (*element_index, *x, *y) {
                (Some(i), None, None) => target(i).is_some_and(|e| {
                    editor.editable(e)
                        || (editor == Editor::Sandbox
                            && e["role"] == "Button"
                            && e["label"] == "Apply QA")
                }),
                (None, Some(x), Some(y)) => cell(x, y),
                _ => false,
            }
        }
        Scroll {
            element_index,
            x,
            y,
            amount,
            ..
        } if (1..=50).contains(&amount.unwrap_or(3)) => match (*element_index, *x, *y) {
            (Some(i), None, None) => target(i).is_some_and(|e| {
                editor.editable(e) || (editor == Editor::Sandbox && e["role"] == "List")
            }),
            (None, Some(x), Some(y)) => cell(x, y),
            (None, None, None) => body,
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TITLE: &str = "Без имени 1 — LibreOffice Calc";

    fn surface(title: &str, class: &str) -> Value {
        json!({
            "window_surface":{
                "class":class,"title":title,"is_on_screen":true,"minimized":false,
                "owner_window_id":null,"frame":{"x":-2,"y":-8,"w":1922,"h":1041}
            },
            "owned_surfaces":[],
            "window_bounds":{"x":-2,"y":-8,"width":1922,"height":1041},
            "screenshot_width":1568,"screenshot_height":849
        })
    }

    // Relevant geometry from the pinned driver's MSAA projection on Windows,
    // including the maximized frame offset and reduced PNG dimensions.
    fn sheet() -> Vec<Value> {
        vec![
            json!({"element_index":715,"role":"ScrollBar","frame":{"x":1854,"y":164,"w":17,"h":807}}),
            json!({"element_index":716,"role":"ScrollBar","frame":{"x":-1,"y":971,"w":1850,"h":17}}),
            json!({"element_index":722,"role":"TabItem","frame":{"x":127,"y":988,"w":60,"h":22}}),
            json!({"element_index":731,"role":"Edit","frame":{"x":4,"y":128,"w":125,"h":22}}),
            json!({"element_index":3,"role":"Button","label":"Сохранить"}),
        ]
    }

    fn command(mut v: Value) -> DesktopAction {
        v["window_id"] = json!(99);
        v["snapshot_id"] = json!("fresh");
        serde_json::from_value(v).unwrap()
    }
    fn allowed(v: Value) -> bool {
        permits(
            &command(v),
            "soffice.bin",
            TITLE,
            &sheet(),
            &surface(TITLE, "SALFRAME"),
        )
    }

    #[test]
    fn normal_spreadsheet_work_is_in_scope() {
        for key in [
            "down",
            "tab",
            "shift+tab",
            "enter",
            "Ctrl+Home",
            "ctrl+shift+right",
            "ctrl+b",
            "ctrl+i",
            "ctrl+u",
        ] {
            assert!(
                allowed(json!({"op":"press_key","key":key,"foreground":true})),
                "{key}"
            );
        }
        for text in [
            "Товар\nЧай\nКофе\nКакао\n",
            "Количество\tЦена",
            "150\r\n300\r\n200\r\n",
            "42,50",
            "Группа-1",
        ] {
            assert!(
                allowed(json!({"op":"type_text","text":text,"foreground":true})),
                "{text:?}"
            );
        }
        assert!(allowed(json!({"op":"scroll","direction":"down"})));
    }

    #[test]
    fn paths_formulas_controls_and_other_commands_are_not_in_scope() {
        for text in [
            "",
            "\n",
            r"C:\file.ods",
            "document\t =A1",
            "1\r+1",
            "42\n-DDE()",
            "@SUM(A1)",
            "https://host",
            "A\u{200B}=B",
            "\u{FEFF}=1",
            "1\u{1B}",
            "A\n +1",
            "=HYPERLINK()",
        ] {
            assert!(!allowed(json!({"op":"type_text","text":text})), "{text:?}");
        }
        for key in [
            "ctrl+s",
            "ctrl+shift+s",
            "ctrl+o",
            "ctrl+p",
            "ctrl+v",
            "ctrl+x",
            "ctrl+a",
            "alt+f11",
            "delete",
            "backspace",
            "alt+f4",
            "shift+delete",
            "ctrl+shift+pagedown",
            "f7",
            "ctrl+enter",
            "cmd+r",
            "ctrl++b",
        ] {
            assert!(!allowed(json!({"op":"press_key","key":key})), "{key}");
        }
        assert!(!allowed(json!({"op":"click","element_index":3})));
        assert!(!allowed(
            json!({"op":"type_text","element_index":731,"text":"Цена"})
        ));
        assert!(!allowed(json!({"op":"hold_key","key":"ctrl","ms":100})));
        assert!(!allowed(
            json!({"op":"drag","from_x":120,"from_y":155,"to_x":200,"to_y":155})
        ));
    }

    #[test]
    fn calc_points_must_be_inside_observed_grid_and_uncovered() {
        for x in [65, 120, 200] {
            assert!(allowed(
                json!({"op":"click","x":x,"y":155,"foreground":true})
            ));
        }
        for (x, y) in [
            (0, 155),
            (100, 87),
            (120, 142),
            (1500, 155),
            (120, 805),
            (1568, 849),
            (u32::MAX, u32::MAX),
        ] {
            assert!(!allowed(json!({"op":"click","x":x,"y":y})), "{x},{y}");
        }
        assert!(!allowed(json!({"op":"click","x":120,"y":155,"count":2})));
        assert!(!allowed(
            json!({"op":"click","x":120,"y":155,"button":"right"})
        ));
        let click = command(json!({"op":"click","x":120,"y":155}));
        let ok = |e: &[Value], s: &Value| permits(&click, "soffice.bin", TITLE, e, s);
        let mut s = surface(TITLE, "SALFRAME");
        let mut elements = sheet();
        assert!(!ok(&elements[1..], &s));
        let mut shifted = sheet();
        shifted[0]["frame"]["y"] = json!(-100);
        shifted[0]["frame"]["h"] = json!(1071);
        assert!(!ok(&shifted, &s));
        elements.push(json!({"role":"Hyperlink","frame":{"x":110,"y":170,"w":50,"h":40}}));
        assert!(!ok(&elements, &s));
        elements[5]["frame"]["x"] = json!(146);
        assert!(!ok(&elements, &s));
        s["screenshot_width"] = json!(0);
        assert!(!ok(&sheet(), &s));
        s["screenshot_width"] = json!(1568);
        s["window_bounds"]["x"] = json!(-1922);
        assert!(!ok(&sheet(), &s));
    }

    #[test]
    fn no_implicit_consent_for_dialogs_unknown_apps_or_web_content() {
        let write = command(json!({"op":"type_text","text":"Hello"}));
        for (app, title, class) in [
            ("soffice.bin", TITLE, "#32770"),
            ("soffice.bin", TITLE, "SALSUBFRAME"),
            ("soffice.bin", "Сохранить как", "SALFRAME"),
            ("msedge.exe", TITLE, "SALFRAME"),
            ("cmd.exe", TITLE, "SALFRAME"),
            ("powershell.exe", TITLE, "SALFRAME"),
            ("excel.exe", "Open", "XLMAIN"),
            ("winword.exe", "Save as", "OpusApp"),
        ] {
            assert!(!permits(
                &write,
                app,
                title,
                &sheet(),
                &surface(title, class)
            ));
        }
        let ok = |e: &[Value], s: &Value| permits(&write, "soffice.bin", TITLE, e, s);
        let mut s = surface(TITLE, "SALFRAME");
        assert!(!ok(&[], &s));
        for field in ["in_web_content", "modal", "is_password"] {
            let mut elements = sheet();
            elements[0][field] = json!(true);
            assert!(!ok(&elements, &s));
        }
        s["window_surface"]["owner_window_id"] = json!(8);
        assert!(!ok(&sheet(), &s));
        s["window_surface"]["owner_window_id"] = Value::Null;
        s["owned_surfaces"] = json!([{"class":"#32770"}]);
        assert!(!ok(&sheet(), &s));
        s["owned_surfaces"] = Value::Null;
        assert!(!ok(&sheet(), &s));
    }

    #[test]
    fn supported_editors_use_native_roles_and_window_classes() {
        for (app, title, class, role, label) in [
            (
                "notepad.exe",
                "Без имени — Блокнот",
                "Notepad",
                "Document",
                "",
            ),
            ("WINWORD.EXE", "Document1 - Word", "OpusApp", "Document", ""),
            (
                "soffice.bin",
                "Untitled 1 - LibreOffice Writer",
                "SALFRAME",
                "Document",
                "",
            ),
            ("EXCEL.EXE", "Book1 - Excel", "XLMAIN", "DataItem", "C12"),
            (
                "qa-field.exe",
                "LocalPC QA Sandbox",
                "WindowsForms10.Window.8.app.0",
                "Edit",
                "QA Text",
            ),
        ] {
            let s = surface(title, class);
            let cmd = command(json!({"op":"type_text","element_index":7,"text":"LocalPC42"}));
            let mut el = json!({"role":role,"label":label,"element_index":7});
            let ok = |items: &[Value]| permits(&cmd, app, title, items, &s);
            assert!(ok(std::slice::from_ref(&el)), "{app}");
            assert!(!ok(&[el.clone(), el.clone()]));
            el["enabled"] = json!(false);
            assert!(!ok(&[el]));
        }
    }
}
