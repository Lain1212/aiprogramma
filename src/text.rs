pub fn clip(text: &str, n: usize) -> String {
    let mut out: String = text.chars().take(n).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

/// Конец текста.
pub fn tail(text: &str, n: usize) -> &str {
    let from = n.checked_sub(1).and_then(|n| text.char_indices().rev().nth(n));
    from.map_or(text, |(at, _)| &text[at..])
}

pub fn clip_middle(text: &str, n: usize) -> String {
    let count = text.chars().count();
    if count <= n {
        return text.to_owned();
    }
    let head = n * 2 / 5;
    let tail = n - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}\n[… пропущено {} символов …]\n{end}", count - n)
}

#[cfg(test)]
mod tests {
    #[test]
    fn clips_on_character_boundaries() {
        assert_eq!(super::clip("Привет", 3), "При…");
        assert_eq!(super::clip("Привет", 6), "Привет");
        assert_eq!((super::tail("Привет", 3), super::tail("Привет", 9)), ("вет", "Привет"));
        let s = super::clip_middle(&"я".repeat(100), 10);
        assert!(s.starts_with("яяяя\n") && s.ends_with("\nяяяяяя") && s.contains("90"));
    }
}
