use super::{Aside, Output, judge::Opens};
use crate::{cage, platform};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeSet, VecDeque},
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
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
    let own = [crate::paths::data(), crate::paths::browser()].map(|path| path.to_string_lossy().to_lowercase());
    let kept: Vec<_> = text.lines().filter(|l| !own.iter().any(|own| l.to_lowercase().contains(own))).collect();
    if kept.len() == text.lines().count() { text.to_owned() } else { kept.join("\n") }
}

/// Как выполнить команду.
#[derive(Clone, Debug, Default)]
pub struct How {
    /// Урезать права и разрешить запись только в эти папки.
    pub cage: Option<Vec<PathBuf>>,
    pub opens: Opens,
    /// Пользователь сам попросил посмотреть папку приложения.
    pub own: bool,
}

/// Команда с обычными правами или в клетке.
enum Running {
    Plain(platform::Process),
    Caged(cage::Process),
}

impl Running {
    fn plain(cmd: &mut Command) -> Result<(Self, Vec<Box<dyn Read + Send>>)> {
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut process = platform::Process::spawn(cmd).context("Не удалось запустить команду")?;
        let out = process.child.stdout.take().map(|pipe| Box::new(pipe) as _);
        let errors = process.child.stderr.take().map(|pipe| Box::new(pipe) as _);
        Ok((Self::Plain(process), out.into_iter().chain(errors).collect()))
    }

    fn ended(&mut self) -> Result<Option<i32>> {
        match self {
            Self::Plain(process) => Ok(process.child.try_wait()?.map(|status| status.code().unwrap_or(-1))),
            Self::Caged(process) => process.ended(),
        }
    }

    fn kill(&mut self) {
        match self {
            Self::Plain(process) => process.kill_tree(),
            Self::Caged(process) => process.kill(),
        }
    }
}

/// Команда и так выполняется в PowerShell. Если завернуть её ещё раз, `powershell -Command "…"`, внешний
/// подставит вместо `$_` пустоту. Возвращает то, что внутри, если кроме обёртки ничего нет.
pub fn bare(command: &str) -> Option<String> {
    let (program, mut rest) = command.trim().split_once(char::is_whitespace)?;
    if !["powershell", "powershell.exe"].contains(&program.to_lowercase().as_str()) {
        return None;
    }
    loop {
        let (flag, tail) = rest.trim_start().split_once(char::is_whitespace)?;
        rest = tail.trim();
        match flag.to_lowercase().as_str() {
            "-noprofile" | "-nop" | "-nologo" | "-noninteractive" => (),
            "-command" | "-c" => break,
            _ => return None,
        }
    }
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inside = rest[1..].strip_suffix(quote)?;
    let mut script = String::new();
    let mut chars = inside.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        match (c, next) {
            ('`', Some('"' | '$' | '`')) | ('\\', Some('"')) if quote == '"' => script.extend(chars.next()),
            _ if c == quote => {
                // Кавычка внутри бывает только удвоенной. Одиночная — это конец строки, дальше что-то ещё.
                chars.next_if_eq(&quote)?;
                script.push(quote);
            }
            _ => script.push(c),
        }
    }
    (!script.trim().is_empty()).then_some(script)
}

pub fn fits(script: &str, dir: &Path) -> Result<()> {
    ensure!(!script.trim().is_empty(), "Пустая команда");
    ensure!(script.len() < 24_000, "Слишком длинная команда. Сохрани её в файл .ps1");
    ensure!(dir.is_dir(), "Нет папки {}", dir.display());
    Ok(())
}

pub fn run(script: &str, dir: &Path, seconds: u64, cancel: &AtomicBool, how: &How) -> Result<Output> {
    fits(script, dir)?;
    let limit = Duration::from_secs(seconds.clamp(1, 900));
    let mut cmd = platform::shell(script);
    cmd.current_dir(dir);
    let before = folders(dir);
    // Клетка открыта, пока команда работает, поэтому объявлена раньше.
    let cage = how.cage.as_deref().map(cage::enter).transpose();
    let started = match &cage {
        Ok(None) => Running::plain(&mut cmd),
        Ok(Some(cage)) => cage.start(&cmd).map(|(process, pipes)| {
            (Running::Caged(process), pipes.map(|pipe| Box::new(pipe) as Box<dyn Read + Send>).into_iter().collect())
        }),
        Err(e) => Err(anyhow::anyhow!("{e:#}")),
    };
    let (mut process, pipes) = match started {
        Ok(started) => started,
        Err(e) if how.cage.is_some() => {
            let why = format!("{e:#}");
            let text = format!("Не выполнялась: {why}");
            return Ok(Output { failed: true, aside: Some(Aside::Barred(why)), ..Output::text(text) });
        }
        Err(e) => return Err(e),
    };
    let output = Arc::new(Mutex::new(Capture::default()));
    let complained = Arc::<AtomicBool>::default();
    let readers: Vec<_> = pipes
        .into_iter()
        .enumerate()
        .map(|(i, mut pipe)| {
            let errors = i == 1;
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
        if let Some(code) = process.ended()? {
            break Some(code);
        }
        if cancel.load(Ordering::Acquire) || started.elapsed() > limit {
            process.kill();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    if status.is_some() {
        // Открытые командой программы продолжают работать и могут держать вывод. Из клетки не остаётся ничего.
        if let Running::Plain(process) = &mut process {
            process.release();
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while readers.iter().any(|r| !r.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
    ensure!(!cancel.load(Ordering::Acquire), "Остановлено пользователем");
    let text = output.lock().map(|o| o.text()).unwrap_or_default();
    let text = if how.own { text } else { without_own(&text) };
    let text = crate::text::clip_middle(&text, SHOWN);
    let (ok, head) = match status {
        Some(0) => (true, "Готово, код 0".to_owned()),
        Some(platform::MUTED) if !complained.load(Ordering::Acquire) => {
            (true, "Готово. Часть пропущена: туда нет доступа или такого нет".to_owned())
        }
        Some(platform::MUTED) => (false, "Ошибка, код 1".to_owned()),
        Some(code) => (false, format!("Ошибка, код {code}")),
        None => (false, format!("Прервано: не завершилась за {} с", limit.as_secs())),
    };
    let body = if text.is_empty() { "(вывода нет)" } else { &text };
    let note = match how.opens {
        Opens::Site if ok => SITE,
        Opens::Window if ok => WINDOW,
        _ => "",
    };
    let settled = ok && (text.is_empty() || !note.is_empty());
    // Windows печатает только папку, внутри которой создана новая, и модель путает их пути.
    let made: String = folders(dir)
        .iter()
        .filter(|name| !before.contains(*name))
        .take(5)
        .map(|name| format!("\n[Новая папка: {}]", dir.join(name).display()))
        .collect();
    let refused = how.cage.as_ref().and_then(|_| cage::refusal(&text));
    let (limits, aside) = match refused {
        _ if how.cage.is_none() => (String::new(), None),
        Some(line) if ok => (format!("\n[Команда шла с урезанными правами, и часть ей не дали: {line}]"), None),
        Some(line) => (String::new(), Some(Aside::Barred(line))),
        None if ok => (String::new(), None),
        None => (TIGHT.into(), Some(Aside::Unclear)),
    };
    Ok(Output { failed: !ok, settled, aside, ..Output::text(format!("{head}\n{body}{made}{note}{limits}")) })
}

fn folders(dir: &Path) -> BTreeSet<OsString> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let folder = |entry: &std::fs::DirEntry| entry.file_type().is_ok_and(|kind| kind.is_dir());
    entries.filter(folder).map(|entry| entry.file_name()).collect()
}

const TIGHT: &str = "\n[Команда шла с урезанными правами: менять можно только рабочую и временную папку. Если помешало это, повтори её без изменений, и пользователя спросят про обычные права.]";

const SITE: &str = "\n[Адрес передан браузеру, страница открывается. Если просили только открыть её, всё сделано: сразу ответь, ничего не проверяй.]";

const WINDOW: &str = "\n[Программа запущена. Если просили только открыть её, всё сделано: сразу ответь, ничего не проверяй. В её окне ещё ничего не сделано и не сохранено, там может быть вопрос. Если задача этого требует, продолжай через look.]";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_wrapped_in_powershell_is_unwrapped() {
        for (whole, inside) in [
            (r#"powershell -Command "gc a.csv | % { $_.Length }""#, "gc a.csv | % { $_.Length }"),
            (r#"powershell.exe -NoProfile -c "echo \"раз\" `"два`" ""три"" `$x""#, r#"echo "раз" "два" "три" $x"#),
            ("powershell -Command 'echo ''раз'' \"$x\"'", "echo 'раз' \"$x\""),
        ] {
            assert_eq!(bare(whole).as_deref(), Some(inside), "{whole}");
        }
        for other in [
            "Get-Date", "powershell", "powershell -File a.ps1", r#"powershell -Command "a" ; del "b""#,
            r#"powershell -ExecutionPolicy Bypass -Command "& .\a.ps1""#, "powershell -Command Get-Date | Out-File a.txt",
            r#"powershell -Command """#, r#"cmd /c "dir""#,
        ] {
            assert_eq!(bare(other), None, "{other}");
        }
    }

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
        let made = run("mkdir новая", &dir, 30, &AtomicBool::new(false), &How::default()).unwrap();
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
    #[cfg(unix)]
    fn commands_report_status_timeout_and_cancel() {
        let dir = std::env::temp_dir();
        let go = AtomicBool::new(false);
        let ok = run("echo привет; echo ошибка >&2", &dir, 10, &go, &How::default()).unwrap();
        assert!(!ok.failed && ok.text.contains("привет") && ok.text.contains("ошибка"));
        let bad = run("exit 3", &dir, 10, &go, &How::default()).unwrap();
        assert!(bad.failed && bad.text.contains("код 3"));
        let started = Instant::now();
        let slow = run("sleep 30", &dir, 1, &go, &How::default()).unwrap();
        assert!(slow.failed && slow.text.contains("Прервано"));
        assert!(started.elapsed().as_secs() < 5);
        go.store(true, Ordering::Release);
        assert!(run("sleep 30", &dir, 10, &go, &How::default()).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn powershell_returns_russian_text_and_exit_codes() {
        let dir = std::env::temp_dir();
        let go = AtomicBool::new(false);
        let ok = run("Write-Output \"привет\"", &dir, 60, &go, &How::default()).unwrap();
        assert!(!ok.failed && ok.text.contains("привет"), "{}", ok.text);
        let bad = run("cmd /c exit 3", &dir, 60, &go, &How::default()).unwrap();
        assert!(bad.failed && bad.text.contains("код 3"), "{}", bad.text);
        let quiet = run("Get-Item C:\\нет, C:\\Windows -ErrorAction SilentlyContinue | ForEach-Object Name", &dir, 60, &go, &How::default()).unwrap();
        assert!(!quiet.failed && quiet.text.contains("Windows"), "{}", quiet.text);
        let loud = run("Get-Item C:\\нет", &dir, 60, &go, &How::default()).unwrap();
        assert!(loud.failed && loud.text.starts_with("Ошибка, код 1"), "{}", loud.text);
        let short = run("'a', 'b' | Measure-Object -Line; [pscustomobject]@{Дерево='ёлка'}", &dir, 60, &go, &How::default());
        let short = short.unwrap();
        assert!(!short.failed && short.text.contains("Lines") && short.text.contains("ёлка"), "{}", short.text);
        let both = run("[pscustomobject]@{Дерево='ёлка'}; cmd /c exit 3", &dir, 60, &go, &How::default()).unwrap();
        assert!(both.text.contains("код 3") && both.text.contains("ёлка"), "{}", both.text);
        let work = dir.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&work).unwrap();
        std::fs::write(work.join("a.txt"), "СИСЮЛИ").unwrap();
        let script = "Get-Content a.txt; Set-Content b.txt 'да'; Add-Content b.txt 'нет'; Get-Content b.txt; 'ёж' > c.txt; Get-Content c.txt; Select-String -Path a.txt -Pattern 'СЮЛ' -Quiet; Get-Content env:OS";
        let files = run(script, &work, 60, &go, &How::default()).unwrap();
        std::fs::remove_dir_all(&work).unwrap();
        assert!(!files.failed, "{}", files.text);
        assert!(files.text.contains("СИСЮЛИ\nда\nнет\nёж\nTrue\nWindows_NT"), "{}", files.text);
        assert!(run("Get-Item Z:\\нет-такого", &dir, 60, &go, &How::default()).unwrap().failed);
    }
}
