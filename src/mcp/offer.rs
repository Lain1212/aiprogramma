//! Что из чужих инструментов видит модель. Немного — напрямую, много — через поиск:
//! маленькая модель тонет в десятках описаний, а каждое стоит токенов.
use super::{
    book::Known,
    schema::{signature, simplify, tidy},
};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};

pub const FIND: &str = "find_tools";
pub const USE: &str = "use_tool";
/// Около полутора тысяч токенов: столько же занимают все инструменты для окон.
const ROOM: usize = 6_000;
const FEW: usize = 12;
const NAME: usize = 64;
const ABOUT: usize = 300;
const FOUND: usize = 5;
const LISTED: usize = 60;

/// Инструмент сервера, каким его видит модель.
#[derive(Clone, Debug, PartialEq)]
pub struct Foreign {
    /// Имя для модели: `сервер__инструмент`.
    pub name: String,
    pub server: String,
    pub tool: String,
    pub title: String,
    pub about: String,
    pub schema: Value,
    /// Сервер обещает, что ничего не меняет. Разрешению это не замена.
    pub reads: bool,
    /// Сервер предупреждает, что может удалить или испортить.
    pub destroys: bool,
}

impl Foreign {
    fn function(&self) -> Value {
        json!({"type":"function","function":{"name":self.name,"description":self.about,"parameters":self.schema}})
    }

    fn lines(&self) -> String {
        format!("{} — {}\n{}", self.name, self.about, signature(&self.schema))
    }

    fn score(&self, words: &[String]) -> usize {
        let fields: Vec<_> = self.schema["properties"].as_object().into_iter().flat_map(|all| all.keys()).cloned().collect();
        let places = [
            (6, self.name.to_lowercase()),
            (3, self.title.to_lowercase()),
            (2, self.about.to_lowercase()),
            (1, fields.join(" ").to_lowercase()),
        ];
        let weigh = |word: &String| places.iter().filter(|(_, text)| text.contains(word)).map(|(n, _)| n).sum::<usize>();
        words.iter().map(weigh).sum()
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Offer {
    tools: Vec<Foreign>,
    servers: Vec<String>,
}

impl Offer {
    pub fn add(&mut self, server: &str, known: &Known, off: &BTreeSet<String>) {
        let mut taken: HashSet<String> = self.tools.iter().map(|tool| tool.name.clone()).collect();
        let before = self.tools.len();
        for tool in &known.tools {
            let own = tool["name"].as_str().unwrap_or_default();
            if off.contains(own) {
                continue;
            }
            let hints = &tool["annotations"];
            let title = tool["title"].as_str().or(hints["title"].as_str()).unwrap_or(own);
            let about = tool["description"].as_str().filter(|text| !text.trim().is_empty()).unwrap_or(title);
            self.tools.push(Foreign {
                name: full(server, own, &mut taken),
                server: server.to_owned(),
                tool: own.to_owned(),
                title: tidy(title, 60),
                about: tidy(about, ABOUT),
                schema: simplify(&tool["inputSchema"]),
                reads: hints["readOnlyHint"] == true,
                destroys: hints["destructiveHint"] == true,
            });
        }
        if self.tools.len() > before {
            self.servers.push(tidy(server, 40));
        }
    }

    pub fn get(&self, name: &str) -> Option<&Foreign> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    fn direct(&self) -> bool {
        let size = || self.tools.iter().map(|tool| tool.function().to_string().len()).sum::<usize>();
        self.tools.len() <= FEW && size() <= ROOM
    }

    pub fn schemas(&self) -> Vec<Value> {
        if self.direct() {
            return self.tools.iter().map(Foreign::function).collect();
        }
        let servers = crate::text::clip(&self.servers.join(", "), 200);
        let find = format!(
            "Найти инструмент подключённых программ: {servers}. Возвращает имена и параметры. Вызови сначала его, потом {USE}"
        );
        vec![
            json!({"type":"function","function":{"name":FIND,"description":find,"parameters":{"type":"object",
                "properties":{"query":{"type":"string","description":"Что нужно сделать, два-три слова по-английски"}},
                "required":["query"]}}}),
            json!({"type":"function","function":{"name":USE,"description":format!("Вызвать инструмент, который нашёл {FIND}"),
                "parameters":{"type":"object","properties":{
                    "name":{"type":"string","description":"Имя вида сервер__инструмент"},
                    "arguments":{"type":"object","description":"Его параметры"}},
                "required":["name","arguments"]}}}),
        ]
    }

    /// Без этой строки модель не вспоминает о подключённых программах и лезет в консоль.
    pub fn told(&self) -> Option<String> {
        if self.tools.is_empty() {
            return None;
        }
        let servers = crate::text::clip(&self.servers.join(", "), 200);
        let way = match self.direct() {
            true => String::new(),
            false => format!(" Нужный инструмент сначала найди через {FIND}, потом вызови через {USE}."),
        };
        Some(format!(
            "К тебе подключены программы: {servers}. Если просьба про них, работай их инструментами, а не командами и окнами.{way}"
        ))
    }

    pub fn find(&self, query: &str) -> String {
        let query = query.to_lowercase();
        let words: Vec<_> = query.split(|c: char| !c.is_alphanumeric()).map(stem).filter(|word| word.len() > 1).collect();
        let mut found: Vec<_> = self.tools.iter().map(|tool| (tool.score(&words), tool)).collect();
        found.retain(|(score, _)| *score > 0);
        found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        if !found.is_empty() {
            let shown = found.iter().take(FOUND).map(|(_, tool)| tool.lines());
            return shown.collect::<Vec<_>>().join("\n\n");
        }
        let all = self.tools.iter().take(LISTED).map(|tool| format!("{} — {}", tool.name, tidy(&tool.about, 60)));
        let more = self.tools.len().saturating_sub(LISTED);
        let rest = if more > 0 { format!("\n…и ещё {more}") } else { String::new() };
        format!("По этим словам ничего нет. Вот что есть:\n{}{rest}", all.collect::<Vec<_>>().join("\n"))
    }
}

/// Окончание слова мешает искать: creating и create — об одном.
fn stem(word: &str) -> String {
    let size = word.chars().count();
    let kept = match size {
        0..=4 => size,
        5 | 6 => size - 1,
        _ => size - 3,
    };
    word.chars().take(kept).collect()
}

fn slug(text: &str, longest: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' };
        if c != '_' || !out.ends_with('_') {
            out.push(c);
        }
    }
    out.trim_matches('_').chars().take(longest).collect()
}

fn full(server: &str, tool: &str, taken: &mut HashSet<String>) -> String {
    let server = Some(slug(server, 24)).filter(|name| !name.is_empty()).unwrap_or_else(|| "server".into());
    let tool = Some(slug(tool, NAME - 5 - server.len())).filter(|name| !name.is_empty()).unwrap_or_else(|| "tool".into());
    let name = format!("{server}__{tool}");
    let mut fresh = name.clone();
    for n in 2.. {
        if taken.insert(fresh.clone()) {
            break;
        }
        fresh = format!("{name}_{n}");
    }
    fresh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::client::Era;

    fn known(tools: Vec<Value>) -> Known {
        Known { era: Era::Legacy, tools }
    }

    fn tool(name: &str, about: &str) -> Value {
        json!({"name":name,"description":about,"inputSchema":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}})
    }

    #[test]
    fn a_few_tools_are_given_directly_and_many_through_search() {
        let mut offer = Offer::default();
        offer.add("Unity MCP", &known(vec![tool("read_console", "Logs"), tool("manage scene!", "Scenes")]), &BTreeSet::new());
        let names = |offer: &Offer| -> Vec<String> {
            offer.schemas().iter().map(|x| x["function"]["name"].as_str().unwrap().to_owned()).collect()
        };
        assert_eq!(names(&offer), ["Unity_MCP__read_console", "Unity_MCP__manage_scene"]);
        assert!(offer.told().is_some_and(|text| text.contains("Unity MCP") && !text.contains(FIND)));
        assert_eq!(offer.get("Unity_MCP__manage_scene").unwrap().tool, "manage scene!");
        let many = (0..20).map(|i| tool(&format!("do_{i}"), "Делает")).collect();
        offer.add("много", &known(many), &BTreeSet::from(["do_3".to_owned()]));
        assert_eq!(names(&offer), [FIND, USE]);
        assert!(offer.schemas()[0].to_string().contains("Unity MCP, много"));
        assert!(offer.told().is_some_and(|text| text.contains("Unity MCP, много") && text.contains(FIND)));
        assert!(offer.get("server__do_2").is_some() && offer.get("server__do_3").is_none());
        let long = known(vec![tool("a", &"слово ".repeat(5000))]);
        let mut one = Offer::default();
        one.add("x", &long, &BTreeSet::new());
        assert_eq!(names(&one), ["x__a"], "длинное описание обрезано и не мешает");
        assert_eq!((Offer::default().schemas(), Offer::default().told()), (Vec::new(), None));
    }

    #[test]
    fn search_finds_by_meaningful_parts_of_words() {
        let mut offer = Offer::default();
        let tools = vec![
            tool("manage_gameobject", "Create, modify or delete objects"),
            tool("read_console", "Get log messages"),
            tool("run_tests", "Start tests"),
        ];
        offer.add("unity", &known(tools), &BTreeSet::new());
        let found = offer.find("creating game objects");
        assert!(found.starts_with("unity__manage_gameobject — Create, modify or delete objects\n  path*: string"), "{found}");
        assert!(!found.contains("run_tests"));
        assert!(offer.find("console logs").starts_with("unity__read_console"));
        let all = offer.find("щщщ");
        assert!(all.contains("ничего нет") && all.contains("unity__run_tests — Start tests"));
    }

    #[test]
    fn names_never_clash() {
        let mut offer = Offer::default();
        let same = known(vec![tool("a.b", ""), tool("a b", ""), tool("ф", ""), tool(&"x".repeat(200), "")]);
        offer.add("s", &same, &BTreeSet::new());
        let names: Vec<_> = offer.tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names[..3], ["s__a_b", "s__a_b_2", "s__tool"]);
        assert!(names[3].len() <= NAME);
    }
}
