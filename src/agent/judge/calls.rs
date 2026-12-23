//! Команды PowerShell и методы .NET, у которых важен смысл, а не только пути.
use super::{
    cmdlets::{Cmdlet, Gives, Role},
    facts::{ADMIN, BUILT, Bound, CLOSES, Deed, Facts, NAMED, STEERS, SYSTEM, bit, fill, inside, member, stem},
    tree::{Kind, Node},
    value::{ANY, NAME, Place, Value, WEB, below, holed, last, leaf, parent, replaced},
};
use std::path::PathBuf;

/// Модули самой Windows: их подключение ничего не меняет.
const MODULES: [&str; 14] = [
    "microsoft.powershell.management", "microsoft.powershell.utility", "microsoft.powershell.archive",
    "microsoft.powershell.security", "microsoft.powershell.diagnostics", "bitstransfer", "nettcpip", "netadapter", "storage",
    "scheduledtasks", "cimcmdlets", "appx", "dnsclient", "pester",
];

impl Facts<'_> {
    pub(super) fn special(&mut self, cmdlet: &'static Cmdlet, bound: &Bound, input: Option<Value>) -> Value {
        let path = || bound.get("Path").or_else(|| bound.get("LiteralPath"));
        let literal = bound.has("LiteralPath");
        let given = |name: &str| bound.get(name).cloned().or_else(|| input.clone()).unwrap_or_default();
        let target = || path().cloned().or_else(|| input.clone()).unwrap_or_default();
        let fetched = |facts: &Self, value: &Value| value.items.iter().any(|item| facts.got(item));
        if cmdlet.gives == Gives::Input {
            return given("InputObject");
        }
        if cmdlet.gives == Gives::Data {
            let web = path().is_some_and(|path| fetched(self, path)) || input.is_some_and(|input| input.has(WEB));
            return Value { items: vec![if web { WEB } else { ANY }.into()], list: true };
        }
        match cmdlet.name {
            "Get-ChildItem" => {
                let here = Value::one(".");
                let path = path().unwrap_or(&here);
                if path == &here {
                    self.touch(path, true, Role::Look);
                }
                let items = path.map(|item| if bound.has("Name") { ANY.into() } else { inside(&self.place(item, literal)) });
                return Value { list: true, ..items };
            }
            "Get-Item" | "Resolve-Path" | "Convert-Path" => {
                let whole = |item: &str| match self.place(item, literal) {
                    Place::File(spot) => spot.text(),
                    _ => ANY.into(),
                };
                return path().map(|path| path.map(whole)).unwrap_or_default();
            }
            "Split-Path" => {
                let odd = ["Qualifier", "NoQualifier", "IsAbsolute"].iter().any(|name| bound.has(name));
                let leaf = bound.has("Leaf");
                return target().map(|item| match () {
                    () if odd => ANY.into(),
                    () if leaf => last(item),
                    () => parent(item),
                });
            }
            "Join-Path" => return target().with(&bound.get("ChildPath").cloned().unwrap_or_default(), below),
            "Get-Location" => return self.get("pwd"),
            "Write-Output" => return given("InputObject"),
            "ForEach-Object" => {
                let Some(name) = bound.get("MemberName") else { return bound.blocks.clone() };
                let Some(name) = name.known().map(str::to_owned) else {
                    self.note(Deed::Hidden(NAMED));
                    return Value::hole(ANY);
                };
                let args: Vec<_> = bound.get("ArgumentList").into_iter().cloned().collect();
                let owner = given("InputObject");
                let acts = ["delete", "kill", "moveto", "copyto", "invoke"].contains(&name.to_lowercase().as_str());
                return if acts || !args.is_empty() { self.invoke(&owner, &name, &args) } else { member(&owner, &name) };
            }
            "Select-Object" => {
                let input = given("InputObject");
                return bound.text("ExpandProperty").map_or(input.clone(), |name| member(&input, name));
            }
            "Get-Variable" if bound.has("ValueOnly") => {
                return bound.text("Name").map(str::to_owned).map_or(Value::hole(ANY), |name| self.get(&name));
            }
            "Set-Variable" | "New-Variable" => match bound.text("Name").map(str::to_owned) {
                Some(name) => self.put(&name, given("Value")),
                None => self.forget(&given("Name")),
            },
            "New-Object" if bound.has("ComObject") => self.note(Deed::Hidden(STEERS)),
            "New-Object" => {
                let Some(name) = bound.text("TypeName") else {
                    self.note(Deed::Hidden(NAMED));
                    return Value::hole(ANY);
                };
                let args: Vec<_> = bound.get("ArgumentList").into_iter().flat_map(|args| &args.items).map(Value::one).collect();
                return self.create(name, &args);
            }
            "Get-Date" => {
                let format = bound.text("Format").or_else(|| bound.text("UFormat"));
                return Value::hole(if format.is_some_and(leaf) { NAME } else { ANY });
            }
            "Get-Random" => return if bound.has("InputObject") || input.is_some() { given("InputObject") } else { Value::hole(NAME) },
            "New-Item" | "mkdir" => {
                let folder = path().cloned().unwrap_or_else(|| Value::one("."));
                let folder = if bound.has("Name") { folder.with(&given("Name"), below) } else { folder };
                let kind = bound.text("ItemType").unwrap_or(if bound.has("ItemType") { "?" } else { "file" }).to_lowercase();
                let how = match kind.as_str() {
                    _ if cmdlet.name == "mkdir" => "Создаст папку",
                    "directory" | "container" | "d" => "Создаст папку",
                    "file" | "leaf" => "Создаст файл",
                    _ => {
                        self.note(Deed::Unclear("создаёт ссылку на другое место"));
                        "Создаст"
                    }
                };
                let mut made = Value { list: folder.list, ..Value::default() };
                for item in &folder.items {
                    let place = self.place(item, true);
                    made.items.push(if let Place::File(spot) = &place { spot.text() } else { ANY.into() });
                    self.note(Deed::Change(place, how.into()));
                }
                return made;
            }
            "New-TemporaryFile" => return Value::one(below(&std::env::temp_dir().to_string_lossy(), &NAME.to_string())),
            "Copy-Item" | "Move-Item" => {
                let from = path().cloned().unwrap_or_default();
                let to = bound.get("Destination").cloned().unwrap_or_else(|| Value::one("."));
                let copy = cmdlet.name == "Copy-Item";
                let verb = if copy { "Скопирует" } else { "Переместит" };
                self.carry(&from, literal, &to, verb, !copy);
            }
            "Rename-Item" => {
                let mut from = path().cloned().unwrap_or_default();
                for item in &mut from.items {
                    let place = self.place(item, literal);
                    *item = if let Place::File(spot) = &place { spot.text() } else { ANY.into() };
                    self.note(Deed::Change(place, "Переименует".into()));
                }
                let to = from.with(&given("NewName"), |from, name| if leaf(name) { below(&parent(from), name) } else { name.into() });
                to.items.iter().for_each(|item| self.quiet(item));
            }
            "Set-Location" => self.go(path(), literal),
            "Push-Location" => {
                self.push();
                self.go(path(), literal);
            }
            "Pop-Location" => self.pop(),
            "Expand-Archive" => {
                let from = path().cloned().unwrap_or_default();
                let near = from.map(|item| stem(&last(item)));
                let to = bound.get("DestinationPath").cloned().unwrap_or(near);
                self.carry(&from, literal, &to, "Распакует", false);
            }
            "Invoke-WebRequest" | "Invoke-RestMethod" => {
                let method = bound.text("Method").unwrap_or(if bound.has("Method") { "?" } else { "get" }).to_lowercase();
                let sends = bound.has("Body") || bound.has("InFile") || !["get", "head", "default"].contains(&method.as_str());
                self.fetch(&given("Uri"), bound.get("OutFile"), sends);
                return Value::hole(WEB);
            }
            "Start-BitsTransfer" => {
                let to = bound.get("Destination").cloned().unwrap_or_else(|| Value::one("."));
                self.touch(&to, false, Role::Write);
                self.fetch(&given("Source"), Some(&to), bound.has("TransferType"));
            }
            "Invoke-Expression" => return self.source(&given("Command")),
            "Invoke-Command" | "Start-Job" => {
                if ["ComputerName", "Session", "ConnectionUri", "VMId", "VMName", "ContainerId"].iter().any(|name| bound.has(name)) {
                    self.note(Deed::Hidden("Выполняет команду на другом компьютере"));
                }
                if bound.has("DefinitionName") {
                    self.note(Deed::Hidden(NAMED));
                }
                if let Some(file) = bound.get("FilePath").or_else(|| bound.get("LiteralPath")) {
                    let name = file.items.join(" ");
                    self.program(&name, Vec::new(), None);
                }
                return if cmdlet.name == "Start-Job" { Value::hole(ANY) } else { bound.blocks.clone() };
            }
            "Import-Module" => {
                let known = |item: &String| MODULES.contains(&item.to_lowercase().as_str());
                if !given("Name").items.iter().all(known) {
                    self.note(Deed::Unclear("подключает модуль"));
                }
            }
            "Stop-Process" => {
                let who = bound.get("Name").or_else(|| bound.get("Id")).map(|who| who.items.join(", "));
                let who = who.filter(|who| !holed(who)).unwrap_or_else(|| "программу".into());
                self.note(Deed::Harm(CLOSES, format!("Закроет {who}")));
            }
            "Start-Process" => self.start_process(bound),
            "Invoke-Item" => path().cloned().unwrap_or_default().items.iter().for_each(|item| self.open(item, Vec::new(), false)),
            _ => (),
        }
        Value::hole(ANY)
    }

    /// Файл скачан этой же командой.
    pub(super) fn got(&self, path: &str) -> bool {
        matches!(self.place(path, true), Place::File(spot) if self.fetched.contains(&spot.path))
    }

    /// Меняет путь, но рассказывать об этом отдельно незачем.
    fn quiet(&mut self, item: &str) {
        let place = self.place(item, true);
        self.note(Deed::Change(place, String::new()));
    }

    pub(super) fn carry(&mut self, from: &Value, literal: bool, to: &Value, verb: &str, moves: bool) {
        let what = from.items.iter().map(|item| if holed(item) { "файлы".into() } else { last(item) }).collect::<Vec<_>>();
        let how = format!("{verb} {} в", crate::text::clip(&what.join(", "), 60));
        for item in &from.items {
            let place = self.place(item, literal);
            if moves {
                self.note(Deed::Change(place, String::new()));
            } else {
                self.note(Deed::Look { place, content: true });
            }
        }
        let web = from.items.iter().any(|item| self.got(item));
        for item in &to.items {
            let place = self.place(item, true);
            if let Place::File(spot) = place.clone()
                && web
            {
                let inner = from.items.iter().map(|item| spot.path.join(last(item))).collect::<Vec<_>>();
                self.fetched.extend(inner);
                self.fetched.push(spot.path);
            }
            self.note(Deed::Change(place, how.clone()));
        }
    }

    pub(super) fn fetch(&mut self, urls: &Value, to: Option<&Value>, sends: bool) {
        for url in &urls.items {
            self.note(Deed::Fetch { url: url.clone(), sends });
        }
        for item in to.iter().flat_map(|to| &to.items) {
            if let Place::File(spot) = self.place(item, true) {
                let names = urls.items.iter().map(|url| spot.path.join(last(url)));
                self.fetched.extend(names.collect::<Vec<PathBuf>>());
                self.fetched.push(spot.path);
            }
        }
    }

    fn start_process(&mut self, bound: &Bound) {
        match bound.text("Verb").map(str::to_lowercase).as_deref() {
            Some("runas") => self.note(Deed::Harm(ADMIN, "Запустит программу с правами администратора".into())),
            Some("open") => (),
            None if !bound.has("Verb") => (),
            _ => self.note(Deed::Hidden("Запускает программу необычным способом")),
        }
        let args = bound.get("ArgumentList").map(|args| args.items.clone()).unwrap_or_default();
        let waits = bound.has("Wait");
        let before = self.dir().map(PathBuf::from);
        if let Some(dir) = bound.get("WorkingDirectory") {
            self.go(Some(dir), true);
        }
        match bound.text("FilePath") {
            Some(name) => self.open(name, args, waits),
            None => self.note(Deed::Hidden(NAMED)),
        }
        if bound.has("WorkingDirectory") {
            let before = before.map(|dir| Value::one(dir.to_string_lossy())).unwrap_or(Value::hole(ANY));
            self.go(Some(&before), true);
        }
    }

    // .NET

    pub(super) fn static_member(&mut self, node: &Node) -> Value {
        let owner = node.kids.first().filter(|kid| kid.is(Kind::Type)).map(|kid| short(&kid.text)).unwrap_or_default();
        if owner == "environment" && node.text.eq_ignore_ascii_case("CurrentDirectory") {
            return Value::one(self.start.to_string_lossy());
        }
        if !pure(&owner) && !["environment", "io.path", "console"].contains(&owner.as_str()) {
            self.note(Deed::Unclear("обращается к незнакомой части .NET"));
        }
        Value::hole(ANY)
    }

    pub(super) fn method(&mut self, node: &Node) -> Value {
        let owner = node.kids.first();
        let value = owner.filter(|owner| !owner.is(Kind::Type)).map(|owner| self.eval(owner)).unwrap_or_default();
        let args: Vec<_> = node.kids.iter().skip(1).map(|kid| self.eval(kid)).collect();
        match owner.filter(|owner| node.is(Kind::StaticCall) && owner.is(Kind::Type)) {
            Some(owner) => self.of_type(&short(&owner.text), &node.text.to_lowercase(), &args),
            None => {
                let lower = node.text.to_lowercase();
                // Список пополняется: в нём теперь и новое, и прежнее.
                if let Some(root) = owner.filter(|owner| owner.is(Kind::Var))
                    && ["add", "addrange", "append", "insert", "enqueue", "push"].contains(&lower.as_str())
                {
                    let mut all = value.clone();
                    args.iter().for_each(|arg| all.add(arg.clone()));
                    self.put(&root.text, Value { list: true, ..all });
                    return Value::hole(ANY);
                }
                self.invoke(&value, &node.text, &args)
            }
        }
    }

    fn net_touch(&mut self, path: Option<&Value>, role: Role) {
        for item in path.iter().flat_map(|path| &path.items) {
            let place = self.net(item);
            self.note(match role {
                Role::Look => Deed::Look { place, content: false },
                Role::Read => Deed::Look { place, content: true },
                Role::Erase => Deed::Erase(place),
                _ => Deed::Change(place, "Запишет".into()),
            });
        }
    }

    fn of_type(&mut self, owner: &str, name: &str, args: &[Value]) -> Value {
        let first = args.first();
        let one = || first.cloned().unwrap_or_default();
        let second = args.get(1);
        let starts = |words: &[&str]| words.iter().any(|word| name.starts_with(word));
        match owner {
            _ if name == "new" => return self.create(owner, args),
            "io.file" if starts(&["exists", "get"]) => self.net_touch(first, Role::Look),
            "io.file" if starts(&["read", "openread", "opentext"]) => self.net_touch(first, Role::Read),
            "io.file" | "io.directory" if name == "delete" => self.net_touch(first, Role::Erase),
            "io.file" | "io.directory" if ["copy", "move"].contains(&name) => {
                self.net_touch(first, if name == "copy" { Role::Read } else { Role::Write });
                self.net_touch(second, Role::Write);
            }
            "io.file" => args.iter().take(if name == "replace" { 3 } else { 1 }).for_each(|arg| self.net_touch(Some(arg), Role::Write)),
            "io.directory" if name == "getcurrentdirectory" => return Value::one(self.start.to_string_lossy()),
            "io.directory" if starts(&["exists", "get", "enumerate"]) => {
                self.net_touch(first, Role::Look);
                return Value { list: true, ..one().map(|item| inside(&self.net(item))) };
            }
            "io.directory" if name.starts_with("create") => {
                for item in one().items {
                    let place = self.net(&item);
                    self.note(Deed::Change(place, "Создаст папку".into()));
                }
                return one();
            }
            "io.compression.zipfile" => match name {
                "openread" => self.net_touch(first, Role::Read),
                _ => {
                    self.net_touch(first, Role::Read);
                    self.net_touch(second, Role::Write);
                }
            },
            "io.path" => {
                return match name {
                    "combine" | "join" => args.iter().skip(1).fold(one(), |path, part| {
                        path.with(part, |path, part| if part.contains(':') || part.starts_with('\\') { part.into() } else { below(path, part) })
                    }),
                    "getfilename" => one().map(last),
                    "getfilenamewithoutextension" => one().map(|item| stem(&last(item))),
                    "getextension" => member(&one(), "extension"),
                    "getdirectoryname" => one().map(parent),
                    "getfullpath" => one().map(|item| match self.net(item) {
                        Place::File(spot) => spot.text(),
                        _ => ANY.into(),
                    }),
                    "gettemppath" => Value::one(std::env::temp_dir().to_string_lossy()),
                    "gettempfilename" => Value::one(below(&std::env::temp_dir().to_string_lossy(), &NAME.to_string())),
                    "getrandomfilename" => Value::hole(NAME),
                    _ => Value::hole(ANY),
                };
            }
            "environment" => return self.environment(name, args),
            "string" => {
                return match name {
                    "format" => one().known().map_or(Value::hole(ANY), |format| fill(format, &args[1..])),
                    _ => {
                        let mut all = Value::default();
                        args.iter().for_each(|arg| all.add(arg.clone()));
                        bit(&all)
                    }
                };
            }
            "math" => return Value::hole(NAME),
            "guid" if name == "newguid" => return Value::hole(NAME),
            "scriptblock" | "management.automation.scriptblock" => return self.source(&one()),
            "diagnostics.process" if name == "start" => {
                match first.and_then(Value::known) {
                    Some(program) => self.open(program, second.map(|args| args.items.clone()).unwrap_or_default(), false),
                    None => self.note(Deed::Hidden(NAMED)),
                }
            }
            "diagnostics.process" if name.starts_with("get") => (),
            "microsoft.win32.registry" if name == "getvalue" => (),
            "microsoft.win32.registry" => self.note(Deed::Harm(SYSTEM, "Изменит реестр Windows".into())),
            "reflection.assembly" if name == "loadwithpartialname" => (),
            "console" | "gc" | "windows.forms.screen" => (),
            "windows.forms.sendkeys" | "activator" | "wmi" | "management.automation.language.parser" => {
                self.note(Deed::Hidden(STEERS));
            }
            _ if pure(owner) => {
                let mut all = Value::default();
                args.iter().for_each(|arg| all.add(arg.clone()));
                return Value::hole(all.unknown());
            }
            _ => self.note(Deed::Unclear("вызывает незнакомый метод .NET")),
        }
        Value::hole(ANY)
    }

    fn environment(&mut self, name: &str, args: &[Value]) -> Value {
        let first = args.first().and_then(Value::known).map(str::to_owned);
        match (name, first) {
            ("getenvironmentvariable", Some(name)) => self.get(&format!("env:{name}")),
            ("getfolderpath", Some(folder)) => {
                let home = crate::paths::home();
                let path = match folder.to_lowercase().as_str() {
                    "desktop" | "desktopdirectory" => crate::paths::desktop(),
                    "mydocuments" | "personal" => home.join("Documents"),
                    "mypictures" => home.join("Pictures"),
                    "mymusic" => home.join("Music"),
                    "myvideos" => home.join("Videos"),
                    "userprofile" => home,
                    "applicationdata" => home.join(r"AppData\Roaming"),
                    "localapplicationdata" => home.join(r"AppData\Local"),
                    _ => return Value::hole(ANY),
                };
                Value::one(path.to_string_lossy())
            }
            ("setenvironmentvariable", name) => {
                let process = args.get(2).is_none_or(|scope| scope.known().is_some_and(|scope| scope.eq_ignore_ascii_case("process")));
                match name {
                    Some(name) if process => self.put(&format!("env:{name}"), args.get(1).cloned().unwrap_or_default()),
                    name => {
                        let name = name.unwrap_or_default();
                        self.note(Deed::Harm(SYSTEM, format!("Изменит переменную Windows {name}")));
                    }
                }
                Value::default()
            }
            _ => Value::hole(ANY),
        }
    }

    fn create(&mut self, name: &str, args: &[Value]) -> Value {
        let name = short(name);
        let first = args.first();
        match name.as_str() {
            "io.streamreader" => self.net_touch(first, Role::Read),
            "io.streamwriter" | "io.filestream" => self.net_touch(first, Role::Write),
            "io.fileinfo" | "io.directoryinfo" => {
                return first.cloned().unwrap_or_default().map(|item| match self.net(item) {
                    Place::File(spot) => spot.text(),
                    _ => ANY.into(),
                });
            }
            "drawing.bitmap" if first.is_some_and(|first| !first.items.iter().all(|item| leaf(item))) => {
                self.net_touch(first, Role::Read);
            }
            "net.webclient" | "net.http.httpclient" => (),
            "diagnostics.process" | "diagnostics.processstartinfo" => {
                self.note(Deed::Hidden("Запускает программу необычным способом"));
            }
            _ if name.starts_with("collections.") => {
                let mut all = Value { list: true, ..Value::default() };
                args.iter().filter(|arg| !arg.items.iter().all(|item| item.parse::<f64>().is_ok())).for_each(|arg| all.add(arg.clone()));
                return all;
            }
            _ if pure(&name) => (),
            _ => self.note(Deed::Unclear("создаёт незнакомый предмет .NET")),
        }
        Value::hole(ANY)
    }

    fn invoke(&mut self, owner: &Value, name: &str, args: &[Value]) -> Value {
        let first = args.first();
        let one = || first.cloned().unwrap_or_default();
        let lower = name.to_lowercase();
        match lower.as_str() {
            "delete" => {
                owner.items.iter().for_each(|item| {
                    let place = self.place(item, true);
                    self.note(Deed::Erase(place));
                });
                Value::default()
            }
            "moveto" | "copyto" => {
                self.carry(owner, true, &one(), if lower == "moveto" { "Переместит" } else { "Скопирует" }, lower == "moveto");
                Value::default()
            }
            "save" if first.is_some() => {
                self.net_touch(first, Role::Write);
                Value::default()
            }
            "load" if first.is_some() => {
                self.net_touch(first, Role::Read);
                Value::hole(ANY)
            }
            "kill" | "closemainwindow" | "terminate" => {
                self.note(Deed::Harm(CLOSES, "Закроет программу".into()));
                Value::hole(ANY)
            }
            "downloadstring" | "downloaddata" | "getstringasync" | "getasync" | "openread" => {
                self.fetch(&one(), None, false);
                Value::hole(WEB)
            }
            "downloadfile" => {
                self.net_touch(args.get(1), Role::Write);
                self.fetch(&one(), args.get(1), false);
                Value::default()
            }
            _ if lower.starts_with("upload") || ["postasync", "putasync", "sendasync"].contains(&lower.as_str()) => {
                self.fetch(&one(), None, true);
                Value::hole(WEB)
            }
            "invoke" | "invokereturnasis" | "getnewclosure" => {
                if owner.items.iter().any(|item| *item != super::value::CODE.to_string()) {
                    self.note(Deed::Hidden(BUILT));
                }
                owner.clone()
            }
            "getfiles" | "getdirectories" | "enumeratefiles" | "enumeratedirectories" | "getfilesysteminfos" => {
                Value { list: true, ..owner.map(|item| inside(&self.place(item, true))) }
            }
            "replace" => match (first.and_then(Value::known), args.get(1).and_then(Value::known)) {
                (Some(what), Some(with)) => owner.map(|item| replaced(item, what, with)),
                _ => Value::hole(owner.unknown()),
            },
            "tolower" | "toupper" | "tolowerinvariant" | "toupperinvariant" => owner.clone(),
            "trim" | "trimend" | "trimstart" if args.iter().all(|arg| arg.known().is_some_and(|c| c.len() <= 2)) => {
                if owner.all_known() && args.is_empty() { owner.map(|item| item.trim().to_owned()) } else { owner.clone() }
            }
            "tostring" if args.is_empty() => owner.clone(),
            "tostring" => {
                let small = first.and_then(Value::known).is_some_and(leaf);
                if small { Value::hole(NAME) } else { Value::hole(owner.unknown()) }
            }
            "toarray" | "getenumerator" | "clone" | "where" | "foreach" => owner.clone(),
            _ if HARMLESS.contains(&lower.as_str()) || lower.starts_with("add") => {
                if owner.list || lower.starts_with("add") { Value::hole(owner.unknown()) } else { bit(owner) }
            }
            _ => {
                self.note(Deed::Unclear("вызывает незнакомый метод"));
                Value::hole(owner.unknown())
            }
        }
    }
}

/// Имя типа без приставки System.
fn short(name: &str) -> String {
    let name = name.to_lowercase();
    name.strip_prefix("system.").map(str::to_owned).unwrap_or(name)
}

/// Типы, которые только считают и хранят.
fn pure(name: &str) -> bool {
    const TYPES: &[&str] = &[
        "string", "char", "int", "int32", "int64", "long", "uint32", "byte", "double", "decimal", "float", "single", "bool",
        "boolean", "math", "convert", "bitconverter", "datetime", "datetimeoffset", "timespan", "guid", "version", "uri", "array",
        "object", "psobject", "pscustomobject", "random", "regex", "xml", "stringcomparer", "timezoneinfo", "bigint", "hashtable",
        "enum", "ordered", "cultureinfo",
    ];
    const SPACES: &[&str] = &[
        "text.", "globalization.", "collections.", "linq.", "numerics.", "xml.", "security.cryptography.", "net.dns", "net.webutility",
        "web.httputility", "diagnostics.stopwatch", "io.memorystream", "runtime.interopservices.runtimeinformation", "drawing.",
    ];
    let whole = ["net.servicepointmanager", "net.securityprotocoltype", "io.searchoption", "windows.forms.screen", "management.automation.psobject"];
    let base = name.split(['[', '`']).next().unwrap_or(name);
    TYPES.contains(&base) || whole.contains(&base) || SPACES.iter().any(|space| base.starts_with(space))
}

/// Методы, которые ничего не меняют вокруг, у какого бы предмета их ни вызвали.
const HARMLESS: &[&str] = &[
    "split", "substring", "remove", "removeat", "insert", "padleft", "padright", "startswith", "endswith", "contains", "containskey",
    "containsvalue", "indexof", "lastindexof", "compareto", "equals", "gettype", "gethashcode", "count", "sort", "reverse", "clear",
    "append", "appendline", "appendformat", "getvalue", "keys", "values", "dispose", "close", "flush", "write", "writeline", "read",
    "readline", "readtoend", "readbyte", "readblock", "peek", "enqueue", "dequeue", "push", "pop", "next", "nextdouble", "nextbytes",
    "getbytes", "getstring", "getchars", "computehash", "match", "matches", "ismatch", "tochararray", "touniversaltime", "tolocaltime",
    "toshortdatestring", "tolongdatestring", "subtract", "getlength", "getupperbound", "copyto", "exists", "find", "findall",
    "selectnodes", "selectsinglenode", "getattribute", "setattribute", "appendchild", "createelement", "waitforexit", "refresh",
    "trygetvalue", "loadxml",
];
