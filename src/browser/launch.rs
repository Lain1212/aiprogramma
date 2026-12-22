use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

const KNOWN: [(&str, &str); 2] = [
    ("msedge.exe", r"Microsoft\Edge\Application"),
    ("chrome.exe", r"Google\Chrome\Application"),
];

pub fn installed() -> Vec<PathBuf> {
    let find = |(exe, folder): &(&str, &str)| {
        let usual = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(|root| Path::new(&root).join(folder).join(exe));
        crate::platform::app_path(exe).into_iter().chain(usual).find(|path| path.is_file())
    };
    KNOWN.iter().filter_map(find).collect()
}

pub fn arguments(profile: &Path, read: usize, write: usize) -> Vec<OsString> {
    let mut folder = OsString::from("--user-data-dir=");
    folder.push(profile);
    let mut all = vec![folder, format!("--remote-debugging-io-pipes={read},{write}").into()];
    all.extend(
        [
            "--remote-debugging-pipe",
            "--no-first-run",
            "--no-default-browser-check",
            "--hide-crash-restore-bubble",
            // Иначе браузер подтянет в этот профиль пароли и историю из учётной записи.
            "--disable-sync",
            // Видео по просьбе пользователя должно сразу играть со звуком.
            "--autoplay-policy=no-user-gesture-required",
            // Запущенный от администратора, он перезапустил бы себя без каналов.
            "--do-not-de-elevate",
            // Окно обычно закрыто чатом, а закрытые окна браузер почти останавливает.
            "--disable-backgrounding-occluded-windows",
            "--disable-renderer-backgrounding",
            "--disable-background-timer-throttling",
            "about:blank",
        ]
        .map(OsString::from),
    );
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_opens_no_port_and_keeps_its_own_profile() {
        let args = arguments(Path::new("D:/Мой помощник/Browser"), 412, 420);
        let text: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
        assert_eq!(text[0], "--user-data-dir=D:/Мой помощник/Browser");
        assert_eq!(text[1], "--remote-debugging-io-pipes=412,420");
        assert!(text.iter().any(|arg| arg == "--remote-debugging-pipe"));
        assert!(!text.iter().any(|arg| arg.contains("port") || arg.contains("automation")));
    }
}
