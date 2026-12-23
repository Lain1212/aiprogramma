//! Что команда сделает: дерево обходится так, как его выполнял бы PowerShell, но ничего не выполняется.
use super::{
    cmdlets::{self, Cmdlet, Param, Role},
    tree::{Kind, Node},
    value::{ANY, BELOW, CODE, NAME, Place, Spot, Value, WEB, below, holed, last, leaf, parent, place, replaced},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

const STEPS: usize = 30_000;
const DEEP: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Deed {
    Look { place: Place, content: bool },
    /// Второе поле — начало рассказа: «Скопирует a.txt в».
    Change(Place, String),
    Erase(Place),
    /// `dir` — папка запуска, если известна.
    Run { name: String, args: Vec<String>, looks: bool, dir: Option<PathBuf> },
    /// Окно с обычными правами: программа, файл или папка.
    Open { what: String, args: Vec<String> },
    Site(String),
    Fetch { url: String, sends: bool },
    /// Понятная опасность: чем грозит и что именно сделает.
    Harm(&'static str, String),
    /// Понятно, но с урезанными правами не работает.
    Outside(&'static str),
    Unclear(&'static str),
    Hidden(&'static str),
}

pub const SYSTEM: &str = "Меняет настройки системы";
pub const ADMIN: &str = "Получает права администратора";
pub const CLOSES: &str = "Закрывает программы, несохранённое пропадёт";
pub const SECRET: &str = "Может прочитать пароли или ключи";
pub const INTERNET: &str = "Запускает код из интернета";
pub const ERASES: &str = "Удаляет мимо корзины, вернуть будет нельзя";
pub const BUILT: &str = "Непонятно, что сделает: код собирается на ходу";
pub const NAMED: &str = "Непонятно, что сделает: имя вычисляется на ходу";
pub const TANGLED: &str = "Непонятно, что сделает: команда слишком запутанная";
pub const STEERS: &str = "Управляет другими программами";

/// Известное о переменных и текущей папке в одном месте команды.
#[derive(Clone, Default)]
struct Scope {
    vars: HashMap<String, Value>,
    dir: Option<PathBuf>,
    /// Код выполнится неизвестно когда, прежние значения не в счёт.
    blind: bool,
}

pub struct Facts<'a> {
    pub deeds: Vec<Deed>,
    pub(super) start: PathBuf,
    /// Файлы, скачанные этой же командой.
    pub(super) fetched: Vec<PathBuf>,
    parse: &'a mut dyn FnMut(&str) -> Option<Node>,
    scope: Scope,
    functions: HashMap<String, Vec<Node>>,
    aliases: HashMap<String, Value>,
    shared: HashSet<String>,
    items: Vec<Value>,
    live: Option<Value>,
    stack: Vec<Option<PathBuf>>,
    steps: usize,
    deep: usize,
}

struct Arg<'n> {
    name: Option<&'n str>,
    value: Option<&'n Node>,
}

/// Значения параметров одной команды.
#[derive(Default)]
pub(super) struct Bound {
    values: HashMap<&'static str, Value>,
    /// Что вернули блоки кода, переданные команде.
    pub blocks: Value,
}

impl Bound {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    pub fn has(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.get(name)?.known()
    }
}

impl<'a> Facts<'a> {
    pub fn new(dir: &Path, parse: &'a mut dyn FnMut(&str) -> Option<Node>) -> Self {
        Self {
            deeds: Vec::new(),
            start: dir.to_owned(),
            fetched: Vec::new(),
            parse,
            scope: Scope { dir: Some(dir.to_owned()), ..Scope::default() },
            functions: HashMap::new(),
            aliases: HashMap::new(),
            shared: HashSet::new(),
            items: Vec::new(),
            live: None,
            stack: Vec::new(),
            steps: 0,
            deep: 0,
        }
    }

    pub(super) fn note(&mut self, deed: Deed) {
        if !self.deeds.contains(&deed) {
            self.deeds.push(deed);
        }
    }

    pub(super) fn launches(&mut self, name: &str, args: Vec<String>, looks: bool) {
        let dir = self.scope.dir.clone();
        self.note(Deed::Run { name: name.into(), args, looks, dir });
    }

    pub(super) fn internet(&mut self) {
        self.note(Deed::Harm(INTERNET, "Запустит то, что скачает".into()));
    }

    pub(super) fn dir(&self) -> Option<&Path> {
        self.scope.dir.as_deref()
    }

    pub(super) fn place(&self, text: &str, literal: bool) -> Place {
        place(text, self.dir(), literal)
    }

    /// Путь для методов .NET: они считают его от папки запуска, а не от текущей.
    pub(super) fn net(&self, text: &str) -> Place {
        place(text, Some(&self.start), true)
    }

    /// Текст, который PowerShell выполнит как код.
    pub(super) fn source(&mut self, code: &Value) -> Value {
        if code.has(WEB) {
            self.internet();
        } else if let Some(text) = code.known().map(str::to_owned) {
            return self.nested(&text);
        } else if code.items.iter().any(|item| *item != CODE.to_string()) {
            self.note(Deed::Hidden(BUILT));
        }
        Value::hole(code.unknown())
    }

    pub(super) fn nested(&mut self, text: &str) -> Value {
        if self.deep >= DEEP {
            self.note(Deed::Hidden(TANGLED));
            return Value::hole(ANY);
        }
        let Some(tree) = (self.parse)(text) else {
            self.note(Deed::Hidden(BUILT));
            return Value::hole(ANY);
        };
        self.deep += 1;
        let value = self.eval(&tree);
        self.deep -= 1;
        value
    }

    /// Отдельный процесс PowerShell: своих переменных у него ещё нет.
    pub(super) fn elsewhere(&mut self, text: &str) {
        let fresh = Scope { dir: self.scope.dir.clone(), ..Scope::default() };
        let scope = std::mem::replace(&mut self.scope, fresh);
        let (functions, aliases) = (std::mem::take(&mut self.functions), std::mem::take(&mut self.aliases));
        let live = self.live.take();
        self.nested(text);
        self.live = live;
        (self.scope, self.functions, self.aliases) = (scope, functions, aliases);
    }

    pub fn eval(&mut self, node: &Node) -> Value {
        self.steps += 1;
        if self.steps > STEPS {
            self.note(Deed::Hidden(TANGLED));
            return Value::hole(ANY);
        }
        let kids = &node.kids;
        match node.kind {
            Kind::Str | Kind::Num => Value::one(&node.text),
            Kind::Text => {
                let values: Vec<_> = kids.iter().map(|kid| self.eval(kid)).collect();
                fill(&node.text, &values)
            }
            Kind::Var => self.get(&node.text),
            Kind::List => Value::list(kids.iter().flat_map(|kid| self.eval(kid).items).collect()),
            Kind::Array => Value { list: true, ..self.all(kids) },
            Kind::Group | Kind::Sub | Kind::Paren | Kind::Flow => self.all(kids),
            Kind::Pipe => {
                let mut input = None;
                for kid in kids {
                    input = Some(if kid.is(Kind::Cmd) { self.command(kid, input) } else { self.eval(kid) });
                }
                input.unwrap_or_default()
            }
            Kind::Cmd => self.command(node, None),
            Kind::Expr => {
                self.redirects(kids);
                self.owner(node)
            }
            Kind::Bin => self.binary(node),
            Kind::Un => self.unary(node),
            Kind::Cast => self.cast(node),
            Kind::Member => member(&self.owner(node), &node.text),
            Kind::StaticMember => self.static_member(node),
            Kind::Call | Kind::StaticCall => self.method(node),
            Kind::Index => {
                let owner = self.owner(node);
                self.all(kids.get(1..).unwrap_or_default());
                if owner.list { owner } else { bit(&owner) }
            }
            Kind::Code => self.code(node),
            Kind::Hash => {
                self.all(kids);
                Value::hole(ANY)
            }
            Kind::Set => self.set(node),
            Kind::If => self.branches(kids),
            Kind::Try => self.attempt(node),
            Kind::Each => {
                let items = self.owner(node);
                self.repeat(kids.get(1..).unwrap_or_default(), |facts| facts.put(&node.text, items.clone()))
            }
            Kind::Loop | Kind::Switch => {
                let item = if node.is(Kind::Switch) { Some(self.owner(node)) } else { self.items.last().cloned() };
                self.items.push(item.unwrap_or_else(|| Value::hole(ANY)));
                let value = self.repeat(kids, |_| ());
                self.items.pop();
                value
            }
            Kind::Func => {
                let mut shared = Vec::new();
                assigned(node, &mut |name, _| shared.extend(outer(name)));
                self.shared.extend(shared);
                let name = node.text.to_lowercase();
                let name = name.rsplit(':').next().unwrap_or("").to_owned();
                self.functions.entry(name).or_default().push(node.clone());
                Value::default()
            }
            Kind::Given => {
                let default = self.default(node).or(&Value::hole(ANY));
                self.put(&node.text, default);
                Value::default()
            }
            Kind::Merge | Kind::Type => Value::hole(ANY),
            Kind::Append | Kind::Write | Kind::Param | Kind::Splat | Kind::Error | Kind::Unknown => {
                self.all(kids);
                let computed = node.is(Kind::Unknown) && node.text.starts_with("имя");
                self.note(if computed { Deed::Hidden(NAMED) } else { Deed::Unclear("необычная запись") });
                Value::hole(ANY)
            }
        }
    }

    pub(super) fn all(&mut self, nodes: &[Node]) -> Value {
        let mut all = Value::default();
        for node in nodes {
            all.add(self.eval(node));
        }
        all
    }

    /// Значение первого потомка: того, у кого берут свойство или вызывают метод.
    pub(super) fn owner(&mut self, node: &Node) -> Value {
        node.kids.first().map(|kid| self.eval(kid)).unwrap_or_default()
    }

    /// Значение параметра, если его не передали.
    fn default(&mut self, given: &Node) -> Value {
        let value = given.kids.iter().find(|kid| !kid.is(Kind::Type) && !kid.is(Kind::Group));
        value.map(|kid| self.eval(kid)).unwrap_or_default()
    }

    // Переменные

    pub(super) fn get(&mut self, name: &str) -> Value {
        let name = plain(name);
        match name.as_str() {
            "_" | "psitem" | "input" => return self.items.last().cloned().unwrap_or_else(|| Value::hole(ANY)),
            "null" => return Value::default(),
            "true" | "false" => return Value::one(name),
            "home" => return Value::one(crate::paths::home().to_string_lossy()),
            "pwd" => return self.dir().map_or(Value::hole(ANY), |dir| Value::one(dir.to_string_lossy())),
            "pid" | "lastexitcode" | "?" => return Value::hole(NAME),
            "executioncontext" => {
                self.note(Deed::Unclear("обращается к устройству PowerShell"));
                return Value::hole(ANY);
            }
            _ => (),
        }
        if let Some(value) = self.scope.vars.get(&name) {
            return value.clone();
        }
        if let Some(env) = name.strip_prefix("env:") {
            return std::env::var(env).map_or(Value::hole(ANY), Value::one);
        }
        if name.contains(':') {
            self.note(Deed::Unclear("читает файл как переменную"));
            return Value::hole(ANY);
        }
        if self.scope.blind || AUTOMATIC.contains(&name.as_str()) { Value::hole(ANY) } else { Value::one("") }
    }

    pub(super) fn put(&mut self, name: &str, value: Value) {
        self.shared.extend(outer(name));
        let name = plain(name);
        match name.as_str() {
            "env:path" | "env:pathext" | "env:psmodulepath" | "env:comspec" | "env:systemroot" => {
                self.note(Deed::Unclear("меняет, где искать программы"));
            }
            "psdefaultparametervalues" | "executioncontext" | "ofs" => {
                self.note(Deed::Unclear("меняет работу самого PowerShell"));
            }
            _ if name.contains(':') && !name.starts_with("env:") => {
                self.note(Deed::Unclear("меняет устройство PowerShell"));
            }
            _ => (),
        }
        self.scope.vars.insert(name, value);
    }

    pub(super) fn forget(&mut self, name: &Value) {
        match name.known().map(str::to_owned) {
            Some(name) => self.put(name.trim_start_matches('+'), Value::hole(ANY)),
            None => self.note(Deed::Unclear("имя переменной вычисляется на ходу")),
        }
    }

    fn set(&mut self, node: &Node) -> Value {
        let [left, right] = node.kids.as_slice() else { return Value::default() };
        let mut value = self.eval(right);
        let mut left = left;
        while left.is(Kind::Cast) && !left.kids.is_empty() {
            left = &left.kids[0];
        }
        match left.kind {
            Kind::Var => {
                if node.text != "Equals" {
                    let old = self.get(&left.text);
                    value = if node.text == "PlusEquals" { plus(&old, &value) } else { Value::hole(NAME) };
                }
                self.put(&left.text, value);
            }
            Kind::List => {
                for kid in left.kids.iter().filter(|kid| kid.is(Kind::Var)) {
                    self.put(&kid.text, Value { list: false, ..value.clone() });
                }
            }
            Kind::Member => {
                let owner = self.owner(left);
                for item in owner.items.iter().filter(|item| item.contains(['\\', '/'])) {
                    let place = self.place(item, true);
                    self.note(Deed::Change(place, "Изменит свойства".into()));
                }
            }
            Kind::Index => {
                self.all(left.kids.get(1..).unwrap_or_default());
                let old = self.owner(left);
                if let Some(root) = left.kids.first().filter(|root| root.is(Kind::Var)) {
                    self.put(&root.text, old.or(&value));
                }
            }
            Kind::StaticMember => {
                let owner = left.kids.first().map(|kid| kid.text.to_lowercase()).unwrap_or_default();
                let owner = owner.trim_start_matches("system.");
                if !["console", "net.servicepointmanager"].contains(&owner) {
                    self.note(Deed::Unclear("меняет настройки .NET"));
                }
            }
            _ => self.note(Deed::Unclear("необычное присваивание")),
        }
        Value::default()
    }

    // Порядок выполнения

    fn code(&mut self, node: &Node) -> Value {
        if let Some(item) = self.live.take() {
            self.items.push(item.clone());
            let value = self.repeat(&node.kids, |_| ());
            self.items.pop();
            self.live = Some(item);
            return value;
        }
        let blind = Scope { blind: true, ..Scope::default() };
        let scope = std::mem::replace(&mut self.scope, blind);
        self.items.push(Value::hole(ANY));
        self.all(&node.kids);
        self.items.pop();
        self.scope = scope;
        Value::hole(CODE)
    }

    /// Тело, которое может выполниться ноль или много раз.
    fn repeat(&mut self, body: &[Node], each: impl FnOnce(&mut Self)) -> Value {
        let mut names: HashMap<String, bool> = self.shared.iter().map(|name| (name.clone(), false)).collect();
        for node in body {
            assigned(node, &mut |name, number| {
                *names.entry(plain(name)).or_insert(true) &= number;
            });
        }
        let start = self.scope.clone();
        for (name, number) in names.into_iter().filter(|(name, _)| !name.contains(':')) {
            // Счётчик остаётся числом, если им и был.
            let old = self.scope.vars.get(&name);
            let number = number && old.is_none_or(|old| old.items.iter().all(|item| leaf(item)));
            self.scope.vars.insert(name, Value::hole(if number { NAME } else { ANY }));
        }
        if body.iter().any(walks) {
            self.scope.dir = None;
        }
        each(self);
        let value = self.all(body);
        self.meet(&start);
        value
    }

    fn meet(&mut self, other: &Scope) {
        if self.scope.dir != other.dir {
            self.scope.dir = None;
        }
        let missing = |name: &str, value: &Value| match () {
            () if name.starts_with("env:") => value.clone(),
            () if other.blind => Value::hole(ANY),
            () => Value::one(""),
        };
        for (name, value) in &mut self.scope.vars {
            let old = other.vars.get(name).cloned().unwrap_or_else(|| missing(name, value));
            *value = std::mem::take(value).or(&old);
        }
        for (name, value) in &other.vars {
            self.scope.vars.entry(name.clone()).or_insert_with(|| value.clone().or(&missing(name, value)));
        }
    }

    fn branches(&mut self, kids: &[Node]) -> Value {
        let mut value = Value::default();
        let mut ends = Vec::new();
        for pair in kids.chunks(2) {
            let [test, body] = pair else {
                value.add(self.eval(&pair[0]));
                break;
            };
            self.eval(test);
            let before = self.scope.clone();
            value.add(self.eval(body));
            ends.push(std::mem::replace(&mut self.scope, before));
        }
        for end in ends {
            self.meet(&end);
        }
        value
    }

    fn attempt(&mut self, node: &Node) -> Value {
        let (tries, last) = node.kids.split_at(node.kids.len() - usize::from(node.text == "1" && !node.kids.is_empty()));
        let mut value = Value::default();
        for kid in tries {
            let before = self.scope.clone();
            value.add(self.eval(kid));
            self.meet(&before);
        }
        value.add(self.all(last));
        value
    }

    // Команды

    fn redirects(&mut self, kids: &[Node]) {
        for kid in kids.iter().filter(|kid| kid.is(Kind::Write) || kid.is(Kind::Append)) {
            let to = self.all(&kid.kids);
            self.touch(&to, false, Role::Write);
        }
    }

    /// Отмечает действие с каждым путём из значения.
    pub(super) fn touch(&mut self, paths: &Value, literal: bool, role: Role) {
        for item in &paths.items {
            let place = self.place(item, literal);
            self.note(match role {
                Role::Look => Deed::Look { place, content: false },
                Role::Read => Deed::Look { place, content: true },
                Role::Write => Deed::Change(place, "Запишет".into()),
                Role::Erase => Deed::Erase(place),
                Role::Data | Role::Odd => return,
            });
        }
    }

    fn command(&mut self, node: &Node, input: Option<Value>) -> Value {
        self.redirects(&node.kids);
        let extra = |kid: &&Node| matches!(kid.kind, Kind::Write | Kind::Append | Kind::Merge);
        let mut words = node.kids.iter().filter(|kid| !extra(kid));
        let Some(head) = words.next() else { return Value::default() };
        let args: Vec<_> = words
            .map(|node| match node.kind {
                Kind::Param => Arg { name: Some(&node.text), value: node.kids.first() },
                _ => Arg { name: None, value: Some(node) },
            })
            .collect();
        if head.is(Kind::Code) {
            let given = self.values(&args);
            return self.at_once(input.unwrap_or(given), |facts| facts.code(head));
        }
        let name = self.eval(head);
        if let Some(name) = name.known() {
            return self.call(name, &args, input);
        }
        self.values(&args);
        if !name.has(CODE) {
            if name.has(WEB) {
                self.internet();
            } else {
                self.note(Deed::Hidden(NAMED));
            }
        }
        Value::hole(name.unknown())
    }

    /// Код в скобках внутри выполнится прямо сейчас, а `$_` в нём — `item`.
    fn at_once<T>(&mut self, item: Value, f: impl FnOnce(&mut Self) -> T) -> T {
        let live = self.live.replace(item);
        let value = f(self);
        self.live = live;
        value
    }

    fn values(&mut self, args: &[Arg]) -> Value {
        let mut all = Value { list: true, ..Value::default() };
        for arg in args {
            all.add(arg.value.map(|node| self.argument(node)).unwrap_or_default());
        }
        all
    }

    fn argument(&mut self, node: &Node) -> Value {
        if node.is(Kind::Splat) { Value::hole(ANY) } else { self.eval(node) }
    }

    fn call(&mut self, name: &str, args: &[Arg], input: Option<Value>) -> Value {
        let short = name.strip_prefix("Microsoft.PowerShell.").and_then(|rest| rest.split_once('\\'));
        let name = short.map_or(name, |(_, name)| name);
        let given = self.aliases.get(&name.to_lowercase()).cloned();
        let name = match &given {
            Some(value) => {
                let Some(name) = value.known() else {
                    self.values(args);
                    self.note(Deed::Hidden(NAMED));
                    return Value::hole(ANY);
                };
                name
            }
            None => cmdlets::alias(name).unwrap_or(name),
        };
        let lower = name.to_lowercase();
        if let Some(bodies) = self.functions.get(&lower).cloned() {
            return self.function(&bodies, args, input);
        }
        if let Some(cmdlet) = cmdlets::find(name) {
            return self.cmdlet(cmdlet, args, input);
        }
        if let Some(manner) = cmdlets::manner(name) {
            self.values(args);
            match manner {
                cmdlets::Manner::Looks => (),
                cmdlets::Manner::Changes => self.note(Deed::Harm(SYSTEM, format!("Выполнит {name}"))),
                cmdlets::Manner::Installs => self.note(Deed::Outside("Ставит программы из интернета")),
            }
            return Value::hole(ANY);
        }
        match lower.as_str() {
            "set-alias" | "new-alias" => {
                let values = self.values(args);
                match values.items.as_slice() {
                    [short, full, ..] if values.all_known() => {
                        let full = Value::one(full);
                        let old = self.aliases.remove(&short.to_lowercase());
                        self.aliases.insert(short.to_lowercase(), old.map_or(full.clone(), |old| old.or(&full)));
                    }
                    _ => self.note(Deed::Hidden(NAMED)),
                }
                return Value::default();
            }
            "clear-host" | "help" | "set-psreadlineoption" | "clear-history" => return self.values(args),
            "get-credential" => {
                self.note(Deed::Harm(SECRET, "Запросит имя и пароль".into()));
                return self.values(args);
            }
            _ => (),
        }
        let verb = name.split_once('-').is_some_and(|(verb, _)| verb.starts_with(char::is_uppercase));
        if verb && !name.contains(['\\', '/', '.']) {
            self.values(args);
            self.note(Deed::Unclear("незнакомая команда PowerShell"));
            return Value::hole(ANY);
        }
        let mut words = Vec::new();
        for arg in args {
            let value = arg.value.map(|node| self.argument(node));
            match (arg.name, value) {
                (Some(name), Some(value)) => words.extend(value.items.iter().map(|item| format!("-{name}:{item}"))),
                (Some(name), None) => words.push(format!("-{name}")),
                (None, value) => words.extend(value.unwrap_or_default().items),
            }
        }
        self.program(name, words, input)
    }

    fn function(&mut self, bodies: &[Node], args: &[Arg], input: Option<Value>) -> Value {
        if self.deep >= DEEP {
            self.note(Deed::Hidden(TANGLED));
            return Value::hole(ANY);
        }
        self.deep += 1;
        let live = self.live.take();
        let before = self.scope.clone();
        let mut result = Value::default();
        for body in bodies {
            let named = self.given(body, args, input.is_some());
            self.scope.vars.extend(named);
            self.items.push(input.clone().unwrap_or_else(|| Value::hole(ANY)));
            for kid in body.kids.iter().filter(|kid| !kid.is(Kind::Given)).flat_map(|code| &code.kids) {
                let params = kid.is(Kind::Group) && kid.kids.iter().any(|kid| kid.is(Kind::Given));
                if !params {
                    result.add(self.eval(kid));
                }
            }
            self.items.pop();
            let inner = std::mem::replace(&mut self.scope, before.clone());
            self.scope.dir = inner.dir;
            let shared = |(name, _): &(String, Value)| self.shared.contains(name);
            let shared: Vec<_> = inner.vars.into_iter().filter(shared).collect();
            self.scope.vars.extend(shared);
        }
        self.live = live;
        self.deep -= 1;
        result
    }

    /// Параметры функции с их значениями.
    fn given(&mut self, body: &Node, args: &[Arg], piped: bool) -> HashMap<String, Value> {
        let mut left = Vec::new();
        givens(body, &mut left);
        let (mut extra, mut named) = (Vec::new(), HashMap::new());
        let mut words = args.iter();
        while let Some(arg) = words.next() {
            let start = arg.name.map(str::to_lowercase);
            let found = start.and_then(|word| left.iter().position(|param| param.text.to_lowercase().starts_with(&word)));
            let Some(at) = found else {
                extra.extend(arg.value.map(|node| self.argument(node)));
                continue;
            };
            let param = left.remove(at);
            let switch = param.kids.iter().any(|kid| kid.is(Kind::Type) && kid.text.to_lowercase().contains("switch"));
            let value = match arg.value {
                Some(node) => self.argument(node),
                None if switch => Value::one("True"),
                None => words.next().and_then(|next| next.value).map(|node| self.argument(node)).unwrap_or_default(),
            };
            named.insert(plain(&param.text), value);
        }
        let mut extra = extra.into_iter();
        for param in left {
            let value = match extra.next() {
                Some(value) => value,
                None if piped => Value::hole(ANY),
                None => self.default(param),
            };
            named.insert(plain(&param.text), value);
        }
        named.insert("args".into(), Value::list(extra.flat_map(|value| value.items).collect()));
        named
    }

    fn cmdlet(&mut self, cmdlet: &'static Cmdlet, args: &[Arg], input: Option<Value>) -> Value {
        let later = ["Start-Job", "New-Object", "Set-Variable", "New-Variable", "Add-Member", "Write-Output", "Set-Item"];
        let bound = if later.contains(&cmdlet.name) {
            let live = self.live.take();
            let bound = self.bind(cmdlet, args);
            self.live = live;
            bound
        } else {
            let item = input.clone().unwrap_or_else(|| Value::hole(ANY));
            self.at_once(item, |facts| facts.bind(cmdlet, args))
        };
        let Some(mut bound) = bound else {
            self.note(Deed::Unclear("незнакомый параметр команды"));
            return Value::hole(ANY);
        };
        if cmdlet.params.iter().any(|param| param.role == Role::Odd && bound.has(param.name)) {
            self.note(Deed::Unclear("необычный способ запуска команды"));
        }
        let paths: Vec<_> = cmdlet.params.iter().filter(|param| !matches!(param.role, Role::Data | Role::Odd)).collect();
        // Путь, который пришёл по конвейеру. Если команда берёт и текст, то неизвестное пришло как текст.
        let texts = cmdlet.params.iter().any(|param| param.piped && param.name == "InputObject");
        let text = |input: &Value| texts && input.items.iter().all(|item| [ANY, WEB].iter().any(|hole| *item == hole.to_string()));
        if let (Some(input), Some(first)) = (&input, paths.iter().find(|param| param.piped))
            && !paths.iter().any(|param| param.role == first.role && bound.has(param.name))
            && !text(input)
        {
            bound.values.insert(first.name, input.clone());
        }
        for param in paths {
            if let Some(value) = bound.get(param.name).cloned() {
                self.touch(&value, param.literal, param.role);
            }
        }
        self.special(cmdlet, &bound, input)
    }

    fn bind(&mut self, cmdlet: &'static Cmdlet, args: &[Arg]) -> Option<Bound> {
        let mut bound = Bound::default();
        let mut loose = Vec::new();
        let mut clear = !args.iter().any(|arg| arg.value.is_some_and(|node| node.is(Kind::Splat)));
        let mut words = args.iter().peekable();
        while let Some(arg) = words.next() {
            let param = arg.name.map(|name| cmdlet.param(name));
            let node = match param {
                Some(Some(param)) if param.switch => arg.value,
                Some(_) => arg.value.or_else(|| words.next_if(|next| next.name.is_none()).and_then(|next| next.value)),
                None => arg.value,
            };
            let value = node.map(|node| self.argument(node)).unwrap_or_default();
            let code = node.is_some_and(|node| node.is(Kind::Code));
            if code {
                bound.blocks.add(value.clone());
            }
            match param {
                None => loose.push((code, value)),
                Some(None) => clear = false,
                Some(Some(param)) => {
                    if param.name.ends_with("Variable") || param.name == "Variable" {
                        self.forget(&value);
                    }
                    bound.values.insert(param.name, value);
                }
            }
        }
        let mut free: Vec<_> = cmdlet.params.iter().filter(|param| param.at.is_some() && !bound.has(param.name)).collect();
        free.sort_by_key(|param| param.at);
        for (code, value) in loose {
            let fits = |param: &&Param| code == BLOCKS.contains(&param.name);
            let first = free.first().and_then(|param| param.at);
            let same = || free.iter().copied().filter(|param| param.at == first);
            let rest = || cmdlet.params.iter().find(|param| param.rest || code && BLOCKS.contains(&param.name));
            let other = || same().next().filter(|_| !code || rest().is_none());
            match same().find(fits).or_else(other) {
                Some(param) => {
                    free.retain(|other| other.at != first);
                    bound.values.insert(param.name, value);
                }
                None => match rest() {
                    Some(param) => bound.values.entry(param.name).or_default().add(value),
                    None => clear = false,
                },
            }
        }
        clear.then_some(bound)
    }

    /// Переходит в другую папку.
    pub(super) fn go(&mut self, to: Option<&Value>, literal: bool) {
        let Some(to) = to else { return };
        self.scope.dir = match to.known().map(|text| self.place(text, literal)) {
            Some(Place::File(Spot { path, mask })) if mask.is_empty() => Some(path),
            _ => None,
        };
    }

    pub(super) fn push(&mut self) {
        self.stack.push(self.scope.dir.clone());
    }

    pub(super) fn pop(&mut self) {
        self.scope.dir = self.stack.pop().flatten();
    }

    // Выражения

    fn binary(&mut self, node: &Node) -> Value {
        let [left, right] = node.kids.as_slice() else { return Value::hole(ANY) };
        let a = self.eval(left);
        let parts: Vec<_> = if right.is(Kind::List) {
            right.kids.iter().map(|kid| self.eval(kid)).collect()
        } else {
            vec![self.eval(right)]
        };
        let mut b = Value { list: right.is(Kind::List), ..Value::default() };
        parts.iter().cloned().for_each(|part| b.add(part));
        match node.text.as_str() {
            "Plus" => plus(&a, &b),
            "Format" => a.known().map_or(Value::hole(ANY), |format| fill(format, &parts)),
            "DotDot" => {
                let number = |value: &Value| value.known()?.parse::<i64>().ok();
                match (number(&a), number(&b)) {
                    (Some(from), Some(to)) if from.abs_diff(to) < 64 => {
                        Value::list((from.min(to)..=from.max(to)).map(|n| n.to_string()).collect())
                    }
                    _ => Value { items: vec![NAME.into()], list: true },
                }
            }
            "Join" => match b.known() {
                Some(glue) if a.all_known() => Value::one(a.items.join(glue)),
                _ => Value::hole(b.or(&a).unknown()),
            },
            "Multiply" if !a.items.iter().all(|item| leaf(item) && (holed(item) || item.parse::<f64>().is_ok())) => {
                Value::hole(a.unknown())
            }
            "Ireplace" | "Creplace" => {
                let known = |at: usize| parts.get(at).map_or(Some(""), |part| part.known());
                match (known(0), known(1)) {
                    (Some(what), Some(with)) => a.map(|text| replaced(text, what, with)),
                    _ => Value::hole(a.unknown()),
                }
            }
            "Isplit" | "Csplit" => Value { list: true, ..bit(&a) },
            "As" => a,
            // Сравнение со списком отбирает из него подходящее.
            _ if a.list => a,
            _ => Value::hole(NAME),
        }
    }

    fn unary(&mut self, node: &Node) -> Value {
        let value = self.owner(node);
        match node.text.as_str() {
            "PlusPlus" | "MinusMinus" | "PostfixPlusPlus" | "PostfixMinusMinus" => {
                if let Some(var) = node.kids.first().filter(|kid| kid.is(Kind::Var)) {
                    self.put(&var.text, Value::hole(NAME));
                }
                Value::hole(NAME)
            }
            "Minus" => value.map(|text| format!("-{text}")),
            "Comma" => Value { list: true, ..value },
            "Join" if value.all_known() => Value::one(value.items.concat()),
            "Join" => Value::hole(value.unknown()),
            "Isplit" | "Csplit" => Value { list: true, ..bit(&value) },
            _ => Value::hole(NAME),
        }
    }

    fn cast(&mut self, node: &Node) -> Value {
        let value = self.owner(node);
        let name = node.text.to_lowercase();
        let base = name.trim_start_matches("system.").trim_end_matches("[]");
        match base {
            "string" | "io.fileinfo" | "io.directoryinfo" | "object" | "array" | "psobject" => value,
            "void" => Value::default(),
            "char" => match value.known().and_then(|text| text.parse().ok()).and_then(char::from_u32) {
                Some(c) => Value::one(c),
                None => value.map(|text| if leaf(text) && !holed(text) { text.into() } else { ANY.into() }),
            },
            "scriptblock" | "management.automation.scriptblock" => self.source(&value),
            _ if base.starts_with("collections.") => Value { list: true, ..value },
            _ if NUMBERS.contains(&base) => match value.known() {
                Some(text) if text.parse::<f64>().is_ok() => value,
                _ => Value::hole(NAME),
            },
            _ if PLAIN.contains(&base) => bit(&value),
            _ => {
                self.note(Deed::Unclear("незнакомый тип .NET"));
                Value::hole(ANY)
            }
        }
    }
}

const BLOCKS: [&str; 5] = ["FilterScript", "Process", "ScriptBlock", "Expression", "RemainingScripts"];
const NUMBERS: [&str; 17] = [
    "int", "int16", "int32", "int64", "long", "uint32", "uint64", "double", "decimal", "float", "single", "byte", "bool",
    "boolean", "switch", "short", "bigint",
];
const PLAIN: [&str; 16] = [
    "datetime", "timespan", "guid", "version", "uri", "regex", "xml", "hashtable", "ordered", "pscustomobject", "ipaddress",
    "net.ipaddress", "globalization.cultureinfo", "cultureinfo", "net.securityprotocoltype", "text.encoding",
];
const AUTOMATIC: [&str; 18] = [
    "args", "matches", "error", "host", "myinvocation", "psversiontable", "psboundparameters", "psculture", "psuiculture",
    "pshome", "profile", "pscmdlet", "stacktrace", "event", "eventargs", "sender", "$", "^",
];

/// Имя переменной без указания области.
fn plain(name: &str) -> String {
    let name = name.to_lowercase();
    match name.split_once(':') {
        Some(("global" | "script" | "local" | "private" | "using" | "variable", rest)) => rest.to_owned(),
        _ => name,
    }
}

/// Имя переменной, которую видно и за пределами функции.
fn outer(name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    let shared = ["global:", "script:", "env:"].iter().any(|area| lower.starts_with(area));
    shared.then(|| plain(name))
}

/// Все переменные, которым внутри что-то присваивают. Второе поле — это только счёт.
fn assigned(node: &Node, found: &mut dyn FnMut(&str, bool)) {
    let vars = |kids: &[Node], found: &mut dyn FnMut(&str, bool), number| {
        kids.iter().filter(|kid| kid.is(Kind::Var)).for_each(|var| found(&var.text, number));
    };
    match node.kind {
        Kind::Set => {
            let number = node.text == "MinusEquals" || node.text == "PlusEquals" && node.kids.get(1).is_some_and(counts);
            let mut left = &node.kids[..node.kids.len().min(1)];
            while let [inner] = left
                && matches!(inner.kind, Kind::Cast | Kind::Index)
            {
                left = &inner.kids[..inner.kids.len().min(1)];
            }
            match left {
                [list] if list.is(Kind::List) => vars(&list.kids, found, false),
                left => vars(left, found, number),
            }
        }
        Kind::Each => found(&node.text, false),
        Kind::Un if node.text.contains("PlusPlus") || node.text.contains("MinusMinus") => vars(&node.kids, found, true),
        // Список пополняют методом.
        Kind::Call if node.text.to_lowercase().starts_with("add") => vars(&node.kids[..1], found, false),
        _ => (),
    }
    node.kids.iter().for_each(|kid| assigned(kid, found));
}

fn counts(node: &Node) -> bool {
    match node.kind {
        Kind::Num => true,
        Kind::Expr | Kind::Pipe | Kind::Paren => node.kids.iter().all(counts),
        _ => false,
    }
}

/// Внутри меняют текущую папку.
fn walks(node: &Node) -> bool {
    let head = node.kids.first().filter(|_| node.is(Kind::Cmd));
    let moves = |head: &Node| {
        let name = cmdlets::alias(&head.text).unwrap_or(&head.text).to_lowercase();
        ["set-location", "push-location", "pop-location"].contains(&name.as_str())
    };
    head.is_some_and(moves) || node.kids.iter().any(walks)
}

fn givens<'n>(node: &'n Node, found: &mut Vec<&'n Node>) {
    for kid in &node.kids {
        match kid.kind {
            Kind::Given => found.push(kid),
            Kind::Group if found.is_empty() => givens(kid, found),
            _ => (),
        }
    }
}

fn plus(a: &Value, b: &Value) -> Value {
    if a.list || b.list {
        let mut all = a.clone();
        all.add(b.clone());
        return Value { list: true, ..all };
    }
    let number = |value: &Value| value.known()?.parse::<i64>().ok();
    match (number(a), number(b)) {
        (Some(a), Some(b)) => Value::one(a.saturating_add(b).to_string()),
        _ => a.with(b, |a, b| format!("{a}{b}")),
    }
}

/// Часть значения: символ, кусок, свойство. Из имени без косой черты выйдет такое же имя.
pub(super) fn bit(value: &Value) -> Value {
    let small = !value.items.is_empty() && value.items.iter().all(|item| leaf(item));
    Value::hole(if small { NAME } else { value.unknown() })
}

pub(super) fn member(owner: &Value, name: &str) -> Value {
    let of = |f: &dyn Fn(&str) -> String| {
        owner.map(|text| if text.contains(['\\', '/']) { f(text) } else { Value::one(text).unknown().into() })
    };
    match name.to_lowercase().as_str() {
        "fullname" | "pspath" | "path" | "providerpath" | "literalpath" => of(&str::to_owned),
        "directoryname" | "directory" | "parent" | "psparentpath" => of(&parent),
        "name" | "pschildname" => of(&last),
        "basename" => of(&|text| stem(&last(text))),
        "extension" => of(&|text| match last(text) {
            name if holed(&name) => if leaf(&name) { NAME.into() } else { ANY.into() },
            name => name.rfind('.').map_or(String::new(), |at| name[at..].to_owned()),
        }),
        "length" | "count" | "longlength" | "year" | "month" | "day" | "hour" | "minute" | "second" => Value::hole(NAME),
        _ => Value::hole(owner.unknown()),
    }
}

/// Имя без расширения.
pub(super) fn stem(name: &str) -> String {
    match name.rfind('.') {
        Some(at) if at > 0 && !holed(name) => name[..at].to_owned(),
        _ => name.to_owned(),
    }
}

/// Подставляет значения в строку с местами вида {0}.
pub(super) fn fill(format: &str, values: &[Value]) -> Value {
    let mut out = Value::one("");
    let mut chars = format.chars().peekable();
    let mut text = String::new();
    while let Some(c) = chars.next() {
        if matches!(c, '{' | '}') && chars.next_if_eq(&c).is_some() || c != '{' {
            text.push(c);
            continue;
        }
        let inside: String = chars.by_ref().take_while(|c| *c != '}').collect();
        let (at, how) = inside.split_once([':', ',']).map_or((inside.as_str(), None), |(at, how)| (at, Some(how)));
        let value = at.trim().parse::<usize>().ok().and_then(|at| values.get(at)).cloned().unwrap_or_default();
        let value = match how {
            Some(how) if leaf(how) => bit(&value),
            Some(_) => Value::hole(value.unknown()),
            None => value,
        };
        let known = std::mem::take(&mut text);
        out = out.with(&value, |a, b| format!("{a}{known}{b}"));
    }
    out.map(|a| format!("{a}{text}"))
}

/// То, что лежит в папке, или сам файл, если путь ведёт к нему.
pub(super) fn inside(place: &Place) -> String {
    match place {
        Place::File(spot) if spot.mask.is_empty() && spot.path.is_file() => spot.text(),
        Place::File(spot) => below(&spot.path.to_string_lossy(), &BELOW.to_string()),
        // Неизвестно где, но это файлы, а не текст.
        Place::Unknown => below(&ANY.to_string(), &BELOW.to_string()),
        _ => ANY.into(),
    }
}
