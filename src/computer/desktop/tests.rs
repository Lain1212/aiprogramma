use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::VecDeque;

fn action(args: Value) -> DesktopAction {
    serde_json::from_value(args).unwrap()
}

fn window() -> Value {
    json!({"window_id":87,"pid":123456789,"app_name":"notepad.exe","title":"Fixture",
        "is_on_screen":true,"minimized":false,"bounds":{"x":-400,"y":1,"width":370,"height":40},"z_index":1})
}

fn state(id: &str, text: &str) -> Value {
    json!({"window_id":87,"pid":123456789,"snapshot_id":id,"elements":[
        {"element_index":12,"role":"Edit","label":"Test","value":text,"element_token":format!("{id}:12")},
        {"element_index":13,"role":"Button","label":"OK","element_token":format!("{id}:13")}
    ]})
}

struct TestDriver {
    calls: Vec<(String, Value)>,
    window: Value,
    others: Vec<Value>,
    later: Option<Vec<Value>>,
    states: VecDeque<Value>,
    refuses: &'static str,
    lasts: Option<usize>,
    front: u64,
}

impl TestDriver {
    fn new(after: &str) -> Self {
        Self {
            calls: Vec::new(),
            window: window(),
            others: Vec::new(),
            later: None,
            refuses: "",
            lasts: None,
            front: 0,
            states: VecDeque::from([
                state("s00000001", ""),
                state("s00000002", ""),
                state("s00000003", after),
            ]),
        }
    }

    fn inspect(&mut self) -> Desktop {
        let mut d = Desktop::default();
        let obs = d
            .run(
                self,
                &DesktopAction::Inspect {
                    window_id: Some(87),
                },
            )
            .unwrap();
        assert!(obs.text.contains("12 Edit") && obs.window == Some(87) && obs.full);
        assert_eq!(obs.element_labels[1], (13, "Button \"OK\"".into()));
        assert_eq!(obs.snapshot_id, Some(d.last.as_ref().unwrap().id.clone()));
        d
    }
}

impl Rpc for TestDriver {
    fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        self.calls.push((name.into(), args.clone()));
        let s = match name {
            "list_windows" => {
                let mut all = self.others.clone();
                all.push(self.window.clone());
                all.retain(|w| !w.is_null());
                json!({"windows":all})
            }
            "list_apps" => {
                json!({"apps":[{"pid":123456789,"name":"Notepad","active":true,"running":true}]})
            }
            "get_window_state" | "verify_state" => {
                let mut state = if self.states.len() > 1 {
                    self.states.pop_front().unwrap()
                } else {
                    self.states[0].clone()
                };
                if name == "get_window_state" && args["window_id"] != 87 {
                    state["window_id"] = args["window_id"].clone();
                }
                if let dialog @ Value::Object(_) = state["opens"].take()
                    && !self.others.contains(&dialog)
                {
                    self.others.push(dialog);
                }
                state
            }
            "type_text" | "click" | "double_click" | "right_click" | "press_key" | "scroll"
            | "drag" => {
                if args["delivery_mode"] == self.refuses {
                    return Err(NotSent("background_unavailable".into()).into());
                }
                if let Some(later) = self.later.take() {
                    self.window = Value::Null;
                    self.others = later;
                }
                json!({})
            }
            "bring_to_front" => {
                self.front = args["window_id"].as_u64().unwrap();
                json!({"landed_on_target":true})
            }
            "key_down" => bail!("user_input_detected"),
            "key_up" => json!({}),
            _ => bail!("Unexpected action {name}"),
        };
        Ok(json!({"structuredContent":s}))
    }
    fn wait(&mut self, _: u64) {
        self.lasts = self.lasts.map(|left| left.saturating_sub(1));
        if self.lasts == Some(0) {
            self.window = Value::Null;
        }
    }
    fn front(&self, window: u64) -> bool {
        self.front == window
    }
}

#[test]
fn a_slow_window_has_time_to_close() {
    for (key, closes) in [("alt+f4", true), ("f5", false)] {
        let mut driver = TestDriver::new("");
        driver.states.truncate(1);
        let mut desktop = driver.inspect();
        driver.lasts = Some(15);
        let press = action(json!({"op":"press_key","key":key,"window_id":87,
            "snapshot_id":desktop.last.as_ref().unwrap().id}));
        let seen = desktop.run(&mut driver, &press).unwrap();
        assert_eq!(seen.moved, closes, "{key}: {}", seen.text);
    }
    let mut driver = TestDriver::new("");
    driver.states.truncate(1);
    let mut desktop = driver.inspect();
    let press = action(json!({"op":"press_key","key":"Alt + F4","window_id":87,
        "snapshot_id":desktop.last.as_ref().unwrap().id}));
    let seen = desktop.run(&mut driver, &press).unwrap();
    assert!(!seen.moved && seen.text.contains("кнопку закрытия"), "{}", seen.text);
}

#[test]
fn refused_input_is_sent_the_other_way_only_once() {
    for (refuses, op, order) in [
        ("foreground", json!({"op":"press_key","key":"f5"}), ["foreground", "background"]),
        ("background", json!({"op":"click","element_index":13}), ["background", "foreground"]),
    ] {
        let mut driver = TestDriver::new("");
        driver.refuses = refuses;
        let mut desktop = driver.inspect();
        let mut op = op;
        op["window_id"] = json!(87);
        op["snapshot_id"] = json!(desktop.last.as_ref().unwrap().id);
        desktop.run(&mut driver, &action(op)).unwrap();
        let modes: Vec<_> = driver
            .calls
            .iter()
            .filter(|(name, _)| matches!(name.as_str(), "press_key" | "click"))
            .map(|(_, args)| args["delivery_mode"].as_str().unwrap())
            .collect();
        assert_eq!(modes, order);
    }
}

#[test]
fn a_shortcut_never_turns_into_a_letter() {
    let mut driver = TestDriver::new("");
    driver.refuses = "foreground";
    let mut desktop = driver.inspect();
    let press = action(json!({"op":"press_key","key":"ctrl+s","window_id":87,
        "snapshot_id":desktop.last.as_ref().unwrap().id}));
    let error = desktop.run(&mut driver, &press).err().unwrap().to_string();
    assert!(error.contains("не нажато"), "{error}");
    assert_eq!(driver.calls.iter().filter(|(name, _)| name == "press_key").count(), 1);
}

#[test]
fn text_without_a_number_goes_to_the_only_field_at_the_cursor() {
    for (refuses, tries) in [("", 1), ("foreground", 3)] {
        let mut driver = TestDriver::new("чай");
        driver.refuses = refuses;
        let mut desktop = driver.inspect();
        let mut cmd = action(json!({"op":"type_text","window_id":87,"text":"чай"}));
        desktop.prelook(&mut driver, &mut cmd).unwrap();
        assert!(desktop.run(&mut driver, &cmd).unwrap().verified);
        let sent: Vec<_> = driver.calls.iter().filter(|(name, _)| name == "type_text").collect();
        assert_eq!(sent.len(), tries);
        assert_eq!((&sent[0].1["element_index"], &sent[0].1["delivery_mode"]), (&json!(12), &json!("foreground")));
        assert!(tries == 1 || (sent[2].1["element_index"].is_null() && sent[2].1["delivery_mode"] == "background"));
    }
}

#[test]
fn a_slow_field_has_time_to_take_the_whole_text() {
    let mut driver = TestDriver::new("ча");
    for _ in 0..12 {
        driver.states.push_back(state("s00000004", "ча"));
    }
    driver.states.push_back(state("s00000005", "чай"));
    let mut desktop = driver.inspect();
    let mut cmd = action(json!({"op":"type_text","window_id":87,"text":"чай"}));
    desktop.prelook(&mut driver, &mut cmd).unwrap();
    assert!(desktop.run(&mut driver, &cmd).unwrap().verified);
}

#[test]
fn a_dialog_that_opens_during_reading_is_found() {
    let mut dialog = window();
    dialog["window_id"] = json!(90);
    dialog["title"] = json!("Сохранить как");
    let mut driver = TestDriver::new("готово");
    driver.states[2]["owned_surfaces"] = json!([{"window_id":90}]);
    driver.states[2]["opens"] = dialog;
    let mut desktop = driver.inspect();
    let press = action(json!({"op":"press_key","key":"ctrl+s","window_id":87,
        "snapshot_id":desktop.last.as_ref().unwrap().id}));
    let seen = desktop.run(&mut driver, &press).unwrap();
    assert!(seen.moved && seen.window == Some(90), "{}", seen.text);
}

#[test]
fn a_popup_that_goes_away_does_not_stop_keys() {
    let mut driver = TestDriver::new("готово");
    driver.states[1]["owned_surfaces"] = json!([{"window_id":90}]);
    let mut desktop = driver.inspect();
    let press = action(json!({"op":"press_key","key":"escape","window_id":87,
        "snapshot_id":desktop.last.as_ref().unwrap().id}));
    desktop.run(&mut driver, &press).unwrap();
    assert!(driver.calls.iter().any(|(name, _)| name == "press_key"));
}

#[test]
fn only_a_real_window_above_stops_keys() {
    for (above, passes) in [
        (json!({"window_id":90,"class":"tooltips_class32","title":"Имя файла"}), true),
        (json!({"window_id":90,"class":"Popup","title":"","frame":{"h":40}}), true),
        (json!({"window_id":90,"class":"Popup","title":"","frame":{"h":300}}), false),
        (json!({"window_id":90,"class":"#32770","title":"Заменить файл?","frame":{"h":80}}), false),
    ] {
        let mut driver = TestDriver::new("готово");
        for state in driver.states.iter_mut().skip(1) {
            state["owned_surfaces"] = json!([above]);
        }
        let mut desktop = driver.inspect();
        let press = action(json!({"op":"press_key","key":"escape","window_id":87,
            "snapshot_id":desktop.last.as_ref().unwrap().id}));
        let result = desktop.run(&mut driver, &press);
        assert_eq!(driver.calls.iter().any(|(name, _)| name == "press_key"), passes, "{above}");
        if above["class"] == "#32770" {
            assert!(result.err().unwrap().to_string().contains("Заменить файл?"));
        }
    }
}

#[test]
fn a_menu_opens_with_a_real_click() {
    let mut driver = TestDriver::new("");
    for state in &mut driver.states {
        let elements = state["elements"].as_array_mut().unwrap();
        elements.push(json!({"element_index":14,"role":"MenuBar","label":"Application"}));
        elements.push(json!({"element_index":15,"role":"MenuItem","label":"Файл"}));
    }
    let mut desktop = driver.inspect();
    let click = action(json!({"op":"click","element_index":15,"window_id":87,
        "snapshot_id":desktop.last.as_ref().unwrap().id}));
    desktop.run(&mut driver, &click).unwrap();
    let sent = driver.calls.iter().find(|(name, _)| name == "click").unwrap();
    assert_eq!(sent.1["delivery_mode"], "foreground");
    let raised = |driver: &TestDriver| driver.calls.iter().filter(|(name, _)| name == "bring_to_front").count();
    assert_eq!(raised(&driver), 1);

    let mut again = |driver: &mut TestDriver| {
        let click = action(json!({"op":"click","element_index":15,"window_id":87,
            "snapshot_id":desktop.last.as_ref().unwrap().id}));
        desktop.run(driver, &click).unwrap();
    };
    again(&mut driver);
    assert_eq!(raised(&driver), 1, "окно и так впереди");
    driver.front = 5;
    again(&mut driver);
    assert_eq!(raised(&driver), 2, "вперёд вышло другое окно, и меню закрылось бы");
}

#[test]
fn a_windows_question_is_answered_with_the_mouse() {
    let mut driver = TestDriver::new("");
    for state in &mut driver.states {
        state["window_surface"] = json!({"class":"#32770"});
    }
    let mut desktop = driver.inspect();
    let click = action(json!({"op":"click","element_index":13,"window_id":87,
        "snapshot_id":desktop.last.as_ref().unwrap().id}));
    desktop.run(&mut driver, &click).unwrap();
    let sent = driver.calls.iter().find(|(name, _)| name == "click").unwrap();
    assert_eq!(sent.1["delivery_mode"], "foreground");
}

#[test]
fn a_press_the_window_did_not_hear_is_repeated_with_the_mouse() {
    let mut driver = TestDriver::new("");
    let mut desktop = driver.inspect();
    let mut press = |driver: &mut TestDriver, index: u32| {
        driver.calls.clear();
        let click = action(json!({"op":"click","element_index":index,"window_id":87,
            "snapshot_id":desktop.last.as_ref().unwrap().id}));
        let seen = desktop.run(driver, &click).unwrap();
        let sent = driver.calls.iter().find(|(name, _)| name == "click").unwrap();
        (sent.1["delivery_mode"].as_str().unwrap().to_owned(), seen.verified)
    };
    assert_eq!(press(&mut driver, 13), ("background".into(), false));
    assert_eq!(press(&mut driver, 12), ("background".into(), false), "другой элемент");
    assert_eq!(press(&mut driver, 13), ("background".into(), false));
    assert_eq!(press(&mut driver, 13), ("foreground".into(), false));
    driver.states.push_back(state("s00000005", ""));
    driver.states.push_back(state("s00000006", "нажато"));
    assert!(press(&mut driver, 13).1);
    driver.states.push_back(state("s00000007", "нажато"));
    assert_eq!(press(&mut driver, 13).0, "background", "окно услышало, мышь больше не нужна");
}

#[test]
fn text_goes_to_the_only_field() {
    let mut driver = TestDriver::new("чай");
    let mut desktop = driver.inspect();
    let mut cmd = action(json!({"op":"type_text","window_id":87,"text":"чай","element_index":13}));
    cmd.bind_observation(desktop.last.as_ref().map(|s| s.id.as_str()));
    desktop.prelook(&mut driver, &mut cmd).unwrap();
    assert!(desktop.run(&mut driver, &cmd).unwrap().verified);
    let sent = driver.calls.iter().find(|(name, _)| name == "type_text").unwrap();
    assert_eq!(sent.1["element_index"], 12);
}

#[test]
fn text_and_enter_go_together_even_to_an_unseen_window() {
    let mut driver = TestDriver::new("");
    let mut desktop = Desktop::default();
    let mut cmd = action(json!({"op":"type_text","window_id":87,"text":"a.txt","enter":true}));
    assert!(cmd.summary().contains("Enter"));
    desktop.prelook(&mut driver, &mut cmd).unwrap();
    assert!(desktop.run(&mut driver, &cmd).unwrap().full);
    let sent: Vec<_> =
        driver.calls.iter().filter(|(name, _)| name == "type_text" || name == "press_key").collect();
    assert_eq!((sent[0].0.as_str(), &sent[0].1["text"]), ("type_text", &json!("a.txt")));
    assert_eq!((sent[1].0.as_str(), &sent[1].1["key"]), ("press_key", &json!("enter")));
    assert_eq!(sent[1].1["delivery_mode"], "foreground");
}

#[test]
fn answer_after_input_is_short_and_follows_the_new_window() {
    let press = |desktop: &Desktop| {
        action(json!({"op":"press_key","key":"ctrl+s","window_id":87,
            "snapshot_id":desktop.last.as_ref().unwrap().id}))
    };
    let mut driver = TestDriver::new("готово");
    let mut desktop = driver.inspect();
    let same = desktop.run(&mut driver, &press(&desktop)).unwrap();
    assert!(same.verified && !same.full && !same.moved);
    assert!(same.text.contains("12 Edit \"Test\" = \"готово\"") && !same.text.contains("13 Button"));

    let mut dialog = window();
    dialog["window_id"] = json!(90);
    dialog["title"] = json!("Сохранить как");
    let mut driver = TestDriver::new("");
    let mut desktop = driver.inspect();
    driver.later = Some(vec![window(), dialog.clone()]);
    let opened = desktop.run(&mut driver, &press(&desktop)).unwrap();
    assert!(opened.moved && opened.full && opened.window == Some(90));
    assert!(opened.text.contains("Сохранить как") && opened.text.contains("13 Button"));

    let mut driver = TestDriver::new("");
    let mut desktop = driver.inspect();
    dialog["pid"] = json!(5);
    driver.later = Some(vec![window(), dialog]);
    let ignored = desktop.run(&mut driver, &press(&desktop)).unwrap();
    assert!(!ignored.moved && ignored.window == Some(87));

    let mut driver = TestDriver::new("");
    let mut desktop = driver.inspect();
    driver.later = Some(vec![]);
    let closed = desktop.run(&mut driver, &press(&desktop)).unwrap();
    assert!(closed.moved && closed.verified && closed.window.is_none());
    assert!(closed.text.contains("закрылось"));
}

#[test]
fn list_for_the_model_has_no_empty_or_repeated_rows() {
    let mut driver = TestDriver::new("");
    driver.states[0]["elements"] = json!([
        {"element_index":1,"role":"Pane"},
        {"element_index":2,"role":"Button","label":"Файл","parent_index":1},
        {"element_index":3,"role":"Text","label":"Файл","parent_index":2},
        {"element_index":4,"role":"ScrollBar","label":"Вертикально"},
        {"element_index":5,"role":"Button","label":"Вниз","parent_index":4},
        {"element_index":6,"role":"Edit","enabled":false},
        {"element_index":7,"role":"Text","label":"Готово"}
    ]);
    let cmd = DesktopAction::Inspect { window_id: Some(87) };
    let text = Desktop::default().run(&mut driver, &cmd).unwrap().text;
    let rows: Vec<_> = text.lines().skip(2).collect();
    assert_eq!(rows, ["2 Button \"Файл\"", "6 Edit \"\" недоступно", "7 Text \"Готово\""]);
}

#[test]
fn plan_stops_after_keys_that_open_something() {
    let key = |key: &str| action(json!({"op":"press_key","key":key,"window_id":1})).leads_elsewhere();
    for k in ["ctrl+s", "Ctrl+Shift+S", "ctrl+o", "alt+f4", "ctrl+p"] {
        assert!(key(k), "{k}");
    }
    for k in ["ctrl+a", "enter", "ctrl+l", "shift+tab", "ctrl+shift+left", "f5"] {
        assert!(!key(k), "{k}");
    }
}

#[test]
fn verify_requires_two_consistent_qwen_samples() {
    let mut driver = TestDriver::new("");
    let cmd =
        action(json!({"op":"verify_element","window_id":87,"role":"Button","label_contains":"OK"}));
    assert!(cmd.read_only());
    for (status, stable, samples, verified) in [
        ("satisfied", true, 2, true),
        ("satisfied", true, 1, false),
        ("unknown", false, 2, false),
        ("unsatisfied", true, 2, false),
    ] {
        driver
            .states
            .push_front(json!({"status":status,"stable":stable,"samples":samples}));
        let obs = Desktop::default().run(&mut driver, &cmd).unwrap();
        assert_eq!(obs.verified, verified);
        let args = &driver.calls.last().unwrap().1;
        assert_eq!(
            args["expect"][0]["element"]["selector"]["label_contains"],
            "OK"
        );
        assert_eq!(args["stable_samples"], 2);
    }
}

#[test]
fn keyboard_refuses_a_restarted_session_or_unknown_window() {
    let old = TestDriver::new("").inspect().last.unwrap();
    for reason in ["session", "pid", "unknown", "empty", "missing_binding"] {
        let mut driver = TestDriver::new("");
        let mut desktop = driver.inspect();
        let mut token = desktop.last.as_ref().unwrap().id.clone();
        match reason {
            "session" => token = old.id.clone(),
            "pid" => driver.window["pid"] = json!(0),
            "unknown" => driver.window["app_name"] = json!(""),
            "empty" => driver.states[0]["elements"] = json!([]),
            _ => driver.states[0]["snapshot_id"] = Value::Null,
        }
        for key in ["ctrl+s", "enter"] {
            let cmd =
                action(json!({"op":"press_key","key":key,"window_id":87,"snapshot_id":token}));
            assert!(desktop.run(&mut driver, &cmd).is_err(), "{reason}");
        }
        assert!(
            driver
                .calls
                .iter()
                .all(|(name, _)| matches!(name.as_str(), "list_windows" | "get_window_state"))
        );
    }
}

#[test]
fn privileged_arguments_and_commands_never_reach_qwen() {
    for arg in [
        json!({"op":"launch","app":"notepad","additional_arguments":["file"]}),
        json!({"op":"launch","app":"notepad","urls":["file:///something"]}),
        json!({"op":"page","javascript":"1"}),
        json!({"op":"key_down","key":"ctrl"}),
        json!({"op":"screenshot","screenshot_out_file":"path"}),
    ] {
        assert!(serde_json::from_value::<DesktopAction>(arg).is_err());
    }
    let mut driver = TestDriver::new("");
    for command in [
        "cmd",
        "notepad.exe /p",
        "file:///foo",
        "calc && cmd",
        r"C:\Windows\notepad.exe",
    ] {
        assert!(
            Desktop::default()
                .run(
                    &mut driver,
                    &DesktopAction::Launch {
                        app: command.into()
                    }
                )
                .is_err()
        );
    }
    assert!(driver.calls.is_empty());
}

#[test]
fn blocks_self_and_terminals() {
    let mut w: Window = serde_json::from_value(window()).unwrap();
    w.app = "WindowsTerminal.EXE".into();
    assert!(w.check_target().is_err());
    w.app = "notepad.exe".into();
    w.pid = std::process::id().into();
    assert!(w.check_target().is_err());
}

#[test]
fn active_window_and_running_app_use_live_process() {
    let mut driver = TestDriver::new("");
    let obs = Desktop::default()
        .run(&mut driver, &DesktopAction::ListWindows)
        .unwrap();
    assert!(obs.target.contains("notepad.exe") && obs.text.contains("window_id=87"));
    let obs = Desktop::default()
        .run(
            &mut driver,
            &DesktopAction::FindApplication {
                query: "notepad".into(),
            },
        )
        .unwrap();
    assert!(obs.text.contains("running=true") && obs.text.contains("active=true"));
}

#[test]
fn type_text_cannot_target_a_button_or_reuse_an_old_token() {
    for (index, token) in [(13, ""), (12, "expired")] {
        let mut driver = TestDriver::new("");
        let mut desktop = driver.inspect();
        let mut cmd = action(
            json!({"op":"type_text","window_id":87,"snapshot_id":token,"text":"test","element_index":index}),
        );
        cmd.bind_observation(Some(&desktop.last.as_ref().unwrap().id));
        assert!(desktop.run(&mut driver, &cmd).is_err());
        assert!(driver.calls.iter().all(|(name, _)| name != "type_text"));
    }
}

#[test]
fn rebinds_index_to_new_qwen_snapshot_and_checks_value() {
    let mut driver = TestDriver::new("тест");
    let mut desktop = driver.inspect();
    let cmd = action(
        json!({"op":"type_text","window_id":87,"snapshot_id":desktop.last.as_ref().unwrap().id,"element_index":12,"text":"тест"}),
    );
    assert!(cmd.needs_confirmation() && !cmd.read_only() && cmd.summary().contains("тест"));
    let result = desktop.run(&mut driver, &cmd).unwrap();
    assert!(result.verified && result.text.contains("тест"));
    assert!(result.snapshot_id.unwrap().starts_with("s00000003-"));
    let (_, args) = driver
        .calls
        .iter()
        .find(|(name, _)| name == "type_text")
        .unwrap();
    assert_eq!(args["snapshot_id"], "s00000002");
    assert_eq!(args["element_index"], 12);
    assert!(desktop.run(&mut driver, &cmd).is_err());
    assert_eq!(
        driver
            .calls
            .iter()
            .filter(|(name, _)| name == "type_text")
            .count(),
        1
    );
}

#[test]
fn a_click_reaches_its_element_after_the_window_has_grown() {
    let mut driver = TestDriver::new("");
    let mut desktop = driver.inspect();
    for state in &mut driver.states {
        state["elements"] = json!([
            {"element_index":12,"role":"Text","label":"Сохранено"},
            {"element_index":13,"role":"Edit","label":"Test","value":""},
            {"element_index":14,"role":"Button","label":"OK"}
        ]);
    }
    let id = desktop.last.as_ref().unwrap().id.clone();
    let cmd = action(json!({"op":"click","window_id":87,"snapshot_id":id,"element_index":13}));
    let seen = desktop.run(&mut driver, &cmd).unwrap();
    let (_, sent) = driver.calls.iter().find(|(name, _)| name == "click").unwrap();
    assert_eq!(sent["element_index"], 14);
    assert!(!seen.full && seen.text.contains("14 Text \"Сохранено\"") && !seen.text.contains("Button"), "{}", seen.text);
    let again = desktop.run(&mut driver, &DesktopAction::Inspect { window_id: Some(87) }).unwrap().text;
    assert!(again.contains("12 Edit") && again.contains("13 Button \"OK\"") && again.contains("14 Text"), "{again}");
}

#[test]
fn what_a_click_lands_on_is_known_before_it() {
    let mut driver = TestDriver::new("");
    driver.states[0]["elements"] = json!([
        {"element_index":12,"role":"Edit","label":"Test","value":"","frame":{"x":-400,"y":1,"w":370,"h":40}},
        {"element_index":13,"role":"Button","label":"OK","frame":{"x":-100,"y":10,"w":50,"h":20}},
        {"element_index":14,"role":"Image","label":" ","frame":{"x":-90,"y":12,"w":10,"h":10}}
    ]);
    driver.states[0]["screenshot_width"] = json!(370);
    driver.states[0]["screenshot_height"] = json!(40);
    let desktop = driver.inspect();
    let label = |more: Value| {
        let mut args = json!({"op":"click","window_id":87,"snapshot_id":desktop.last.as_ref().unwrap().id});
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        desktop.label(&action(args)).map(str::to_owned)
    };
    assert_eq!(label(json!({"element_index":13})).as_deref(), Some("OK"));
    assert_eq!(label(json!({"element_index":14})), None);
    assert_eq!(label(json!({"element_index":13,"button":"right"})), None, "правая кнопка только открывает меню");
    assert_eq!(label(json!({"element_index":13,"window_id":11})), None);
    let at = |x: i32, y: i32| label(json!({"x":x,"y":y}));
    assert_eq!(at(315, 15).as_deref(), Some("OK"), "из подписанных под точкой берётся самый маленький");
    assert_eq!(at(20, 20).as_deref(), Some("Test"));
}

#[test]
fn stale_replaced_or_disabled_elements_do_not_click() {
    for change in [
        "label",
        "enabled",
        "pid",
        "bounds",
        "title",
        "snapshot_id",
        "window_id",
    ] {
        let mut driver = TestDriver::new("");
        let mut desktop = driver.inspect();
        let mut cmd = json!({"op":"click","window_id":87,"snapshot_id":desktop.last.as_ref().unwrap().id,"element_index":13});
        match change {
            "label" => driver.states[0]["elements"][1]["label"] = json!("Delete"),
            "enabled" => driver.states[0]["elements"][1]["enabled"] = json!(false),
            "pid" => driver.window["pid"] = json!(42),
            "bounds" => driver.window["bounds"]["width"] = json!(471),
            "title" => driver.window["title"] = json!("Changed"),
            "snapshot_id" => cmd["snapshot_id"] = json!("old"),
            _ => cmd["window_id"] = json!(11),
        }
        assert!(desktop.run(&mut driver, &action(cmd)).is_err(), "{change}");
        assert!(driver.calls.iter().all(|(name, _)| name != "click"));
    }
}

#[test]
fn an_element_stays_the_same_when_its_window_goes_back() {
    let mut driver = TestDriver::new("");
    driver.states[0]["elements"][1]["actions"] = json!(["invoke", "expand"]);
    let mut desktop = driver.inspect();
    driver.states[0]["elements"][1]["actions"] = json!(["expand"]);
    let id = desktop.last.as_ref().unwrap().id.clone();
    let cmd = action(json!({"op":"click","window_id":87,"snapshot_id":id,"element_index":13}));
    assert!(!desktop.run(&mut driver, &cmd).unwrap().verified);
    assert_eq!(driver.calls.iter().filter(|(name, _)| name == "click").count(), 1);
}

#[test]
fn dispatches_single_atomic_inputs_but_does_not_claim_success_for_unchanged_ui() {
    for (name, cmd) in [
        ("click", json!({"op":"click","element_index":13})),
        (
            "double_click",
            json!({"op":"click","element_index":13,"count":2}),
        ),
        (
            "right_click",
            json!({"op":"click","element_index":13,"button":"right"}),
        ),
        ("press_key", json!({"op":"press_key","key":"enter"})),
        ("press_key", json!({"op":"press_key","key":"Ctrl+S"})),
        ("scroll", json!({"op":"scroll","direction":"down"})),
        (
            "type_text",
            json!({"op":"type_text","text":"missing","element_index":12}),
        ),
    ] {
        let mut driver = TestDriver::new("");
        let mut desktop = driver.inspect();
        let mut cmd = cmd;
        cmd["window_id"] = json!(87);
        cmd["snapshot_id"] = json!(desktop.last.as_ref().unwrap().id);
        let cmd = action(cmd);
        assert!(cmd.needs_confirmation());
        let result = desktop.run(&mut driver, &cmd).unwrap();
        assert!(!result.verified);
        assert_eq!(driver.calls.iter().filter(|(n, _)| n == name).count(), 1);
        assert_eq!(driver.calls.last().unwrap().0, "get_window_state");
        if let DesktopAction::PressKey { key, .. } = &cmd
            && key == "Ctrl+S"
        {
            let (_, args) = driver.calls.iter().find(|(n, _)| n == name).unwrap();
            assert_eq!((&args["key"], &args["modifiers"]), (&json!("s"), &json!(["ctrl"])));
            assert_eq!(args["delivery_mode"], "foreground");
        }
    }
}

#[test]
fn held_keys_are_released_even_on_reported_input_interference() {
    let mut driver = TestDriver::new("");
    let mut desktop = driver.inspect();
    let cmd = action(
        json!({"op":"hold_key","key":"shift","ms":10,"window_id":87,"snapshot_id":desktop.last.as_ref().unwrap().id}),
    );
    assert!(cmd.advanced() && cmd.needs_confirmation());
    assert!(desktop.run(&mut driver, &cmd).is_err());
    let last = &driver.calls[driver.calls.len() - 2..];
    assert_eq!(last[0].0, "key_down");
    assert_eq!(last[1].0, "key_up");
    assert_eq!(last[0].1, last[1].1);
}

fn picture(pixel: u8) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let img = image::RgbImage::from_pixel(32, 32, image::Rgb([pixel, 0, 0]));
    img.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

#[test]
fn native_png_shape_and_malformed_screenshot() {
    struct Screen(Vec<u8>);
    impl Rpc for Screen {
        fn call(&mut self, tool: &str, _: Value) -> Result<Value> {
            assert_eq!(tool, "get_desktop_state");
            Ok(
                json!({"content":[{"type":"image","mimeType":"image/png","data":STANDARD.encode(&self.0)}],
            "structuredContent":{"screenshot_width":32,"screenshot_height":32,"scale_factor":1.5}}),
            )
        }
        fn front(&self, _: u64) -> bool {
            true
        }
    }
    let mut screen = Screen(picture(7));
    let cmd = DesktopAction::Screenshot { window_id: None };
    let obs = Desktop::default().run(&mut screen, &cmd).unwrap();
    assert_eq!(obs.image.unwrap(), screen.0);
    assert!(obs.text.contains("1.5"));
    screen.0 = vec![0, 1, 2];
    assert!(Desktop::default().run(&mut screen, &cmd).is_err());
}

#[test]
fn drag_rechecks_both_pixel_targets_and_window_extent() {
    struct Screen {
        driver: TestDriver,
        images: VecDeque<Vec<u8>>,
    }
    impl Rpc for Screen {
        fn call(&mut self, tool: &str, args: Value) -> Result<Value> {
            let mut result = self.driver.call(tool, args)?;
            if tool == "get_window_state" {
                let bytes = self.images.pop_front().context("missing test frame")?;
                result["content"] =
                    json!([{"type":"image","mimeType":"image/png","data":STANDARD.encode(bytes)}]);
                result["structuredContent"]["screenshot_width"] = json!(32);
                result["structuredContent"]["screenshot_height"] = json!(32);
            }
            Ok(result)
        }
        fn front(&self, window: u64) -> bool {
            self.driver.front(window)
        }
    }
    for (second_frame, to_x, allowed) in [(7, 30, true), (8, 30, false), (7, 32, false)] {
        let mut fixture = Screen {
            driver: TestDriver::new("changed"),
            images: VecDeque::from([picture(7), picture(second_frame), picture(8)]),
        };
        let mut desktop = Desktop::default();
        let shot = desktop
            .run(
                &mut fixture,
                &DesktopAction::Screenshot {
                    window_id: Some(87),
                },
            )
            .unwrap();
        let cmd = action(
            json!({"op":"drag","from_x":1,"from_y":1,"to_x":to_x,"to_y":30,"window_id":87,"snapshot_id":shot.snapshot_id}),
        );
        assert_eq!(desktop.run(&mut fixture, &cmd).is_ok(), allowed);
        assert_eq!(
            fixture.driver.calls.iter().any(|(name, _)| name == "drag"),
            allowed
        );
    }
}

#[test]
fn a_window_that_only_draws_is_shown_as_a_picture() {
    struct Game(TestDriver);
    impl Rpc for Game {
        fn call(&mut self, tool: &str, args: Value) -> Result<Value> {
            let mut result = self.0.call(tool, args.clone())?;
            if tool == "get_window_state" && args["include_screenshot"] == true {
                let data = STANDARD.encode(picture(7));
                result["content"] = json!([{"type":"image","mimeType":"image/png","data":data}]);
                result["structuredContent"]["screenshot_width"] = json!(32);
                result["structuredContent"]["screenshot_height"] = json!(32);
            }
            Ok(result)
        }
        fn wait(&mut self, _: u64) {}
        fn front(&self, window: u64) -> bool {
            self.0.front(window)
        }
    }
    let open = |inner: Value| {
        let mut driver = TestDriver::new("");
        driver.states.truncate(1);
        driver.states[0]["elements"] = json!([
            inner,
            {"element_index":9,"role":"TitleBar","label":"Космос"},
            {"element_index":10,"role":"MenuBar","label":"System","parent_index":9},
            {"element_index":11,"role":"MenuItem","label":"System","parent_index":10},
            {"element_index":12,"role":"Button","label":"Minimize","parent_index":9},
            {"element_index":13,"role":"Button","label":"Close","parent_index":9}
        ]);
        Game(driver)
    };
    let look = DesktopAction::Inspect { window_id: Some(87) };
    let find = DesktopAction::FindElement { window_id: 87, query: "Играть".into() };
    let mut game = open(json!({"element_index":1,"role":"Pane","label":"Космос"}));
    let mut desktop = Desktop::default();
    assert!(desktop.run(&mut game, &find).unwrap().image.is_some());
    let seen = desktop.run(&mut game, &look).unwrap();
    assert!(seen.image.is_some() && seen.text.contains("только на снимке"), "{}", seen.text);
    let click = action(json!({"op":"click","x":10,"y":10,"window_id":87,"snapshot_id":seen.snapshot_id}));
    let after = desktop.run(&mut game, &click).unwrap();
    assert!(after.vain && after.image.is_some() && after.text.starts_with("В окне ничего не изменилось"), "{}", after.text);
    let mut usual = open(json!({"element_index":1,"role":"Button","label":"Играть"}));
    let seen = Desktop::default().run(&mut usual, &look).unwrap();
    assert!(seen.image.is_none() && seen.text.contains("1 Button \"Играть\""), "{}", seen.text);
}

#[test]
fn pixels_without_window_screenshot_are_rejected() {
    let mut driver = TestDriver::new("");
    let mut desktop = driver.inspect();
    let cmd = action(
        json!({"op":"click","x":10,"y":10,"window_id":87,"snapshot_id":desktop.last.as_ref().unwrap().id}),
    );
    assert!(desktop.run(&mut driver, &cmd).is_err());
    assert!(driver.calls.iter().all(|(name, _)| name != "click"));
}

fn auto_fixture() -> TestDriver {
    let mut d = TestDriver::new("ok");
    d.window["title"] = json!("Без имени — Блокнот");
    d.window["is_app_target"] = json!(true);
    for s in &mut d.states {
        s["window_surface"] = json!({"class":"Notepad","title":"Без имени — Блокнот",
            "owner_window_id":null,"minimized":false,"is_on_screen":true});
        s["owned_surfaces"] = json!([]);
        s["elements"][0]["label"] = json!("Текстовый редактор");
    }
    d
}

#[test]
fn auto_requires_window_consent_then_rechecks_before_input() -> Result<()> {
    for fault in [
        "",
        "modal",
        "changed_pid",
        "other_active",
        "rename",
        "stale",
    ] {
        let mut d = auto_fixture();
        let mut desktop = d.inspect();
        let mut cmd =
            action(json!({"op":"type_text","window_id":87,"text":"ok","element_index":12}));
        cmd.bind_observation(Some(&desktop.last.as_ref().unwrap().id));
        assert_eq!(
            desktop.prepare(&cmd, Approval::Check)?,
            Some(Consent::OfferWindow)
        );
        assert!(d.calls.iter().all(|(name, _)| name != "type_text"));
        assert_eq!(desktop.prepare(&cmd, Approval::GrantWindow)?, None);
        match fault {
            "modal" => {
                for state in &mut d.states {
                    state["owned_surfaces"] = json!([{"class":"#32770"}]);
                }
            }
            "other_active" => d.window["is_app_target"] = json!(false),
            "changed_pid" => d.window["pid"] = json!(4),
            "rename" => d.window["title"] = json!("Save As"),
            "stale" => desktop.last.as_mut().unwrap().id = "new".into(),
            _ => (),
        }
        let result = desktop.run(&mut d, &cmd);
        assert_eq!(
            result.is_ok(),
            fault.is_empty(),
            "{fault} {:?}",
            result.err()
        );
        assert_eq!(
            d.calls
                .iter()
                .filter(|(name, _)| name == "type_text")
                .count(),
            usize::from(fault.is_empty())
        );
    }
    Ok(())
}

#[test]
fn auto_denies_stale_duplicate_and_other_windows() -> Result<()> {
    let mut d = auto_fixture();
    let mut desktop = d.inspect();
    let mut cmd = action(json!({"op":"type_text","text":"ok","window_id":87}));
    cmd.bind_observation(Some(&desktop.last.as_ref().unwrap().id));
    desktop.prepare(&cmd, Approval::GrantWindow)?;
    assert_eq!(desktop.prepare(&cmd, Approval::Check)?, None);
    desktop.uncertain_input = Some("ok".into());
    assert_eq!(
        desktop.prepare(&cmd, Approval::Check)?,
        Some(Consent::Once)
    );
    assert!(!desktop.grant.is_some());
    desktop.uncertain_input = None;
    desktop.prepare(&cmd, Approval::GrantWindow)?;
    desktop.last.as_mut().unwrap().window.pid += 1;
    assert_eq!(
        desktop.prepare(&cmd, Approval::Check)?,
        Some(Consent::OfferWindow)
    );
    assert!(
        Desktop::default()
            .prepare(&cmd, Approval::GrantWindow)
            .is_err()
    );
    Ok(())
}

#[test]
#[ignore = "Read-only policy check on the supplied empty QA Calc PID"]
fn native_calc_auto_policy() -> Result<()> {
    let exe = PathBuf::from(std::env::var("TEST_CUA_DRIVER")?);
    let target = std::env::var("TEST_CALC_PID")?;
    let mut driver = Driver::connect(&exe, Default::default())?;
    let mut desktop = Desktop::default();
    let pid = if target == "NEW" {
        ensure!(
            !windows(&mut driver)?
                .iter()
                .any(|w| w.app.eq_ignore_ascii_case("soffice.bin")),
            "Use closed LibreOffice"
        );
        desktop.execute(
            &mut driver,
            &DesktopAction::Launch {
                app: "libreoffice_calc".into(),
            },
        )?;
        thread::sleep(Duration::from_secs(1));
        None
    } else {
        Some(target.parse::<u64>()?)
    };
    let w = windows(&mut driver)?
        .into_iter()
        .find(|w| {
            pid.is_none_or(|pid| w.pid == pid)
                && w.app.eq_ignore_ascii_case("soffice.bin")
                && matches!(
                    w.title.as_str(),
                    "Без имени 1 — LibreOffice Calc"
                        | "Untitled 1 - LibreOffice Calc"
                        | "Untitled 1 — LibreOffice Calc"
                )
        })
        .context("Need a new blank Calc window")?;
    let shot = desktop.execute(
        &mut driver,
        &DesktopAction::Screenshot {
            window_id: Some(w.id),
        },
    )?;
    let token = shot.snapshot_id.context("missing snapshot")?;
    let candidate = |mut v: Value| {
        v["window_id"] = json!(w.id);
        v["snapshot_id"] = json!(token);
        action(v)
    };
    let first =
        candidate(json!({"op":"type_text","text":"Товар\nЧай\nКофе\nКакао\n","foreground":true}));
    ensure!(
        desktop.prepare(&first, Approval::Check)? == Some(Consent::OfferWindow),
        "No grant"
    );
    desktop.prepare(&first, Approval::GrantWindow)?;
    for action in [
        json!({"op":"press_key","key":"ctrl+home"}),
        json!({"op":"press_key","key":"ctrl+b"}),
        json!({"op":"type_text","text":"Цена\n150\n300\n200\n","foreground":true}),
    ] {
        ensure!(
            desktop
                .prepare(&candidate(action), Approval::Check)?
                .is_none(),
            "Extra prompt"
        );
    }
    let state = desktop.last.as_ref().unwrap();
    if state.surface["screenshot_width"] == 1568 && state.surface["screenshot_height"] == 849 {
        let click = candidate(json!({"op":"click","x":120,"y":155,"foreground":true}));
        ensure!(
            desktop.prepare(&click, Approval::Check)?.is_none(),
            "B1 was rejected"
        );
        eprintln!("Verified B1 on a live Calc window");
    }
    let save = candidate(json!({"op":"press_key","key":"ctrl+s"}));
    ensure!(desktop.prepare(&save, Approval::Check)? == Some(Consent::Once));
    Ok(())
}

#[test]
#[ignore = "Opens a blank Calc on an interactive desktop, changes selection only"]
fn native_calc_auto_navigation() -> Result<()> {
    let exe = PathBuf::from(std::env::var("TEST_CUA_DRIVER")?);
    let mut driver = Driver::connect(&exe, Default::default())?;
    ensure!(
        !windows(&mut driver)?
            .iter()
            .any(|w| w.app.eq_ignore_ascii_case("soffice.bin")),
        "Use closed LibreOffice"
    );
    let mut desktop = Desktop::default();
    desktop.execute(
        &mut driver,
        &DesktopAction::Launch {
            app: "libreoffice_calc".into(),
        },
    )?;
    thread::sleep(Duration::from_secs(1));
    let target = windows(&mut driver)?
        .into_iter()
        .find(|w| {
            w.app.eq_ignore_ascii_case("soffice.bin")
                && matches!(
                    w.title.as_str(),
                    "Без имени 1 — LibreOffice Calc"
                        | "Untitled 1 - LibreOffice Calc"
                        | "Untitled 1 — LibreOffice Calc"
                )
        })
        .context("Need a new blank Calc window")?;
    let id = target.id;
    let shot = desktop.execute(
        &mut driver,
        &DesktopAction::Screenshot {
            window_id: Some(id),
        },
    )?;
    ensure!(shot.image.is_some(), "Missing screenshot");
    for (i, key) in ["ctrl+home", "right", "ctrl+home"].into_iter().enumerate() {
        let mut command = action(json!({"op":"press_key","window_id":id,"key":key}));
        command.prefer_foreground_for_calc();
        command.bind_observation(Some(
            &desktop.last.as_ref().context("missing observation")?.id,
        ));
        let consent = desktop.prepare(&command, Approval::Check)?;
        if i == 0 {
            ensure!(
                consent == Some(Consent::OfferWindow),
                "Calc not eligible: {consent:?}"
            );
            desktop.prepare(&command, Approval::GrantWindow)?;
        } else {
            ensure!(consent.is_none(), "additional prompt {consent:?}")
        }
        let outcome = desktop.execute(&mut driver, &command)?;
        eprintln!(
            "Calc {key} received screenshot={} auto={}",
            outcome.image.is_some(),
            desktop.grant.is_some()
        );
        ensure!(
            desktop.grant.is_some() && outcome.image.is_some(),
            "disconnected"
        );
    }
    let mut save = action(json!({"op":"press_key","window_id":id,"key":"ctrl+s"}));
    save.bind_observation(Some(&desktop.last.as_ref().unwrap().id));
    ensure!(
        desktop.prepare(&save, Approval::Check)? == Some(Consent::Once),
        "unexpected save"
    );
    Ok(())
}

#[test]
#[ignore = "Interactive Windows desktop, opens a new blank LibreOffice Calc window"]
fn windows_calc_observation() -> Result<()> {
    let exe = PathBuf::from(std::env::var("TEST_CUA_DRIVER")?);
    let mut driver = Driver::connect(&exe, Default::default())?;
    let mut desktop = Desktop::default();
    ensure!(
        !windows(&mut driver)?
            .iter()
            .any(|w| w.app.eq_ignore_ascii_case("soffice.bin")),
        "Use an isolated session with LibreOffice closed"
    );
    let result = desktop.execute(
        &mut driver,
        &DesktopAction::Launch {
            app: "libreoffice_calc".into(),
        },
    )?;
    ensure!(
        result.target.contains("LibreOffice"),
        "Launch not confirmed"
    );
    thread::sleep(Duration::from_secs(2));
    let all = windows(&mut driver)?;
    let w = all
        .iter()
        .find(|w| w.app.eq_ignore_ascii_case("soffice.bin") && w.title.contains("Calc"))
        .context("Calc window missing")?;
    let id = w.id;
    let obs = desktop.execute(
        &mut driver,
        &DesktopAction::Screenshot {
            window_id: Some(id),
        },
    )?;
    let img = obs.image.context("No Calc screenshot")?;
    eprintln!(
        "Calc PNG {} bytes, {} UIA elements",
        img.len(),
        obs.element_labels.len()
    );
    ensure!(
        img.len() > 1024 && obs.snapshot_id.is_some(),
        "No usable Calc snapshot"
    );
    Ok(())
}

#[test]
#[ignore = "Interactive Windows, observe Explorer and browser. TEST_OPEN_EDGE=1 opens a new Edge window"]
fn windows_application_observation() -> Result<()> {
    let exe = PathBuf::from(std::env::var("TEST_CUA_DRIVER")?);
    let mut driver = Driver::connect(&exe, Default::default())?;
    let mut desktop = Desktop::default();
    if std::env::var("TEST_OPEN_EDGE").as_deref() == Ok("1") {
        desktop.execute(&mut driver, &DesktopAction::Launch { app: "edge".into() })?;
        thread::sleep(Duration::from_secs(2));
    }
    let entries = windows(&mut driver)?;
    for apps in [
        &["explorer.exe"][..],
        &["chrome.exe", "msedge.exe", "firefox.exe", "zen.exe"][..],
    ] {
        let w = entries
            .iter()
            .find(|w| {
                apps.iter().any(|name| w.app.eq_ignore_ascii_case(name))
                    && !w.minimized
                    && !w.title.is_empty()
                    && w.bounds["width"].as_i64().unwrap_or(0) > 400
            })
            .context("No suitable window in this category")?;
        let obs = desktop.execute(
            &mut driver,
            &DesktopAction::Screenshot {
                window_id: Some(w.id),
            },
        )?;
        let bytes = obs.image.context("No screenshot")?.len();
        eprintln!(
            "{} PNG {} bytes, {} UIA elements",
            w.app,
            bytes,
            obs.element_labels.len()
        );
        ensure!(
            bytes > 1024 && obs.snapshot_id.is_some(),
            "No usable snapshot"
        );
    }
    Ok(())
}

#[test]
#[ignore = "Interactive Windows QA only. Needs an isolated LocalPC QA Sandbox window"]
fn native_window_actions() -> Result<()> {
    let exe =
        PathBuf::from(std::env::var_os("TEST_CUA_DRIVER").context("TEST_CUA_DRIVER missing")?);
    let window_id = std::env::var("TEST_CUA_WINDOW")?.parse::<u64>()?;
    let mut driver = Driver::connect(&exe, Default::default())?;
    let mut desktop = Desktop::default();
    let window = state::resolve(&mut driver, Some(window_id))?;
    ensure!(
        window.title == "LocalPC QA Sandbox",
        "Use the sandbox window only"
    );
    let shot = desktop.execute(
        &mut driver,
        &DesktopAction::Screenshot {
            window_id: Some(window_id),
        },
    )?;
    let png = shot.image.context("No window screenshot")?;
    eprintln!(
        "QA window PNG {} bytes, first UIA entries:\n{}",
        png.len(),
        shot.text.lines().take(12).collect::<Vec<_>>().join("\n")
    );
    let token = |desktop: &Desktop| -> Result<String> {
        let current = desktop.last.as_ref().context("missing screenshot")?;
        ensure!(
            current.window.pid == window.pid && current.window.title == "LocalPC QA Sandbox",
            "Sandbox changed"
        );
        Ok(current.id.clone())
    };
    let index = |desktop: &Desktop, role: &str, label: Option<&str>| -> Result<u32> {
        let current = desktop.last.as_ref().context("missing UIA state")?;
        let element = current
            .elements
            .iter()
            .find(|e| {
                e["role"]
                    .as_str()
                    .is_some_and(|r| r.eq_ignore_ascii_case(role))
                    && label.is_none_or(|s| e["label"] == s)
            })
            .with_context(|| format!("QA target {role} {label:?} not found"))?;
        Ok(u32::try_from(
            element["element_index"].as_u64().context("missing index")?,
        )?)
    };
    let edit = index(&desktop, "Edit", None)?;
    index(&desktop, "Button", Some("Apply QA"))?;
    let text = format!("LocalPC QA {}", uuid::Uuid::new_v4().simple());
    let type_command = DesktopAction::TypeText {
        window_id,
        snapshot_id: token(&desktop)?,
        text: text.clone(),
        element_index: Some(edit),
        enter: false,
        foreground: false,
    };
    let typed = desktop.execute(&mut driver, &type_command)?;
    eprintln!(
        "type_text verified={} preview={}",
        typed.verified,
        typed.text.lines().take(4).collect::<Vec<_>>().join("\n")
    );
    ensure!(
        typed.verified
            && desktop
                .last
                .as_ref()
                .and_then(|s| s.element(edit))
                .is_some_and(|e| e["value"] == text || e["label"] == text),
        "Text readback did not match"
    );
    let button = index(&desktop, "Button", Some("Apply QA"))?;
    let click = action(
        json!({"op":"click","window_id":window_id,"snapshot_id":token(&desktop)?,"element_index":button}),
    );
    let clicked = desktop.execute(&mut driver, &click)?;
    eprintln!(
        "click verified={} preview={}",
        clicked.verified,
        clicked.text.lines().take(6).collect::<Vec<_>>().join("\n")
    );
    index(&desktop, "Button", Some("Applied QA"))?;
    ensure!(clicked.verified, "Button transition not verified");
    let key = action(
        json!({"op":"press_key","window_id":window_id,"snapshot_id":token(&desktop)?,"key":"f7"}),
    );
    let pressed = desktop.execute(&mut driver, &key)?;
    eprintln!("F7 dispatched, UIA changed={}", pressed.verified);
    index(&desktop, "Text", Some("Keyboard QA"))?;
    ensure!(pressed.verified, "F7 did not change the sandbox state");
    let list = index(&desktop, "List", None)?;
    let scroll = action(
        json!({"op":"scroll","window_id":window_id,"snapshot_id":token(&desktop)?,"element_index":list,"direction":"down","amount":3}),
    );
    let scrolled = desktop.execute(&mut driver, &scroll)?;
    eprintln!(
        "scroll dispatched, UIA changed={}, PNG changed={}",
        scrolled.verified,
        pressed.image != scrolled.image
    );
    ensure!(
        scrolled.verified && pressed.image != scrolled.image,
        "No observed scroll change"
    );
    let check = action(
        json!({"op":"verify_element","window_id":window_id,"role":"Button","label_contains":"Applied QA"}),
    );
    let checked = desktop.execute(&mut driver, &check)?;
    eprintln!("{}", checked.text);
    ensure!(checked.verified, "Button transition was not stable");
    Ok(())
}
