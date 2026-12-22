use super::address;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Url, blocking::Client, redirect::Policy};
use std::{
    io::Read,
    net::{IpAddr, ToSocketAddrs},
    time::Duration,
};

const LARGEST: u64 = 6 * 1024 * 1024;
const LITTLE: usize = 300;
const EMPTY: &str = "На странице почти нет текста: её рисует скрипт. Такую видно только в браузере";

// Имя обычного сайта может вести на роутер или другой домашний адрес.
fn home(url: &Url) -> bool {
    let place = (url.host_str().unwrap_or_default(), url.port_or_known_default().unwrap_or(443));
    place.to_socket_addrs().is_ok_and(|mut all| {
        all.any(|at| match at.ip().to_canonical() {
            IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
            IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        })
    })
}

fn allowed(url: &Url) -> bool {
    address(url.as_str()).is_ok() && !home(url)
}

/// Вид и содержимое страницы, полученной прямо с этого компьютера.
pub(super) fn fetch(url: &str) -> Result<(String, String)> {
    let url = Url::parse(url)?;
    ensure!(allowed(&url), "Это адрес домашней сети, а не сайта");
    let redirects = Policy::custom(|hop| {
        if hop.previous().len() > 6 || !allowed(hop.url()) { hop.stop() } else { hop.follow() }
    });
    let client = Client::builder()
        .user_agent(concat!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) LocalPC-Agent/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .redirect(redirects)
        .build()?;
    let request = client.get(url).header("Accept-Language", "ru,en;q=0.8");
    let answer = request.send().context("Сайт не отвечает")?;
    match answer.status().as_u16() {
        200..300 => (),
        404 | 410 => bail!("Такой страницы нет"),
        code @ (401 | 403 | 429 | 503) => bail!("Сайт не пускает программы (HTTP {code}). Такую страницу видно только в браузере"),
        code => bail!("Сайт ответил ошибкой (HTTP {code})"),
    }
    let kind = answer.headers().get("content-type").and_then(|v| v.to_str().ok());
    let kind = kind.unwrap_or("text/html").to_lowercase();
    let texts = ["text/", "json", "xml", "javascript"];
    ensure!(texts.iter().any(|t| kind.contains(t)), "Это не страница, а файл ({kind})");
    let mut bytes = Vec::new();
    answer.take(LARGEST).read_to_end(&mut bytes).context("Страница оборвалась")?;
    let body = decode(&bytes, &kind);
    Ok((kind, body))
}

/// Название и текст страницы.
pub(super) fn page(url: &str) -> Result<(String, String)> {
    let (kind, body) = fetch(url)?;
    if !kind.contains("html") {
        return Ok((String::new(), body));
    }
    let (title, text) = readable(&body);
    ensure!(text.chars().count() >= LITTLE / 3, EMPTY);
    Ok((title, text))
}

/// Текст кусочка страницы одной строкой.
pub(super) fn line(html: &str) -> String {
    strip(html, &[]).split_whitespace().filter(|word| *word != "#").collect::<Vec<_>>().join(" ")
}

fn decode(bytes: &[u8], kind: &str) -> String {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_lowercase();
    let named = [kind, &start].into_iter().find_map(|text| {
        let name = text.split_once("charset=")?.1.trim_start_matches(['"', '\'', ' ']);
        let end = name.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(name.len());
        encoding_rs::Encoding::for_label(&name.as_bytes()[..end])
    });
    named.unwrap_or(encoding_rs::UTF_8).decode(bytes).0.into_owned()
}

fn readable(html: &str) -> (String, String) {
    let title = between(html, "title").map(|text| strip(text, &[])).unwrap_or_default();
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    const EXTRA: [&str; 6] = ["nav", "header", "footer", "aside", "form", "button"];
    let body = between(html, "body").unwrap_or(html);
    let main = between(body, "main").map(|main| strip(main, &EXTRA));
    let text = main
        .filter(|text| text.chars().count() > LITTLE)
        .or_else(|| Some(strip(body, &EXTRA)).filter(|text| text.chars().count() > LITTLE))
        .unwrap_or_else(|| strip(body, &[]));
    (title, text)
}

pub(super) fn between<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = html;
    while let Some((_, tag)) = rest.split_once('<') {
        if named(tag) == (name.to_owned(), false) {
            let inside = &tag[end(tag)..];
            let close = closing(inside, name, ["title", "h2", "p"].contains(&name));
            return Some(&inside[..close.unwrap_or(inside.len())]);
        }
        rest = tag;
    }
    None
}

fn closing(html: &str, name: &str, first: bool) -> Option<usize> {
    let whole = format!("</{name}");
    let same = |at: &usize| {
        let found = html.as_bytes().get(*at..*at + whole.len());
        found.is_some_and(|found| found.eq_ignore_ascii_case(whole.as_bytes()))
    };
    let mut places = html.match_indices('<').map(|(at, _)| at).filter(same);
    if first { places.next() } else { places.next_back() }
}

fn named(tag: &str) -> (String, bool) {
    let closing = tag.starts_with('/');
    let name = tag[usize::from(closing)..].chars().take_while(char::is_ascii_alphanumeric);
    (name.map(|c| c.to_ascii_lowercase()).collect(), closing)
}

// В кавычках тоже бывает «>».
fn end(tag: &str) -> usize {
    let mut quote = None;
    for (at, c) in tag.char_indices() {
        match (quote, c) {
            (None, '>') => return at + 1,
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if q == c => quote = None,
            _ => (),
        }
    }
    tag.len()
}

fn strip(html: &str, extra: &[&str]) -> String {
    const HIDDEN: [&str; 7] = ["script", "style", "noscript", "svg", "template", "iframe", "select"];
    let mut out = String::new();
    let mut rest = html;
    while let Some((text, tag)) = rest.split_once('<') {
        push(&mut out, text);
        if let Some(comment) = tag.strip_prefix("!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        if !tag.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            out.push('<');
            rest = tag;
            continue;
        }
        let ((name, closing), end) = (named(tag), end(tag));
        rest = &tag[end..];
        if !closing && (HIDDEN.contains(&&*name) || extra.contains(&&*name)) {
            if !tag[..end].ends_with("/>") {
                rest = skip(rest, &name);
            }
            continue;
        }
        let lines = match &*name {
            "h1" | "h2" | "h3" | "h4" | "p" | "table" | "ul" | "ol" | "article" | "section" => 2,
            "br" | "div" | "tr" | "li" | "dt" | "dd" | "blockquote" | "pre" | "hr" => 1,
            _ => 0,
        };
        if lines > 0 && !out.ends_with('\n') {
            out.push('\n');
        }
        if lines > 1 {
            out.push('\n');
        }
        out.push_str(match (&*name, closing) {
            ("h1" | "h2" | "h3" | "h4", false) => "# ",
            ("li", false) => "- ",
            ("td" | "th", true) => " | ",
            _ => "",
        });
    }
    push(&mut out, rest);
    tidy(&out)
}

fn skip<'a>(html: &'a str, name: &str) -> &'a str {
    let after = |tag: &'a str| &tag[end(tag)..];
    if ["script", "style"].contains(&name) {
        return closing(html, name, true).map_or("", |at| after(&html[at..]));
    }
    let (mut rest, mut depth) = (html, 1);
    while let Some((_, tag)) = rest.split_once('<') {
        rest = tag;
        let (found, closing) = named(tag);
        if found == name {
            rest = after(tag);
            depth = if closing { depth - 1 } else { depth + 1 };
        }
        if depth == 0 {
            return rest;
        }
    }
    ""
}

fn push(out: &mut String, text: &str) {
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        spaced(out, before);
        match after.split_once(';').filter(|(name, _)| name.len() <= 8).and_then(|(name, tail)| Some((symbol(name)?, tail))) {
            Some((c, tail)) => {
                out.push(c);
                rest = tail;
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    spaced(out, rest);
}

fn spaced(out: &mut String, text: &str) {
    for c in text.chars() {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.ends_with(char::is_whitespace) {
            out.push(' ');
        }
    }
}

fn symbol(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        return char::from_u32(code.ok()?).filter(|c| !c.is_control());
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" | "ensp" | "emsp" | "thinsp" => ' ',
        "laquo" => '«',
        "raquo" => '»',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "times" => '×',
        "deg" => '°',
        "euro" => '€',
        "ldquo" => '“',
        "rdquo" => '”',
        "lsquo" => '‘',
        "rsquo" => '’',
        "minus" => '−',
        _ => return None,
    })
}

fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || ["-", "|", "#"].contains(&line) {
            gap = true;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if gap { "\n\n" } else { "\n" });
        }
        out.push_str(line);
        gap = false;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_text_of_a_page_is_left() {
        let long = "Длинный текст. ".repeat(30);
        let html = format!(
            "<!doctype html><html><head><title>Чай &amp; кофе</title><style>a>b{{}}</style></head><body>\
             <nav><ul><li>Меню</li></ul></nav><main class=\"a>b\"><h1>Чай</h1><p>Стоит <b>100</b>&nbsp;&#8381;\n  за пачку</p>\
             <script>if (a < b) {{ '</p>' }}</script><!-- <p>скрыто</p> --><ul><li>зелёный</li><li>чёрный</li></ul>\
             <table><tr><td>Вес</td><td>50 г</td></tr></table><p>{long}</p><svg><svg></svg>путь</svg></main>\
             <footer>Подвал</footer></body></html>"
        );
        let (title, text) = readable(&html);
        assert_eq!(title, "Чай & кофе");
        assert!(text.starts_with("# Чай\n\nСтоит 100 ₽ за пачку\n\n- зелёный\n- чёрный\n\nВес | 50 г |"), "{text}");
        for gone in ["Меню", "Подвал", "скрыто", "путь", "if (a"] {
            assert!(!text.contains(gone), "{gone}: {text}");
        }
    }

    #[test]
    fn a_strange_page_does_not_lose_its_text() {
        assert_eq!(readable("<body><header>Только шапка").1, "Только шапка");
        assert_eq!(strip("5 < 6 & 7 &foo; &#0;", &[]), "5 < 6 & 7 &foo; &#0;");
        assert_eq!(strip("<p", &[]), "");
        assert_eq!(strip("<script>конца нет", &[]), "");
        assert_eq!(readable(""), Default::default());
    }

    #[test]
    fn old_encodings_are_read() {
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode("<meta charset=\"windows-1251\">Привет");
        assert!(decode(&bytes, "text/html").ends_with("Привет"));
        assert!(decode(&bytes, "text/html; charset=windows-1251").ends_with("Привет"));
        assert_eq!(decode("Привет".as_bytes(), "text/plain"), "Привет");
    }

    #[test]
    fn a_site_cannot_lead_home() {
        for bad in ["http://127.0.0.1/", "http://localhost/", "http://192.168.0.1/admin"] {
            assert!(!allowed(&Url::parse(bad).unwrap()), "{bad}");
        }
        assert!(home(&Url::parse("http://192.168.0.1/").unwrap()));
    }
}
