//! Картинки экранов для проверки глазами: PREVIEW_DIR=папка cargo test --features preview preview
use super::*;
use crate::{
    agent::State,
    host::Status,
    runtime::Ready,
    storage::{Outcome, ToolCall, ToolResult},
};
use egui_kittest::{Harness, kittest::Queryable};

fn shot(name: &str, size: [f32; 2], setup: impl FnOnce(&mut App)) {
    click(name, size, "", setup)
}

fn click(name: &str, size: [f32; 2], label: &str, setup: impl FnOnce(&mut App)) {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let mut harness = Harness::builder()
        .with_size(size)
        // Нажатия в тестовом рендере попадают в цель только без масштаба.
        .with_pixels_per_point(if label.is_empty() { 1.5 } else { 1. })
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
    if !label.is_empty() {
        harness.get_by_label_contains(label).click();
        harness.run_steps(12);
    }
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
    app.agent.host.status = Status::Ready(Ready { ctx: 16384, vision: true, gpu: true });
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
    answer.thinking = "Сначала прочитаю файл.".into();
    chat.push(answer);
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
    shot("5-settings", [1120., 860.], |app| {
        fill(app);
        app.page = Page::Settings;
        app.memory = "- Зовут Лёша\n- Работает в Unity".into();
    });
    click("7-menu", [1120., 600.], "Q4_K_M", fill);
    click("8-mode", [1120., 600.], "Спрашивать", fill);
    click("9-steps", [1120., 860.], "powershell ./", fill);
    shot("6-small", [660., 560.], |app| {
        fill(app);
        app.agent.chat_id = app.current.id.clone();
        app.agent.state = State::Working("npm install".into());
    });
}
