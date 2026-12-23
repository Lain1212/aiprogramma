//! Настройки серверов в общепринятом виде `mcpServers`. Разбор терпимый: их копируют из чужих инструкций.
use super::{line, program::fill};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Command,
};

const HIDDEN: &str = "•••";
const NAME: usize = 60;

#[derive(Clone, Default, PartialEq)]
pub struct Config {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub on: bool,
    /// Пользователь разрешил этому серверу работать без вопросов.
    pub trusted: bool,
    /// Инструменты, которые пользователь выключил.
    pub off: BTreeSet<String>,
    /// Поля других программ. Нам они не нужны, но пропасть из файла не должны.
    rest: Map<String, Value>,
}

/// В `env` и `headers` лежат ключи, поэтому в журнал настройки попадают без значений.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    }
}

fn pairs(value: Value) -> BTreeMap<String, String> {
    let Value::Object(map) = value else { return BTreeMap::new() };
    map.into_iter().filter_map(|(name, value)| Some((name, text(&value)?))).collect()
}

fn list(value: Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().filter_map(text).collect(),
        Value::String(line) => line.split_whitespace().map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

impl Config {
    pub fn read(value: Value) -> Result<Self> {
        let Value::Object(mut rest) = value else { bail!("Настройки сервера должны быть в фигурных скобках") };
        let mut take = |names: &[&str]| {
            let found: Vec<_> = names.iter().filter_map(|name| rest.remove(*name)).collect();
            found.into_iter().find(|value| !value.is_null()).unwrap_or_default()
        };
        let said = |value: Value| text(&value).unwrap_or_default().trim().to_owned();
        let mut config = Self {
            command: said(take(&["command"])),
            args: list(take(&["args"])),
            env: pairs(take(&["env"])),
            cwd: said(take(&["cwd"])),
            url: said(take(&["url", "serverUrl", "httpUrl"])),
            headers: pairs(take(&["headers"])),
            on: take(&["disabled"]) != true,
            trusted: take(&["trusted"]) == true,
            off: list(take(&["disabledTools"])).into_iter().collect(),
            rest: Map::new(),
        };
        config.on &= take(&["enabled"]) != false;
        take(&["type", "transport"]);
        config.rest = rest;
        // Команду иногда пишут одной строкой: "npx -y пакет".
        if let Some((program, line)) = config.command.split_once(' ')
            && config.args.is_empty()
            && !program.contains(['/', '\\', '"'])
        {
            config.args = line.split_whitespace().map(str::to_owned).collect();
            config.command = program.to_owned();
        }
        ensure!(!config.command.is_empty() || !config.url.is_empty(), "В настройках сервера нет ни command, ни url");
        let web = config.url.starts_with("http://") || config.url.starts_with("https://");
        ensure!(web || config.url.is_empty(), "Адрес сервера должен начинаться с http:// или https://");
        Ok(config)
    }

    pub fn write(&self) -> Value {
        let mut out = self.rest.clone();
        let mut put = |name: &str, value: Value| {
            let empty = match &value {
                Value::String(text) => text.is_empty(),
                Value::Array(items) => items.is_empty(),
                Value::Object(map) => map.is_empty(),
                other => *other == false,
            };
            if !empty {
                out.insert(name.into(), value);
            }
        };
        put("command", json!(self.command));
        put("args", json!(self.args));
        put("env", json!(self.env));
        put("cwd", json!(self.cwd));
        put("url", json!(self.url));
        put("headers", json!(self.headers));
        put("disabled", json!(!self.on));
        put("trusted", json!(self.trusted));
        put("disabledTools", json!(self.off));
        Value::Object(out)
    }

    /// Что именно запустится: одна и та же строка у одинаковых серверов.
    pub fn print(&self) -> String {
        let what = json!([self.command, self.args, self.env, self.cwd, self.url, self.headers]);
        Sha256::digest(what.to_string()).iter().take(12).map(|byte| format!("{byte:02x}")).collect()
    }

    /// Полная команда для пользователя. Ключи заменены точками.
    pub fn describe(&self) -> String {
        let quoted = |word: &String| if word.contains(' ') { format!("\"{word}\"") } else { word.clone() };
        let mut line = if self.url.is_empty() { quoted(&self.command) } else { self.url.clone() };
        for arg in &self.args {
            line.push(' ');
            line.push_str(&quoted(arg));
        }
        for (name, value) in self.env.iter().chain(&self.headers) {
            let hidden = self.headers.contains_key(name) || private(name, value);
            line.push_str(&format!("\n{name}: {}", if hidden { HIDDEN } else { value }));
        }
        self.hide(&line)
    }

    /// Значения, которые нельзя показывать модели и писать в журнал.
    fn secrets(&self) -> impl Iterator<Item = &str> {
        let env = self.env.iter().filter(|(name, value)| private(name, value)).map(|(_, value)| value);
        let usual = |name: &str| ["accept", "content-type", "user-agent"].contains(&name.to_lowercase().as_str());
        let headers = self.headers.iter().filter(move |(name, _)| !usual(name));
        // В "Bearer ключ" прятать нужно только сам ключ.
        let headers = headers.filter_map(|(_, value)| value.rsplit(' ').next());
        env.map(String::as_str).chain(headers).filter(|value| value.len() >= 6)
    }

    pub fn hide(&self, text: &str) -> String {
        self.secrets().fold(text.to_owned(), |text, secret| text.replace(secret, HIDDEN))
    }

    /// Те же настройки, где вместо `${…}` стоят настоящие значения.
    pub fn ready(&self, root: Option<&Path>) -> Result<Self> {
        let known = |name: &str| match name {
            "CLAUDE_PLUGIN_ROOT" => root.map(|root| root.as_os_str().to_owned()),
            "userHome" => Some(crate::paths::home().into_os_string()),
            name => std::env::var_os(name),
        };
        let one = |text: &String| fill(text, &known);
        let all = |map: &BTreeMap<String, String>| {
            map.iter().map(|(name, value)| Ok((name.clone(), one(value)?))).collect::<Result<_>>()
        };
        Ok(Self {
            command: one(&self.command)?,
            args: self.args.iter().map(one).collect::<Result<_>>()?,
            env: all(&self.env)?,
            cwd: one(&self.cwd)?,
            url: one(&self.url)?,
            headers: all(&self.headers)?,
            ..self.clone()
        })
    }

    pub fn program(&self) -> Result<Command> {
        let mut command = super::program::command(&self.command, &self.args)?;
        command.envs(&self.env);
        if !self.cwd.is_empty() {
            ensure!(Path::new(&self.cwd).is_dir(), "Нет папки {}, в которой должен работать сервер", self.cwd);
            command.current_dir(&self.cwd);
        }
        Ok(command)
    }

    /// Что запускается. У `npx` и `uvx` это первое слово, дальше идут настройки самого сервера.
    fn package(&self) -> Option<&str> {
        const TAKES: [&str; 6] = ["--from", "--package", "-p", "--python", "--with", "--index-url"];
        let after = |at: usize| at.checked_sub(1).is_some_and(|at| TAKES.contains(&self.args[at].as_str()));
        let mut words = self.args.iter().enumerate().filter(|(at, word)| !word.starts_with('-') && !after(*at));
        let stem = Path::new(&self.command).file_stem().map(|stem| stem.to_string_lossy().to_lowercase());
        let named = |(_, word): &(usize, &String)| word.contains(char::is_alphabetic);
        let found = match stem.as_deref() {
            Some("npx" | "uvx" | "bunx" | "dnx") => words.find(named),
            _ => words.rfind(named),
        };
        found.map(|(_, word)| word.as_str())
    }

    fn guess(&self) -> String {
        let site = reqwest::Url::parse(&self.url).ok();
        let host = site.as_ref().and_then(|url| url.host_str());
        let package = self.package();
        let whole = host.or(package).unwrap_or(&self.command);
        let last = whole.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(whole);
        let name = last.split('@').next().unwrap_or(last);
        let extra = ["mcp-", "server-", "for-"];
        let short = extra.iter().fold(name, |name, word| name.trim_start_matches(word)).trim_end_matches("-mcp");
        if short.is_empty() { "server".into() } else { short.into() }
    }
}

/// Похоже ли значение на ключ. Пути и обычные настройки модели нужны, их прятать нельзя.
fn private(name: &str, value: &str) -> bool {
    const WORDS: [&str; 7] = ["KEY", "TOKEN", "SECRET", "PASS", "AUTH", "COOKIE", "CREDENTIAL"];
    let name = name.to_uppercase();
    let random = value.len() >= 20
        && !value.contains(['/', '\\', ' ', '.', ':'])
        && value.contains(|c: char| c.is_ascii_digit())
        && value.contains(|c: char| c.is_ascii_alphabetic());
    WORDS.iter().any(|word| name.contains(word)) || random
}

/// Разбирает вставленный кусок: с внешними скобками и без, с комментариями, для любой программы.
pub fn parse(text: &str) -> Result<BTreeMap<String, Config>> {
    let whole = text;
    let text = clean(text);
    ensure!(!text.is_empty(), "Вставьте настройки сервера из его инструкции");
    if text.split_whitespace().count() == 1 && (text.starts_with("http://") || text.starts_with("https://")) {
        let config = Config::read(json!({"url":text}))?;
        return Ok(BTreeMap::from([(config.guess(), config)]));
    }
    if let Some((name, config)) = line::read(whole).filter(|_| !text.starts_with('{')) {
        let config = Config::read(config)?;
        return Ok(BTreeMap::from([(if name.is_empty() { config.guess() } else { name }, config)]));
    }
    let text = match (text.find('{'), text.rfind('}')) {
        (Some(from), Some(to)) if from < to && !text.starts_with('"') => text[from..=to].to_owned(),
        _ if text.starts_with('{') => text,
        _ if text.starts_with('"') => format!("{{{text}}}"),
        _ => bail!("Это не похоже на настройки сервера. Вставьте из его инструкции кусок с mcpServers, команду или адрес"),
    };
    let value = serde_json::from_str(&text).map_err(|e| {
        anyhow!("Не получилось разобрать строку {}. Скопируйте кусок ещё раз, целиком, вместе со скобками", e.line())
    })?;
    let mut servers = BTreeMap::new();
    for (name, value) in unfold(value)? {
        let config = Config::read(value).with_context(|| format!("Сервер {name}"))?;
        let name = if name.is_empty() { config.guess() } else { name };
        let name = name.trim().chars().filter(|c| !c.is_control()).take(NAME).collect();
        servers.insert(name, config);
    }
    ensure!(!servers.is_empty(), "Здесь нет ни одного сервера");
    Ok(servers)
}

pub fn unfold(value: Value) -> Result<Map<String, Value>> {
    let Value::Object(mut map) = value else { bail!("Здесь нет настроек сервера") };
    if map.get("mcp").is_some_and(|inner| inner["servers"].is_object()) {
        map = map["mcp"].as_object().cloned().unwrap_or_default();
    }
    for name in ["mcpServers", "servers", "context_servers"] {
        if let Some(Value::Object(inner)) = map.get_mut(name) {
            return Ok(std::mem::take(inner));
        }
    }
    if ["command", "url", "serverUrl", "httpUrl"].iter().any(|name| map.get(*name).is_some_and(Value::is_string)) {
        let name = map.remove("name").as_ref().and_then(text).unwrap_or_default();
        return Ok(Map::from_iter([(name, Value::Object(map))]));
    }
    map.retain(|_, value| value.is_object());
    Ok(map)
}

/// Убирает то, чего в JSON быть не должно, но в инструкциях встречается.
pub fn clean(text: &str) -> String {
    let lines = text.trim_start_matches('\u{feff}').lines();
    let text: Vec<_> = lines.filter(|line| !line.trim_start().starts_with("```")).collect();
    let text = text.join("\n");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.trim();
    while let Some(c) = rest.chars().next() {
        if c == '"' {
            let end = ending(&rest[1..]).map_or(rest.len(), |end| end + 2);
            out.push_str(&string(&rest[..end]));
            rest = &rest[end..];
        } else if rest.starts_with("//") && !out.ends_with(':') {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
        } else if rest.starts_with("/*") {
            rest = &rest[rest.find("*/").map_or(rest.len(), |end| end + 2)..];
        } else {
            if matches!(c, '}' | ']') {
                let kept = out.trim_end().len();
                if out[..kept].ends_with(',') {
                    out.remove(kept - 1);
                }
            }
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out.trim().trim_matches(',').to_owned()
}

fn ending(text: &str) -> Option<usize> {
    let mut escaped = false;
    text.char_indices().find_map(|(at, c)| {
        let end = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        end.then_some(at)
    })
}

/// Путь Windows часто вставляют с одиночными косыми чертами: "C:\Users\me".
fn string(quoted: &str) -> String {
    let bytes = quoted.as_bytes();
    let path = bytes.len() > 5 && bytes[2] == b':' && bytes[3] == b'\\' && bytes[4] != b'\\';
    let known = if path { "\"\\" } else { "\"\\/bfnrtu" };
    let mut out = String::with_capacity(quoted.len());
    let mut chars = quoted.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '\\' {
            match chars.next_if(|next| known.contains(*next)) {
                Some(next) => out.push(next),
                None => out.push('\\'),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> (String, Config) {
        let mut found = parse(text).unwrap_or_else(|e| panic!("{e:#}\n{text}"));
        assert_eq!(found.len(), 1, "{text}");
        found.pop_first().unwrap()
    }

    #[test]
    fn a_piece_from_any_manual_is_understood() {
        let inner = r#""unity": {"command": "uvx", "args": ["--from", "pkg", "mcp"]}"#;
        for text in [
            format!("{{\"mcpServers\": {{{inner}}}}}"),
            format!("\"mcpServers\": {{{inner}}}"),
            format!("{{{inner}}}"),
            format!("{inner},"),
            format!("{{\"servers\": {{{inner}}}, \"inputs\": []}}"),
            format!("{{\"mcp\": {{\"servers\": {{{inner}}}}}}}"),
            format!("\u{feff}```json\n{{\n  // сервер\n  \"mcpServers\": {{ /* тут */ {inner}, }},\n}}\n```\n"),
        ] {
            let (name, config) = one(&text);
            assert_eq!((name.as_str(), config.command.as_str()), ("unity", "uvx"));
            assert_eq!(config.args, ["--from", "pkg", "mcp"]);
            assert!(config.on && !config.trusted);
        }
        let (name, config) = one(r#"{"type":"http","url":"http://localhost:8080/mcp","headers":{"X-Id":5}}"#);
        assert_eq!((name.as_str(), config.url.as_str()), ("localhost", "http://localhost:8080/mcp"));
        assert_eq!(config.headers["X-Id"], "5");
        assert_eq!(one("https://mcp.example.com/mcp").0, "mcp.example.com");
        let (name, config) = one(r#"{"command":"npx -y @modelcontextprotocol/server-everything@latest"}"#);
        assert_eq!((name.as_str(), config.command.as_str(), config.args.len()), ("everything", "npx", 2));
        assert_eq!(one(&format!("Добавьте в файл:\n{{{inner}}}\nи перезапустите")).0, "unity");
        assert_eq!(one("code --add-mcp '{\"name\":\"docs\",\"command\":\"npx\"}'").0, "docs");
        let (name, config) = one("npx -y @modelcontextprotocol/server-filesystem C:/Games");
        assert_eq!((name.as_str(), config.args.len()), ("filesystem", 3));
        assert_eq!(one("uvx --from mcpforunityserver mcp-for-unity --transport stdio").0, "unity");
        assert_eq!(one("claude mcp add figma --transport http https://a.ru/mcp").0, "figma");
        let (_, config) = one(r#"{"a":{"serverUrl":"https://a.ru/mcp","disabled":true}}"#);
        assert!(!config.on && config.url == "https://a.ru/mcp");
    }

    #[test]
    fn paths_and_addresses_survive_cleaning() {
        let (_, config) = one(r#"{"a":{"command":"C:\Users\new\uvx.exe","args":["http://x//y", "a\"b", "C:\\t\\n", "\d"]}}"#);
        assert_eq!(config.command, r"C:\Users\new\uvx.exe");
        assert_eq!(config.args, ["http://x//y", "a\"b", r"C:\t\n", r"\d"]);
    }

    #[test]
    fn nonsense_is_explained() {
        let why = |text: &str| format!("{:#}", parse(text).unwrap_err());
        assert!(why("").contains("Вставьте"));
        assert!(why("{\n\"a\": {\"command\" \"x\"}}").contains("строку 2"));
        assert!(why("{\"a\":{\"args\":[]}}").contains("Сервер a: В настройках сервера нет ни command, ни url"));
        assert!(why("{\"a\":{\"url\":\"ftp://a\"}}").contains("http://"));
        assert!(why("{}").contains("ни одного"));
        assert!(why("[1]").contains("не похоже") && why("подключи юнити").contains("не похоже"));
    }

    #[test]
    fn keys_are_never_shown() {
        let (_, config) = one(
            r#"{"a":{"command":"npx","args":["--key","sk-123456"],
                "env":{"API_KEY":"sk-123456","PORT":3000,"HOME_DIR":"D:/Games","ID":"abcdef0123456789abcdef"},
                "headers":{"Authorization":"Bearer qwerty"}}}"#,
        );
        for shown in [config.describe(), format!("{config:?}"), config.hide("сказал sk-123456, Bearer qwerty")] {
            assert!(!shown.contains("123456") && !shown.contains("qwerty") && shown.contains(HIDDEN), "{shown}");
        }
        let shown = config.describe();
        assert!(shown.starts_with("npx --key •••\n"), "{shown}");
        assert!(shown.contains("PORT: 3000") && shown.contains("HOME_DIR: D:/Games") && !shown.contains("abcdef"));
    }

    #[test]
    fn settings_survive_a_rewrite() {
        let text = r#"{"a":{"command":"npx","args":["x"],"timeout":60,"disabledTools":["b"],"trusted":true}}"#;
        let (_, config) = one(text);
        let value = config.write();
        assert_eq!(value["timeout"], 60);
        assert_eq!((&value["trusted"], &value["disabled"]), (&json!(true), &Value::Null));
        assert_eq!(Config::read(value).unwrap(), config);
        let other = Config { args: vec!["y".into()], ..config.clone() };
        let quiet = Config { on: false, trusted: false, ..config.clone() };
        assert!(config.print() != other.print() && config.print() == quiet.print());
    }

    #[test]
    fn a_plugin_knows_its_folder() {
        let (_, config) = one(r#"{"a":{"command":"node","args":["${CLAUDE_PLUGIN_ROOT}/server.js"]}}"#);
        assert_eq!(config.ready(Some(Path::new("/плагин"))).unwrap().args, ["/плагин/server.js"]);
        assert!(config.ready(None).is_err());
    }
}
