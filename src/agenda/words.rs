use super::When;
use anyhow::{Context, Result, ensure};
use chrono::{
    DateTime, Datelike, Days, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday,
};

const DAY: u32 = 24 * 60;
const YEAR: u32 = 366 * DAY;
const FORMS: &str = "Напиши одним из видов: через 10 минут, завтра 18:00, 24.12.2026 09:00, каждый день 09:00, \
    по будням 10:00, каждый пн и ср 19:00, каждый час, после загрузок, раз в 5 минут, пока не случится";

const WEEK: [(Weekday, &str, &str, &str); 7] = [
    (Weekday::Mon, "пн", "понедельник", "mon"),
    (Weekday::Tue, "вт", "вторник", "tue"),
    (Weekday::Wed, "ср", "сред", "wed"),
    (Weekday::Thu, "чт", "четверг", "thu"),
    (Weekday::Fri, "пт", "пятниц", "fri"),
    (Weekday::Sat, "сб", "суббот", "sat"),
    (Weekday::Sun, "вс", "воскресен", "sun"),
];
const MONTHS: [&str; 12] = [
    "января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября",
    "ноября", "декабря",
];

fn weekday(word: &str) -> Option<Weekday> {
    let known = WEEK.iter().find(|(_, short, stem, english)| {
        let whole = word.strip_prefix(english).is_some_and(|rest| rest.is_empty() || rest.ends_with("day"));
        word == *short || word.starts_with(stem) || whole
    });
    known.map(|known| known.0)
}

fn unit(word: &str) -> Option<u32> {
    let begins = |stems: &[&str]| stems.iter().any(|stem| word.starts_with(stem));
    Some(match word {
        "полчаса" => 30,
        "день" | "дня" | "дней" | "сутки" | "суток" | "day" | "days" => DAY,
        _ if begins(&["мин", "min"]) => 1,
        _ if begins(&["час", "hour"]) => 60,
        _ if begins(&["недел", "week"]) && !word.starts_with("weekd") && !word.starts_with("weeke") => 7 * DAY,
        _ => return None,
    })
}

#[derive(Default)]
struct Heard {
    date: Option<NaiveDate>,
    time: Option<NaiveTime>,
    days: Vec<Weekday>,
    span: Option<u32>,
    again: bool,
    until: bool,
    loaded: bool,
    now: bool,
}

fn date(word: &str, today: NaiveDate) -> Option<NaiveDate> {
    let ahead = |days: u64| today.checked_add_days(Days::new(days));
    let year = || {
        let this = NaiveDate::parse_from_str(&format!("{word}.{}", today.year()), "%d.%m.%Y").ok()?;
        if this >= today { Some(this) } else { this.with_year(today.year() + 1) }
    };
    match word {
        "сегодня" | "today" => Some(today),
        "завтра" | "tomorrow" => ahead(1),
        "послезавтра" => ahead(2),
        _ if word.contains('-') => NaiveDate::parse_from_str(word, "%Y-%m-%d").ok(),
        _ => NaiveDate::parse_from_str(word, "%d.%m.%Y").ok().or_else(year),
    }
}

fn clock(word: &str) -> Option<NaiveTime> {
    ["%H:%M", "%H:%M:%S"].iter().find_map(|form| NaiveTime::parse_from_str(word, form).ok())
}

fn hear(text: &str, today: NaiveDate) -> Result<Heard> {
    let mut heard = Heard::default();
    let mut number = None;
    let text = text.to_lowercase();
    let words = text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '/'));
    for word in words.map(|word| word.trim_matches('.')).filter(|word| !word.is_empty()) {
        let whole = ["%Y-%m-%dt%H:%M", "%Y-%m-%dt%H:%M:%S"];
        let whole = whole.iter().find_map(|form| NaiveDateTime::parse_from_str(word, form).ok());
        if let Some(whole) = whole {
            (heard.date, heard.time) = (Some(whole.date()), Some(whole.time()));
        } else if word.contains(':') {
            let time = clock(word).with_context(|| format!("Непонятное время «{word}». {FORMS}"))?;
            heard.time = Some(time);
        } else if let Ok(count) = word.parse::<u32>() {
            number = Some(count);
        } else if let Some(minutes) = unit(word) {
            let more = number.take().unwrap_or(1).saturating_mul(minutes);
            heard.span = Some(heard.span.unwrap_or(0).saturating_add(more));
        } else if let Some(day) = weekday(word) {
            heard.days.push(day);
        } else if let Some(date) = date(word, today) {
            heard.date = Some(date);
        } else if word.contains('.') || word.contains('-') {
            anyhow::bail!("Непонятный день «{word}». {FORMS}");
        } else if word.starts_with("будн") || word.starts_with("weekday") {
            heard.days.extend(WEEK[..5].iter().map(|day| day.0));
            heard.again = true;
        } else if word.starts_with("выходн") || word.starts_with("weekend") {
            heard.days.extend(WEEK[5..].iter().map(|day| day.0));
            heard.again = true;
        } else if word.starts_with("ежедневн") || word == "daily" {
            heard.span = Some(DAY);
            heard.again = true;
        } else if word.starts_with("загруз") || word.starts_with("download") {
            heard.loaded = true;
        } else if matches!(word, "сейчас" | "now") {
            heard.now = true;
        } else if matches!(word, "пока" | "until") {
            heard.until = true;
        } else {
            heard.again |= word.starts_with("кажд") || matches!(word, "по" | "раз" | "every");
        }
    }
    ensure!(number.is_none(), "Непонятно, что значит «{}». {FORMS}", number.unwrap_or_default());
    heard.days.sort_by_key(Weekday::num_days_from_monday);
    heard.days.dedup();
    heard.again |= heard.days.len() > 1;
    Ok(heard)
}

pub fn parse(text: &str, now: DateTime<Local>) -> Result<When> {
    let today = now.date_naive();
    let heard = hear(text, today)?;
    if heard.loaded && !(heard.until && heard.span.is_some()) {
        return Ok(When::Loaded);
    }
    let time = || heard.time.with_context(|| format!("Не хватает времени. {FORMS}"));
    let ahead = |days: u64| today + Days::new(days);
    let span = heard.span.unwrap_or(0);
    ensure!(span <= YEAR, "Дальше года вперёд не записывается");
    if heard.again || heard.until {
        if (1..DAY).contains(&span) {
            return Ok(if heard.until { When::Check(span) } else { When::Every(span) });
        }
        ensure!(span <= DAY || !heard.days.is_empty(), "Так повторять нельзя. {FORMS}");
        return Ok(When::Days { time: time()?, days: heard.days });
    }
    if heard.now {
        return Ok(When::Once(now.with_timezone(&Utc)));
    }
    if span > 0 && (heard.time.is_none() || span % DAY != 0) {
        return Ok(When::Once(now.with_timezone(&Utc) + Duration::minutes(span.into())));
    }
    let time = time()?;
    let named = heard.days.first().and_then(|day| (1..=7).map(ahead).find(|date| date.weekday() == *day));
    let later = (span > 0).then(|| ahead((span / DAY).into()));
    let date = heard.date.or(named).or(later).unwrap_or_else(|| ahead((time <= now.time()).into()));
    let at = exact(date, time);
    ensure!(at > now.with_timezone(&Utc), "Это время уже прошло. Сейчас {}", now.format("%d.%m.%Y %H:%M"));
    Ok(When::Once(at))
}

pub fn exact(date: NaiveDate, time: NaiveTime) -> DateTime<Utc> {
    let naive = date.and_time(time);
    let found = |naive| Local.from_local_datetime(&naive).earliest();
    let local = found(naive).or_else(|| found(naive + Duration::hours(1)));
    local.map_or_else(|| naive.and_utc(), |local| local.with_timezone(&Utc))
}

fn often(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, 1) => "каждую минуту".into(),
        (1, 0) => "каждый час".into(),
        (0, minutes) => format!("раз в {minutes} мин"),
        (hours, 0) => format!("раз в {hours} ч"),
        (hours, minutes) => format!("раз в {hours} ч {minutes} мин"),
    }
}

pub fn told(when: &When, now: DateTime<Local>) -> String {
    match when {
        When::Once(at) => said(*at, now),
        When::Days { time, days } => {
            let time = time.format("%H:%M");
            let short = |day: &Weekday| WEEK[day.num_days_from_monday() as usize].1;
            match days.iter().map(short).collect::<Vec<_>>().join(", ").as_str() {
                "" => format!("каждый день в {time}"),
                "пн, вт, ср, чт, пт" => format!("по будням в {time}"),
                "сб, вс" => format!("по выходным в {time}"),
                names => format!("{names} в {time}"),
            }
        }
        When::Every(minutes) => often(*minutes),
        When::Check(minutes) => format!("{}, пока не дождусь", often(*minutes)),
        When::Loaded => "когда закончатся загрузки".into(),
    }
}

pub fn said(at: DateTime<Utc>, now: DateTime<Local>) -> String {
    let at = at.with_timezone(&Local);
    let day = match (at.date_naive() - now.date_naive()).num_days() {
        0 => "сегодня".to_owned(),
        1 => "завтра".to_owned(),
        _ => format!("{} {}", at.day(), MONTHS[at.month0() as usize]),
    };
    format!("{day} в {}", at.format("%H:%M"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Local> {
        let naive = NaiveDateTime::parse_from_str(text, "%d.%m.%Y %H:%M").unwrap();
        Local.from_local_datetime(&naive).unwrap()
    }

    #[test]
    fn time_is_understood_the_way_people_and_models_write_it() {
        let now = at("23.12.2026 12:00");
        for (words, expected) in [
            ("18:30", "сегодня в 18:30"),
            ("9:00", "завтра в 09:00"),
            ("завтра в 9:05", "завтра в 09:05"),
            ("24.12.2026 09:00", "завтра в 09:00"),
            ("2026-12-31T23:59:00", "31 декабря в 23:59"),
            ("02.01 10:00", "2 января в 10:00"),
            ("в пятницу в 20:00", "25 декабря в 20:00"),
            ("среда 11:00", "30 декабря в 11:00"),
            ("через 10 минут", "сегодня в 12:10"),
            ("через час", "сегодня в 13:00"),
            ("через полчаса", "сегодня в 12:30"),
            ("через 1 час 30 минут", "сегодня в 13:30"),
            ("через 2 дня", "25 декабря в 12:00"),
            ("через 2 дня в 09:00", "25 декабря в 09:00"),
            ("in 5 minutes", "сегодня в 12:05"),
            ("каждый день 09:00", "каждый день в 09:00"),
            ("ежедневно в 21:00", "каждый день в 21:00"),
            ("daily 09:00", "каждый день в 09:00"),
            ("раз в день 09:00", "каждый день в 09:00"),
            ("по будням 10:00", "по будням в 10:00"),
            ("weekends 10:00", "по выходным в 10:00"),
            ("каждый пн и ср 19:00", "пн, ср в 19:00"),
            ("пн, ср 19:00", "пн, ср в 19:00"),
            ("по пятницам в 18:00", "пт в 18:00"),
            ("every friday 18:00", "пт в 18:00"),
            ("каждый час", "каждый час"),
            ("раз в 5 минут", "раз в 5 мин"),
            ("раз в 5 минут, пока не случится", "раз в 5 мин, пока не дождусь"),
            ("каждый час, пока не придёт письмо", "каждый час, пока не дождусь"),
            ("каждое утро 08:00", "каждый день в 08:00"),
            ("по вечерам в 20:00", "каждый день в 20:00"),
            ("сейчас", "сегодня в 12:00"),
            ("каждые 90 минут", "раз в 1 ч 30 мин"),
            ("после загрузок", "когда закончатся загрузки"),
            ("пока не закончатся загрузки", "когда закончатся загрузки"),
            ("раз в 5 минут, пока не закончится загрузка", "раз в 5 мин, пока не дождусь"),
        ] {
            let when = parse(words, now).unwrap_or_else(|e| panic!("{words}: {e}"));
            assert_eq!(told(&when, now), expected, "{words}");
        }
        for wrong in [
            "", "завтра", "25:00", "23.12.2026 11:00", "32.12.2026 10:00", "каждый день", "каждую неделю",
            "каждые 2 дня 10:00", "завтра в 9", "когда-нибудь", "через 0 минут", "через 5 лет", "через 500 дней",
        ] {
            assert!(parse(wrong, now).is_err(), "{wrong}");
        }
    }
}
