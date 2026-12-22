use super::Output;
use crate::platform;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeSet, VecDeque},
    ffi::OsString,
    io::Read,
    path::Path,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use encoding_rs::WINDOWS_1251;
use std::borrow::Cow;

const EDGE: usize = 64 * 1024;
const SHOWN: usize = 8_000;

#[derive(Default)]
struct Capture {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    lost: bool,
}

impl Capture {
    fn push(&mut self, mut bytes: &[u8]) {
        let room = EDGE.saturating_sub(self.head.len()).min(bytes.len());
        self.head.extend(&bytes[..room]);
        bytes = &bytes[room..];
        self.tail.extend(bytes);
        if self.tail.len() > EDGE {
            self.lost = true;
            self.tail.drain(..self.tail.len() - EDGE);
        }
    }

    fn text(&self) -> String {
        let mut bytes = self.head.clone();
        if self.lost {
            bytes.extend("\n[… пропущено …]\n".as_bytes());
        }
        bytes.extend(self.tail.iter());
        let text = String::from_utf8_lossy(&bytes);
        let text: String = text.split_inclusive('\n').map(repaired).collect();
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' {
                if chars.next_if_eq(&'[').is_some() {
                    while chars.next().is_some_and(|c| !c.is_ascii_alphabetic()) {}
                }
            } else if c == '\n' || c == '\t' || !c.is_control() {
                out.push(c);
            }
        }
        out.trim().to_owned()
    }
}

fn repaired(line: &str) -> Cow<'_, str> {
    if line.chars().filter(|c| !c.is_ascii()).count() < 4 {
        return line.into();
    }
    let (bytes, _, lost) = WINDOWS_1251.encode(line);
    match String::from_utf8(bytes.into_owned()) {
        Ok(text) if !lost => text.into(),
        _ => line.into(),
    }
}

fn without_own(text: &str) -> String {
    let own = crate::paths::data().to_string_lossy().to_lowercase();
    let kept: Vec<_> = text.lines().filter(|l| !l.to_lowercase().contains(&own)).collect();
    if kept.len() == text.lines().count() { text.to_owned() } else { kept.join("\n") }
}

pub fn run(script: &str, dir: &Path, seconds: u64, cancel: &AtomicBool) -> Result<Output> {
    ensure!(!script.trim().is_empty(), "Пустая команда");
    ensure!(script.len() < 24_000, "Слишком длинная команда. Сохрани её в файл .ps1");
    ensure!(dir.is_dir(), "Нет папки {}", dir.display());
    let limit = Duration::from_secs(seconds.clamp(1, 900));
    let mut cmd = platform::shell(script);
    cmd.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let before = folders(dir);
    let mut process = platform::Process::spawn(&mut cmd).context("Не удалось запустить команду")?;
    let output = Arc::new(Mutex::new(Capture::default()));
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        process.child.stdout.take().map(|p| Box::new(p) as _),
        process.child.stderr.take().map(|p| Box::new(p) as _),
    ];
    let complained = Arc::<AtomicBool>::default();
    let readers: Vec<_> = pipes
        .into_iter()
        .enumerate()
        .filter_map(|(i, pipe)| Some((i == 1, pipe?)))
        .map(|(errors, mut pipe)| {
            let (output, complained) = (output.clone(), complained.clone());
            thread::spawn(move || {
                let mut buf = [0; 8192];
                while let Ok(n) = pipe.read(&mut buf)
                    && n > 0
                {
                    complained.fetch_or(errors, Ordering::AcqRel);
                    if let Ok(mut out) = output.lock() {
                        out.push(&buf[..n]);
                    }
                }
            })
        })
        .collect();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = process.child.try_wait()? {
            break Some(status);
        }
        if cancel.load(Ordering::Acquire) || started.elapsed() > limit {
            process.kill_tree();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    if status.is_some() {
        // Открытые командой программы продолжают работать и могут держать вывод.
        process.release();
        let deadline = Instant::now() + Duration::from_millis(500);
        while readers.iter().any(|r| !r.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
    ensure!(!cancel.load(Ordering::Acquire), "Остановлено пользователем");
    let text = output.lock().map(|o| o.text()).unwrap_or_default();
    let text = if super::policy::pries(script, dir) { text } else { without_own(&text) };
    let text = crate::text::clip_middle(&text, SHOWN);
    let muted = |s: &std::process::ExitStatus| s.code() == Some(platform::MUTED);
    let (ok, head) = match status {
        Some(s) if s.success() => (true, "Готово, код 0".to_owned()),
        Some(s) if muted(&s) && !complained.load(Ordering::Acquire) => {
            (true, "Готово. Часть пропущена: туда нет доступа или такого нет".to_owned())
        }
        Some(s) if muted(&s) => (false, "Ошибка, код 1".to_owned()),
        Some(s) => (false, format!("Ошибка, код {}", s.code().unwrap_or(-1))),
        None => (false, format!("Прервано: не завершилась за {} с", limit.as_secs())),
    };
    let body = if text.is_empty() { "(вывода нет)" } else { &text };
    let note = match ok && opens(script) {
        true if script.to_lowercase().contains("http") => SITE,
        true => WINDOW,
        false => "",
    };
    let settled = ok && (text.is_empty() || !note.is_empty());
    // Windows печатает только папку, внутри которой создана новая, и модель путает их пути.
    let made: String = folders(dir)
        .iter()
        .filter(|name| !before.contains(*name))
        .take(5)
        .map(|name| format!("\n[Новая папка: {}]", dir.join(name).display()))
        .collect();
    Ok(Output { failed: !ok, settled, ..Output::text(format!("{head}\n{body}{made}{note}")) })
}

fn folders(dir: &Path) -> BTreeSet<OsString> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let folder = |entry: &std::fs::DirEntry| entry.file_type().is_ok_and(|kind| kind.is_dir());
    entries.filter(folder).map(|entry| entry.file_name()).collect()
}

const SITE: &str = "\n[Адрес передан браузеру, страница открывается. Если просили только открыть её, всё сделано: сразу ответь, ничего не проверяй.]";

const WINDOW: &str = "\n[Программа запущена. Если просили только открыть её, всё сделано: сразу ответь, ничего не проверяй. В её окне ещё ничего не сделано и не сохранено, там может быть вопрос. Если задача этого требует, продолжай через look.]";

fn opens(script: &str) -> bool {
    let script = script.to_lowercase();
    let hidden = script.contains("-wait") || script.contains("-nonewwindow");
    let mut words = script.split(|c: char| !(c.is_alphanumeric() || "-_.".contains(c)));
    !hidden
        && words.any(|w| {
            matches!(
                w.trim_end_matches(".exe"),
                "start-process" | "start" | "saps" | "invoke-item" | "ii" | "explorer" | "notepad"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_keeps_both_ends_and_strips_colours() {
        let mut c = Capture::default();
        c.push("\u{1b}[31mначало\u{1b}[0m\r\n".as_bytes());
        for _ in 0..200 {
            c.push(&[b'x'; 1024]);
        }
        c.push("конец".as_bytes());
        let text = c.text();
        assert!(text.starts_with("начало\n") && text.ends_with("конец"));
        assert!(text.contains("пропущено") && c.head.len() + c.tail.len() <= EDGE * 2);
    }

    #[test]
    fn russian_text_survives_a_wrong_encoding() {
        let mut c = Capture::default();
        for text in ["Готово, код 0", "И так далее: Щ, ё, №5"] {
            let broken = WINDOWS_1251.decode(text.as_bytes()).0.into_owned();
            c.push(format!("{broken}\r\n").as_bytes());
        }
        c.push("Обычный текст «в кавычках», café".as_bytes());
        assert_eq!(c.text(), "Готово, код 0\nИ так далее: Щ, ё, №5\nОбычный текст «в кавычках», café");
    }

    #[test]
    fn own_files_are_not_shown_in_a_wide_search() {
        let own = crate::paths::data().join("chats").join("1.json");
        let text = format!("C:\\a.txt\n{}:1: корзина\nC:\\b.txt", own.display());
        assert_eq!(without_own(&text), "C:\\a.txt\nC:\\b.txt");
        assert_eq!(without_own("a\n\nb"), "a\n\nb");
    }

    #[test]
    fn a_new_folder_is_named_by_its_whole_path() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(dir.join("старая")).unwrap();
        let made = run("mkdir новая", &dir, 30, &AtomicBool::new(false)).unwrap();
        let line = format!("[Новая папка: {}]", dir.join("новая").display());
        assert!(made.text.contains(&line) && !made.text.contains("старая"), "{}", made.text);
    }

    #[test]
    fn an_opened_site_needs_no_checking() {
        for text in [SITE, WINDOW] {
            assert!(text.contains("всё сделано") && !text.contains("проверь"), "{text}");
        }
        assert!(WINDOW.contains("ничего не сделано и не сохранено") && !SITE.contains("look"));
    }

    #[test]
    fn a_started_program_is_not_a_finished_task() {
        for yes in ["Start-Process notepad 'a.txt'", "notepad.exe a.txt", "mkdir a; ii a"] {
            assert!(opens(yes), "{yes}");
        }
        for no in ["Get-Process", "Start-Process setup -Wait", "Restart-Service a", "Write-Output 'start-up'"] {
            assert!(!opens(no), "{no}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn commands_report_status_timeout_and_cancel() {
        let dir = std::env::temp_dir();
        let go = AtomicBool::new(false);
        let ok = run("echo привет; echo ошибка >&2", &dir, 10, &go).unwrap();
        assert!(!ok.failed && ok.text.contains("привет") && ok.text.contains("ошибка"));
        let bad = run("exit 3", &dir, 10, &go).unwrap();
        assert!(bad.failed && bad.text.contains("код 3"));
        let started = Instant::now();
        let slow = run("sleep 30", &dir, 1, &go).unwrap();
        assert!(slow.failed && slow.text.contains("Прервано"));
        assert!(started.elapsed().as_secs() < 5);
        go.store(true, Ordering::Release);
        assert!(run("sleep 30", &dir, 10, &go).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn powershell_returns_russian_text_and_exit_codes() {
        let dir = std::env::temp_dir();
        let go = AtomicBool::new(false);
        let ok = run("Write-Output \"привет\"", &dir, 60, &go).unwrap();
        assert!(!ok.failed && ok.text.contains("привет"), "{}", ok.text);
        let bad = run("cmd /c exit 3", &dir, 60, &go).unwrap();
        assert!(bad.failed && bad.text.contains("код 3"), "{}", bad.text);
        let quiet = run("Get-Item C:\\нет, C:\\Windows -ErrorAction SilentlyContinue | ForEach-Object Name", &dir, 60, &go).unwrap();
        assert!(!quiet.failed && quiet.text.contains("Windows"), "{}", quiet.text);
        let loud = run("Get-Item C:\\нет", &dir, 60, &go).unwrap();
        assert!(loud.failed && loud.text.starts_with("Ошибка, код 1"), "{}", loud.text);
        let work = dir.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&work).unwrap();
        std::fs::write(work.join("a.txt"), "СИСЮЛИ").unwrap();
        let script = "Get-Content a.txt; Set-Content b.txt 'да'; Add-Content b.txt 'нет'; Get-Content b.txt; 'ёж' > c.txt; Get-Content c.txt; Select-String -Path a.txt -Pattern 'СЮЛ' -Quiet; Get-Content env:OS";
        let files = run(script, &work, 60, &go).unwrap();
        std::fs::remove_dir_all(&work).unwrap();
        assert!(!files.failed, "{}", files.text);
        assert!(files.text.contains("СИСЮЛИ\nда\nнет\nёж\nTrue\nWindows_NT"), "{}", files.text);
        assert!(run("Get-Item Z:\\нет-такого", &dir, 60, &go).unwrap().failed);
    }
}
