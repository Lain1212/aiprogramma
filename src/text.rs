//! Мелкие операции со строками, общие для агента и интерфейса.

/// Не длиннее `n` символов, с многоточием при обрезке.
pub fn clip(text: &str, n: usize) -> String {
    let mut out: String = text.chars().take(n).collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

/// Начало и конец текста: у вывода команд важное обычно по краям.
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
        let s = super::clip_middle(&"я".repeat(100), 10);
        assert!(s.starts_with("яяяя\n") && s.ends_with("\nяяяяяя") && s.contains("90"));
    }
}
