use super::*;
use crate::{
    agent::State,
    front::Front,
    host::Status,
    hub::Kind,
    plugins::{Plugin, Skill},
    runtime::Ready,
    storage::{ChatMessage, ChatThread, Look, Outcome, Role, ToolCall, ToolResult},
    update,
};
use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use std::path::PathBuf;

fn shot(name: &str, size: [f32; 2], setup: impl FnOnce(&mut App, &mut Hub)) {
    take(name, size, setup, |_| ())
}

fn click(name: &str, size: [f32; 2], labels: &[&str], frames: usize, setup: impl FnOnce(&mut App, &mut Hub)) {
    take(name, size, setup, |harness| {
        for label in labels {
            harness.get_by_label_contains(label).click();
            harness.run_steps(frames);
        }
    });
}

type Screen<'a> = Harness<'a, Option<(App, Hub)>>;

fn take(name: &str, size: [f32; 2], setup: impl FnOnce(&mut App, &mut Hub), act: impl FnOnce(&mut Screen)) {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(1.)
        .with_step_dt(1. / 60.)
        .wgpu()
        .build_state(
            |ctx, screen: &mut Option<(App, Hub)>| {
                if let Some((app, hub)) = screen {
                    app.frame(hub, ctx)
                }
            },
            None,
        );
    let mut hub = Hub::open(dir.clone(), Bell::default(), Front::default()).unwrap();
    let mut app = App::new(&harness.ctx, &hub);
    app.focus = false;
    setup(&mut app, &mut hub);
    *harness.state_mut() = Some((app, hub));
    harness.run_steps(18);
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
    named(chat, "run_command", title, outcome, args, text);
}

fn named(
    chat: &mut ChatThread,
    tool: &str,
    title: &str,
    outcome: Outcome,
    args: &str,
    text: &str,
) {
    let id = uuid::Uuid::new_v4().to_string();
    let mut call = message(Role::Assistant, "");
    call.calls.push(ToolCall { id: id.clone(), name: tool.into(), arguments: args.into() });
    chat.push(call);
    let mut result = message(Role::Tool, text);
    result.tool =
        Some(ToolResult { call_id: id, title: title.into(), outcome, observation: false });
    chat.push(result);
}

fn fill(_: &mut App, hub: &mut Hub) {
    hub.desk.settings.model_path = "Models/Qwen3.5-9B-Q4_K_M.gguf".into();
    hub.desk.agent.host.status = Status::Ready(Ready { ctx: 16384, vision: true, gpu: true, spills: None, pace: None });
    for (title, days) in [("Почему тормозит Unity", 0), ("Рецепт борща", 1), ("Сортировка фотографий по папкам и датам", 20)] {
        let mut chat = ChatThread::blank();
        chat.push(message(Role::User, title));
        chat.updated_at -= chrono::Duration::days(days);
        hub.desk.chats.push(chat);
    }
    let chat = &mut hub.desk.current;
    chat.push(message(Role::User, "Посмотри, почему скрипт не запускается, и почини"));
    step(chat, "Читаю backup.ps1", Outcome::Ok, r#"{"path":"backup.ps1"}"#, "строки 1–20 из 20");
    chat.messages[1].calls[0].name = "read_file".into();
    step(chat, "powershell ./backup.ps1", Outcome::Failed, r#"{"command":"./backup.ps1"}"#, "Ошибка, код 1");
    named(chat, "edit_file", "Меняю backup.ps1", Outcome::Ok, EDIT, "Заменено: 1");
    let mut answer = message(
        Role::Assistant,
        "Скрипт падал из-за **опечатки в пути**: папка называется `Backup`, а в коде написано `Bakup`.\n\n1. Исправил путь.\n2. Добавил проверку, что папка существует.\n\n```powershell\n$target = \"D:\\Backup\"\nif (!(Test-Path $target)) { New-Item $target -ItemType Directory }\n```\n\n| Файл | Что изменилось |\n|---|---|\n| backup.ps1 | путь и проверка |\n\nТеперь он отрабатывает без ошибок.",
    );
    answer.thinking = THOUGHTS.into();
    answer.thought = 12.;
    (answer.took, answer.speed) = (72., 41.);
    chat.push(answer);
}

const EDIT: &str = r#"{"path":"backup.ps1","old_text":"$source = \"C:\\Games\"\n$target = \"D:\\Bakup\"\nCopy-Item $source $target -Recurse","new_text":"$source = \"C:\\Games\"\n$target = \"D:\\Backup\"\nif (!(Test-Path $target)) {\n    New-Item $target -ItemType Directory\n}\nCopy-Item $source $target -Recurse"}"#;

const THOUGHTS: &str = "Пользователь просит починить скрипт. Сначала прочитаю файл и запущу его, чтобы увидеть ошибку.\n\nВ выводе **код 1** и путь `D:\\Bakup`. Такой папки нет, зато есть `D:\\Backup`:\n\n1. похоже на опечатку;\n2. проверки, что папка существует, тоже нет.\n\nИсправлю путь и добавлю проверку.";

fn thinking(app: &mut App, hub: &mut Hub) {
    fill(app, hub);
    hub.desk.current.push(message(Role::User, "А почему он вообще не писал об ошибке?"));
    let mut answer = message(Role::Assistant, "");
    answer.thinking = THOUGHTS.into();
    answer.thought = 5.;
    hub.desk.current.push(answer);
    hub.desk.settings.think = true;
    hub.desk.agent.chat_id = hub.desk.current.id.clone();
    hub.desk.agent.state = State::Thinking { reading: None, tool: None };
}

fn online(app: &mut App, hub: &mut Hub) {
    fill(app, hub);
    hub.desk.current = ChatThread::blank();
    let chat = &mut hub.desk.current;
    chat.push(message(Role::User, "Какая сейчас последняя версия Unity?"));
    step(chat, "Ищу в интернете «последняя версия Unity LTS»", Outcome::Ok, r#"{"query":"последняя версия Unity LTS"}"#, "1. [Unity 6.7 LTS](https://unity.com/releases/editor/whats-new/6000.7.0) · 09.12.2026\n   Released on Dec 9, 2026. Поддерживается два года.\n\n2. [Поддержка версий Unity](https://unity.com/releases/unity-6/support)\n   Unity 6.0 LTS поддерживалась до октября 2026 года.\n\n3. [Что нового в 6.7](https://docs.unity3d.com/6000.7/Documentation/Manual/WhatsNew.html) · 09.12.2026\n   Список изменений по сравнению с прошлой версией.\n\n4. [Unity Hub](https://unity.com/download)\n   Установка и обновление редактора.");
    let last = chat.messages.len() - 2;
    chat.messages[last].calls[0].name = "web_search".into();
    chat.push(message(Role::Assistant, "Последняя версия с долгой поддержкой — **Unity 6.7 LTS**, вышла 9 декабря 2026 года ([Unity](https://unity.com/releases/editor/whats-new/6000.7.0))."));
}

fn sorted(app: &mut App, hub: &mut Hub) {
    fill(app, hub);
    let project = |name: &str, wishes: &str, open| Project {
        name: name.into(),
        wishes: wishes.into(),
        open,
        ..Project::blank()
    };
    hub.desk.projects = vec![
        project("Игра про гонки", "Игра на Unity 6. Пиши на C#, объясняй коротко", true),
        project("Ремонт квартиры", "Бюджет 400 тысяч, считай в рублях", true),
        project("Учёба", "", false),
    ];
    hub.desk.chats[0].project = hub.desk.projects[0].id.clone();
    hub.desk.chats[2].pinned = true;
    hub.desk.current.project = hub.desk.projects[0].id.clone();
}

fn plugin(id: &str, name: &str, about: &str, skills: &[(&str, &str, bool)]) -> Plugin {
    let skill = |(name, about, on): &(&str, &str, bool)| Skill {
        name: (*name).into(),
        about: (*about).into(),
        path: PathBuf::new(),
        on: *on,
    };
    Plugin {
        id: id.into(),
        name: name.into(),
        about: about.into(),
        source: "https://github.com".into(),
        version: "03f38c8".into(),
        on: true,
        skills: skills.iter().map(skill).collect(),
    }
}

fn extended(app: &mut App, hub: &mut Hub) {
    fill(app, hub);
    app.page = Page::Plugins;
    hub.plugins = vec![
        plugin("unity", "Unity", "Чистый код, производительность и устройство проекта на Unity 6", &[
            ("unity-clean-code", "Writes and reviews Unity C# gameplay code", true),
            ("unity-game-feel", "Hit stop, screen shake, tweens, feedback", true),
            ("unity-pixel-art", "Pixel-art camera, blurry or jittering sprites", false),
        ]),
        plugin("obra-notes", "Заметки", "Свой плагин по ссылке", &[("notes", "Keeps meeting notes", true)]),
    ];
    hub.desk.skills = crate::plugins::enabled(&hub.plugins);
}

#[test]
fn preview() {
    shot("1-start", [1120., 780.], |_, hub| hub.desk.settings.model_path.clear());
    shot("2-chat", [1120., 860.], fill);
    shot("3-ask", [1120., 780.], |app, hub| {
        fill(app, hub);
        hub.desk.current.push(message(Role::User, "Удали старые логи"));
        hub.desk.agent.preview_question(&hub.desk.current.id, "Remove-Item D:\\Logs\\* -Recurse", true);
    });
    shot("4-models", [1120., 780.], |app, hub| {
        app.page = Page::Models;
        app.usage.ram_total_gib = 16.;
        app.usage.vram_total_gib = Some(8.);
        let kind = Kind::Model(1, 0);
        hub.jobs.start(kind, |out, _| loop {
            out.tell("2.4 из 6.6 ГБ", Some(0.36));
            std::thread::park();
        });
        while hub.jobs.get(kind).is_some_and(|job| job.part() == 0.) {
            hub.jobs.finished();
        }
    });
    for (name, tab) in [
        ("5-talk", Tab::Talk),
        ("5-look", Tab::Look),
        ("5-model", Tab::Model),
        ("5-skills", Tab::Skills),
        ("5-program", Tab::Program),
    ] {
        shot(name, [1120., 860.], |app, hub| {
            fill(app, hub);
            app.page = Page::Settings;
            app.tab = tab;
            app.memory = "- Зовут Лёша\n- Работает в Unity".into();
            hub.desk.settings.gentle = true;
            if tab == Tab::Program {
                hub.update = update::Check::found();
            }
        });
    }
    for (name, installed) in [("24-voice-install", false), ("24-voice", true)] {
        shot(name, [1120., 860.], |app, hub| {
            fill(app, hub);
            app.page = Page::Settings;
            app.tab = Tab::Voice;
            hub.talk.installed = installed;
            hub.desk.settings.voice.by_name = true;
        });
    }
    shot("25-listening", [1120., 700.], |app, hub| {
        fill(app, hub);
        hub.desk.settings.voice.by_name = true;
        app.preview_listening(hub);
    });
    for (name, look) in [("16-light", Look::Light), ("16-midnight", Look::Midnight), ("16-codex", Look::Black)] {
        shot(name, [1120., 860.], |app, hub| {
            fill(app, hub);
            hub.desk.settings.look = look;
        });
    }
    for (name, look) in [("17-welcome", Look::Graphite), ("17-welcome-codex", Look::Black), ("17-welcome-light", Look::Light)] {
        shot(name, [1120., 780.], |app, hub| {
            fill(app, hub);
            hub.desk.current = ChatThread::blank();
            app.focus = true;
            hub.desk.settings.look = look;
        });
    }
    shot("17-welcome-small", [660., 560.], |app, hub| {
        fill(app, hub);
        hub.desk.current = ChatThread::blank();
    });
    shot("20-plugins", [1120., 1000.], extended);
    click("20-plugins-skills", [1120., 860.], &["Навыки: включено"], 20, extended);
    shot("21-commands", [1120., 700.], |app, hub| {
        extended(app, hub);
        app.page = Page::Chat;
        hub.draft.text = "/".into();
    });
    click("22-plus", [1120., 700.], &[egui_phosphor::regular::PLUS], 20, |app, hub| {
        extended(app, hub);
        app.page = Page::Chat;
    });
    shot("23-no-sidebar", [1120., 700.], |app, hub| {
        fill(app, hub);
        hub.desk.settings.sidebar = false;
    });
    shot("26-projects", [1120., 700.], sorted);
    shot("26-project-welcome", [1120., 700.], |app, hub| {
        sorted(app, hub);
        let id = hub.desk.projects[1].id.clone();
        app.new_chat(hub, &id);
        app.focus = true;
    });
    shot("26-project-new", [1120., 700.], |app, hub| {
        sorted(app, hub);
        let mut project = hub.desk.projects[0].clone();
        project.workspace = "D:\\Games\\Racing".into();
        app.dialogs.project = Some(project);
    });
    take("26-project-menu", [1120., 700.], sorted, |harness| {
        harness.get_by_label("Почему тормозит Unity").click_secondary();
        harness.run_steps(20);
    });
    take("26-project-hover", [1120., 700.], sorted, |harness| {
        harness.get_by_label("Ремонт квартиры").hover();
        harness.run_steps(12);
    });
    take("27-copied", [1120., 860.], fill, |harness| {
        harness.get_all_by_label("Скопировать код").next().unwrap().click();
        harness.run_steps(24);
    });
    let settings = |app: &mut App, hub: &mut Hub| {
        fill(app, hub);
        app.page = Page::Settings;
    };
    take("27-hover", [1120., 700.], settings, |harness| {
        harness.get_by_label("Подробно").hover();
        harness.run_steps(12);
    });
    shot("18-helpers", [1120., 780.], |app, hub| {
        fill(app, hub);
        hub.desk.current = ChatThread::blank();
        hub.desk.current.push(message(Role::User, "Сравни три программы для монтажа видео"));
        hub.desk.agent.chat_id = hub.desk.current.id.clone();
        hub.desk.agent.preview_helpers(&[
            "Найди возможности и требования DaVinci Resolve, бесплатная версия",
            "Найди возможности и требования CapCut для компьютера",
            "Найди возможности и требования Shotcut",
        ]);
        hub.desk.agent.addition = Some(message(Role::User, "И скажи, какая проще для новичка"));
        hub.draft.text = "А ещё".into();
    });
    click("19-helpers-done", [1120., 780.], &["Работал", "Помощники"], 20, |app, hub| {
        fill(app, hub);
        hub.desk.current = ChatThread::blank();
        hub.desk.current.push(message(Role::User, "Где чай дешевле?"));
        step(&mut hub.desk.current, "Помощники · 2", Outcome::Ok, "{}", "**1. Цена чая в a.txt**\n\nЧай стоит 100 рублей (a.txt).\n\n**2. Цена чая в b.txt**\n\nЧай стоит 90 рублей (b.txt).");
        hub.desk.current.messages[1].calls[0].name = crate::agent::kinds::HELPERS.into();
        let mut answer = message(Role::Assistant, "Дешевле в **b.txt**: 90 рублей против 100.");
        (answer.took, answer.speed) = (14.2, 41.);
        hub.desk.current.push(answer);
    });
    click("7-menu", [1120., 600.], &["Qwen3.5 9B"], 20, |app, hub| {
        fill(app, hub);
        hub.desk.agent.host.status =
            Status::Ready(Ready { ctx: 16384, vision: true, gpu: true, spills: Some(45), pace: None });
    });
    click("8-mode", [1120., 600.], &["Спрашивать"], 20, fill);
    click("9-steps", [1120., 860.], &["Работал", "Меняю", "powershell ./"], 20, fill);
    shot("10-thinking", [1120., 860.], thinking);
    click("11-closing", [1120., 860.], &["Рассуждает"], 6, thinking);
    click("12-closed", [1120., 860.], &["Рассуждает"], 20, thinking);
    click("13-web", [1120., 700.], &["Шагов: 1", "Ищу в интернете"], 20, online);
    shot("14-edit", [1120., 700.], |app, hub| {
        online(app, hub);
        hub.edit(0);
    });
    let long = |app: &mut App, hub: &mut Hub| {
        for _ in 0..4 {
            fill(app, hub);
        }
        hub.update = update::Check::found();
        hub.desk.chats[0].pinned = true;
        hub.draft.text = "Первая строка\nвторая\nтретья\nчетвёртая\nпятая\nшестая".into();
    };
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
    shot("6-small", [660., 560.], |app, hub| {
        fill(app, hub);
        hub.desk.agent.chat_id = hub.desk.current.id.clone();
        hub.desk.agent.state = State::Working("npm install".into());
    });
}
