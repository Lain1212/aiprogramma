//! Дорога не из дома. Оба конца на этом компьютере, поэтому чужие серверы не нужны.
use super::*;
use crate::phone::away::{ALPN, STRANGER, host};
use iroh::{
    Endpoint, EndpointAddr, RelayMode,
    endpoint::{Connection, PortmapperConfig, presets},
};
use std::net::SocketAddr;
use tokio::{io, net::TcpListener, runtime::Handle, time::timeout};

/// Крутит сеть, пока проверка занята своим.
fn world() -> Handle {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let handle = runtime.handle().clone();
    std::thread::spawn(move || runtime.block_on(std::future::pending::<()>()));
    handle
}

async fn end() -> Endpoint {
    let builder = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .portmapper_config(PortmapperConfig::Disabled)
        .alpns(vec![ALPN.to_vec()]);
    builder.bind_addr("127.0.0.1:0").unwrap().bind().await.unwrap()
}

/// Чем кончилась связь.
async fn over(line: &Connection) -> String {
    timeout(Duration::from_secs(10), line.closed()).await.expect("связь осталась").to_string()
}

/// То же, что делает телефон: местный вход, а за ним дорога до компьютера.
async fn entrance(line: Connection) -> SocketAddr {
    let door = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = door.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut guest, _) = door.accept().await.unwrap();
            let line = line.clone();
            tokio::spawn(async move {
                let (ask, answer) = line.open_bi().await?;
                io::copy_bidirectional(&mut guest, &mut io::join(answer, ask)).await?;
                anyhow::Ok(())
            });
        }
    });
    address
}

#[test]
fn a_known_phone_comes_from_outside_and_a_forgotten_one_is_cut_off() {
    let (mut room, remote) = Room::paired();
    let world = world();
    let [computer, phone, stranger] = [(); 3].map(|()| world.block_on(end()));
    let here = computer.bound_sockets().into_iter().find(SocketAddr::is_ipv4).unwrap();
    let door = EndpointAddr::new(computer.id()).with_ip_addr(here);
    let (shared, port) = (room.phone.shared.clone(), room.link["p"].parse().unwrap());
    world.spawn(async move { host(&shared, &computer, port).await });

    assert_eq!(remote.post("/away", &json!({"id":"не ключ"})).0, 400);
    assert_eq!(remote.post("/away", &json!({"id":phone.id().to_string()})).0, 200);
    let refused = world.block_on(async {
        let line = stranger.connect(door.clone(), ALPN).await.unwrap();
        over(&line).await
    });
    assert!(refused.contains(STRANGER), "{refused}");

    let line = world.block_on(phone.connect(door.clone(), ALPN)).unwrap();
    let url = format!("https://{}", world.block_on(entrance(line.clone())));
    let outside = Remote { url, ..remote };
    let live = room.during(|| {
        let id = outside.order(json!({"do":"send","text":"я в метро"}))["chat"].as_str().unwrap().to_owned();
        let mut live = outside.live(&id);
        live.until(|line| line["items"][0][0]["text"] == "я в метро");
        live
    });
    assert!(line.close_reason().is_none());

    let (id, since) = (room.phone.devices()[0].id.clone(), Instant::now());
    room.phone.forget(&id).unwrap();
    let cut = world.block_on(over(&line));
    assert!(cut.contains(STRANGER) && since.elapsed() < Duration::from_secs(2), "{cut}");
    let again = world.block_on(async { over(&phone.connect(door, ALPN).await.unwrap()).await });
    assert!(again.contains(STRANGER), "{again}");
    drop(live);
}

fn wait(room: &Room, fits: impl Fn(&Reach) -> bool) -> Reach {
    for _ in 0..600 {
        let reach = room.phone.reach();
        if fits(&reach) {
            return reach;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("не дождались: {:?}", room.phone.reach());
}

#[test]
fn the_door_opens_only_when_asked_and_says_what_is_wrong() {
    let mut room = Room::new();
    let key = room.dir.join("away.key");
    room.phone.away(false, "");
    assert_eq!((room.phone.reach(), room.phone.reach().words()), (Reach::Closed, ""));
    assert!(!key.exists(), "выключенный доступ ничего не заводит");

    room.phone.away(true, "relay.example.com");
    let stuck = wait(&room, |reach| matches!(reach, Reach::Stuck(_)));
    assert!(stuck.words().contains("https://") && stuck.door().is_none());
    let secret = std::fs::read(&key).unwrap();

    room.phone.turn(false).unwrap();
    wait(&room, |reach| *reach == Reach::Closed);
    room.phone.away(true, "relay.example.com");
    assert_eq!(room.phone.reach(), Reach::Closed, "без домашнего входа вести некуда");
    room.phone.turn(true).unwrap();
    room.phone.away(true, "relay.example.com");
    wait(&room, |reach| matches!(reach, Reach::Stuck(_)));
    room.phone.away(false, "");
    wait(&room, |reach| *reach == Reach::Closed);
    assert_eq!((secret.len(), std::fs::read(&key).unwrap()), (32, secret));
}

/// С настоящим ретранслятором: телефон знает только то, что ему сказали дома.
#[test]
#[ignore = "Нужен интернет"]
fn live_away() {
    let (mut room, remote) = Room::paired();
    let since = Instant::now();
    room.phone.away(true, "");
    let door = wait(&room, |reach| matches!(reach, Reach::Open(_))).door().unwrap();
    println!("ИТОГ дверь открыта за {:.1} с: {}", since.elapsed().as_secs_f32(), door.relay);
    let world = world();
    let phone = world.block_on(Endpoint::builder(presets::N0).bind()).unwrap();
    assert_eq!(remote.post("/away", &json!({"id":phone.id().to_string()})).0, 200);
    let address = EndpointAddr::new(door.id.parse().unwrap()).with_relay_url(door.relay.parse().unwrap());
    let since = Instant::now();
    let line = world.block_on(phone.connect(address, ALPN)).unwrap();
    println!("ИТОГ телефон снаружи дошёл за {:.1} с", since.elapsed().as_secs_f32());
    let url = format!("https://{}", world.block_on(entrance(line)));
    let outside = Remote { url, ..remote };
    room.during(|| {
        let home = outside.live("").until(|line| line.get("home").is_some());
        assert_eq!(home["home"]["door"]["id"], door.id);
    });
    room.phone.away(false, "");
    wait(&room, |reach| *reach == Reach::Closed);
}
