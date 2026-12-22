mod bing;
mod direct;
mod tube;

use crate::text;
pub use tube::video;
use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    io::Read,
    sync::Mutex,
    time::{Duration, Instant},
};

const EXA: &str = "https://mcp.exa.ai/mcp";
const PARALLEL: &str = "https://search.parallel.ai/mcp";
const LIMIT: &str = "Бесплатный лимит поиска исчерпан. Попробуйте позже";
const RESULTS: usize = 5;
const SNIPPET: usize = 500;
const PAGE_CHARS: usize = 8000;

#[derive(Debug, PartialEq)]
struct Found {
    title: String,
    url: String,
    date: String,
    text: String,
}

// Cloudflare закрывает эти сервисы для целых стран и сетей VPN. Чтобы не ждать отказа каждый раз,
// закрытый сервис десять минут не спрашиваем.
static CLOSED: Mutex<Vec<(&str, Instant)>> = Mutex::new(Vec::new());
const REFUSED: &str = "Поиск не пускает этот компьютер. Так бывает из-за страны или VPN";

fn closed(service: &str) -> bool {
    let mut list = CLOSED.lock().unwrap_or_else(|e| e.into_inner());
    list.retain(|(_, since)| since.elapsed() < Duration::from_secs(600));
    list.iter().any(|(name, _)| *name == service)
}

fn call(service: &'static str, tool: &str, arguments: Value) -> Result<String> {
    ensure!(!closed(service), REFUSED);
    let client = Client::builder()
        .user_agent(concat!("LocalPC-Agent/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .build()?;
    let response = client
        .post(service)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":tool,"arguments":arguments}}))
        .send()
        .context("Нет связи с поиском. Проверьте интернет")?;
    let status = response.status();
    ensure!(status.as_u16() != 429, LIMIT);
    if [401, 403, 451].contains(&status.as_u16()) {
        CLOSED.lock().unwrap_or_else(|e| e.into_inner()).push((service, Instant::now()));
        bail!(REFUSED);
    }
    ensure!(status.is_success(), "Поиск сейчас не отвечает (HTTP {})", status.as_u16());
    let mut body = String::new();
    response
        .take(4 * 1024 * 1024)
        .read_to_string(&mut body)
        .context("Ответ поиска оборвался")?;
    unpack(&body)
}

fn unpack(body: &str) -> Result<String> {
    let data = if body.trim_start().starts_with('{') {
        body.trim()
    } else {
        body.lines().filter_map(|l| l.strip_prefix("data:")).next_back().unwrap_or_default().trim()
    };
    let answer: Value = serde_json::from_str(data).context("Непонятный ответ поиска")?;
    let limited = |text: &str| text.to_lowercase().contains("rate limit");
    if let Some(error) = answer["error"]["message"].as_str() {
        ensure!(!limited(error), LIMIT);
        bail!("Поиск ответил ошибкой: {}", text::clip(error, 200))
    }
    let parts: Vec<_> = answer["result"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["text"].as_str())
        .collect();
    let text = parts.join("\n");
    if answer["result"]["isError"] == true {
        ensure!(!limited(&text), LIMIT);
        ensure!(!text.contains("NOT_FOUND"), "Такой страницы нет");
        bail!("Не получилось: {}", text::clip(&text, 200))
    }
    Ok(text)
}

fn read_exa(answer: &str) -> Vec<Found> {
    format!("\n{answer}")
        .split("\nTitle: ")
        .skip(1)
        .filter_map(|entry| {
            let (head, text) = entry.split_once("\nHighlights:").unwrap_or((entry, ""));
            let mut lines = head.lines();
            let title = lines.next()?.trim().to_owned();
            let mut found = Found { title, url: String::new(), date: String::new(), text: String::new() };
            for line in lines {
                if let Some(url) = line.strip_prefix("URL: ") {
                    found.url = url.trim().to_owned();
                } else if let Some(date) = line.strip_prefix("Published: ") {
                    found.date = date.trim().to_owned();
                }
            }
            found.text = text.trim().trim_end_matches("---").to_owned();
            (!found.url.is_empty()).then_some(found)
        })
        .collect()
}

fn read_parallel(answer: &str) -> Vec<Found> {
    let answer: Value = serde_json::from_str(answer).unwrap_or_default();
    let field = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_owned();
    answer["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| Found {
            title: field(v, "title"),
            url: field(v, "url"),
            date: field(v, "publish_date"),
            text: v["full_content"].as_str().map(str::to_owned).unwrap_or_else(|| {
                let parts = v["excerpts"].as_array().into_iter().flatten();
                parts.filter_map(Value::as_str).collect::<Vec<_>>().join("\n\n")
            }),
        })
        .filter(|f| !f.url.is_empty())
        .collect()
}

fn date(text: &str) -> Option<String> {
    let day = chrono::NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()?;
    Some(day.format("%d.%m.%Y").to_string())
}

fn plain(text: &str, limit: usize) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    let line: String =
        words.join(" ").chars().filter(|c| !matches!(c, '#' | '*' | '`' | '|' | '~')).collect();
    text::clip(line.trim(), limit)
}

fn list(found: &[Found]) -> String {
    let items = found.iter().take(RESULTS).enumerate().map(|(i, f)| {
        let title = plain(&f.title, 120).replace('[', "(").replace(']', ")");
        let url = f.url.replace('(', "%28").replace(')', "%29").replace(' ', "%20");
        let date = date(&f.date).map_or(String::new(), |d| format!(" · {d}"));
        let title = if title.is_empty() { &url } else { &title };
        format!("{}. [{title}]({url}){date}\n   {}", i + 1, plain(&f.text, SNIPPET))
    });
    items.collect::<Vec<_>>().join("\n\n")
}

pub fn search(query: &str) -> Result<String> {
    let query = text::clip(&query.split_whitespace().collect::<Vec<_>>().join(" "), 400);
    ensure!(!query.is_empty(), "Не хватает поля query");
    let first = call(
        EXA,
        "web_search_exa",
        json!({"query":query,"objective":query,"numResults":RESULTS}),
    )
    .map(|answer| read_exa(&answer));
    let found = match first {
        Ok(found) if !found.is_empty() => found,
        first => {
            let request = json!({"objective":query,"search_queries":[query]});
            let second = call(PARALLEL, "web_search", request).map(|answer| read_parallel(&answer));
            match second {
                Ok(found) if !found.is_empty() => found,
                second => match bing::search(&query) {
                    Ok(found) if !found.is_empty() => found,
                    _ => first.or(second)?,
                },
            }
        }
    };
    Ok(if found.is_empty() {
        "Ничего не нашлось. Попробуй другой запрос.".into()
    } else {
        list(&found)
    })
}

pub fn address(url: &str) -> Result<String> {
    let url = url.trim().trim_matches(['<', '>', '"']);
    let url = if url.contains("://") { url.to_owned() } else { format!("https://{url}") };
    let parsed = reqwest::Url::parse(&url).ok().context("Неверный адрес страницы")?;
    let host = parsed.host_str().unwrap_or_default();
    ensure!(
        matches!(parsed.scheme(), "http" | "https")
            && host.contains('.')
            && host.chars().any(char::is_alphabetic)
            && parsed.username().is_empty()
            && parsed.password().is_none(),
        "Нужен адрес обычного сайта, например https://ru.wikipedia.org"
    );
    Ok(parsed.to_string())
}

pub fn mentioned(url: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    [url.to_owned(), address(url).unwrap_or_default()].iter().any(|url| {
        let url = url.trim().to_lowercase();
        let url = url.trim_start_matches("https://").trim_start_matches("http://");
        let url = url.trim_start_matches("www.").trim_end_matches('/');
        let whole = |at: usize| {
            let before = text[..at].trim_end_matches("www.");
            !before.ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '.')
        };
        !url.is_empty() && text.match_indices(url).any(|(at, _)| whole(at))
    })
}

pub fn site(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned()))
        .unwrap_or_else(|| text::clip(url, 60))
}

pub fn page(url: &str, part: usize) -> Result<String> {
    let url = address(url)?;
    let part = part.clamp(1, 100);
    let offset = (part - 1) * PAGE_CHARS;
    let request = json!({"urls":[url],"maxCharacters":PAGE_CHARS,"offset":offset});
    if let Ok(answer) = call(EXA, "web_fetch_exa", request)
        && !answer.trim().is_empty()
    {
        return Ok(trim_page(&answer, part));
    }
    let found = call(PARALLEL, "web_fetch", json!({"urls":[url],"full_content":true}))
        .ok()
        .and_then(|answer| read_parallel(&answer).into_iter().next())
        .filter(|found| !found.text.trim().is_empty());
    let (title, whole) = match found {
        Some(found) => (found.title, found.text),
        None => direct::page(&url)?,
    };
    let piece: String = whole.chars().skip(offset).take(PAGE_CHARS).collect();
    ensure!(!piece.is_empty(), "Страница закончилась раньше");
    let more = whole.chars().nth(offset + PAGE_CHARS).is_some();
    Ok(format!("# {title}\nURL: {url}\n\n{piece}{}", next(more, part)))
}

fn next(more: bool, part: usize) -> String {
    if more {
        format!("\n\n[Это не вся страница. Дальше: open_page с тем же адресом и part={}]", part + 1)
    } else {
        String::new()
    }
}

fn trim_page(answer: &str, part: usize) -> String {
    if answer.contains("\n[Offset ") && answer.contains(" is past the end of this page") {
        return "Страница закончилась раньше, этой части нет.".into();
    }
    match answer.rfind("\n[Showing characters ") {
        Some(at) => {
            let more = answer[at..].contains("to read more");
            format!("{}{}", answer[..at].trim_end(), next(more, part))
        }
        None => answer.trim_end().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_kinds_of_answers() {
        let stream = "event: message\ndata: {\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"да\"}]},\"id\":1}\n\n";
        assert_eq!(unpack(stream).unwrap(), "да");
        assert_eq!(unpack(r#"{"result":{"content":[{"text":"а"},{"text":"б"}]}}"#).unwrap(), "а\nб");
        let missing = r#"{"result":{"content":[{"text":"Error: CRAWL_NOT_FOUND"}],"isError":true}}"#;
        assert_eq!(unpack(missing).unwrap_err().to_string(), "Такой страницы нет");
        assert!(unpack(r#"{"error":{"message":"oops"}}"#).is_err());
        let limit = unpack(r#"{"error":{"message":"You've hit the free-tier rate limit"}}"#);
        assert_eq!(limit.unwrap_err().to_string(), LIMIT);
        assert!(unpack("<html>").is_err() && unpack("").is_err());
    }

    #[test]
    fn results_become_a_clean_list_with_links() {
        let answer = "Title: Курс [ЦБ]\nURL: https://a.ru/x_(y)\nPublished: 2026-12-22T08:00:00.000Z\nAuthor: N/A\nHighlights:\n# Курс\n\n**83,2** | руб.\n\n---\n\nTitle: Второй\nURL: https://b.ru\nPublished: N/A\nAuthor: N/A\nHighlights:\nтекст";
        let found = read_exa(answer);
        assert_eq!(found.len(), 2);
        assert_eq!(
            list(&found),
            "1. [Курс (ЦБ)](https://a.ru/x_%28y%29) · 22.12.2026\n   Курс 83,2  руб.\n\n2. [Второй](https://b.ru)\n   текст"
        );
        assert!(read_exa("No results").is_empty());
        let found = read_parallel(
            r#"{"results":[{"url":"https://c.ru","title":"Т","publish_date":null,"excerpts":["раз","два"]}]}"#,
        );
        assert_eq!((found[0].text.as_str(), found[0].date.as_str()), ("раз\n\nдва", ""));
    }

    #[test]
    fn only_ordinary_sites_are_opened() {
        assert_eq!(address("habr.com/ru").unwrap(), "https://habr.com/ru");
        assert!(address("http://пример.рф").is_ok());
        for bad in ["file:///etc/passwd", "http://localhost:80", "http://127.0.0.1", "http://[::1]/", "https://a:b@c.ru", "ftp://a.ru", "", "текст"] {
            assert!(address(bad).is_err(), "{bad}");
        }
        assert_eq!(site("https://www.habr.com/ru/x"), "habr.com");
    }

    #[test]
    fn invented_addresses_are_noticed() {
        let text = "Смотри [тут](https://www.habr.com/ru/1/) и example.com.";
        assert!(mentioned("https://habr.com/ru/1", text));
        assert!(mentioned("https://example.com/", text));
        assert!(!mentioned("https://habr.com/ru/1?data=secret", text));
        assert!(!mentioned("https://evil.com/", text) && !mentioned("", text));
        assert!(!mentioned("https://evil.com", "Смотри notevil.com и my.evil.com"));
        assert!(mentioned("https://evil.com", "Смотри www.evil.com"));
        assert!(mentioned("https://a.ru/x_%28y%29", "1. [A](https://a.ru/x_%28y%29)"));
    }

    #[test]
    fn long_pages_are_read_in_parts() {
        let answer = "# T\nURL: u\n\nтекст\n\n[Showing characters 0 to 8000. Call web_fetch_exa with this URL and offset=8000 to read more.]";
        assert!(trim_page(answer, 1).ends_with("текст\n\n[Это не вся страница. Дальше: open_page с тем же адресом и part=2]"));
        assert_eq!(trim_page("# T\n\nвсё\n", 1), "# T\n\nвсё");
        assert!(trim_page("# T\n\n[Offset 8000 is past the end of this page, which has 172 characters.]", 2).contains("закончилась"));
    }

    #[test]
    #[ignore = "Needs the internet"]
    fn live_search_and_page() {
        let query = "официальный сайт игрового движка Unity документация";
        let request = json!({"query":query,"objective":query,"numResults":RESULTS});
        let exa = call(EXA, "web_search_exa", request).map(|a| read_exa(&a).len());
        let request = json!({"objective":query,"search_queries":[query]});
        let parallel = call(PARALLEL, "web_search", request).map(|a| read_parallel(&a).len());
        println!("Exa: {exa:?}\nParallel: {parallel:?}");
        let limited = |r: &Result<usize>| r.as_ref().is_err_and(|e| e.to_string() == LIMIT);
        if limited(&exa) || limited(&parallel) {
            return println!("Общий адрес GitHub исчерпал лимит, проверять нечего");
        }
        assert!(exa.unwrap() > 0 && parallel.unwrap() > 0);
        let found = search(query).unwrap();
        println!("{found}");
        assert!(found.contains("](https://") && found.lines().count() > 5);
        let page = page("https://ru.wikipedia.org/wiki/Unity_(игровой_движок)", 1).unwrap();
        println!("{}", text::clip(&page, 600));
        let (title, text) = direct::page("https://ru.wikipedia.org/wiki/Чай").unwrap();
        println!("Напрямую: {title}, {} знаков\n{}", text.chars().count(), text::clip(&text, 400));
        assert!(title.contains("Чай") && text.contains("напиток") && !text.contains("</"));
        assert!(page.contains("Unity") && page.chars().count() > 2000);
        assert!(super::page("https://habr.com/ru/net-takoy-stranicy-123/", 1).is_err());
    }
}
