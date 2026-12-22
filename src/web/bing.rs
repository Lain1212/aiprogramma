use super::{Found, direct};
use anyhow::Result;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Url;

/// Обычная страница поиска: она открыта и там, где сервисы для программ не отвечают.
pub(super) fn search(query: &str) -> Result<Vec<Found>> {
    let mut url = Url::parse("https://www.bing.com/search")?;
    url.query_pairs_mut().append_pair("q", query).append_pair("setlang", "ru");
    Ok(read(&direct::fetch(url.as_str())?.1))
}

fn read(html: &str) -> Vec<Found> {
    html.split("<li class=\"b_algo\"").skip(1).filter_map(found).collect()
}

fn found(block: &str) -> Option<Found> {
    let head = direct::between(block, "h2")?;
    let href = head.split_once("href=\"")?.1.split_once('"')?.0;
    let text = direct::between(block, "p").map(direct::line).unwrap_or_default();
    let url = target(&direct::line(href))?;
    Some(Found { title: direct::line(head), url, date: String::new(), text })
}

// Ссылка ведёт через сам поиск, настоящий адрес спрятан в ней.
fn target(link: &str) -> Option<String> {
    let url = Url::parse(link).ok()?;
    if !url.host_str()?.ends_with("bing.com") {
        return Some(link.to_owned());
    }
    let (_, hidden) = url.query_pairs().find(|(name, _)| name == "u")?;
    let bytes = URL_SAFE_NO_PAD.decode(hidden.strip_prefix("a1")?.trim_end_matches('=')).ok()?;
    String::from_utf8(bytes).ok().filter(|url| url.starts_with("http"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_read_with_their_real_addresses() {
        let page = r#"<ol><li class="b_algo" data-id><div><a class="tilk" href="https://www.bing.com/x">С</a></div>
            <h2 class=""><a target="_blank" href="https://www.bing.com/ck/a?!&amp;&amp;p=1&amp;u=a1aHR0cHM6Ly93d3cuc3Jhdm5pLnJ1L3ZhbGp1dHkvdXNkLw&amp;ntb=1">Курс <strong>доллара</strong> &quot;ЦБ&quot;</a></h2>
            <div class="b_caption"><p class="b_lineclamp2"><span>1 час назад</span> · Сегодня 80&nbsp;₽</p></div></li>
            <li class="b_algo"><h2><a href="https://ya.ru/a">Без описания</a></h2></li>
            <li class="b_algo"><h2><a href="https://www.bing.com/ck/a?u=a1amF2YXNjcmlwdDox">Обман</a></h2></li>
            <li class="b_ad"><h2><a href="https://ads.ru/">Реклама</a></h2></li></ol>"#;
        let all = read(page);
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(all[0].url, "https://www.sravni.ru/valjuty/usd/");
        assert_eq!((all[0].title.as_str(), all[0].text.as_str()), ("Курс доллара \"ЦБ\"", "1 час назад · Сегодня 80 ₽"));
        assert_eq!((all[1].url.as_str(), all[1].text.as_str()), ("https://ya.ru/a", ""));
    }
}
