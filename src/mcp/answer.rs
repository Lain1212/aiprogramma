//! Ответ чужого инструмента: текст и картинка, если она есть.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;

const LONGEST: usize = 8_000;

#[derive(Debug, Default, PartialEq)]
pub struct Answer {
    pub text: String,
    pub image: Option<Vec<u8>>,
    pub failed: bool,
}

pub fn read(result: &Value) -> Answer {
    let mut answer = Answer { failed: result["isError"] == true, ..Answer::default() };
    let (mut parts, mut extra) = (Vec::new(), 0);
    for item in result["content"].as_array().into_iter().flatten() {
        let said = |name: &str| item[name].as_str().unwrap_or_default();
        match said("type") {
            "text" => parts.push(said("text").to_owned()),
            "image" if answer.image.is_some() => extra += 1,
            "image" => match STANDARD.decode(said("data").trim()) {
                Ok(bytes) => answer.image = Some(bytes),
                Err(_) => parts.push("[Картинка повреждена]".into()),
            },
            "audio" => parts.push("[Звук: приложение его не проигрывает]".into()),
            "resource_link" => parts.push(format!("[{}: {}]", said("name"), said("uri"))),
            "resource" => {
                let inner = &item["resource"];
                let uri = inner["uri"].as_str().unwrap_or_default();
                parts.push(match inner["text"].as_str() {
                    Some(text) => format!("[{uri}]\n{text}"),
                    None => format!("[Файл {uri}, это не текст]"),
                });
            }
            _ => (),
        }
    }
    parts.retain(|part| !part.trim().is_empty());
    if parts.is_empty() && !result["structuredContent"].is_null() {
        parts.push(result["structuredContent"].to_string());
    }
    if extra > 0 {
        parts.push(format!("[Картинок в ответе больше, не показано: {extra}]"));
    }
    answer.text = crate::text::clip_middle(parts.join("\n").trim(), LONGEST);
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_kind_of_content_becomes_text_or_a_picture() {
        let answer = read(&json!({"isError":true,"structuredContent":{"a":1},"content":[
            {"type":"text","text":"раз"},{"type":"image","data":"AQI=","mimeType":"image/png"},
            {"type":"image","data":"AQI="},{"type":"resource_link","name":"лог","uri":"file:///a"},
            {"type":"resource","resource":{"uri":"x://1","text":"два"}},
            {"type":"resource","resource":{"uri":"x://2","blob":"AA=="}},{"type":"новое"}]}));
        assert_eq!(answer.image, Some(vec![1, 2]));
        assert!(answer.failed);
        assert_eq!(answer.text, "раз\n[лог: file:///a]\n[x://1]\nдва\n[Файл x://2, это не текст]\n[Картинок в ответе больше, не показано: 1]");
        assert_eq!(read(&json!({"structuredContent":{"a":1}})).text, "{\"a\":1}");
        let long = read(&json!({"content":[{"type":"text","text":"я".repeat(50_000)}]}));
        assert!(long.text.chars().count() < LONGEST + 100 && long.text.contains("пропущено"));
        assert_eq!(read(&json!({})), Answer::default());
    }
}
