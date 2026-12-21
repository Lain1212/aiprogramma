use super::*;
use anyhow::{bail, ensure};
use std::sync::atomic::Ordering;

fn app() -> Result<LocalPcAgent> {
    let dir = std::env::temp_dir().join(format!("LocalPC-QA-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir)?;
    LocalPcAgent::from_store(AppStore {
        chats_dir: dir.clone(),
        memory_path: dir.join("memory.md"),
        settings_path: dir.join("settings.json"),
    })
}

fn reply(app: &mut LocalPcAgent, text: &str) -> Result<()> {
    app.event_tx.send(RuntimeEvent::Token(text.into()))?;
    app.event_tx.send(RuntimeEvent::Complete(Ok(())))?;
    app.handle_runtime_events();
    Ok(())
}

#[test]
fn desktop_requires_opt_in_and_pending_input_cannot_survive_stop() -> Result<()> {
    let mut a = app()?;
    assert!(!a.instructions().contains("[Computer Use]"));
    let (session, rx) = Session::test_channel();
    a.session = Some(session);
    a.runtime_ready = true;
    a.desktop.adapter.access = Access::Standard;
    a.input = "Проверь окно".into();
    a.send_message();
    let (req, _, _) = rx.recv()?;
    assert!(req[0].content.contains("verify_element"));
    reply(
        &mut a,
        r#"Проверю поле <localpc_tool>{"action":"desktop","reason":"тест","command":{"op":"press_key","window_id":123,"snapshot_id":"old","key":"enter"}}</localpc_tool>"#,
    )?;
    assert!(a.pending_tool.is_some());
    assert!(!a.desktop.adapter.connected);
    a.stop_all("Стоп");
    assert!(a.pending_tool.is_none() && !a.busy());
    assert_eq!(a.desktop.adapter.access, Access::Off);
    let saved = a.store.load_chats()[0].checkpoint.clone().unwrap();
    assert!(a.resume(saved.clone()).is_err());
    a.desktop.adapter.access = Access::ReadOnly;
    a.resume(saved)?;
    let (req, cancel, _) = rx.recv()?;
    assert_eq!(req[1].content, "Проверь окно");
    assert!(req.last().unwrap().content.contains("Старые ID"));
    a.stop_all("Стоп");
    assert!(cancel.load(Ordering::Acquire));
    reply(
        &mut a,
        r#"<localpc_tool>{"action":"desktop_launch","app":"calc"}</localpc_tool>"#,
    )?;
    assert!(!a.busy() && !a.desktop.adapter.connected && !a.desktop.adapter.busy);
    Ok(())
}

#[test]
fn auto_never_grants_file_writes_or_restores_grants() -> Result<()> {
    let mut a = app()?;
    let (session, rx) = Session::test_channel();
    a.session = Some(session);
    a.runtime_ready = true;
    a.desktop.adapter.access = Access::Auto;
    a.input = "Test".into();
    a.send_message();
    let first = a.desktop.task.clone();
    rx.recv()?;
    let path = a.store.chats_dir.join("never-created.txt");
    let call = serde_json::json!({"action":"write_file","path":path,"content":"no"});
    reply(&mut a, &format!("<localpc_tool>{call}</localpc_tool>"))?;
    assert!(a.pending_tool.is_some() && !a.desktop.offer_auto && !path.exists());
    a.stop_all("Stop");
    let cp = a.store.load_chats()[0].checkpoint.clone().unwrap();
    a.desktop.adapter.access = Access::Auto;
    a.resume(cp)?;
    assert_ne!(first, a.desktop.task);
    assert!(!a.desktop.auto_active && !a.desktop.offer_auto && a.pending_tool.is_none());
    Ok(())
}

#[test]
fn long_task_survives_error_and_reloads_without_last_command() -> Result<()> {
    let mut a = app()?;
    let (session, rx) = Session::test_channel();
    a.session = Some(session);
    a.runtime_ready = true;
    a.input = "Проверить все строки".into();
    let path = a.store.chats_dir.join("sample.txt");
    std::fs::write(&path, "line\n".repeat(20))?;
    a.send_message();
    rx.recv()?;
    for step in 1..=13 {
        let path = if step == 1 {
            path.with_extension("missing")
        } else {
            path.clone()
        };
        let call =
            serde_json::json!({"action":"read_file","path":path,"start_line":step,"max_lines":1});
        reply(
            &mut a,
            &format!("Проверю строки <localpc_tool>{call}</localpc_tool>"),
        )?;
        let (messages, _, _) = rx.recv_timeout(Duration::from_secs(2))?;
        assert_eq!(messages[1].content, "Проверить все строки");
        assert!(messages.last().unwrap().content.contains(if step == 1 {
            "Ошибка"
        } else {
            "line"
        }));
    }
    let cp = a.store.load_chats()[0].checkpoint.clone().unwrap();
    assert_eq!(cp.steps, 13);
    assert_eq!(cp.plan, "Проверю строки");
    assert!(cp.notes.contains("line"));
    reply(&mut a, "Готово")?;
    assert!(a.store.load_chats()[0].checkpoint.is_none());
    Ok(())
}

#[test]
fn corrections_are_bounded_and_do_not_activate_input() -> Result<()> {
    let mut a = app()?;
    let (session, rx) = Session::test_channel();
    a.session = Some(session);
    a.runtime_ready = true;
    a.desktop.adapter.access = Access::ReadOnly;
    a.input = "Найди приложение".into();
    a.send_message();
    for _ in 0..3 {
        rx.recv_timeout(Duration::from_secs(1))?;
        reply(&mut a, "<localpc_tool>{oops}</localpc_tool>")?;
    }
    assert!(a.error.is_some() && !a.busy() && !a.desktop.adapter.busy);
    Ok(())
}

fn pump_desktop(app: &mut LocalPcAgent) -> Result<()> {
    let start = Instant::now();
    let ctx = egui::Context::default();
    while app.desktop.adapter.busy {
        ensure!(start.elapsed() < Duration::from_secs(60), "Desktop timeout");
        app.poll_computer(&ctx);
        std::thread::sleep(Duration::from_millis(20));
    }
    ensure!(app.error.is_none(), "Desktop error {:?}", app.error);
    Ok(())
}

// Scripted model turns exercise the actual chat dispatcher, worker, native
// Qwen process and UIA readback. Only the dedicated test form receives input.
#[test]
#[ignore = "Interactive Windows QA only, TEST_CUA_WINDOW must be a fresh qa-field.exe"]
fn native_auto_window_consent() -> Result<()> {
    let id = std::env::var("TEST_CUA_WINDOW")?.parse::<u64>()?;
    let mut a = app()?;
    let (session, rx) = Session::test_channel();
    a.session = Some(session);
    a.runtime_ready = true;
    a.desktop.adapter.access = Access::Auto;
    a.input = "Isolated local QA".into();
    a.send_message();
    let send = |a: &mut LocalPcAgent, mut action: serde_json::Value| -> Result<()> {
        rx.recv_timeout(Duration::from_secs(2))?;
        action["window_id"] = id.into();
        reply(a, &format!("<localpc_tool>{action}</localpc_tool>"))?;
        pump_desktop(a)?;
        eprintln!(
            "offer={} active={} {}",
            a.desktop.offer_auto,
            a.desktop.auto_active,
            short(&a.desktop.details, 140)
        );
        Ok(())
    };
    use serde_json::json;
    send(&mut a, json!({"action":"screenshot"}))?;
    ensure!(
        a.desktop
            .target
            .starts_with("qa-field.exe · \"LocalPC QA Sandbox\""),
        "Sandbox only"
    );
    ensure!(
        a.desktop
            .element_labels
            .iter()
            .any(|(i, l)| *i == 0 && l == "Edit \"QA Text\""),
        "Not the QA field"
    );
    send(
        &mut a,
        json!({"action":"type_text","text":"LocalPC42","element_index":0}),
    )?;
    ensure!(
        a.desktop.offer_auto && a.pending_tool.is_some(),
        "No window grant offered"
    );
    a.grant_auto_window();
    pump_desktop(&mut a)?;
    ensure!(
        a.desktop.auto_active && a.desktop.details.contains("LocalPC42"),
        "First input failed {}",
        short(&a.desktop.details, 280)
    );
    send(&mut a, json!({"action":"click","element_index":1}))?;
    ensure!(
        a.pending_tool.is_none() && a.desktop.details.contains("Applied QA"),
        "Click did not run"
    );
    send(&mut a, json!({"action":"press_key","key":"f7"}))?;
    ensure!(
        a.pending_tool.is_none() && a.desktop.details.contains("Keyboard QA"),
        "F7 did not run"
    );
    send(&mut a, json!({"action":"press_key","key":"ctrl+s"}))?;
    ensure!(
        a.pending_tool.is_some() && !a.desktop.offer_auto && !a.desktop.auto_active,
        "Ctrl+S must require one-time consent"
    );
    a.stop_all("QA stop");
    ensure!(
        !a.busy() && a.desktop.adapter.access == Access::Off && a.pending_tool.is_none(),
        "Stop failed"
    );
    Ok(())
}

// The test is deliberately stricter than the production operator. Validate
// every model turn before passing it on, including read-only requests.
#[test]
#[ignore = "interactive test window + isolated LOCALAPPDATA, TEST_SERVER, TEST_GGUF"]
fn live_agent_sandbox() -> Result<()> {
    let mut a = app()?;
    let id = std::env::var("TEST_CUA_WINDOW")?.parse::<u64>()?;
    let model = model::inspect(&std::env::var("TEST_GGUF")?)?;
    let (tx, rx) = mpsc::channel();
    let projector = std::env::var_os("TEST_MMPROJ").map(std::path::PathBuf::from);
    let resources = a.monitor.sample(None);
    let plans = model.session_plans(
        resources.ram_total_gib - resources.ram_used_gib,
        resources.vram_total_gib.unwrap_or(0.) - resources.vram_used_gib.unwrap_or(0.),
        None,
        projector.is_some(),
    );
    eprintln!(
        "GGUF {} layers, MoE={}, first plan {:?}",
        model.layers, model.moe, plans[0]
    );
    if let Some(p) = &projector {
        a.settings.mmproj = p.display().to_string()
    }
    a.session = Some(Session::start(
        std::env::var("TEST_SERVER")?.into(),
        model,
        plans,
        tx,
        projector,
    )?);
    a.desktop.adapter.access = Access::Standard;
    let ctx = egui::Context::default();
    let mut transcript = String::new();
    let mut observed = false;
    let mut screenshot = false;
    let mut confirmed = false;
    let mut readback = false;
    let start = Instant::now();
    loop {
        ensure!(
            start.elapsed() < Duration::from_secs(420),
            "timeout, {}",
            a.status
        );
        a.poll_computer(&ctx);
        if confirmed
            && a.desktop
                .details
                .contains("Содержимое поля подтверждено чтением")
            && a.desktop.details.contains("LocalPC42")
        {
            readback = true;
        }
        if let Ok(event) = rx.recv_timeout(Duration::from_millis(20)) {
            let ready = matches!(event, RuntimeEvent::Ready(_));
            let complete = matches!(event, RuntimeEvent::Complete(_));
            if let RuntimeEvent::Token(t) = &event {
                transcript.push_str(t);
            }
            if complete {
                eprintln!("GGUF turn: {}", short(&transcript, 600));
                if let Ok(Some(call)) = agent::parse_tool_call(&transcript) {
                    match call {
                        ToolCall::Desktop {
                            command: DesktopAction::Inspect { window_id: Some(w) },
                            ..
                        } if w == id => observed = true,
                        ToolCall::Desktop {
                            command: DesktopAction::Screenshot { window_id: Some(w) },
                            ..
                        } if w == id => {
                            observed = true;
                            screenshot = true;
                        }
                        ToolCall::Desktop {
                            command:
                                DesktopAction::TypeText {
                                    window_id,
                                    text,
                                    element_index: Some(0),
                                    foreground: false,
                                    ..
                                },
                            ..
                        } if observed && !confirmed && window_id == id && text == "LocalPC42" => (),
                        ToolCall::Desktop {
                            command: DesktopAction::VerifyElement { window_id, .. },
                            ..
                        } if window_id == id => (),
                        _ => bail!("unexpected operation refused by QA guard"),
                    }
                }
                transcript.clear();
            }
            a.event_tx.send(event)?;
            a.handle_runtime_events();
            if let Some(e) = &a.error {
                bail!("{e}")
            }
            if ready {
                a.input = format!(
                    "В тестовом окне LocalPC QA Sandbox с window_id={id} сначала получи снимок этого окна через screenshot с window_id. Затем введи ровно LocalPC42 в поле Edit через type_text с element_index. Проверь value по результату и сообщи его. Других окон и действий не используй."
                );
                a.send_message();
            }
            if let Some(tool) = a.pending_tool.clone() {
                ensure!(
                    a.desktop.target.contains("LocalPC QA Sandbox")
                        && a.desktop
                            .element_labels
                            .iter()
                            .any(|(i, l)| *i == 0 && l.contains("QA Text")),
                    "not a sandbox"
                );
                confirmed = true;
                a.complete_tool_action(tool, a.pending_tool_chat.clone(), true, true);
            }
            if complete && !a.busy() {
                ensure!(
                    observed && screenshot && confirmed && a.agent_notes.is_empty(),
                    "model didn't complete both steps"
                );
                ensure!(
                    !a.desktop.unverified && readback,
                    "missing readback: {}",
                    short(&a.desktop.details, 350)
                );
                ensure!(
                    a.active_chat()
                        .unwrap()
                        .messages
                        .last()
                        .unwrap()
                        .content
                        .contains("LocalPC42"),
                    "missing evidence in answer"
                );
                a.stop_all("QA завершён");
                return Ok(());
            }
        }
    }
}
