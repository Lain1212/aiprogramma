//! Картинки экранов для проверки глазами: PREVIEW_DIR=папка cargo test --features preview preview
use super::*;
use crate::{
    agent::State,
    host::Status,
    runtime::Ready,
    storage::{Outcome, ToolCall, ToolResult},
};
use crate::storage::Look;
use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};

fn shot(name: &str, size: [f32; 2], setup: impl FnOnce(&mut App)) {
    take(name, size, setup, |_| ())
}

/// Нажимает на надпись и снимает экран через `frames` кадров.
fn click(name: &str, size: [f32; 2], label: &str, frames: usize, setup: impl FnOnce(&mut App)) {
    take(name, size, setup, |harness| {
        harness.get_by_label_contains(label).click();
        harness.run_steps(frames);
    });
}

type Screen<'a> = Harness<'a, Option<App>>;

fn take(name: &str, size: [f32; 2], setup: impl FnOnce(&mut App), act: impl FnOnce(&mut Screen)) {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let mut harness = Harness::builder()
        .with_size(size)
        // Нажатия в тестовом рендере попадают в цель только без масштаба.
        .with_pixels_per_point(1.)
        .with_step_dt(1. / 60.)
        .wgpu()
        .build_state(
            |ctx, app: &mut Option<App>| {
                if let Some(app) = app {
                    app.frame(ctx)
                }
            },
            None,
        );
    let mut app = App::new(&harness.ctx, dir.clone()).unwrap();
    app.focus = false;
    setup(&mut app);
    *harness.state_mut() = Some(app);
    harness.run_steps(6);
    act(&mut harness);
    let image = harness.render().unwrap();
    if let Some(out) = std::env::var_os("PREVIEW_DIR") {
        image.save(Path::new(&out).join(format!("{name}.png"))).unwrap();
    }
    let _ = std::fs::remove_dir_all(dir);
}

fn message(role: Role, text: &str) -> ChatMessage {
    ChatMessage::new(role, text)
}

fn step(chat: &mut ChatThread, title: &str, outcome: Outcome, args: &str, text: &str) {
    let id = uuid::Uuid::new_v4().to_string();
    let mut call = message(Role::Assistant, "");
    call.calls.push(ToolCall { id: id.clone(), name: "run_command".into(), arguments: args.into() });
    chat.push(call);
    let mut result = message(Role::Tool, text);
    result.tool =
        Some(ToolResult { call_id: id, title: title.into(), outcome, observation: false });
    chat.push(result);
}

fn fill(app: &mut App) {
    app.settings.model_path = "Models/Qwen3.5-9B-Q4_K_M.gguf".into();
    app.agent.host.status = Status::Ready(Ready { ctx: 16384, vision: true, gpu: true, spills: None });
    for (title, days) in [("Почему тормозит Unity", 0), ("Рецепт борща", 1), ("Сортировка фотографий по папкам и датам", 20)] {
        let mut chat = ChatThread::blank();
        chat.push(message(Role::User, title));
        chat.updated_at -= chrono::Duration::days(days);
        app.chats.push(chat);
    }
    let chat = &mut app.current;
    chat.push(message(Role::User, "Посмотри, почему скрипт не запускается, и почини"));
    step(chat, "Читаю backup.ps1", Outcome::Ok, r#"{"path":"backup.ps1"}"#, "строки 1–20 из 20");
    step(chat, "powershell ./backup.ps1", Outcome::Failed, r#"{"command":"./backup.ps1"}"#, "Ошибка, код 1");
    let mut answer = message(
        Role::Assistant,
        "Скрипт падал из-за **опечатки в пути**: папка называется `Backup`, а в коде написано `Bakup`.\n\n1. Исправил путь.\n2. Добавил проверку, что папка существует.\n\n```powershell\n$target = \"D:\\Backup\"\nif (!(Test-Path $target)) { New-Item $target -ItemType Directory }\n```\n\n| Файл | Что изменилось |\n|---|---|\n| backup.ps1 | путь и проверка |\n\nТеперь он отрабатывает без ошибок.",
    );
    answer.thinking = THOUGHTS.into();
    answer.thought = 12.;
    chat.push(answer);
}

const THOUGHTS: &str = "Пользователь просит починить скрипт. Сначала прочитаю файл и запущу его, чтобы увидеть ошибку.\n\nВ выводе **код 1** и путь `D:\\Bakup`. Такой папки нет, зато есть `D:\\Backup`:\n\n1. похоже на опечатку;\n2. проверки, что папка существует, тоже нет.\n\nИсправлю путь и добавлю проверку.";

/// Модель ещё рассуждает.
fn thinking(app: &mut App) {
    fill(app);
    app.current.push(message(Role::User, "А почему он вообще не писал об ошибке?"));
    let mut answer = message(Role::Assistant, "");
    answer.thinking = THOUGHTS.into();
    answer.thought = 5.;
    app.current.push(answer);
    app.settings.think = true;
    app.agent.chat_id = app.current.id.clone();
    app.agent.state = State::Thinking { reading: None, tool: None };
}

fn online(app: &mut App) {
    fill(app);
    app.current = ChatThread::blank();
    let chat = &mut app.current;
    chat.push(message(Role::User, "Какая сейчас последняя версия Unity?"));
    step(chat, "Ищу в интернете «последняя версия Unity LTS»", Outcome::Ok, r#"{"query":"последняя версия Unity LTS"}"#, "1. [Unity 6.7 LTS](https://unity.com/releases/editor/whats-new/6000.7.0) · 09.12.2026\n   Released on Dec 9, 2026. Поддерживается два года.\n\n2. [Поддержка версий Unity](https://unity.com/releases/unity-6/support)\n   Unity 6.0 LTS поддерживалась до октября 2026 года.\n\n3. [Что нового в 6.7](https://docs.unity3d.com/6000.7/Documentation/Manual/WhatsNew.html) · 09.12.2026\n   Список изменений по сравнению с прошлой версией.\n\n4. [Unity Hub](https://unity.com/download)\n   Установка и обновление редактора.");
    let last = chat.messages.len() - 2;
    chat.messages[last].calls[0].name = "web_search".into();
    chat.push(message(Role::Assistant, "Последняя версия с долгой поддержкой — **Unity 6.7 LTS**, вышла 9 декабря 2026 года ([Unity](https://unity.com/releases/editor/whats-new/6000.7.0))."));
}

#[test]
fn preview() {
    shot("1-start", [1120., 780.], |app| app.settings.model_path.clear());
    shot("2-chat", [1120., 860.], fill);
    shot("3-ask", [1120., 780.], |app| {
        fill(app);
        app.current.push(message(Role::User, "Удали старые логи"));
        app.agent.preview_question(&app.current.id, "Remove-Item D:\\Logs\\* -Recurse", true);
    });
    shot("4-models", [1120., 780.], |app| {
        app.page = Page::Models;
        app.usage.ram_total_gib = 16.;
        app.usage.vram_total_gib = Some(8.);
        let (_, progress) = Outbox::new(|| ());
        let (tx, result) = mpsc::channel();
        std::mem::forget(tx);
        app.job = Some(Job {
            kind: Kind::Model(1),
            label: "2.4 из 6.6 ГБ".into(),
            part: Some(0.36),
            stop: Arc::default(),
            progress,
            result,
        });
    });
    for (name, tab) in [
        ("5-talk", Tab::Talk),
        ("5-look", Tab::Look),
        ("5-model", Tab::Model),
        ("5-skills", Tab::Skills),
        ("5-program", Tab::Program),
    ] {
        shot(name, [1120., 860.], |app| {
            fill(app);
            app.page = Page::Settings;
            app.tab = tab;
            app.memory = "- Зовут Лёша\n- Работает в Unity".into();
            app.settings.gentle = true;
            if tab == Tab::Program {
                app.update = update::Check::found();
            }
        });
    }
    for (name, look) in [("16-light", Look::Light), ("16-midnight", Look::Midnight), ("16-black", Look::Black)] {
        shot(name, [1120., 860.], |app| {
            fill(app);
            app.settings.look = look;
        });
    }
    shot("17-welcome", [1120., 780.], |app| {
        fill(app);
        app.current = ChatThread::blank();
        app.focus = true;
    });
    shot("18-helpers", [1120., 780.], |app| {
        fill(app);
        app.current = ChatThread::blank();
        app.current.push(message(Role::User, "Сравни три программы для монтажа видео"));
        app.agent.chat_id = app.current.id.clone();
        app.agent.preview_helpers(&[
            "Найди возможности и требования DaVinci Resolve, бесплатная версия",
            "Найди возможности и требования CapCut для компьютера",
            "Найди возможности и требования Shotcut",
        ]);
        app.agent.addition = Some(message(Role::User, "И скажи, какая проще для новичка"));
        app.input = "А ещё".into();
    });
    click("19-helpers-done", [1120., 780.], "Помощники", 20, |app| {
        fill(app);
        app.current = ChatThread::blank();
        app.current.push(message(Role::User, "Где чай дешевле?"));
        step(&mut app.current, "Помощники · 2", Outcome::Ok, "{}", "**1. Цена чая в a.txt**\n\nЧай стоит 100 рублей (a.txt).\n\n**2. Цена чая в b.txt**\n\nЧай стоит 90 рублей (b.txt).");
        app.current.messages[1].calls[0].name = crate::agent::tools::HELPERS.into();
        let mut answer = message(Role::Assistant, "Дешевле в **b.txt**: 90 рублей против 100.");
        (answer.took, answer.speed) = (14.2, 41.);
        app.current.push(answer);
    });
    click("7-menu", [1120., 600.], "Q4_K_M", 20, |app| {
        fill(app);
        app.agent.host.status =
            Status::Ready(Ready { ctx: 16384, vision: true, gpu: true, spills: Some(45) });
    });
    click("8-mode", [1120., 600.], "Спрашивать", 20, fill);
    click("9-steps", [1120., 860.], "powershell ./", 20, fill);
    shot("10-thinking", [1120., 860.], thinking);
    // Середина анимации и её конец.
    click("11-closing", [1120., 860.], "Рассуждает", 6, thinking);
    click("12-closed", [1120., 860.], "Рассуждает", 20, thinking);
    click("13-web", [1120., 700.], "Ищу в интернете", 20, online);
    shot("14-edit", [1120., 700.], |app| {
        online(app);
        app.edit(0);
    });
    let long = |app: &mut App| {
        for _ in 0..4 {
            fill(app);
        }
        app.update = update::Check::found();
        app.chats[0].pinned = true;
        app.input = "Первая строка\nвторая\nтретья\nчетвёртая\nпятая\nшестая".into();
    };
    // Прокрутили вверх: кнопка «вниз» и действия под сообщением.
    take("15-above", [1120., 640.], long, |harness| {
        harness.event(egui::Event::PointerMoved(egui::pos2(900., 300.)));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., 5000.),
            modifiers: Default::default(),
        });
        harness.run_steps(60);
        harness.event(egui::Event::PointerMoved(egui::pos2(900., 90.)));
        harness.run_steps(5);
    });
    shot("6-small", [660., 560.], |app| {
        fill(app);
        app.agent.chat_id = app.current.id.clone();
        app.agent.state = State::Working("npm install".into());
    });
}
