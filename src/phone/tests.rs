mod away;

use super::*;
use crate::{
    chat::{Delta, Failure, Reply},
    desk::bench::Bench,
    host::Status,
    runtime::Event,
    storage::{ChatMessage, Mode, Role, ToolCall},
};
use reqwest::blocking::{Client, Response};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};

/// То же, что делает приложение на телефоне.
#[derive(Clone)]
struct Remote {
    http: Client,
    url: String,
    key: String,
}

impl Remote {
    fn send(&self, method: &str, path: &str, body: impl Into<reqwest::blocking::Body>) -> Response {
        let request = self.http.request(method.parse().unwrap(), format!("{}{path}", self.url));
        request.bearer_auth(&self.key).body(body).send().unwrap()
    }

    fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        let answer = self.send("POST", path, body.to_string());
        (answer.status().as_u16(), answer.json().unwrap())
    }

    fn order(&self, body: Value) -> Value {
        let (status, answer) = self.post("/order", &body);
        assert_eq!(status, 200, "{answer}");
        answer
    }

    fn live(&self, chat: &str) -> Live {
        Live(BufReader::new(self.send("GET", &format!("/live?chat={chat}&open=1"), "")))
    }

    fn listen_from_a_pocket(&self) -> Live {
        Live(BufReader::new(self.send("GET", "/live", "")))
    }
}

/// Всё, что сказал компьютер, есть в описании протокола.
fn described(said: &Value, known: &Value) -> bool {
    match (said, known) {
        (Value::Object(said), Value::Object(known)) => said
            .iter()
            .all(|(key, value)| known.get(key).is_some_and(|known| described(value, known))),
        (Value::Array(said), Value::Array(known)) => {
            said.len() == known.len() && said.iter().zip(known).all(|(a, b)| described(a, b))
        }
        // Дробные числа после чтения отличаются последним знаком.
        (Value::Number(_), Value::Number(_)) => true,
        _ => said == known,
    }
}

struct Live(BufReader<Response>);

impl Live {
    fn line(&mut self) -> Option<Value> {
        let mut line = String::new();
        self.0.read_line(&mut line).unwrap();
        if line.is_empty() {
            return None;
        }
        let said: Value = serde_json::from_str(&line).unwrap();
        let news: wire::News = serde_json::from_str(&line).unwrap();
        assert!(described(&said, &serde_json::to_value(news).unwrap()), "нет в протоколе: {line}");
        Some(said)
    }

    /// Ждёт строку, которая подходит.
    fn until(&mut self, fits: impl Fn(&Value) -> bool) -> Value {
        let mut seen = Vec::new();
        for _ in 0..40 {
            let line = self.line().unwrap_or_else(|| panic!("поток закрылся: {seen:#?}"));
            if fits(&line) {
                return line;
            }
            seen.push(line);
        }
        panic!("не дождались: {seen:#?}");
    }
}

struct Room {
    bench: Bench,
    phone: Phone,
    link: HashMap<String, String>,
    dir: PathBuf,
    downloads: PathBuf,
    around: Around,
    /// О чём телефон попросил само приложение.
    wishes: Wishes,
}

impl Room {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("Телефон {}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let ears = |samples: &[i16]| Ok(format!("услышано {}", samples.len()));
        let screen = || Ok(b"\xff\xd8picture".to_vec());
        let downloads = dir.join("Загрузки");
        let wake = Arc::new(|| ());
        let mut phone =
            Phone::new(&dir, downloads.clone(), "Домашний".into(), ears, screen, wake).unwrap();
        assert!(phone.invite().is_none());
        phone.turn(true).unwrap();
        let link = reqwest::Url::parse(&phone.invite().unwrap()).unwrap();
        assert_eq!((link.scheme(), link.host_str()), ("localpc", Some("pair")));
        let link = link.query_pairs().into_owned().collect();
        let (around, wishes) = Default::default();
        Self { bench: Bench::new(), phone, link, dir, downloads, around, wishes }
    }

    fn stranger(&self) -> Remote {
        let http = Client::builder()
            .danger_accept_invalid_certs(true)
            .tls_info(true)
            .no_proxy()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        Remote { http, url: format!("https://127.0.0.1:{}", self.link["p"]), key: String::new() }
    }

    fn paired() -> (Self, Remote) {
        let room = Self::new();
        let mut remote = room.stranger();
        let (status, answer) = remote.post("/pair", &json!({"code":room.link["c"],"name":"Pixel"}));
        assert_eq!((status, &answer["pc"]), (200, &json!("Домашний")));
        remote.key = answer["key"].as_str().unwrap().to_owned();
        (room, remote)
    }

    /// Пока телефон занят делом, компьютер работает как обычно.
    fn during<T: Send>(&mut self, work: impl FnOnce() -> T + Send) -> T {
        thread_scope(|| {
            let wishes = self.phone.serve(&mut self.bench.desk);
            if wishes != Wishes::default() {
                self.wishes = wishes;
            }
            self.bench.desk.tick().unwrap();
            self.phone.show(&self.bench.desk, &self.around);
        }, work)
    }
}

fn thread_scope<T: Send>(mut turn: impl FnMut(), work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let work = scope.spawn(work);
        loop {
            turn();
            if work.is_finished() {
                return work.join().unwrap();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    })
}

#[test]
fn only_a_phone_that_saw_the_code_gets_in() {
    let mut room = Room::new();
    let stranger = room.stranger();
    let answer = stranger.send("GET", "/live", "");
    let seen = answer.extensions().get::<reqwest::tls::TlsInfo>().unwrap();
    let print = {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use sha2::{Digest, Sha256};
        URL_SAFE_NO_PAD.encode(Sha256::digest(seen.peer_certificate().unwrap()))
    };
    assert_eq!((answer.status().as_u16(), &print), (401, &room.link["f"]));
    for path in ["/order", "/image", "/hear", "/screen", "/file", "/away"] {
        assert_eq!(stranger.send("POST", path, "{}").status(), 401);
    }
    assert_eq!(stranger.post("/pair", &json!({"code":"угадал","name":"x"})).0, 400);
    let code = json!({"code":room.link["c"],"name":"Pixel"});
    let (status, answer) = stranger.post("/pair", &code);
    assert_eq!(status, 200);
    assert_eq!(stranger.post("/pair", &code).0, 400, "код одноразовый");

    let remote = Remote { key: answer["key"].as_str().unwrap().to_owned(), ..stranger };
    let mut live = room.during(|| {
        let mut live = remote.live("");
        let home = live.until(|line| line.get("home").is_some());
        assert_eq!((&home["home"]["pc"], &home["home"]["mode"]), (&json!("Домашний"), &json!("ask")));
        live
    });
    let id = room.phone.devices()[0].id.clone();
    room.phone.forget(&id).unwrap();
    room.during(|| {
        while live.line().is_some() {}
        assert_eq!(remote.send("GET", "/screen", "").status(), 401);
    });
}

#[test]
fn an_answer_is_seen_while_it_is_written() {
    let (mut room, remote) = Room::paired();
    let (id, mut live) = room.during(|| {
        let id = remote.order(json!({"do":"send","text":"привет"}))["chat"].as_str().unwrap().to_owned();
        let mut live = remote.live(&id);
        let first = live.until(|line| line.get("chat").is_some());
        assert_eq!((&first["from"], &first["items"][0][0]["text"]), (&json!(0), &json!("привет")));
        assert_eq!(first["chat"]["doing"]["busy"], true);
        (id, live)
    });
    room.bench.out.send(Event::Delta(Delta::Text("Здравств".into())));
    room.during(|| {
        let line = live.until(|line| line["items"][0][0]["text"] == "Здравств");
        assert_eq!((&line["from"], &line["items"][0][0]["last"]), (&json!(1), &json!(false)));
    });
    room.bench.out.send(Event::Delta(Delta::Text("уйте".into())));
    room.bench.out.send(Event::Done(Ok(Reply::default())));
    room.during(|| {
        let line = live.until(|line| line["chat"]["doing"]["busy"] == false);
        assert_eq!((&line["from"], &line["items"][0][0]["text"]), (&json!(1), &json!("Здравствуйте")));
        let mut list = remote.live("");
        let home = list.until(|line| line["home"]["chats"][0]["busy"] == false);
        assert_eq!(home["home"]["chats"][0]["id"], *id);

        remote.order(json!({"do":"rename","chat":id,"title":"Встреча"}));
        live.until(|line| line["chat"]["title"] == "Встреча");
        remote.order(json!({"do":"delete","chat":id}));
        live.until(|line| line["gone"] == true);
        assert_eq!(remote.post("/order", &json!({"do":"send","chat":id,"text":"ау"})).0, 400);
    });
}

#[test]
fn a_question_is_answered_from_the_sofa() {
    let (mut room, remote) = Room::paired();
    let id = room.during(|| {
        remote.order(json!({"do":"send","text":"создай папку"}))["chat"].as_str().unwrap().to_owned()
    });
    let call = ToolCall {
        id: "1".into(),
        name: "run_command".into(),
        arguments: json!({"command":"mkdir a"}).to_string(),
    };
    room.bench.out.send(Event::Done(Ok(Reply { calls: vec![call], ..Reply::default() })));
    room.during(|| {
        let mut live = remote.live(&id);
        let line = live.until(|line| !line["chat"]["doing"]["ask"].is_null());
        let ask = &line["chat"]["doing"]["ask"];
        let title = if cfg!(windows) { "Создаст папку a" } else { "mkdir a" };
        assert_eq!((&ask["title"], &ask["danger"]), (&json!(title), &Value::Null));
        let question = ask["id"].as_u64().unwrap();
        let stale = json!({"do":"decide","question":question + 1,"answer":"once"});
        assert_eq!(remote.post("/order", &stale).0, 400);
        remote.order(json!({"do":"decide","question":question,"answer":"deny"}));
        live.until(|line| line.to_string().contains(r#""outcome":"denied""#));
        let late = json!({"do":"decide","question":question,"answer":"once"});
        assert_eq!(remote.post("/order", &late).0, 400);
    });
    assert!(room.bench.desk.agent.idle());
}

#[test]
fn interrupted_work_is_continued_from_the_sofa() {
    let (mut room, remote) = Room::paired();
    let (id, mut live) = room.during(|| {
        let id = remote.order(json!({"do":"send","text":"собери отчёт"}))["chat"].as_str().unwrap().to_owned();
        let mut live = remote.live(&id);
        let line = live.until(|line| line["chat"]["doing"]["busy"] == true);
        assert_eq!(line["chat"]["goal"], Value::Null, "действий ещё не было");
        (id, live)
    });
    let resume = json!({"do":"resume","chat":id});
    room.bench.act("plan", json!({"done":["начать"],"left":["посчитать"]}));
    let goal = |paused: bool| {
        let plan = json!([{"text":"начать","done":true},{"text":"посчитать","done":false}]);
        json!({"text":"собери отчёт","plan":plan,"steps":0,"paused":paused})
    };
    room.during(|| {
        live.until(|line| line["chat"]["goal"] == goal(false));
        assert_eq!(remote.post("/order", &resume).0, 400, "помощник и так работает");
    });
    let before = Thread::of(&room.bench.desk, &id, &Thread::default()).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    let after = Thread::of(&room.bench.desk, &id, &before).unwrap();
    assert_eq!(after.changed_since(&before), None, "время идёт, а посылать нечего");

    room.during(|| {
        remote.order(json!({"do":"stop","chat":id}));
        live.until(|line| line["chat"]["goal"] == goal(true));
    });
    room.bench.out.send(Event::Done(Err(Failure::Stopped)));
    room.during(|| {
        remote.order(resume.clone());
        let line = live.until(|line| line["chat"]["doing"]["busy"] == true);
        assert_eq!(line["chat"]["goal"], goal(false));
    });
    room.bench.reply("Готово");
    room.bench.reply(r#"{"left":"","verdict":"done"}"#);
    room.during(|| {
        live.until(|line| line["chat"]["doing"]["busy"] == false && line["chat"]["goal"].is_null());
        assert_eq!(remote.post("/order", &resume).0, 400, "продолжать нечего");
    });
}

#[test]
fn a_task_is_undone_from_the_sofa() {
    let (mut room, remote) = Room::paired();
    let file = room.downloads.with_file_name("список.txt");
    std::fs::write(&file, "молоко").unwrap();
    room.bench.desk.settings.mode = Mode::Auto;
    room.bench.warm();
    let message = ChatMessage::new(Role::User, "допиши хлеб");
    let id = room.bench.desk.start("", message).unwrap();
    room.bench.act("write_file", json!({"path":file,"content":"молоко, хлеб"}));
    if room.bench.desk.asking().is_some() {
        room.bench.desk.decide(crate::agent::Decision::Once);
        room.bench.settle();
    }
    room.bench.reply("Дописал");
    room.during(|| {
        let mut live = remote.live(&id);
        let line = live.until(|line| line["chat"]["offers"][0]["files"] == 1);
        let offer = &line["chat"]["offers"][0];
        assert_eq!((&offer["after"], &offer["done"]), (&json!(2), &json!(false)));
        remote.order(json!({"do":"undo","chat":id,"task":offer["task"]}));
        live.until(|line| line["chat"]["offers"][0]["done"] == true);
        let again = json!({"do":"undo","chat":id,"task":offer["task"]});
        assert_eq!(remote.post("/order", &again).0, 400);
    });
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "молоко");
}

#[test]
fn pictures_voice_and_settings_travel_too() {
    let (mut room, remote) = Room::paired();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(40, 30).write_to(&mut png, image::ImageFormat::Png).unwrap();
    room.during(|| {
        let answer = remote.send("POST", "/image", png.into_inner());
        assert_eq!(answer.status(), 200);
        let name = answer.json::<Value>().unwrap()["name"].as_str().unwrap().to_owned();
        let picture = remote.send("GET", &format!("/image/{name}"), "");
        assert!(image::load_from_memory(&picture.bytes().unwrap()).is_ok());
        assert_eq!(remote.send("GET", "/image/..%2Fphones.json", "").status(), 400);
        assert_eq!(remote.send("POST", "/image", "не картинка").status(), 400);
        remote.order(json!({"do":"send","images":[name]}));
        let lost = json!({"do":"send","text":"вот","images":["нет.png"]});
        assert_eq!(remote.post("/order", &lost).0, 400);

        assert_eq!(&remote.send("GET", "/screen", "").bytes().unwrap()[..], b"\xff\xd8picture");
        let heard: Value = remote.send("POST", "/hear", vec![0u8; 640]).json().unwrap();
        assert_eq!(heard["text"], "услышано 320");

        remote.order(json!({"do":"set","mode":"auto","think":true}));
        let mut live = remote.live("");
        live.until(|line| line["home"]["mode"] == "auto" && line["home"]["think"] == true);
        let foreign = json!({"do":"model","id":"C:\\чужая.gguf"});
        assert_eq!(remote.post("/order", &foreign).0, 400);
        assert_eq!(remote.post("/order", &json!({"do":"format"})).0, 400);
    });
    room.phone.turn(false).unwrap();
    assert!(remote.http.get(&remote.url).send().is_err());
}

#[test]
fn files_travel_only_while_the_phone_is_open() {
    let (mut room, remote) = Room::paired();
    let downloads = room.downloads.clone();
    let big = vec![7u8; 3_000_000];
    room.during(|| {
        let send = |name: &str, bytes: Vec<u8>| {
            let answer = remote.send("POST", &format!("/file?name={name}"), bytes);
            answer.json::<Value>().unwrap()["name"].as_str().unwrap().to_owned()
        };
        let (kept, unwanted) = (send("a%2Fб.bin", big.clone()), send("b.txt", b"b".to_vec()));
        remote.order(json!({"do":"discard","files":[unwanted]}));
        let gone = json!({"do":"send","text":"вот","files":[unwanted]});
        assert_eq!(remote.post("/order", &gone).0, 400);
        remote.order(json!({"do":"send","text":"посмотри","files":[kept]}));
    });
    let file = downloads.join("a_б.bin");
    assert_eq!(std::fs::read(&file).unwrap(), big);
    assert_eq!(std::fs::read_dir(&downloads).unwrap().count(), 1);
    let text = room.bench.desk.all().find_map(|chat| chat.messages.first()).unwrap().content.clone();
    assert_eq!(text, format!("посмотри\n\"{}\"", file.display()));

    let pocket = room.during(|| remote.listen_from_a_pocket());
    room.during(|| ());
    assert!(room.bench.desk.agent.parcels.offer(&file).is_err(), "телефон в кармане");
    let mut live = room.during(|| {
        let mut live = remote.live("");
        live.until(|line| line.get("home").is_some());
        live
    });
    room.during(|| ());
    room.bench.desk.agent.parcels.offer(&file).unwrap();
    room.during(|| {
        let line = live.until(|line| line["home"]["parcels"][0]["name"] == "a_б.bin");
        let parcel = &line["home"]["parcels"][0];
        assert_eq!(parcel["bytes"], 3_000_000);
        let id = parcel["id"].as_str().unwrap();
        assert_eq!(remote.send("GET", &format!("/parcel/{id}"), "").bytes().unwrap(), big);
        remote.order(json!({"do":"parcel","id":id}));
        live.until(|line| line["home"]["parcels"].as_array().is_some_and(Vec::is_empty));
        assert_eq!(remote.send("GET", &format!("/parcel/{id}"), "").status(), 400);
    });
    drop((pocket, live));
}

#[test]
fn the_model_is_started_and_stopped_from_the_phone() {
    let (mut room, remote) = Room::paired();
    room.during(|| {
        let mut live = remote.live("");
        live.until(|line| line["home"]["engine"]["state"] == "ready");
        remote.order(json!({"do":"engine","on":false}));
        live.until(|line| line["home"]["engine"]["state"] == "off");
    });
    room.bench.desk.settings.model_path.clear();
    room.during(|| {
        assert_eq!(remote.post("/order", &json!({"do":"engine","on":true})).0, 400);
        let (status, answer) = remote.post("/order", &json!({"do":"dance"}));
        assert_eq!(status, 400);
        assert!(answer["error"].as_str().unwrap().contains("Обновите"));
    });
}

#[test]
fn a_shutdown_is_called_off_from_the_sofa() {
    let (mut room, remote) = Room::paired();
    room.around.leaving = Some("Компьютер вот-вот выключится".into());
    room.during(|| {
        remote.live("").until(|line| line["home"]["leaving"] == "Компьютер вот-вот выключится");
        remote.order(json!({"do":"stay"}));
    });
    assert_eq!(room.wishes, Wishes { stay: true, voice: false });
}

/// Компьютер с подставной моделью. К нему подключается настоящий телефон из .github/phone.py.
#[test]
#[ignore = "Ждёт телефон. Нужен PHONE_LINK: куда записать ссылку из QR-кода"]
fn a_computer_waits_for_a_real_phone() {
    let place = std::env::var("PHONE_LINK").expect("PHONE_LINK");
    let mut room = Room::new();
    let work = room.downloads.with_file_name("Работа");
    let gift = work.join("Отчёт с компьютера.pdf");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(&gift, (0..5_000_000u32).map(|i| (i % 251) as u8).collect::<Vec<_>>()).unwrap();
    std::fs::write(work.join("Список.txt"), "молоко").unwrap();
    let desk = &mut room.bench.desk;
    desk.settings.phone = true;
    desk.settings.workspace = work.to_string_lossy().into_owned();
    desk.models = vec![desk.settings.model_path.clone().into()];
    room.phone.away(true, "");
    // Так эмулятор видит компьютер, на котором запущен.
    let [port, print, code] = ["p", "f", "c"].map(|key| &room.link[key]);
    let link = format!("localpc://pair?h=10.0.2.2&p={port}&f={print}&c={code}");
    let about = [link, room.downloads.display().to_string(), gift.display().to_string()];
    std::fs::write(&place, about.join("\n")).unwrap();
    let since = Instant::now();
    let mut says: std::collections::VecDeque<Event> = Default::default();
    let (mut said, mut pause) = (Instant::now(), Duration::ZERO);
    let (mut off, mut loading) = (false, None::<Instant>);
    while since.elapsed() < Duration::from_secs(2100) && Path::new(&place).exists() {
        room.phone.serve(&mut room.bench.desk);
        // Движка здесь нет. Когда телефон просит запустить модель, загружается подставная.
        let asleep = room.bench.desk.agent.host.status == Status::Off;
        if off && !asleep {
            room.bench.reload();
            loading = Some(Instant::now());
        }
        off = asleep;
        if loading.is_some_and(|since| since.elapsed() > Duration::from_secs(6)) {
            room.bench.wake();
            loading = None;
        }
        room.bench.desk.tick().unwrap();
        room.phone.show(&room.bench.desk, &Around::default());
        // Работу остановили с телефона, и ответа на прошлый вопрос уже не ждут.
        if room.bench.desk.agent.idle() && !says.is_empty() {
            says.clear();
            room.bench.out.send(Event::Done(Err(Failure::Stopped)));
        }
        if let Some(body) = room.bench.request() {
            println!("ТЕЛЕФОН → {}", body["messages"].as_array().unwrap().last().unwrap());
            let reply = if body["max_tokens"] == 1 {
                (Duration::ZERO, vec![Event::Done(Ok(Reply::default()))])
            } else {
                answer(&body, &gift)
            };
            (pause, says) = (reply.0, reply.1.into());
            said = Instant::now();
        }
        if said.elapsed() > pause.max(Duration::from_millis(120))
            && let Some(event) = says.pop_front()
        {
            room.bench.out.send(event);
            (said, pause) = (Instant::now(), Duration::ZERO);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// Что ответит подставная модель и сколько перед этим подумает.
fn answer(body: &Value, gift: &Path) -> (Duration, Vec<Event>) {
    let messages = body["messages"].as_array().unwrap();
    let last = messages.last().unwrap();
    let heard = last["content"].to_string();
    let asked = messages.iter().rfind(|message| message["role"] == "user").unwrap()["content"].to_string();
    let call = |name: &str, arguments: Value| {
        let id = uuid::Uuid::new_v4().to_string();
        let call = ToolCall { id, name: name.into(), arguments: arguments.to_string() };
        vec![Event::Done(Ok(Reply { calls: vec![call], ..Reply::default() }))]
    };
    let list = json!({"path":"Список.txt","content":"молоко, хлеб"});
    // Длинная задача: план, действие, остановка с телефона и продолжение.
    if asked.contains("spisok") {
        let plan = json!({"done":["Найти список"],"left":["Дописать хлеб","Проверить, что вышло"]});
        let said = if heard.contains("Вопрос приложения") {
            r#"{"left":"","verdict":"done"}"#
        } else if heard.contains("Работа прерывалась") {
            "Список готов, **хлеб дописан**."
        } else if heard.contains("Записано") {
            return (Duration::ZERO, call("write_file", list));
        } else if last["role"] == "user" {
            return (Duration::ZERO, call("plan", plan));
        } else {
            // За это время телефон успеет нажать «Стоп».
            return (Duration::from_secs(600), call("plan", plan));
        };
        let said = Event::Delta(Delta::Text(said.into()));
        return (Duration::ZERO, vec![said, Event::Done(Ok(Reply::default()))]);
    }
    if last["role"] == "user" {
        if heard.contains("papka") {
            return (Duration::ZERO, call("run_command", json!({"command":"mkdir -p sofa"})));
        }
        if heard.contains("steret") {
            return (Duration::ZERO, call("delete_path", json!({"path":"sofa","forever":true})));
        }
        if heard.contains("hleb") {
            return (Duration::ZERO, call("write_file", list));
        }
        if heard.contains("fayl") {
            return (Duration::ZERO, call("send_to_phone", json!({"path":gift})));
        }
        if heard.contains("potom") {
            // К этому времени телефон уже больше минуты в кармане.
            return (Duration::from_secs(75), call("send_to_phone", json!({"path":gift})));
        }
    }
    let text = match last["role"].as_str() {
        Some("tool") if heard.contains("спросил") => "Файл ждёт на телефоне.",
        Some("tool") if heard.contains("закрыто") => "Телефон закрыт, файл не отправлен.",
        Some("tool") if asked.contains("hleb") => "Хлеб дописан.",
        Some("tool") => "Папка создана, **всё готово**.",
        _ => "Привет с компьютера! Вот что умею:\n\n1. Искать в интернете\n2. Управлять окнами\n\n```\necho ok\n```\n\nЧто сделать?",
    };
    let words = text.split_inclusive(' ').map(|word| Event::Delta(Delta::Text(word.into())));
    (Duration::ZERO, words.chain([Event::Done(Ok(Reply::default()))]).collect())
}
