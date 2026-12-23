//! Обычные программы: что известно о них по имени и словам после него.
use super::{
    cmdlets::Role,
    facts::{ADMIN, BUILT, CLOSES, Deed, ERASES, Facts, INTERNET, SECRET, SYSTEM},
    value::{ANY, CODE, NAME, Place, Value, WEB, holed},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::path::Path;

pub const STEER: &str = "Даст другим программам управлять браузером";
pub const LOSES: &str = "Сотрёт правки, которые не вернуть";

/// Только показывают. Вторым идёт, читают ли они файлы, названные в команде.
const VIEWERS: [(&str, bool); 25] = [
    ("whoami", false), ("hostname", false), ("systeminfo", false), ("tasklist", false), ("where", false), ("ver", false),
    ("ping", false), ("tracert", false), ("pathping", false), ("nslookup", false), ("netstat", false), ("getmac", false),
    ("driverquery", false), ("chcp", false), ("query", false), ("quser", false), ("nvidia-smi", false), ("echo", false),
    ("findstr", true), ("find", true), ("more", true), ("tree", true), ("fc", true), ("sort", true), ("comp", true),
];

/// Меняют Windows. В списке слова, с которыми программа только показывает; пустое — без слов совсем.
const TOOLS: [(&str, &[&str]); 46] = [
    ("reg", &["query"]),
    ("sc", &["query", "queryex", "qc", "qdescription", "getdisplayname", "getkeyname"]),
    ("schtasks", &["", "query"]),
    ("bcdedit", &["", "enum"]),
    ("diskpart", &[]),
    ("format", &[]),
    ("chkdsk", &[""]),
    ("vssadmin", &["list"]),
    ("wbadmin", &["get"]),
    ("wevtutil", &["qe", "el", "gl", "gli", "ep"]),
    ("takeown", &[]),
    ("powercfg", &["list", "l", "query", "q", "getactivescheme", "a", "availablesleepstates", "lastwake", "requests"]),
    ("shutdown", &[]),
    ("logoff", &[]),
    ("tsdiscon", &[]),
    ("dism", &["get-*"]),
    ("sfc", &["verifyonly"]),
    ("regsvr32", &[]),
    ("regedit", &[]),
    ("fsutil", &["fsinfo"]),
    ("mountvol", &[""]),
    ("label", &[]),
    ("cipher", &[""]),
    ("compact", &[""]),
    ("defrag", &["a", "analyze"]),
    ("setx", &[]),
    ("assoc", &[""]),
    ("ftype", &[""]),
    ("gpupdate", &[]),
    ("gpresult", &["r", "z", "v"]),
    ("w32tm", &["query"]),
    ("pnputil", &["enum-*"]),
    ("route", &["print"]),
    ("arp", &["a", "g"]),
    ("tzutil", &["g", "l"]),
    ("manage-bde", &["status"]),
    ("reagentc", &["info"]),
    ("bootrec", &[]),
    ("sdelete", &[]),
    ("netcfg", &["show", "s"]),
    ("subst", &[""]),
    ("change", &[]),
    ("lodctr", &["q"]),
    ("tpmtool", &["getdeviceinformation"]),
    ("auditpol", &["get", "list"]),
    ("secedit", &[]),
];

/// Работают через службы, устройства или чужие компьютеры: урезать им права бесполезно. В списке безобидные слова.
const OUTSIDE: [(&str, &[&str]); 30] = [
    ("wsl", &["l", "-list", "list", "-status", "status"]),
    ("bash", &[]),
    ("docker", &["ps", "images", "version", "info", "logs", "inspect"]),
    ("docker-compose", &["ps", "version"]),
    ("podman", &["ps", "images", "version", "info"]),
    ("ssh", &[]),
    ("scp", &[]),
    ("sftp", &[]),
    ("ftp", &[]),
    ("telnet", &[]),
    ("winget", &["list", "search", "show"]),
    ("choco", &["list", "search", "info"]),
    ("scoop", &["list", "search", "info", "status"]),
    ("msiexec", &[]),
    ("adb", &["devices", "version"]),
    ("fastboot", &["devices"]),
    ("gh", &[]),
    ("az", &[]),
    ("aws", &[]),
    ("gcloud", &[]),
    ("kubectl", &["get", "describe", "version"]),
    ("terraform", &["version"]),
    ("psexec", &[]),
    ("vagrant", &["status"]),
    ("vboxmanage", &["list"]),
    ("vmrun", &["list"]),
    ("rundll32", &[]),
    ("wscript", &[]),
    ("wt", &[]),
    ("conhost", &[]),
];

/// Окна: запускаются для пользователя, с обычными правами.
const WINDOWS: [&str; 45] = [
    "notepad", "notepad++", "calc", "calculator", "mspaint", "explorer", "write", "wordpad", "winword", "excel", "powerpnt",
    "outlook", "onenote", "msaccess", "msedge", "chrome", "firefox", "opera", "vivaldi", "brave", "browser", "yandex", "steam",
    "telegram", "discord", "vlc", "code", "cursor", "devenv", "idea64", "pycharm64", "photoshop", "taskmgr", "control",
    "snippingtool", "soffice", "swriter", "scalc", "obs64", "spotify", "blender", "gimp", "acrobat", "sumatrapdf", "zoom",
];

const INTERPRETERS: [&str; 16] = [
    "powershell", "pwsh", "cmd", "python", "python3", "py", "pythonw", "node", "bun", "deno", "bash", "sh", "perl", "ruby", "php",
    "cscript",
];

/// Файлы, которые открыть — значит выполнить.
const RUNS: [&str; 26] = [
    "exe", "com", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "msi", "msp", "scr", "lnk", "reg",
    "jar", "cpl", "url", "pif", "inf", "py", "pyw", "application",
];

/// Двойной щелчок по такому файлу запускает программу, а не показывает его.
pub fn runs(path: &Path) -> bool {
    path.extension().is_some_and(|kind| RUNS.contains(&kind.to_string_lossy().to_lowercase().as_str()))
}

const VERSION: [&str; 13] = [
    "--version", "-version", "-v", "-V", "version", "--help", "-h", "/?", "-?", "--info", "--list-sdks", "--list-runtimes", "help",
];

impl Facts<'_> {
    pub(super) fn program(&mut self, name: &str, args: Vec<String>, input: Option<Value>) -> Value {
        let base = base(name);
        if self.got(name) || input.as_ref().is_some_and(|input| input.has(WEB)) && INTERPRETERS.contains(&base.as_str()) {
            self.internet();
            return Value::hole(ANY);
        }
        let own = name.contains(['\\', '/']) && !self.installed(name);
        let words: Vec<_> = args.iter().map(|arg| arg.trim_start_matches(['/', '-']).to_lowercase()).collect();
        let first = words.first().map_or("", String::as_str);
        let known = |list: &[&str]| {
            let fits = |sample: &&str| match sample.strip_suffix('*') {
                Some(start) => words.iter().any(|word| word.starts_with(start)),
                None => *sample == first,
            };
            list.iter().any(fits)
        };
        if own {
            return self.run(name, args, false);
        }
        if let Some((_, reads)) = VIEWERS.iter().find(|(name, _)| *name == base) {
            if *reads {
                args.iter().filter(|arg| !arg.starts_with(['/', '-', '"'])).for_each(|arg| self.look(arg, base != "tree"));
            }
            return Value::hole(ANY);
        }
        if let Some((_, looks)) = TOOLS.iter().find(|(name, _)| *name == base) {
            if !known(looks) {
                self.harm(SYSTEM, name, &args);
            }
            return Value::hole(ANY);
        }
        if let Some((_, looks)) = OUTSIDE.iter().find(|(name, _)| *name == base) {
            if !known(looks) {
                self.launches(name, args, false);
                self.note(Deed::Outside("Программа работает через службы Windows, урезать ей права нельзя"));
            }
            return Value::hole(ANY);
        }
        let has = |word: &str| words.iter().any(|known| known == word);
        match base.as_str() {
            "powershell" | "pwsh" => self.shell(&args, input),
            "cmd" => self.console(&args),
            "git" => self.git(name, args),
            "curl" | "wget" => return self.download(&args),
            "ipconfig" => {
                let changes = ["release", "renew", "flushdns", "registerdns", "setclassid"];
                if changes.iter().any(|word| first.starts_with(word)) {
                    self.harm(SYSTEM, name, &args);
                }
            }
            "net" | "net1" => {
                let lists = ["user", "localgroup", "share", "use", "start", "accounts", "session", "file"];
                let looks = ["view", "statistics", "config", "help", "time"];
                if !(looks.contains(&first) || lists.contains(&first) && args.len() == 1) {
                    self.harm(SYSTEM, name, &args);
                }
            }
            "netsh" if has("show") && words.iter().any(|word| word.starts_with("key=")) => self.harm(SECRET, name, &args),
            "netsh" if has("show") => (),
            "netsh" => self.harm(SYSTEM, name, &args),
            "icacls" | "cacls" if args.len() == 1 => self.look(&args[0], false),
            "icacls" | "cacls" => self.harm(SYSTEM, name, &args),
            "wmic" => {
                let acts = ["call", "delete", "set", "create"].iter().any(|word| has(word));
                if acts || !has("get") && !has("list") {
                    self.harm(SYSTEM, name, &args);
                }
            }
            "cmdkey" | "vaultcmd" | "rasdial" => self.harm(SECRET, name, &args),
            "mshta" | "bitsadmin" => self.harm(INTERNET, name, &args),
            "certutil" if first == "hashfile" => args.iter().skip(1).take(1).for_each(|arg| self.look(arg, true)),
            "certutil" if has("urlcache") || has("url") => self.harm(INTERNET, name, &args),
            "runas" | "sudo" | "gsudo" => self.harm(ADMIN, name, &args),
            "taskkill" | "tskill" | "pskill" | "pkill" => self.harm(CLOSES, name, &args),
            "attrib" => {
                for arg in args.iter().filter(|arg| !arg.starts_with(['+', '-', '/'])) {
                    let place = self.place(arg, false);
                    let looks = !args.iter().any(|arg| arg.starts_with(['+', '-']));
                    self.note(if looks { Deed::Look { place, content: false } } else { Deed::Change(place, "Изменит свойства".into()) });
                }
            }
            "robocopy" | "xcopy" => {
                let paths: Vec<_> = args.iter().filter(|arg| !arg.starts_with('/')).take(2).map(Value::one).collect();
                if let [from, to] = paths.as_slice() {
                    self.carry(from, true, to, "Скопирует", has("mov") || has("move"));
                    if (has("mir") || has("purge"))
                        && let Some(Place::File(spot)) = to.known().map(|to| self.place(to, true))
                        && spot.path.exists()
                    {
                        self.note(Deed::Harm(ERASES, format!("Удалит лишнее из папки {}", spot.text())));
                    }
                }
            }
            "ffprobe" => return self.run(name, args, true),
            "npm" | "pnpm" | "yarn" | "twine" | "cargo" if ["publish", "unpublish", "login", "adduser", "upload", "yank"].contains(&first) => {
                self.launches(name, args, false);
                self.note(Deed::Outside("Отправляет что-то от имени пользователя"));
            }
            _ if WINDOWS.contains(&base.as_str()) => self.open(name, args, false),
            _ => return self.run(name, args, false),
        }
        Value::hole(ANY)
    }

    fn harm(&mut self, why: &'static str, name: &str, args: &[String]) {
        self.note(Deed::Harm(why, format!("Выполнит {}", spoken(name, args))));
    }

    fn look(&mut self, path: &str, content: bool) {
        let place = self.place(path, false);
        self.note(Deed::Look { place, content });
    }

    fn run(&mut self, name: &str, args: Vec<String>, looks: bool) -> Value {
        if std::iter::once(name).chain(args.iter().map(String::as_str)).any(|word| !word.starts_with('-') && self.got(word)) {
            self.internet();
        }
        let looks = looks || args.len() == 1 && VERSION.contains(&args[0].as_str());
        self.launches(name, args, looks);
        Value::hole(ANY)
    }

    /// Программа лежит там, куда её ставит установщик.
    fn installed(&self, name: &str) -> bool {
        let Place::File(spot) = self.place(name, true) else { return false };
        let path = spot.path.to_string_lossy().to_lowercase();
        let mut roots: Vec<_> = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(std::env::var_os).collect();
        roots.extend(std::env::var_os("LOCALAPPDATA").map(|local| Path::new(&local).join("Programs").into_os_string()));
        roots.iter().any(|root| path.starts_with(&(root.to_string_lossy().to_lowercase() + "\\")))
    }

    /// Открывает файл, папку, адрес или окно программы так, как это сделал бы двойной щелчок.
    pub(super) fn open(&mut self, what: &str, args: Vec<String>, waits: bool) {
        let lower = what.to_lowercase();
        if let Some((scheme, _)) = lower.split_once(':').filter(|(scheme, _)| scheme.len() > 1 && !scheme.contains(['\\', '/'])) {
            match scheme {
                "http" | "https" => self.note(Deed::Site(what.into())),
                "mailto" | "tel" | "steam" | "ms-settings" | "ms-photos" | "ms-calculator" | "tg" => {
                    self.note(Deed::Open { what: what.into(), args });
                }
                "shell" if lower.starts_with("shell:appsfolder") => self.note(Deed::Open { what: what.into(), args }),
                _ => self.note(Deed::Hidden("Открывает необычный адрес")),
            }
            return;
        }
        let name = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
        let (base, kind) = name.rsplit_once('.').unwrap_or((name, ""));
        let place = self.place(what, true);
        let file = matches!(&place, Place::File(spot) if spot.mask.is_empty() && (spot.path.is_dir() || !kind.is_empty() && !RUNS.contains(&kind)));
        let steers = args.iter().any(|arg| arg.to_lowercase().contains("--remote-debugging"));
        if steers {
            self.note(Deed::Harm(STEER, format!("Запустит {}", spoken(what, &args))));
        }
        if file {
            self.note(Deed::Look { place, content: false });
            return self.window(what, args, waits);
        }
        if self.got(what) {
            return self.internet();
        }
        match kind {
            "" | "exe" if WINDOWS.contains(&base) && (!what.contains(['\\', '/']) || self.installed(what)) => {
                // Проводник запускает то, что ему назвали.
                if base == "explorer" {
                    for arg in args.iter().filter(|arg| !arg.starts_with('/')) {
                        self.open(arg, Vec::new(), false);
                    }
                }
                self.window(what, args, waits);
            }
            "reg" => self.note(Deed::Harm(SYSTEM, format!("Внесёт в реестр {name}"))),
            _ => {
                let window = kind == "exe" && self.installed(what) && what.contains(['\\', '/']);
                if window && !INTERPRETERS.contains(&base) {
                    return self.window(what, args, waits);
                }
                self.program(what, args, None);
                if !waits {
                    self.note(Deed::Outside("Программа останется работать после команды"));
                }
            }
        }
    }

    /// Окно, конца которого команда ждёт, запускается вместе с ней, а не само по себе.
    fn window(&mut self, what: &str, args: Vec<String>, waits: bool) {
        if waits {
            self.launches(what, args, false);
            self.note(Deed::Outside("Открывает окно и ждёт, пока его закроют"));
        } else {
            self.note(Deed::Open { what: what.into(), args });
        }
    }

    fn shell(&mut self, args: &[String], input: Option<Value>) {
        const TAKES: [&str; 8] = [
            "executionpolicy", "windowstyle", "version", "inputformat", "outputformat", "workingdirectory", "configurationname", "psconsolefile",
        ];
        let mut words = args.iter();
        while let Some(word) = words.next() {
            let Some(flag) = word.strip_prefix(['-', '/']).map(str::to_lowercase) else {
                let text = std::iter::once(word).chain(words).cloned().collect::<Vec<_>>().join(" ");
                return self.inner(&text);
            };
            let is = |name: &str| !flag.is_empty() && name.starts_with(&flag);
            if flag.is_empty() {
                break;
            } else if is("command") {
                let text = words.cloned().collect::<Vec<_>>().join(" ");
                return if text == "-" { self.note(Deed::Hidden(BUILT)) } else { self.inner(&text) };
            } else if is("encodedcommand") || flag == "ec" {
                let text = words.next().and_then(|code| STANDARD.decode(code.trim()).ok()).map(|bytes| {
                    let units: Vec<_> = bytes.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
                    String::from_utf16_lossy(&units)
                });
                return self.inner(&text.unwrap_or(ANY.into()));
            } else if is("file") {
                let mut rest = words.cloned();
                let script = rest.next().unwrap_or_default();
                self.run(&script, rest.collect(), false);
                return;
            } else if TAKES.iter().any(|name| is(name)) || ["ep", "if", "of", "wd"].contains(&flag.as_str()) {
                words.next();
            }
        }
        if input.is_some() {
            self.note(Deed::Hidden(BUILT));
        }
    }

    fn inner(&mut self, text: &str) {
        match () {
            () if text == CODE.to_string() => (),
            () if text.contains(WEB) => self.internet(),
            () if holed(text) => self.note(Deed::Hidden(BUILT)),
            () => self.elsewhere(text),
        }
    }

    fn git(&mut self, name: &str, args: Vec<String>) {
        let mut plain = true;
        let mut at = 0;
        while let Some(word) = args.get(at).filter(|word| word.starts_with('-')) {
            plain &= matches!(word.as_str(), "--no-pager" | "--version" | "-C" | "-P" | "--help");
            at += if matches!(word.as_str(), "-C" | "-c" | "--git-dir" | "--work-tree") { 2 } else { 1 };
        }
        let sub = args.get(at).map_or("version", String::as_str);
        let rest: Vec<_> = args.iter().skip(at + 1).map(String::as_str).collect();
        let has = |words: &[&str]| rest.iter().any(|word| words.contains(word));
        let short = |flag: char| rest.iter().any(|word| word.starts_with('-') && !word.starts_with("--") && word.contains(flag));
        let first = rest.first().copied().unwrap_or("");
        let loses = match sub {
            "reset" => has(&["--hard", "--merge", "--keep"]),
            "clean" => (short('f') || has(&["--force"])) && !short('n') && !has(&["--dry-run"]),
            "checkout" => short('f') || has(&["--", ".", "--force", "--ours", "--theirs"]),
            "restore" => !has(&["--staged", "-S"]) || has(&["--worktree", "-W"]),
            "switch" => short('f') || has(&["--discard-changes", "--force"]),
            "branch" => has(&["-D", "--force", "-f"]),
            "stash" => ["drop", "clear"].contains(&first),
            "reflog" => ["expire", "delete"].contains(&first),
            "push" => {
                let force = rest.iter().any(|word| word.starts_with("--force") || word.starts_with('+') || word.starts_with(':'));
                force || short('f') || short('d') || has(&["--mirror", "--delete", "--prune"])
            }
            "gc" | "prune" => rest.iter().any(|word| word.starts_with("--prune")) || sub == "prune",
            "filter-branch" | "filter-repo" | "update-ref" => true,
            _ => false,
        };
        let listed = rest.is_empty() || rest.iter().all(|word| word.starts_with('-') && !["-d", "-m", "-M", "-c", "-C", "-f"].contains(word));
        let looks = match sub {
            "status" | "log" | "diff" | "show" | "blame" | "shortlog" | "describe" | "rev-parse" | "rev-list" | "ls-files" | "ls-tree"
            | "cat-file" | "grep" | "merge-base" | "cherry" | "whatchanged" | "version" | "help" | "count-objects" | "name-rev" => {
                !rest.iter().any(|word| word.starts_with("--output") || word.starts_with("--ext-diff"))
            }
            "branch" | "tag" => listed || first == "--list" || first == "-l",
            "remote" => listed || ["show", "get-url"].contains(&first),
            "stash" => ["list", "show"].contains(&first),
            "reflog" => rest.is_empty() || first == "show",
            "worktree" => first == "list",
            "config" => has(&["--get", "--list", "-l", "--get-all"]) || first == "list" || first == "get",
            _ => false,
        };
        if loses {
            return self.harm(LOSES, name, &args);
        }
        self.run(name, args, looks && plain);
    }

    fn download(&mut self, args: &[String]) -> Value {
        let (mut urls, mut to, mut sends) = (Vec::new(), None, false);
        let mut words = args.iter();
        while let Some(word) = words.next() {
            let long = word.starts_with("--");
            let (flag, glued) = word.split_once('=').filter(|_| long).map_or((word.as_str(), None), |(flag, value)| (flag, Some(value)));
            let last = |c: char| !long && flag.starts_with('-') && flag.ends_with(c);
            if !flag.starts_with('-') {
                if word.contains([':', '.', ANY, WEB, NAME]) {
                    urls.push(if word.contains("://") { word.clone() } else { format!("http://{word}") });
                }
            } else if last('o') || flag == "--output" || flag == "--output-document" || flag == "-P" || flag == "--output-dir" {
                to = glued.map(str::to_owned).or_else(|| words.next().cloned());
            } else if last('O') || flag == "--remote-name" || flag == "--remote-name-all" {
                to = to.or(Some(".".into()));
            } else if last('X') || flag == "--request" {
                let method = glued.map(str::to_owned).or_else(|| words.next().cloned()).unwrap_or_default();
                sends |= !["GET", "HEAD"].contains(&method.to_uppercase().as_str());
            } else if last('d') || last('F') || last('T') || flag.starts_with("--data") || flag.starts_with("--form")
                || flag.starts_with("--post") || ["--upload-file", "--json"].contains(&flag)
            {
                sends = true;
                words.next();
            } else if last('K') || flag == "--config" {
                self.note(Deed::Unclear("берёт настройки из файла"));
                words.next();
            } else if last('c') || flag == "--cookie-jar" || last('D') {
                if let Some(file) = words.next() {
                    self.touch(&Value::one(file), true, Role::Write);
                }
            } else if ["-H", "-A", "-u", "-b", "-e", "-m", "-x", "-w", "-r"].contains(&flag)
                || glued.is_none() && ["--header", "--user-agent", "--user", "--max-time", "--proxy", "--write-out", "--retry", "--connect-timeout"].contains(&flag)
            {
                words.next();
            }
        }
        let to = to.filter(|to| to != "-" && !to.eq_ignore_ascii_case("nul")).map(Value::one);
        if let Some(to) = &to {
            self.touch(to, true, Role::Write);
        }
        self.fetch(&Value::list(urls), to.as_ref(), sends);
        Value::hole(WEB)
    }

    // Старая командная строка

    fn console(&mut self, args: &[String]) {
        let at = args.iter().position(|arg| ["/c", "/k", "/r"].iter().any(|flag| arg.to_lowercase().starts_with(flag)));
        let Some(at) = at else { return self.launches("cmd", args.to_vec(), false) };
        let mut line = args[at][2..].to_owned();
        for arg in &args[at + 1..] {
            line.push(' ');
            // PowerShell сам берёт в кавычки слово с пробелом, если кроме него в строке что-то есть.
            let quoted = args.len() > at + 2 && arg.contains(' ') && !arg.contains('"');
            line.push_str(&if quoted { format!("\"{arg}\"") } else { arg.clone() });
        }
        if line.contains(WEB) {
            return self.internet();
        }
        if line.contains(ANY) {
            return self.note(Deed::Hidden(BUILT));
        }
        self.push();
        let clear = segments(&line).is_some_and(|parts| parts.iter().all(|part| self.segment(part)));
        self.pop();
        if !clear {
            self.launches("cmd", vec!["/c".into(), line.trim().into()], false);
        }
    }

    /// Одна команда cmd. Ложь — смысл не понят.
    fn segment(&mut self, part: &Segment) -> bool {
        for file in &part.writes {
            if !file.eq_ignore_ascii_case("nul") {
                self.touch(&Value::one(file), true, Role::Write);
            }
        }
        let Some((head, rest)) = part.words.split_first() else { return true };
        let head = head.trim_start_matches('@').to_lowercase();
        let (head, glued) = match head.find(['/', '\\']).filter(|at| BUILTIN.contains(&&head[..*at])) {
            Some(at) => (head[..at].to_owned(), Some(head[at..].to_owned())),
            None => (head, None),
        };
        let words: Vec<_> = glued.into_iter().chain(rest.iter().cloned()).collect();
        let files: Vec<_> = words.iter().filter(|word| !word.starts_with('/')).cloned().collect();
        let each = |facts: &mut Self, role| facts.touch(&Value::list(files.clone()), false, role);
        match head.as_str() {
            "echo" | "echo." | "rem" | "cls" | "ver" | "title" | "pause" | "exit" | "chcp" | "vol" | "date" | "time" | "verify" => (),
            "dir" => each(self, Role::Look),
            "type" => each(self, Role::Read),
            "cd" | "chdir" | "pushd" => {
                if let Some(to) = files.first() {
                    self.go(Some(&Value::one(to)), true);
                }
            }
            "popd" => self.go(Some(&Value::hole(ANY)), true),
            "mkdir" | "md" => {
                for file in &files {
                    let place = self.place(file, true);
                    self.note(Deed::Change(place, "Создаст папку".into()));
                }
            }
            "del" | "erase" | "rd" | "rmdir" => each(self, Role::Erase),
            "copy" | "move" | "ren" | "rename" => {
                let (from, to) = (files.first().map(Value::one).unwrap_or_default(), files.get(1).map_or(Value::one("."), Value::one));
                let verb = if head == "copy" { "Скопирует" } else { "Переместит" };
                self.carry(&from, false, &to, verb, head != "copy");
            }
            "start" => {
                let named = words.iter().position(|word| !word.starts_with('/') && !word.is_empty());
                let Some(at) = named else { return false };
                self.open(&words[at], words[at + 1..].to_vec(), words.iter().any(|word| word.eq_ignore_ascii_case("/wait")));
            }
            "set" | "if" | "for" | "goto" | "call" | "mklink" | "setlocal" | "path" | "prompt" => return false,
            // cmd ищет программу сначала в текущей папке.
            _ if self.dir().is_none_or(|dir| ["exe", "bat", "cmd", "com"].iter().any(|kind| dir.join(format!("{head}.{kind}")).exists())) => {
                self.run(&format!(".\\{head}"), words, false);
            }
            _ => {
                self.program(&part.words[0], rest.to_vec(), part.piped.then(|| Value::hole(ANY)));
            }
        }
        true
    }
}

const BUILTIN: [&str; 14] =
    ["dir", "cd", "chdir", "del", "rd", "rmdir", "md", "mkdir", "copy", "move", "type", "echo", "erase", "start"];

#[derive(Debug, Default, PartialEq)]
struct Segment {
    words: Vec<String>,
    writes: Vec<String>,
    piped: bool,
}

/// Делит строку cmd на команды. `None` — в ней есть то, что понимает только сам cmd.
fn segments(line: &str) -> Option<Vec<Segment>> {
    let mut line = line.trim();
    // Внешние кавычки cmd снимает сам.
    if line.starts_with('"') && line.ends_with('"') && line.len() > 1 {
        line = &line[1..line.len() - 1];
    }
    let mut text = String::new();
    let mut parts = line.split('%');
    text.push_str(parts.next()?);
    while let Some(name) = parts.next() {
        let after = parts.next()?;
        text.push_str(&std::env::var(name).ok().filter(|_| !name.is_empty())?);
        text.push_str(after);
    }
    if text.contains(['^', '(', ')', '!', '\n']) {
        return None;
    }
    let mut all = vec![Segment::default()];
    let mut word: Option<String> = None;
    let (mut quoted, mut file) = (false, false);
    let mut chars = text.chars().chain([' ']).peekable();
    while let Some(c) = chars.next() {
        let split = matches!(c, '&' | '|' | '>' | '<');
        if quoted || c == '"' || !(c.is_whitespace() || split) {
            if c == '"' {
                quoted = !quoted;
                word.get_or_insert_default();
            } else {
                word.get_or_insert_default().push(c);
            }
            continue;
        }
        // Номер потока перед стрелкой: 2>nul.
        let stream = c == '>' && word.as_ref().is_some_and(|word| ["1", "2"].contains(&word.as_str()));
        if let Some(word) = word.take().filter(|_| !stream) {
            let part = all.last_mut()?;
            if std::mem::take(&mut file) {
                part.writes.push(word);
            } else {
                part.words.push(word);
            }
        }
        match c {
            '>' => {
                let _ = chars.next_if_eq(&'>');
                if chars.next_if_eq(&'&').is_some() {
                    chars.next();
                } else {
                    file = true;
                }
            }
            '<' => return None,
            '&' | '|' => {
                let twice = chars.next_if_eq(&c).is_some();
                all.push(Segment { piped: c == '|' && !twice, ..Segment::default() });
            }
            _ => (),
        }
    }
    (!quoted).then_some(all)
}

/// Имя программы без папки и расширения.
fn base(name: &str) -> String {
    let file = name.rsplit(['\\', '/']).next().unwrap_or(name).to_lowercase();
    [".exe", ".cmd", ".bat", ".com"].iter().find_map(|end| file.strip_suffix(end)).unwrap_or(&file).to_owned()
}

/// За что ручается человек, разрешая программу до конца задачи: сам python ничего не говорит, важно, что он запустит.
pub fn key(name: &str, args: &[String]) -> String {
    const RUNNERS: [&str; 4] = ["npx", "bunx", "uvx", "pipx"];
    let base = base(name);
    match args {
        _ if !INTERPRETERS.contains(&base.as_str()) && !RUNNERS.contains(&base.as_str()) => base,
        [script, ..] if !script.starts_with(['-', '/']) => format!("{base} {script}"),
        args => format!("{base} {}", args.join(" ")),
    }
}

/// Команда так, как её покажут в вопросе.
pub fn spoken(name: &str, args: &[String]) -> String {
    let name = name.rsplit(['\\', '/']).next().unwrap_or(name);
    let args = args.iter().map(|arg| arg.replace([NAME, ANY, WEB, CODE, super::value::BELOW], "…"));
    let text = std::iter::once(name.to_owned()).chain(args).collect::<Vec<_>>().join(" ");
    crate::text::clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), 80)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_console_line_is_split_like_cmd_does() {
        let words = |line: &str| {
            let parts = segments(line)?;
            Some(parts.iter().map(|part| format!("{}>{}", part.words.join("|"), part.writes.join("|"))).collect::<Vec<_>>())
        };
        for (line, want) in [
            ("dir /b", vec!["dir|/b>"]),
            (r#""echo 1 > "a b.txt" && del x""#, vec!["echo|1>a b.txt", "del|x>"]),
            ("tool 2>nul | sort", vec!["tool>nul", "sort>"]),
            ("a 2>&1 & b", vec!["a>", "b>"]),
        ] {
            assert_eq!(words(line), Some(want.iter().map(|part| (*part).to_owned()).collect()), "{line}");
        }
        for odd in ["for %i in (1) do x", "echo ^& del x", "echo %нет-такой%", "a < b", "echo \"1"] {
            assert_eq!(words(odd), None, "{odd}");
        }
    }
}
