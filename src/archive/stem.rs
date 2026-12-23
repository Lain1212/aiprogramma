//! Слова для поиска: без окончаний, без регистра и без тех, что есть в любом разговоре.
//!
//! Русские окончания отрезаются по правилам Snowball: http://snowball.tartarus.org/algorithms/russian/stemmer.html

const VOWELS: &str = "аеиоуыэюя";
const IDLE: &str = "а без бы был была были было быть в вам вас ваш во вот все всё вы где да для до его ее если есть еще \
    же за и из или им их к как ко когда кто ли мне мной можно мой мы на над надо нам нас наш не него нее нет ни них но \
    ну о об он она они оно от по под при про с со так там те тебе тебя то тоже той только том тот ты у уже чем что \
    чтобы эта эти это этой этом этот я \
    a an and are as at be by for from in is it of on or that the this to was with you";

const GERUND_A: &str = "в вши вшись";
const GERUND: &str = "ив ивши ившись ыв ывши ывшись";
const ADJECTIVE: &str = "ее ие ые ое ими ыми ей ий ый ой ем им ым ом его ого ему ому их ых ую юю ая яя ою ею";
const PARTICIPLE_A: &str = "ем нн вш ющ щ";
const PARTICIPLE: &str = "ивш ывш ующ";
const VERB_A: &str = "ла на ете йте ли й л ем н ло но ет ют ны ть ешь нно";
const VERB: &str = "ила ыла ена ейте уйте ите или ыли ей уй ил ыл им ым ен ило ыло ено ят ует уют ит ыт ены ить ыть ишь ую ю";
const NOUN: &str = "а ев ов ие ье е иями ями ами еи ии и ией ей ой ий й иям ям ием ем ам ом о у ах иях ях ы ь ию ью ю ия ья я";

/// Слово текста: где оно начинается и какое.
pub fn tokens(text: &[char]) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut inside = false;
    for (at, c) in text.iter().enumerate() {
        let part = c.is_alphanumeric();
        if part && !inside {
            found.push((at, String::new()));
        }
        if let Some((_, word)) = found.last_mut().filter(|_| part) {
            word.extend(c.to_lowercase().map(|c| if c == 'ё' { 'е' } else { c }));
        }
        inside = part;
    }
    found
}

/// Основа слова. `None` — искать по такому слову бесполезно.
pub fn stem(word: &str) -> Option<&str> {
    let long = word.chars().nth(1).is_some() || word.contains(|c: char| c.is_numeric());
    if !long || IDLE.split_whitespace().any(|idle| idle == word) {
        return None;
    }
    if word.contains(|c: char| ('а'..='я').contains(&c)) {
        return Some(russian(word));
    }
    let plural = word.len() > 3 && word.is_ascii() && word.ends_with('s') && !word.ends_with("ss");
    Some(if plural { &word[..word.len() - 1] } else { word })
}

fn after(word: &str, from: usize, fits: impl Fn(char) -> bool) -> usize {
    word[from..].char_indices().find(|(_, c)| fits(*c)).map_or(word.len(), |(at, c)| from + at + c.len_utf8())
}

fn vowel(c: char) -> bool {
    VOWELS.contains(c)
}

/// Отрезает самое длинное из окончаний. Те, что в `shy`, бывают только после «а» и «я».
fn cut<'a>(word: &'a str, from: usize, shy: &str, free: &str) -> Option<&'a str> {
    let tail = word.get(from..)?;
    let before = |end: &str| tail.strip_suffix(end);
    let free = free.split_whitespace().filter(|end| before(end).is_some());
    let shy = shy.split_whitespace().filter(|end| before(end).is_some_and(|rest| rest.ends_with(['а', 'я'])));
    let end = free.chain(shy).max_by_key(|end| end.len())?;
    word.strip_suffix(end)
}

fn russian(word: &str) -> &str {
    let open = after(word, 0, vowel);
    let near = after(word, open, |c| !vowel(c));
    let far = after(word, after(word, near, vowel), |c| !vowel(c));
    let trim = |word, ends| cut(word, open, "", ends).unwrap_or(word);
    let mut left = cut(word, open, GERUND_A, GERUND).unwrap_or_else(|| {
        let left = trim(word, "ся сь");
        let adjective = cut(left, open, "", ADJECTIVE);
        let adjective = adjective.map(|left| cut(left, open, PARTICIPLE_A, PARTICIPLE).unwrap_or(left));
        let verb = || cut(left, open, VERB_A, VERB);
        adjective.or_else(verb).unwrap_or_else(|| trim(left, NOUN))
    });
    left = trim(left, "и");
    left = cut(left, far, "", "ост ость").unwrap_or(left);
    left = trim(left, "ейш ейше");
    match cut(left, open, "", "нн") {
        Some(_) => &left[..left.len() - 'н'.len_utf8()],
        None => trim(left, "ь"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_of_a_word_share_a_stem() {
        for forms in [
            "отчет отчета отчетом отчеты отчетов отчетах",
            "важная важный важного важными",
            "презентация презентацию презентаций презентации",
            "работать работал работали работает",
            "договор договора договору договоры",
            "сделанный сделанная сделанного",
            "готовность готовности",
            "reports report",
        ] {
            let stems: Vec<_> = forms.split(' ').map(|word| stem(word).unwrap()).collect();
            assert!(stems.iter().all(|stem| *stem == stems[0]), "{stems:?}");
        }
        for (word, expected) in [
            ("вагонов", "вагон"),
            ("важнейшими", "важн"),
            ("валяется", "валя"),
            ("вероятностью", "вероятн"),
            ("по-русски", "по-русск"),
            ("вс", "вс"),
        ] {
            assert_eq!(stem(word), Some(expected));
        }
        assert_eq!((stem("что"), stem("я"), stem("7"), stem("glass")), (None, None, Some("7"), Some("glass")));
    }

    #[test]
    fn words_know_their_places() {
        let text: Vec<char> = "Ёлка, 2 шт. (PDF)".chars().collect();
        let words = [(0, "елка".to_owned()), (6, "2".into()), (8, "шт".into()), (13, "pdf".into())];
        assert_eq!(tokens(&text), words);
        assert!(tokens(&[]).is_empty());
    }
}
