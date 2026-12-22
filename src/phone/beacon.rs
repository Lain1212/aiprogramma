//! Отзывается, когда телефон ищет свой компьютер: адрес в домашней сети со временем меняется.
use anyhow::Result;
use std::{
    net::{IpAddr, Ipv4Addr, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

const CALL: &str = "localpc?";
const REPLY: &str = "localpc!";

pub fn listen(port: u16, serves: u16, print: String, stop: Arc<AtomicBool>) -> Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    let call = format!("{CALL}{print}");
    thread::spawn(move || {
        let mut bytes = [0; 128];
        while !stop.load(Ordering::Acquire) {
            let Ok((size, from)) = socket.recv_from(&mut bytes) else { continue };
            if &bytes[..size] == call.as_bytes() {
                let _ = socket.send_to(format!("{REPLY}{serves}").as_bytes(), from);
            }
        }
    });
    Ok(())
}

fn rank(ip: Ipv4Addr) -> u8 {
    match ip.octets() {
        [192, 168, ..] => 0,
        [10, ..] => 1,
        _ => 2,
    }
}

/// Адреса этого компьютера в домашней сети. С VPN их бывает несколько, телефон попробует все.
pub fn addresses() -> Vec<Ipv4Addr> {
    let networks = sysinfo::Networks::new_with_refreshed_list();
    let mut found: Vec<_> = networks
        .iter()
        .flat_map(|(_, network)| network.ip_networks())
        .filter_map(|network| match network.addr {
            IpAddr::V4(ip) if ip.is_private() => Some(ip),
            _ => None,
        })
        .collect();
    found.sort_by_key(|ip| (rank(*ip), *ip));
    found.dedup();
    found.truncate(6);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_phone_gets_an_answer() {
        let stop = Arc::<AtomicBool>::default();
        let free = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        listen(free, 47821, "отпечаток".into(), stop.clone()).unwrap();
        let phone = UdpSocket::bind("127.0.0.1:0").unwrap();
        phone.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut bytes = [0; 64];
        phone.send_to("localpc?чужой".as_bytes(), ("127.0.0.1", free)).unwrap();
        assert!(phone.recv_from(&mut bytes).is_err());
        phone.send_to("localpc?отпечаток".as_bytes(), ("127.0.0.1", free)).unwrap();
        let (size, _) = phone.recv_from(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], b"localpc!47821");
        stop.store(true, Ordering::Release);
    }

    #[test]
    fn home_addresses_come_first() {
        assert!(rank(Ipv4Addr::new(192, 168, 1, 5)) < rank(Ipv4Addr::new(10, 8, 0, 2)));
        println!("{:?}", addresses());
    }
}
