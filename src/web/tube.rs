use super::direct;
use anyhow::{Context, Result, ensure};
use reqwest::Url;
use serde_json::Value;

const SITE: &str = "https://www.youtube.com";
const CHANNELS: &str = "EgIQAg==";

#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub title: String,
    pub url: String,
}

/// Первое видео по запросу или самое новое на канале с таким названием.
pub fn video(query: &str, latest: bool) -> Result<Video> {
    let query = query.trim();
    ensure!(!query.is_empty(), "Не хватает поля query");
    if latest && let Some(video) = newest(query)? {
        return Ok(video);
    }
    let found = results(query, None)?;
    first(&found, &["videoRenderer", "lockupViewModel"])
        .and_then(described)
        .with_context(|| format!("На YouTube ничего не нашлось по запросу «{query}»"))
}

fn newest(name: &str) -> Result<Option<Video>> {
    let found = results(name, Some(CHANNELS))?;
    let channel = first(&found, &["channelRenderer"]).and_then(|found| found["channelId"].as_str());
    let Some(id) = channel else { return Ok(None) };
    let mut feed = Url::parse(&format!("{SITE}/feeds/videos.xml"))?;
    feed.query_pairs_mut().append_pair("channel_id", id);
    if let Some(video) = direct::fetch(feed.as_str()).ok().and_then(|(_, feed)| fresh(&feed)) {
        return Ok(Some(video));
    }
    let page = data(&direct::fetch(&format!("{SITE}/channel/{id}/videos"))?.1)?;
    Ok(first(&page, &["lockupViewModel", "videoRenderer"]).and_then(described))
}

// Короткие ролики в ленте идут вперемешку с обычными, их просят редко.
fn fresh(feed: &str) -> Option<Video> {
    feed.split("<entry>").skip(1).find_map(|entry| {
        let url = entry.split_once("rel=\"alternate\" href=\"")?.1.split_once('"')?.0;
        let title = direct::line(direct::between(entry, "title")?);
        url.starts_with(&format!("{SITE}/watch?")).then(|| Video { title, url: direct::line(url) })
    })
}

fn results(query: &str, filter: Option<&str>) -> Result<Value> {
    let mut url = Url::parse(&format!("{SITE}/results"))?;
    url.query_pairs_mut().append_pair("search_query", query);
    if let Some(filter) = filter {
        url.query_pairs_mut().append_pair("sp", filter);
    }
    data(&direct::fetch(url.as_str())?.1)
}

fn data(page: &str) -> Result<Value> {
    let (_, rest) = page.split_once("var ytInitialData = ").context("YouTube не показал результаты")?;
    let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
    values.next().and_then(Result::ok).context("YouTube не показал результаты")
}

fn first<'a>(value: &'a Value, names: &[&str]) -> Option<&'a Value> {
    match value {
        Value::Object(fields) => names
            .iter()
            .find_map(|name| fields.get(*name))
            .or_else(|| fields.values().find_map(|field| first(field, names))),
        Value::Array(items) => items.iter().find_map(|item| first(item, names)),
        _ => None,
    }
}

fn described(found: &Value) -> Option<Video> {
    let id = found["videoId"].as_str().or(found["contentId"].as_str())?;
    let old = found["title"]["runs"][0]["text"].as_str();
    let title = old.or(found["metadata"]["lockupMetadataViewModel"]["title"]["content"].as_str())?;
    let plain = id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
    plain.then(|| Video { title: title.to_owned(), url: format!("{SITE}/watch?v={id}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_video_is_taken_from_the_page() {
        let page = r#"<script>var ytInitialData = {"a":{"items":[{"adSlotRenderer":{"x":1}},
            {"videoRenderer":{"videoId":"xtxjm7ciwmc","title":{"runs":[{"text":"Группа \"крови\""}]}}},
            {"videoRenderer":{"videoId":"RcQuuvMHbOM","title":{"runs":[{"text":"Другая"}]}}}]}};</script>"#;
        let video = first(&data(page).unwrap(), &["videoRenderer"]).and_then(described).unwrap();
        assert_eq!(video.title, "Группа \"крови\"");
        assert_eq!(video.url, "https://www.youtube.com/watch?v=xtxjm7ciwmc");
        assert!(data("<html>Подтвердите, что вы не робот</html>").is_err());
        let strange = serde_json::json!({"videoId":"a\" & calc.exe","title":{"runs":[{"text":"x"}]}});
        assert!(described(&strange).is_none());
    }

    #[test]
    fn the_newest_ordinary_video_is_taken_from_the_feed() {
        let feed = r#"<feed><title>Канал</title><link rel="alternate" href="https://www.youtube.com/channel/UC1"/>
            <entry><title>Короткий</title><link rel="alternate" href="https://www.youtube.com/shorts/aaaaaaaaaaa"/></entry>
            <entry><title>GTA 6 &amp; я #19</title><link rel="alternate" href="https://www.youtube.com/watch?v=qePN49tL7vk"/></entry>
            <entry><title>Старое</title><link rel="alternate" href="https://www.youtube.com/watch?v=UcJWX_jYn5M"/></entry></feed>"#;
        let video = fresh(feed).unwrap();
        assert_eq!((video.title.as_str(), video.url.as_str()), ("GTA 6 & я #19", "https://www.youtube.com/watch?v=qePN49tL7vk"));
        assert!(fresh("<feed></feed>").is_none());
    }

    #[test]
    #[ignore = "ходит в интернет"]
    fn live_search_of_videos() {
        let song = video("кино группа крови", false).unwrap();
        assert!(song.title.to_lowercase().contains("крови"), "{song:?}");
        let last = video("Kuplinov Play", true).unwrap();
        println!("{song:?}\n{last:?}");
    }
}
