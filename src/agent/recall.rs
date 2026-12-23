//! Прошлые чаты не должны уйти к чужим: когда о поиске в них и об адресах лучше спросить самого пользователя.
use super::{
    Agent, Env, Output, context, foreign, given,
    kinds::{self, Mark, RECALL},
    tools::Tool,
};
use crate::{
    archive::Wish,
    browser::{Action, Request},
    storage::{ChatMessage, ChatThread, Outcome},
};

const STRANGERS: &str = "Помощник только что читал чужой текст, а теперь хочет заглянуть в ваши прошлые чаты";
const AWAY: &str = "Этого адреса вы не называли, а помощник помнит записи из ваших прошлых чатов. С адресом могут уйти и они";

/// Команды, которые ходят в сеть и без полного адреса.
const NETWORK: [&str; 8] =
    ["curl", "wget", "iwr", "irm", "invoke-webrequest", "invoke-restmethod", "webclient", "httpclient"];

impl Agent {
    pub(super) fn recall(&mut self, chat: &ChatThread, env: &Env, query: String, number: Option<usize>) {
        let news = self.archive.news(&chat.id, env.others.into_iter().flatten());
        let job = self.archive.job(&chat.id, news, Wish { query, number });
        self.work(move |_| job().map(Output::text));
    }
}

/// Почему об этом действии нужно спросить даже в режиме «Сам».
pub(super) fn guard(tool: &Tool, messages: &[ChatMessage]) -> Option<&'static str> {
    let unknown = |url: &str| !here(url) && !given(messages, url);
    let away = match tool {
        Tool::Recall { .. } => {
            let task = &messages[context::task(messages).min(messages.len())..];
            return used(task, strange).then_some(STRANGERS);
        }
        Tool::Page { url, .. } | Tool::Site { url } | Tool::Browse(Request { action: Action::Open { url }, .. }) => {
            unknown(url)
        }
        Tool::Command { command, .. } => {
            let urls = addresses(command);
            urls.iter().any(|url| unknown(url)) || urls.is_empty() && networks(command)
        }
        _ => false,
    };
    (away && used(messages, |name| name == RECALL)).then_some(AWAY)
}

/// Инструменты, которые показывают модели чужой текст.
fn strange(name: &str) -> bool {
    use Mark::{Eye, Globe, Helpers, Keyboard, Pointer, Window};
    foreign::named(name) || matches!(kinds::of(name).mark, Globe | Helpers | Eye | Window | Pointer | Keyboard)
}

fn used(messages: &[ChatMessage], fits: impl Fn(&str) -> bool) -> bool {
    let calls = || messages.iter().flat_map(|message| &message.calls);
    let results = messages.iter().filter_map(|message| message.tool.as_ref());
    results
        .filter(|result| result.outcome != Outcome::Denied)
        .any(|result| calls().any(|call| call.id == result.call_id && fits(&call.name)))
}

/// Этот же компьютер: отсюда ничего не уходит.
fn here(url: &str) -> bool {
    ["localhost", "127.0.0.1", "[::1]"].contains(&crate::web::site(url).as_str())
}

fn addresses(command: &str) -> Vec<&str> {
    let parts = command.split(|c: char| c.is_whitespace() || "'\"`<>|;,()".contains(c));
    parts
        .filter_map(|part| {
            let (before, _) = part.split_once("://")?;
            let scheme = before.trim_end_matches(|c: char| c.is_ascii_alphabetic()).len();
            Some(&part[scheme..]).filter(|url| !url.to_lowercase().starts_with("file:"))
        })
        .collect()
}

fn networks(command: &str) -> bool {
    let command = command.to_lowercase();
    command.split(|c: char| !c.is_alphanumeric() && c != '-').any(|word| NETWORK.contains(&word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_found_inside_commands() {
        let found = addresses("iwr -Uri='https://a.ru/x?q=1' ; start file:///C:/a.txt; echo (http://b.ru)");
        assert_eq!(found, ["https://a.ru/x?q=1", "http://b.ru"]);
        assert!(networks("curl.exe a.ru") && networks("(New-Object Net.WebClient)") && !networks("echo curly"));
        assert!(here("http://localhost:3000/a") && !here("http://1.2.3.4/") && !here("https://localhost.ru"));
    }
}
