use super::{
    fixture::{KEY, Site, program},
    *,
};
use serde_json::json;
use std::fs;

struct Room {
    servers: Servers,
    data: PathBuf,
}

impl Room {
    fn new() -> Self {
        let data = std::env::temp_dir().join(format!("Серверы {}", uuid::Uuid::new_v4()));
        fs::create_dir(&data).unwrap();
        Self { servers: Servers::open(&data, Arc::new(|| ())), data }
    }

    fn add(&self, name: &str, settings: Value) -> View {
        self.servers.add(&json!({"mcpServers":{name:settings}}).to_string()).unwrap();
        self.settled(name)
    }

    fn view(&self, name: &str) -> View {
        self.servers.list().iter().find(|view| view.name == name).unwrap().clone()
    }

    fn settled(&self, name: &str) -> View {
        let start = Instant::now();
        loop {
            let view = self.view(name);
            if !matches!(view.stage, Stage::Connecting | Stage::Waiting) {
                return view;
            }
            assert!(start.elapsed() < Duration::from_secs(240), "{view:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn call(&self, name: &str, args: Value) -> Result<Answer> {
        let offer = self.servers.offer();
        let tool = offer.get(name).with_context(|| format!("нет {name}"))?;
        self.servers.call(tool, &args, &AtomicBool::new(false))
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.data);
    }
}

fn names(view: &View) -> Vec<&str> {
    view.tools.iter().map(|(name, ..)| name.as_str()).collect()
}

const TOOLS: [&str; 6] = ["echo", "wipe", "picture", "grow", "die", "slow"];

#[test]
fn old_and_new_servers_work_the_same_way() {
    let room = Room::new();
    let sites = [Site::open(false), Site::open(true)];
    for (name, settings) in [
        ("old-program", program(false)),
        ("new-program", program(true)),
        ("old-site", sites[0].settings(KEY)),
        ("new-site", sites[1].settings(KEY)),
    ] {
        let view = room.add(name, settings);
        assert_eq!((&view.stage, names(&view)), (&Stage::Ready, TOOLS.to_vec()), "{name}");
        assert!(!view.command.contains(KEY), "{}", view.command);
        let answer = room.call(&format!("{name}__echo"), json!({"text":"привет"})).unwrap();
        assert!(answer.text.contains(": привет, ключ •••") && !answer.failed, "{name}: {}", answer.text);
        let old = answer.text.contains("hello \"2025-11-25\"");
        assert_eq!(old, name.starts_with("old"), "{name}: {}", answer.text);
        let answer = room.call(&format!("{name}__picture"), json!({})).unwrap();
        assert!(answer.image.unwrap().starts_with(b"\x89PNG"), "{name}");
        let answer = room.call(&format!("{name}__wipe"), json!({})).unwrap();
        assert_eq!((answer.failed, answer.text.as_str()), (true, "Так нельзя"));
    }
    assert!(!sites[1].fake().log.contains(&"named false".to_owned()));
    assert!(sites[0].fake().log.iter().any(|line| line == "reply {}"), "на проверку связи нужно отвечать");
    let foreign = room.servers.offer();
    let foreign = foreign.get("old-program__wipe").unwrap();
    assert!(foreign.destroys && !foreign.reads);
}

#[test]
fn a_fallen_server_explains_itself_and_starts_again() {
    let room = Room::new();
    room.add("a", program(false));
    let first = room.call("a__echo", json!({})).unwrap().text;
    assert!(first.starts_with("Сказано 1"));
    let error = room.call("a__die", json!({})).unwrap_err().to_string();
    assert!(error.contains("закрылся") && error.contains("Ключ ••• не подошёл\nПадаю"), "{error}");
    assert!(matches!(room.view("a").stage, Stage::Failed(_)));
    let again = room.call("a__echo", json!({})).unwrap().text;
    assert!(again.starts_with("Сказано 1"), "{again}");
    assert_eq!(room.view("a").stage, Stage::Ready);
}

#[test]
fn a_stopped_call_does_not_break_the_server() {
    let room = Room::new();
    room.add("a", program(false));
    room.call("a__echo", json!({})).unwrap();
    let offer = room.servers.offer();
    let stop = AtomicBool::new(false);
    let start = Instant::now();
    let error = thread::scope(|scope| {
        let call = scope.spawn(|| room.servers.call(offer.get("a__slow").unwrap(), &json!({}), &stop));
        thread::sleep(Duration::from_millis(300));
        stop.store(true, Ordering::Release);
        call.join().unwrap().unwrap_err()
    });
    assert!(error.to_string().contains("Остановлено") && start.elapsed() < Duration::from_secs(5));
    let after = room.call("a__echo", json!({})).unwrap().text;
    assert!(after.starts_with("Сказано 3") && after.contains("cancelled true"), "{after}");
}

#[test]
fn new_tools_appear_after_a_call() {
    let room = Room::new();
    for (name, settings) in [("a", program(false)), ("b", Site::open(true).settings(KEY))] {
        room.add(name, settings);
        room.call(&format!("{name}__grow"), json!({})).unwrap();
        assert!(room.servers.offer().get(&format!("{name}__added")).is_none());
        room.servers.renew(&AtomicBool::new(false));
        assert!(room.servers.offer().get(&format!("{name}__added")).is_some(), "{name}");
    }
}

#[test]
fn the_list_is_known_without_starting_anything() {
    let room = Room::new();
    let site = Site::open(false);
    room.add("a", site.settings(KEY));
    let asked = site.fake().log.len();
    let again = Servers::open(&room.data, Arc::new(|| ()));
    again.tend();
    assert_eq!(again.list()[0].stage, Stage::Ready);
    assert_eq!(names(&again.list()[0]), TOOLS);
    assert_eq!(*again.offer(), *room.servers.offer());
    thread::sleep(Duration::from_millis(100));
    assert_eq!(site.fake().log.len(), asked);
}

#[test]
fn a_restarted_site_is_met_again() {
    let room = Room::new();
    let site = Site::open(false);
    room.add("a", site.settings(KEY));
    site.forget();
    assert!(room.call("a__echo", json!({})).unwrap().text.starts_with("Сказано 1"));
    assert_eq!(site.fake().log.iter().filter(|line| line.starts_with("hello")).count(), 2);
}

#[test]
fn failures_are_told_in_plain_words() {
    let room = Room::new();
    let failed = |name: &str, settings: Value| match room.add(name, settings).stage {
        Stage::Failed(why) => why,
        other => panic!("{name}: {other:?}"),
    };
    assert!(failed("key", Site::open(false).settings("sk-wrong")).contains("Нужен ключ"));
    assert!(failed("none", json!({"command":"npx-которого-нет"})).contains("Не нашлась программа"));
    assert!(failed("closed", json!({"url":"http://127.0.0.1:9/mcp"})).contains("никто не отвечает"));
    let blank = json!({"command":"npx","args":["${input:нет-такого-ключа}"]});
    assert!(failed("blank", blank).contains("${input:нет-такого-ключа}"));
    let mut silent = program(false);
    silent["env"] = json!({});
    assert!(failed("silent", silent).contains("не запустился"));
}

#[test]
fn decisions_of_the_user_are_kept() {
    let room = Room::new();
    let mut settings = program(false);
    settings["trusted"] = json!(true);
    assert!(!room.add("a", settings.clone()).trusted, "доверие нельзя вставить вместе с настройками");
    room.servers.trust("a", true).unwrap();
    room.servers.allow("a", "echo", false).unwrap();
    let old = room.servers.offer();
    assert!(room.servers.trusted("a") && old.get("a__echo").is_none() && old.get("a__wipe").is_some());
    assert!(room.add("a", program(false)).trusted, "те же настройки доверия не лишают");
    assert!(room.servers.offer().get("a__echo").is_none());
    settings["args"].as_array_mut().unwrap().push(json!("--test-threads=1"));
    assert!(!room.add("a", settings).trusted, "а у другой команды его нет");
    room.servers.switch("a", false).unwrap();
    assert_eq!(room.view("a").stage, Stage::Off);
    let error = room.servers.call(old.get("a__wipe").unwrap(), &json!({}), &AtomicBool::new(false));
    assert!(error.unwrap_err().to_string().contains("выключен"));
    assert_eq!(*room.servers.offer(), Offer::default());
    room.servers.remove("a").unwrap();
    assert!(room.servers.list().is_empty());
    assert!(!fs::read_to_string(room.data.join("servers.json")).unwrap().contains("--exact"));
}

#[test]
fn a_server_from_a_plugin_waits_for_permission() {
    let room = Room::new();
    let found = |settings: Value| Found {
        plugin: "helper".into(),
        title: "Помощник".into(),
        root: std::env::temp_dir(),
        text: json!({"mcpServers":{"db":settings}}).to_string(),
    };
    room.servers.offered(vec![found(program(false))]);
    let view = room.view("db");
    assert_eq!((view.on, view.stage, view.plugin.as_deref()), (false, Stage::Off, Some("Помощник")));
    assert!(view.command.contains("--exact"));
    room.servers.switch("db", true).unwrap();
    assert_eq!(room.settled("db").stage, Stage::Ready);
    assert!(room.servers.remove("db").is_err());
    let again = Servers::open(&room.data, Arc::new(|| ()));
    again.offered(vec![found(program(false))]);
    assert!(again.list()[0].on, "разрешение запомнено");
    let other = json!({"command":"node","args":["other.js"]});
    room.servers.offered(vec![found(other)]);
    assert!(!room.view("db").on, "другую команду нужно разрешить заново");
    room.servers.offered(Vec::new());
    assert!(room.servers.list().is_empty());
}

/// `npx` и похожие в Windows — файлы `.cmd`. Аргументы не должны превратиться в команды.
#[cfg(windows)]
#[test]
fn a_script_gets_its_arguments_untouched() {
    let room = Room::new();
    let script = "@echo off\r\n>\"%~dp0args.txt\" echo %*\r\n\"%FAKE_EXE%\" mcp::fixture::serve --exact --ignored --nocapture\r\n";
    fs::write(room.data.join("fake.cmd"), script).unwrap();
    let mut settings = program(false);
    settings["env"]["FAKE_EXE"] = settings["command"].take();
    settings["command"] = json!(room.data.join("fake"));
    settings["args"] = json!(["a b", "x&echo 1>pwned.txt", "%FAKE_KEY%", "\"q\""]);
    settings["cwd"] = json!(room.data);
    assert_eq!(room.add("a", settings).stage, Stage::Ready);
    assert!(room.call("a__echo", json!({})).is_ok());
    let args = fs::read_to_string(room.data.join("args.txt")).unwrap();
    assert!(args.contains("a b") && args.contains("x&echo 1>pwned.txt") && !args.contains(KEY), "{args}");
    assert!(!room.data.join("pwned.txt").exists());
}

#[test]
#[ignore = "Needs the internet and Node.js"]
fn live_mcp_everything() {
    let room = Room::new();
    let package = "@modelcontextprotocol/server-everything";
    let view = room.add("everything", json!({"command":"npx","args":["-y",package]}));
    println!("{:?}, инструментов {}: {}", view.stage, view.tools.len(), names(&view).join(", "));
    assert_eq!(view.stage, Stage::Ready);
    let schemas = room.servers.offer().schemas();
    println!("модели достанется инструментов: {}, знаков: {}", schemas.len(), json!(schemas).to_string().len());
    let check = |name: &str| {
        let answer = room.call(&format!("{name}__echo"), json!({"message":"чай"})).unwrap();
        assert!(answer.text.contains("чай"), "{answer:?}");
        let sum = room.call(&format!("{name}__get-sum"), json!({"a":2,"b":40})).unwrap();
        assert!(sum.text.contains("42"), "{sum:?}");
        let picture = room.call(&format!("{name}__get-tiny-image"), json!({})).unwrap();
        assert!(picture.image.is_some_and(|bytes| bytes.starts_with(b"\x89PNG")));
    };
    check("everything");
    println!("{}", room.servers.offer().find("add numbers"));
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let args = ["-y", package, "streamableHttp"].map(String::from);
    let mut site = program::command("npx", &args).unwrap();
    let _site = crate::platform::Process::spawn(site.env("PORT", port.to_string())).unwrap();
    let start = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(start.elapsed() < Duration::from_secs(120), "сервер не поднялся");
        thread::sleep(Duration::from_millis(200));
    }
    let view = room.add("site", json!({"type":"http","url":format!("http://127.0.0.1:{port}/mcp")}));
    println!("по HTTP: {:?}, инструментов {}", view.stage, view.tools.len());
    assert_eq!(view.stage, Stage::Ready);
    check("site");
}
