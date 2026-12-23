//! Настройки, данные командой: `npx -y пакет`, `ИМЯ=значение uvx пакет`, `claude mcp add имя -- npx пакет`.
use serde_json::{Map, Value, json};

const RUNNERS: [&str; 19] = [
    "npx", "npm", "node", "bunx", "bun", "deno", "pnpm", "yarn", "uvx", "uv", "python", "python3", "py", "pipx",
    "docker", "podman", "dotnet", "dnx", "java",
];
const ENDINGS: [&str; 3] = [".exe", ".cmd", ".bat"];
const PROGRAMS: [&str; 5] = ["claude", "codex", "gemini", "qwen", "copilot"];

/// Имя сервера, если оно названо, и его настройки. `None`, если это не команда.
pub fn read(text: &str) -> Option<(String, Value)> {
    let whole = text.replace("\\\n", " ").replace("`\n", " ").replace("^\n", " ");
    let line = whole.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with(['#', '`']))?;
    let line = line.trim_start_matches("$ ").trim_start_matches("> ");
    let mut words = words(line);
    let before = words.iter().take_while(|word| pair(word, '=').is_some()).count();
    let mut found = Found::default();
    found.env.extend(words.drain(..before).filter_map(|word| pair(&word, '=')));
    match words.as_slice() {
        [program, mcp, add, rest @ ..] if PROGRAMS.contains(&bare(program).as_str()) && mcp == "mcp" && add == "add" => {
            found.added(rest)
        }
        [program, ..] if runs(program) => found.line = words,
        _ => return None,
    }
    let (command, args) = found.line.split_first().map_or(("", &[][..]), |(first, rest)| (first.as_str(), rest));
    let config = json!({"command":command,"args":args,"env":found.env,"url":found.url,"headers":found.headers});
    Some((found.name, config))
}

#[derive(Default)]
struct Found {
    name: String,
    line: Vec<String>,
    url: String,
    env: Map<String, Value>,
    headers: Map<String, Value>,
}

impl Found {
    /// Слова после `mcp add`: у разных программ порядок свой, но смысл ключей один.
    fn added(&mut self, words: &[String]) {
        let mut rest = words;
        while let [word, next @ ..] = rest {
            rest = next;
            let many = |sign: char| next.iter().map_while(|word| pair(word, sign)).collect::<Vec<_>>();
            let taken = match word.as_str() {
                "--" => {
                    self.line = next.to_vec();
                    return;
                }
                "-e" | "--env" => {
                    let found = many('=');
                    let count = found.len();
                    self.env.extend(found);
                    count
                }
                "-H" | "--header" => {
                    let found = many(':');
                    let count = found.len();
                    self.headers.extend(found);
                    count
                }
                "--url" => {
                    self.url = next.first().cloned().unwrap_or_default();
                    1
                }
                "--trust" => 0,
                key if key.starts_with('-') => usize::from(!key.contains('=')),
                address if address.starts_with("http://") || address.starts_with("https://") => {
                    self.url = address.to_owned();
                    0
                }
                _ if self.name.is_empty() => {
                    self.name = word.clone();
                    0
                }
                _ => {
                    self.line = std::iter::once(word).chain(next).cloned().collect();
                    return;
                }
            };
            rest = next.get(taken..).unwrap_or_default();
        }
    }
}

fn bare(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase();
    ENDINGS.iter().find_map(|ending| name.strip_suffix(ending)).unwrap_or(&name).to_owned()
}

fn runs(program: &str) -> bool {
    let name = bare(program);
    let whole = program.starts_with(['/', '~']) || program.get(1..3).is_some_and(|x| x == ":\\" || x == ":/");
    let file = ENDINGS.iter().any(|ending| program.to_lowercase().ends_with(ending));
    RUNNERS.contains(&name.as_str()) || name == "cmd" || whole || file
}

fn pair(word: &str, sign: char) -> Option<(String, Value)> {
    let (name, value) = word.split_once(sign)?;
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c));
    (plain && !name.starts_with('-') && !value.starts_with("//")).then(|| (name.to_owned(), json!(value.trim())))
}

/// Делит строку на слова, как командная строка. Косая черта — часть пути Windows, а не особый знак.
fn words(line: &str) -> Vec<String> {
    let (mut all, mut word, mut quote, mut begun) = (Vec::new(), String::new(), None, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(open) if c == open => quote = None,
            _ if c == '\\' && chars.peek() == Some(&'"') => word.extend(chars.next()),
            None if c == '"' || c == '\'' => (quote, begun) = (Some(c), true),
            None if c.is_whitespace() => {
                if begun || !word.is_empty() {
                    all.push(std::mem::take(&mut word));
                }
                begun = false;
            }
            _ => word.push(c),
        }
    }
    if begun || !word.is_empty() {
        all.push(word);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(text: &str) -> (String, String, Value) {
        let (name, config) = read(text).unwrap_or_else(|| panic!("{text}"));
        let args = config["args"].as_array().unwrap().iter().map(|x| x.as_str().unwrap());
        let line = std::iter::once(config["command"].as_str().unwrap()).chain(args).collect::<Vec<_>>().join("|");
        (name, line, config)
    }

    #[test]
    fn a_plain_command_is_enough() {
        let (name, line, _) = whole("```bash\n# запуск\n$ npx -y @scope/server \"C:\\Мои файлы\"\n```");
        assert_eq!((name.as_str(), line.as_str()), ("", r"npx|-y|@scope/server|C:\Мои файлы"));
        let (_, line, config) = whole("API_KEY='a b' uvx --from pkg \\\n  mcp");
        assert_eq!((line.as_str(), &config["env"]), ("uvx|--from|pkg|mcp", &json!({"API_KEY":"a b"})));
        assert_eq!(whole(r#""C:\Program Files\s.exe" --x"#).1, r"C:\Program Files\s.exe|--x");
        for text in ["подключи юнити", "unity", "\"@a/b\": {\"command\":\"npx\"}", "", "[1]"] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn a_command_for_another_program_is_understood() {
        let (name, line, config) =
            whole("claude mcp add --scope user --transport stdio -e KEY=1 OTHER=2 air -- cmd /c npx -y air-mcp");
        assert_eq!((name.as_str(), line.as_str()), ("air", "cmd|/c|npx|-y|air-mcp"));
        assert_eq!(config["env"], json!({"KEY":"1","OTHER":"2"}));
        let (name, line, config) =
            whole("claude mcp add --transport http docs https://a.ru/mcp --header \"Authorization: Bearer x\"");
        assert_eq!((name.as_str(), line.as_str(), &config["url"]), ("docs", "", &json!("https://a.ru/mcp")));
        assert_eq!(config["headers"], json!({"Authorization":"Bearer x"}));
        assert_eq!(whole("codex mcp add unity --url http://localhost:8080/mcp").2["url"], "http://localhost:8080/mcp");
        assert_eq!(whole("gemini mcp add -s user files npx -y pkg").1, "npx|-y|pkg");
    }
}
