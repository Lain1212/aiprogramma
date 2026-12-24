pub struct Source<'a> {
    pub name: Option<String>,
    pub text: &'a str,
}

pub const ABSENT: &str = "[этого в прочитанном нет]";
const UNPROVEN: &str = "[Дословных цитат нет, вывод не сверен с прочитанным]";

pub fn checked(report: &str, known: &str, read: &[Source]) -> String {
    if read.is_empty() {
        return report.to_owned();
    }
    let texts: Vec<_> = read.iter().map(|source| words(source.text)).collect();
    let known = words(known);
    let (mut out, mut from, mut proven) = (String::new(), 0, false);
    for (start, end) in quotes(report) {
        let quote = &report[start..end];
        out.push_str(&report[from..end]);
        from = end;
        if let Some(close) = report[end..].chars().next().filter(|c| "»”\"".contains(*c)) {
            out.push(close);
            from += close.len_utf8();
        }
        match texts.iter().position(|text| holds(text, quote)) {
            Some(at) => {
                proven = true;
                if let Some(name) = read[at].name.as_ref().filter(|name| !report.contains(*name) && !out.contains(*name)) {
                    out.push_str(&format!(" ({name})"));
                }
            }
            None if holds(&known, quote) => (),
            None => out.push_str(&format!(" {ABSENT}")),
        }
    }
    out.push_str(&report[from..]);
    if !proven && !out.contains(ABSENT) {
        out.push_str(&format!("\n{UNPROVEN}"));
    }
    out
}

fn quotes(text: &str) -> Vec<(usize, usize)> {
    let (mut found, mut open, mut depth) = (Vec::new(), None, 0);
    for (at, c) in text.char_indices() {
        let inside = at + c.len_utf8();
        match (c, open) {
            ('«', None) => (open, depth) = (Some(('»', inside)), 1),
            ('“', None) => (open, depth) = (Some(('”', inside)), 1),
            ('"', None) => (open, depth) = (Some(('"', inside)), 1),
            ('«', Some(('»', _))) => depth += 1,
            ('\n', Some(('"', _))) => open = None,
            (_, Some((close, start))) if c == close => {
                depth -= 1;
                if depth == 0 {
                    found.push((start, at));
                    open = None;
                }
            }
            _ => (),
        }
    }
    found.retain(|(start, end)| text[*start..*end].contains(char::is_alphanumeric));
    found
}

fn holds(text: &[String], quote: &str) -> bool {
    let quote = quote.replace("...", "…");
    quote.split('…').map(words).filter(|part| !part.is_empty()).all(|part| {
        text.windows(part.len()).any(|window| window == part)
    })
}

fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let (mut word, mut gap) = (String::new(), String::new());
    for c in text.chars().chain([' ']) {
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase().map(|c| if c == 'ё' { 'е' } else { c }));
            continue;
        }
        if !word.is_empty() {
            let digits = |text: &str| text.chars().all(|c| c.is_ascii_digit());
            let thousands = word.len() == 3 && digits(&word) && [" ", "\u{a0}", "\u{202f}", "\u{2009}"].contains(&gap.as_str());
            match words.last_mut().filter(|last| thousands && digits(last)) {
                Some(last) => last.push_str(&word),
                None => words.push(word.clone()),
            }
            word.clear();
            gap.clear();
        }
        gap.push(c);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(report: &str, texts: &[(&str, &str)]) -> String {
        let read: Vec<_> =
            texts.iter().map(|(name, text)| Source { name: Some((*name).into()), text }).collect();
        checked(report, "Цена чая в файле «Прайс 2026»", &read)
    }

    #[test]
    fn a_real_quote_gets_its_source() {
        let read = [("a.txt", "Чай — 1 290 ₽\nкофе 250"), ("b.txt", "чай 90")];
        assert_eq!(told("Чай дешевле: «чай 90».", &read), "Чай дешевле: «чай 90» (b.txt).");
        assert_eq!(told("В a.txt «Чай — 1290 ₽»", &read), "В a.txt «Чай — 1290 ₽»");
        assert_eq!(told("«чай 90» и ещё раз «чай 90»", &read), "«чай 90» (b.txt) и ещё раз «чай 90»");
    }

    #[test]
    fn an_invented_quote_is_marked() {
        let read = [("a.txt", "чай 1000 рублей")];
        assert_eq!(told("a.txt: «чай 100»", &read), format!("a.txt: «чай 100» {ABSENT}"));
        assert_eq!(told("a.txt: \"чай 1000\", «Кофе 5»", &read), format!("a.txt: \"чай 1000\", «Кофе 5» {ABSENT}"));
    }

    #[test]
    fn a_shortened_quote_and_nested_marks_are_fine() {
        let read = [("a.txt", "Магазин «Чай и кофе» открыт с девяти утра до позднего вечера")];
        let same = "a.txt: «Магазин «Чай и кофе» открыт … до позднего вечера»";
        assert_eq!(told(same, &read), same);
    }

    #[test]
    fn words_of_the_task_are_neither_proof_nor_a_lie() {
        let report = "В «Прайс 2026» чая нет";
        assert_eq!(told(report, &[("a.txt", "кофе")]), format!("{report}\n{UNPROVEN}"));
        assert_eq!(told(report, &[]), report);
    }
}
