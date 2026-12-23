//! Кто может подключиться: ключ этого компьютера и привязанные телефоны.
use crate::platform::write_atomic;
use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const INVITE_LIVES: Duration = Duration::from_secs(600);
const MOST: usize = 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub since: DateTime<Utc>,
    #[serde(default)]
    pub seen: Option<DateTime<Utc>>,
    /// Хранится только отпечаток: по файлу ключ телефона не восстановить.
    key: String,
    /// Чем телефон называет себя, когда приходит не из дома. Это открытый ключ, секрет остался на телефоне.
    #[serde(default)]
    pub away: Option<String>,
}

pub struct Keys {
    file: PathBuf,
    pub devices: Vec<Device>,
    invite: Option<(String, Instant)>,
}

fn secret() -> String {
    let parts = [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()];
    URL_SAFE_NO_PAD.encode(parts.map(uuid::Uuid::into_bytes).concat())
}

fn print(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(bytes))
}

impl Keys {
    pub fn open(dir: &Path) -> Self {
        let file = dir.join("phones.json");
        let devices = fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self { file, devices: devices.unwrap_or_default(), invite: None }
    }

    fn save(&self) -> Result<()> {
        write_atomic(&self.file, &serde_json::to_vec_pretty(&self.devices)?)
    }

    /// Одноразовый код для QR. Старый действует, пока не истёк.
    pub fn invite(&mut self) -> String {
        match &self.invite {
            Some((code, since)) if since.elapsed() < INVITE_LIVES => code.clone(),
            _ => {
                let code = secret();
                self.invite = Some((code.clone(), Instant::now()));
                code
            }
        }
    }

    pub fn revoke_invite(&mut self) {
        self.invite = None;
    }

    pub fn pair(&mut self, code: &str, name: &str) -> Result<String> {
        let fits = self.invite.as_ref().is_some_and(|(known, since)| {
            since.elapsed() < INVITE_LIVES && print(known.as_bytes()) == print(code.as_bytes())
        });
        if !fits {
            bail!("Код устарел. Откройте на компьютере Настройки → Телефон и отсканируйте новый")
        }
        self.invite = None;
        let key = secret();
        let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
        let name = if name.trim().is_empty() { "Телефон".into() } else { name.trim().to_owned() };
        self.devices.push(Device {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            since: Utc::now(),
            seen: Some(Utc::now()),
            key: print(key.as_bytes()),
            away: None,
        });
        if self.devices.len() > MOST {
            self.devices.remove(0);
        }
        self.save()?;
        Ok(key)
    }

    pub fn known(&mut self, key: &str) -> Option<String> {
        let key = print(key.as_bytes());
        let device = self.devices.iter_mut().find(|device| device.key == key)?;
        let now = Utc::now();
        let stale = device.seen.is_none_or(|seen| (now - seen).num_minutes() >= 5);
        device.seen = Some(now);
        let id = device.id.clone();
        if stale {
            let _ = self.save();
        }
        Some(id)
    }

    /// Телефон, который уже дома, договаривается, как его узнать снаружи. Пустое имя отменяет договор.
    pub fn introduce(&mut self, key: &str, away: &str) -> Result<()> {
        let key = print(key.as_bytes());
        let device = self.devices.iter_mut().find(|device| device.key == key);
        device.context("Телефон не привязан")?.away = Some(away.to_owned()).filter(|id| !id.is_empty());
        self.save()
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "Доступ не из дома ещё делается"))]
    pub fn welcome_from_away(&self, id: &str) -> bool {
        self.devices.iter().any(|device| device.away.as_deref() == Some(id))
    }

    pub fn forget(&mut self, id: &str) -> Result<()> {
        self.devices.retain(|device| device.id != id);
        self.save()
    }
}

/// Сертификат этого компьютера. Телефон узнаёт его по отпечатку из QR-кода.
pub struct Identity {
    pub print: String,
    pub config: Arc<ServerConfig>,
}

impl Identity {
    pub fn open(dir: &Path) -> Result<Self> {
        let (cert_file, key_file) = (dir.join("phone.crt"), dir.join("phone.key"));
        let known = fs::read(&cert_file).and_then(|cert| Ok((cert, fs::read(&key_file)?)));
        if let Ok((cert, key)) = known
            && let Ok(identity) = Self::new(cert, key)
        {
            return Ok(identity);
        }
        let params = rcgen::CertificateParams::new(vec!["localpc".to_owned()])?;
        let key = rcgen::KeyPair::generate()?;
        let cert = params.self_signed(&key)?.der().to_vec();
        let key = key.serialize_der();
        write_atomic(&key_file, &key)?;
        write_atomic(&cert_file, &cert)?;
        Self::new(cert, key)
    }

    fn new(cert: Vec<u8>, key: Vec<u8>) -> Result<Self> {
        let print = print(&cert);
        // Поставщик со стойкостью к квантовым компьютерам тянет за собой сборку на C.
        #[expect(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(cert)], PrivatePkcs8KeyDer::from(key).into())
            .context("Ключ компьютера повреждён")?;
        Ok(Self { print, config: Arc::new(config) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn a_code_works_once_and_a_forgotten_phone_loses_access() {
        let dir = dir();
        let mut keys = Keys::open(&dir);
        assert!(keys.pair("", "x").is_err() && keys.pair("чужой", "x").is_err());
        let code = keys.invite();
        assert_eq!(keys.invite(), code);
        let key = keys.pair(&code, " Pixel\n9 ").unwrap();
        assert!(keys.pair(&code, "второй").is_err());
        assert_ne!(keys.invite(), code);
        assert!(keys.known(&key).is_some() && keys.known("").is_none() && keys.known(&code).is_none());

        let mut again = Keys::open(&dir);
        assert_eq!((again.devices.len(), again.devices[0].name.as_str()), (1, "Pixel9"));
        assert!(!fs::read_to_string(dir.join("phones.json")).unwrap().contains(&key));
        assert!(!again.welcome_from_away("") && again.introduce("чужой", "a").is_err());
        again.introduce(&key, "дорога").unwrap();
        assert!(Keys::open(&dir).welcome_from_away("дорога"));
        let id = again.known(&key).unwrap();
        again.forget(&id).unwrap();
        assert!(again.known(&key).is_none() && !again.welcome_from_away("дорога"));
        assert!(Keys::open(&dir).devices.is_empty());
    }

    #[test]
    fn an_old_code_is_refused() {
        let mut keys = Keys::open(&dir());
        let code = keys.invite();
        keys.invite = Some((code.clone(), Instant::now().checked_sub(INVITE_LIVES).unwrap()));
        assert!(keys.pair(&code, "x").is_err());
    }

    #[test]
    fn the_computer_keeps_its_face_after_a_restart() {
        let dir = dir();
        let first = Identity::open(&dir).unwrap().print;
        assert_eq!((first.len(), &Identity::open(&dir).unwrap().print), (43, &first));
        fs::write(dir.join("phone.key"), b"broken").unwrap();
        assert_ne!(Identity::open(&dir).unwrap().print, first);
    }
}
