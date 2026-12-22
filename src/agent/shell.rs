//! Команды PowerShell с ограничением времени и объёма вывода.
use super::Output;
use crate::platform;
use anyhow::{Context, Result, ensure};
use std::{
    collections::VecDeque,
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

const EDGE: usize = 64 * 1024;
const SHOWN: usize = 8_000;

/// Начало и конец вывода. Середина бесконечного вывода не копится в памяти.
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
        // Цвета и движения курсора модели не нужны.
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

pub fn run(script: &str, dir: &Path, seconds: u64, cancel: &AtomicBool) -> Result<Output> {
    ensure!(!script.trim().is_empty(), "Пустая команда");
    ensure!(script.len() < 24_000, "Слишком длинная команда. Сохрани её в файл .ps1");
    ensure!(dir.is_dir(), "Нет папки {}", dir.display());
    let limit = Duration::from_secs(seconds.clamp(1, 900));
    let mut cmd = platform::shell(script);
    cmd.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut process = platform::Process::spawn(&mut cmd).context("Не удалось запустить команду")?;
    let output = Arc::new(Mutex::new(Capture::default()));
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        process.child.stdout.take().map(|p| Box::new(p) as _),
        process.child.stderr.take().map(|p| Box::new(p) as _),
    ];
    let readers: Vec<_> = pipes
        .into_iter()
        .flatten()
        .map(|mut pipe| {
            let output = output.clone();
            thread::spawn(move || {
                let mut buf = [0; 8192];
                while let Ok(n) = pipe.read(&mut buf)
                    && n > 0
                {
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
    let text = crate::text::clip_middle(&text, SHOWN);
    let (ok, head) = match status {
        Some(s) if s.success() => (true, "Готово, код 0".to_owned()),
        Some(s) => (false, format!("Ошибка, код {}", s.code().unwrap_or(-1))),
        None => (false, format!("Прервано: не завершилась за {} с", limit.as_secs())),
    };
    let body = if text.is_empty() { "(вывода нет)" } else { &text };
    let note = if ok && opens(script) { WINDOW } else { "" };
    Ok(Output { failed: !ok, ..Output::text(format!("{head}\n{body}{note}")) })
}

/// Иначе маленькая модель запускает программу и сразу говорит, что всё готово.
const WINDOW: &str = "\n[Программа запущена, но что в её окне, отсюда не видно: там может быть вопрос или ошибка. Внутри окна ещё ничего не сделано и не сохранено. Если задача этого требует, доделай её и проверь результат.]";

/// Команда открывает программу или файл в отдельном окне.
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
        // Файлы без пометки о кодировке, как их пишет сам Блокнот.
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
