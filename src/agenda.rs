//! Расписание: что напомнить или сделать потом. Само ничего не запускает, а только знает,
//! чему пришло время.
use crate::platform::write_atomic;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Datelike, Days, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MOST: usize = 50;
const CHECKS: u32 = 200;
/// Дело, опоздавшее сильнее, уже не начинают: утренняя сводка вечером не нужна.
const STALE: Duration = Duration::hours(12);
/// Опоздавшее выключение отменяется, иначе компьютер погас бы сразу после включения.
const LATE: Duration = Duration::minutes(10);

const WEEK: [(Weekday, &str, [&str; 4]); 7] = [
    (Weekday::Mon, "пн", ["mon", "monday", "понедельник", "понедельникам"]),
    (Weekday::Tue, "вт", ["tue", "tuesday", "вторник", "вторникам"]),
    (Weekday::Wed, "ср", ["wed", "wednesday", "среда", "среду"]),
    (Weekday::Thu, "чт", ["thu", "thursday", "четверг", "четвергам"]),
    (Weekday::Fri, "пт", ["fri", "friday", "пятница", "пятницу"]),
    (Weekday::Sat, "сб", ["sat", "saturday", "суббота", "субботу"]),
    (Weekday::Sun, "вс", ["sun", "sunday", "воскресенье", "воскресеньям"]),
];
const MONTHS: [&str; 12] = [
    "января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября",
    "ноября", "декабря",
];

/// Что сделать с компьютером, когда дело закончено.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Power {
    Off,
    Sleep,
}

impl Power {
    pub fn text(self) -> &'static str {
        match self {
            Self::Off => "выключить компьютер",
            Self::Sleep => "усыпить компьютер",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    Once(DateTime<Utc>),
    /// По местному времени. Без дней — каждый день.
    Days { time: NaiveTime, days: Vec<Weekday> },
    /// Проверять раз в столько минут, пока помощник не скажет, что дождался.
    Check(u32),
    /// Когда закончатся загрузки этого приложения.
    Loaded,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub what: String,
    /// Только сказать об этом, а не делать самому.
    pub remind: bool,
    pub when: When,
    pub then: Option<Power>,
}

/// Слова модели, из которых складывается дело.
#[derive(Clone, Debug, Default)]
pub struct Words<'a> {
    pub what: &'a str,
    pub kind: &'a str,
    pub at: &'a str,
    pub minutes: Option<u32>,
    pub repeat: &'a str,
    pub every: Option<u32>,
    pub then: &'a str,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub id: u32,
    pub order: Order,
    /// Чат, где об этом попросили.
    pub from: String,
    /// Чат, где помощник это делает.
    #[serde(default)]
    pub chat: String,
    /// Делать без вопросов: так разрешил пользователь.
    pub free: bool,
    pub on: bool,
    pub next: DateTime<Utc>,
    #[serde(default)]
    pub runs: u32,
}

/// О чём модель просит расписание.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Add(Order),
    Remove(u32),
    List,
    /// Событие, которого ждала проверка, случилось.
    Met,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Due {
    Remind { plan: Plan, late: bool },
    Run(Plan),
    /// Время прошло, пока программа не работала.
    Missed(Plan),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Well,
    Failed,
    Stopped,
}

/// Чем закончилось дело, которое помощник делал по расписанию.
#[derive(Clone, Debug, PartialEq)]
pub struct End {
    pub plan: Plan,
    /// Дождались события или сделали дело.
    pub done: bool,
    /// Проверка больше не повторится, хотя событие не случилось.
    pub gave_up: bool,
    pub then: Option<Power>,
}

#[derive(Default)]
pub struct Agenda {
    path: PathBuf,
    plans: Vec<Plan>,
    /// Приложение сейчас что-то скачивает.
    pub loading: bool,
    running: Option<Plan>,
    met: bool,
}

fn day(text: &str) -> Option<Weekday> {
    let known = WEEK.iter().find(|(_, short, names)| *short == text || names.contains(&text));
    known.map(|(day, ..)| *day)
}

/// День и время из слов: «18:30», «завтра 09:00», «24.12.2026 09:00», «2026-12-24T09:00».
fn moment(text: &str, now: DateTime<Local>) -> Result<(Option<NaiveDate>, NaiveTime)> {
    let today = now.date_naive();
    let ahead = |days: u64| today.checked_add_days(Days::new(days));
    let (mut date, mut time) = (None, None);
    let text = text.to_lowercase();
    for part in text.split(|c: char| c.is_whitespace() || c == ',').filter(|part| !part.is_empty()) {
        let whole = ["%Y-%m-%dt%H:%M", "%Y-%m-%dt%H:%M:%S"];
        let whole = whole.iter().find_map(|form| NaiveDateTime::parse_from_str(part, form).ok());
        if let Some(whole) = whole {
            (date, time) = (Some(whole.date()), Some(whole.time()));
        } else if part.contains(':') {
            let clock = ["%H:%M", "%H:%M:%S"];
            time = clock.iter().find_map(|form| NaiveTime::parse_from_str(part, form).ok());
            ensure!(time.is_some(), "Непонятное время «{part}». Напиши, например, 18:30");
        } else if part.contains('-') {
            date = NaiveDate::parse_from_str(part, "%Y-%m-%d").ok();
            ensure!(date.is_some(), "Непонятный день «{part}». Напиши, например, 24.12.2026");
        } else if part.contains('.') {
            let full = NaiveDate::parse_from_str(part, "%d.%m.%Y").ok();
            let year = || {
                let this = NaiveDate::parse_from_str(&format!("{part}.{}", now.year()), "%d.%m.%Y").ok()?;
                if this >= today { Some(this) } else { this.with_year(now.year() + 1) }
            };
            date = full.or_else(year);
            ensure!(date.is_some(), "Непонятный день «{part}». Напиши, например, 24.12.2026");
        } else {
            let known = match part {
                "сегодня" | "today" => Some(today),
                "завтра" | "tomorrow" => ahead(1),
                "послезавтра" => ahead(2),
                name => day(name).and_then(|day| {
                    (1..=7).filter_map(ahead).find(|date| date.weekday() == day)
                }),
            };
            date = known.or(date);
        }
    }
    let time = time.context("Не хватает времени. Напиши его в at, например: 18:30 или завтра 09:00")?;
    Ok((date, time))
}

/// Местное время как точный момент. Час, которого нет из-за перевода часов, сдвигается вперёд.
fn exact(date: NaiveDate, time: NaiveTime) -> DateTime<Utc> {
    let naive = date.and_time(time);
    let found = |naive| Local.from_local_datetime(&naive).earliest();
    let local = found(naive).or_else(|| found(naive + Duration::hours(1)));
    local.map_or_else(|| naive.and_utc(), |local| local.with_timezone(&Utc))
}

fn days(text: &str) -> Result<Option<Vec<Weekday>>> {
    let text = text.trim().to_lowercase();
    Ok(Some(match text.as_str() {
        "" | "no" | "none" | "once" | "нет" => return Ok(None),
        "daily" | "day" | "every day" | "everyday" | "каждый день" | "ежедневно" => Vec::new(),
        "weekdays" | "будни" | "по будням" => WEEK[..5].iter().map(|day| day.0).collect(),
        "weekends" | "выходные" | "по выходным" => WEEK[5..].iter().map(|day| day.0).collect(),
        list => {
            let split = list.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '/'));
            let mut days: Vec<_> = split.filter_map(day).collect();
            ensure!(
                !days.is_empty(),
                "Непонятное повторение «{list}». Есть daily, weekdays, weekends или дни: mon, wed"
            );
            days.sort_by_key(Weekday::num_days_from_monday);
            days.dedup();
            days
        }
    }))
}

impl Order {
    pub fn parse(words: &Words, now: DateTime<Local>) -> Result<Self> {
        let then = match words.then.trim() {
            "" | "none" | "nothing" => None,
            "shutdown" | "off" => Some(Power::Off),
            "sleep" => Some(Power::Sleep),
            other => bail!("Действия {other} нет. Есть shutdown и sleep"),
        };
        let kind = words.kind.trim();
        ensure!(
            ["", "remind", "remind_user", "task", "assistant_does", "check", "downloads"].contains(&kind),
            "Действия {kind} нет. Есть remind_user, assistant_does, check, downloads, list, remove и met"
        );
        let mut what = words.what.trim().to_owned();
        if what.is_empty() {
            let power = then.context("Не хватает поля what: о чём напомнить или что сделать")?;
            what = power.text().to_owned();
        }
        let when = match kind {
            "check" => When::Check(words.every.unwrap_or(5).clamp(1, 24 * 60)),
            "downloads" => When::Loaded,
            _ => Self::time(words, now)?,
        };
        let remind = !matches!(kind, "task" | "assistant_does" | "check");
        Ok(Self { what: crate::text::clip(&what, 2000), remind, when, then })
    }

    fn time(words: &Words, now: DateTime<Local>) -> Result<When> {
        let repeat = days(words.repeat)?;
        if let Some(minutes) = words.minutes.filter(|_| repeat.is_none()) {
            ensure!((1..=366 * 24 * 60).contains(&minutes), "in_minutes — от одной минуты до года");
            return Ok(When::Once(now.with_timezone(&Utc) + Duration::minutes(minutes.into())));
        }
        let (date, time) = moment(words.at, now)?;
        if let Some(days) = repeat {
            return Ok(When::Days { time, days });
        }
        let date = date.unwrap_or_else(|| {
            let passed = time <= now.time();
            now.date_naive() + Days::new(passed.into())
        });
        let at = exact(date, time);
        ensure!(at > now.with_timezone(&Utc), "Это время уже прошло. Сейчас {}", now.format("%d.%m.%Y %H:%M"));
        Ok(When::Once(at))
    }

    /// Что будет с компьютером после дела. Когда дело и есть выключение, второй раз о нём не говорят.
    pub fn power(&self) -> Option<Power> {
        self.then.filter(|then| self.what != then.text())
    }

    /// Когда это будет, словами для человека.
    pub fn when(&self, now: DateTime<Local>) -> String {
        match &self.when {
            When::Once(at) => said(*at, now),
            When::Days { time, days } => {
                let time = time.format("%H:%M");
                let names = |days: &[Weekday]| {
                    let short = |day: &Weekday| WEEK[day.num_days_from_monday() as usize].1;
                    days.iter().map(short).collect::<Vec<_>>().join(", ")
                };
                match names(days).as_str() {
                    "" => format!("каждый день в {time}"),
                    "пн, вт, ср, чт, пт" => format!("по будням в {time}"),
                    "сб, вс" => format!("по выходным в {time}"),
                    names => format!("{names} в {time}"),
                }
            }
            When::Check(1) => "раз в минуту, пока не дождусь".into(),
            When::Check(minutes) => format!("раз в {minutes} мин, пока не дождусь"),
            When::Loaded => "когда закончатся загрузки".into(),
        }
    }

    fn next(&self, after: DateTime<Utc>) -> DateTime<Utc> {
        match &self.when {
            When::Once(at) => *at,
            When::Loaded => after,
            When::Check(minutes) => after + Duration::minutes((*minutes).into()),
            When::Days { time, days } => {
                let first = after.with_timezone(&Local).date_naive();
                (0..=7)
                    .map(|ahead| first + Days::new(ahead))
                    .filter(|date| days.is_empty() || days.contains(&date.weekday()))
                    .map(|date| exact(date, *time))
                    .find(|at| *at > after)
                    .unwrap_or(after + Duration::days(7))
            }
        }
    }
}

/// «сегодня в 18:30», «завтра в 09:00», «24 декабря в 09:00».
pub fn said(at: DateTime<Utc>, now: DateTime<Local>) -> String {
    let at = at.with_timezone(&Local);
    let day = match (at.date_naive() - now.date_naive()).num_days() {
        0 => "сегодня".to_owned(),
        1 => "завтра".to_owned(),
        _ => format!("{} {}", at.day(), MONTHS[at.month0() as usize]),
    };
    format!("{day} в {}", at.format("%H:%M"))
}

impl Agenda {
    pub fn open(path: PathBuf) -> Self {
        let plans = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                let _ = std::fs::rename(&path, path.with_extension("json.broken"));
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self { path, plans, ..Self::default() }
    }

    fn save(&self) -> Result<()> {
        write_atomic(&self.path, &serde_json::to_vec_pretty(&self.plans)?)
            .context("Не удалось сохранить расписание")
    }

    pub fn plans(&self) -> &[Plan] {
        &self.plans
    }

    pub fn work(&mut self, step: &Step, chat: &str, free: bool, now: DateTime<Local>) -> Result<String> {
        match step {
            Step::Add(order) => self.add(order.clone(), chat, free, now),
            Step::Remove(id) => self.remove(*id),
            Step::List => Ok(self.list(now)),
            Step::Met => self.meet(),
        }
    }

    /// Новое дело. Возвращает рассказ о нём для модели.
    pub fn add(&mut self, order: Order, from: &str, free: bool, now: DateTime<Local>) -> Result<String> {
        ensure!(self.plans.len() < MOST, "В расписании уже {MOST} дел. Сначала убери лишние");
        ensure!(
            order.when != When::Loaded || self.loading,
            "Приложение сейчас ничего не скачивает. Если загрузка идёт в другой программе, поставь do=check и опиши, как её проверить"
        );
        if let Some(same) = self.plans.iter().find(|plan| plan.on && plan.order == order) {
            return Ok(format!("Такое дело уже есть, номер {}", same.id));
        }
        let id = self.plans.iter().map(|plan| plan.id).max().unwrap_or(0) + 1;
        let next = match order.when {
            // Первый раз смотрим сразу: вдруг уже случилось.
            When::Check(_) => now.with_timezone(&Utc),
            _ => order.next(now.with_timezone(&Utc)),
        };
        let mut text = format!("Записано под номером {id}: {}", order.when(now));
        if let Some(then) = order.then {
            text.push_str(&format!(", потом {}", then.text()));
        }
        // Одно выключение и есть всё дело, слов для него нет.
        if order.then.is_none() || order.power().is_some() {
            text.push_str(&match order.remind {
                true => format!(". Пользователь увидит только эти слова: «{}»", crate::text::clip(&order.what, 200)),
                false => ". Это задание ты получишь и выполнишь сам".to_owned(),
            });
        }
        text.push_str(". Приложение начнёт само, пока оно запущено. Ждать не нужно");
        self.plans.push(Plan {
            id,
            order,
            from: from.to_owned(),
            chat: String::new(),
            free,
            on: true,
            next,
            runs: 0,
        });
        self.save()?;
        Ok(text)
    }

    pub fn remove(&mut self, id: u32) -> Result<String> {
        let at = self.plans.iter().position(|plan| plan.id == id);
        let at = at.with_context(|| format!("Дела с номером {id} нет"))?;
        let plan = self.plans.remove(at);
        self.save()?;
        Ok(format!("Убрано из расписания: {}", plan.order.what))
    }

    pub fn turn(&mut self, id: u32, on: bool, now: DateTime<Utc>) -> Result<()> {
        let plan = self.plans.iter_mut().find(|plan| plan.id == id).context("Этого дела уже нет")?;
        plan.on = on;
        plan.runs = 0;
        if on && plan.next < now {
            plan.next = plan.order.next(now);
        }
        self.save()
    }

    pub fn list(&self, now: DateTime<Local>) -> String {
        if self.plans.is_empty() {
            return "В расписании пусто".into();
        }
        let line = |plan: &Plan| {
            let mut line = format!("{}. {}", plan.id, plan.order.when(now));
            if !plan.on {
                line.push_str(", выключено");
            } else if matches!(plan.order.when, When::Days { .. }) {
                line.push_str(&format!(", следующий раз {}", said(plan.next, now)));
            }
            let how = if plan.order.remind { "напомнить" } else { "сделать" };
            line.push_str(&format!(". {how}: {}", crate::text::clip(&plan.order.what, 200)));
            if let Some(then) = plan.order.then {
                line.push_str(&format!(". Потом {}", then.text()));
            }
            line
        };
        self.plans.iter().map(line).collect::<Vec<_>>().join("\n")
    }

    /// Помощник говорит, что событие, которого он ждал, случилось.
    pub fn meet(&mut self) -> Result<String> {
        let waits = self.running.as_ref().is_some_and(|plan| matches!(plan.order.when, When::Check(_)));
        ensure!(waits, "Сейчас нет проверки по расписанию, закрывать нечего");
        self.met = true;
        Ok("Проверка закончена, больше она не повторится".into())
    }

    /// Ждёт событие, а не время: спящий компьютер его не дождётся.
    pub fn waits(&self) -> bool {
        self.plans.iter().any(|plan| plan.on && matches!(plan.order.when, When::Check(_) | When::Loaded))
    }

    pub fn running(&self) -> Option<&Plan> {
        self.running.as_ref()
    }

    /// Запоминает чат, где помощник делает это дело.
    pub fn settle(&mut self, id: u32, chat: &str) {
        let known = self.plans.iter_mut().chain(&mut self.running).filter(|plan| plan.id == id);
        known.for_each(|plan| plan.chat = chat.to_owned());
        let _ = self.save();
    }

    /// Чему пришло время. Пока помощник занят, его собственные дела ждут, а напоминания нет.
    pub fn due(&mut self, now: DateTime<Utc>, idle: bool) -> Option<Due> {
        let free = idle && self.running.is_none();
        let loading = self.loading;
        let at = self.plans.iter().position(|plan| {
            let time = match plan.order.when {
                When::Loaded => !loading,
                _ => plan.next <= now,
            };
            plan.on && time && (plan.order.remind || free)
        })?;
        let mut plan = self.plans[at].clone();
        let late = match plan.order.when {
            When::Once(_) | When::Days { .. } => now - plan.next,
            When::Check(_) | When::Loaded => Duration::zero(),
        };
        if late > LATE {
            plan.order.then = None;
        }
        match plan.order.when {
            When::Once(_) | When::Loaded => drop(self.plans.remove(at)),
            When::Days { .. } | When::Check(_) => {
                self.plans[at].next = plan.order.next(now);
                self.plans[at].runs += 1;
                plan.runs += 1;
            }
        }
        let _ = self.save();
        Some(if plan.order.remind {
            Due::Remind { plan, late: late > LATE }
        } else if late > STALE {
            Due::Missed(plan)
        } else {
            self.met = false;
            self.running = Some(plan.clone());
            Due::Run(plan)
        })
    }

    /// Помощник освободился.
    pub fn finish(&mut self, how: How) -> Option<End> {
        let plan = self.running.take()?;
        let check = matches!(plan.order.when, When::Check(_));
        let done = if check { self.met } else { how == How::Well };
        // Остановили руками: значит, проверять больше не просят.
        let gave_up = check && !done && (how == How::Stopped || plan.runs >= CHECKS);
        if check && done {
            self.plans.retain(|known| known.id != plan.id);
        } else if gave_up {
            self.plans.iter_mut().filter(|known| known.id == plan.id).for_each(|known| known.on = false);
        }
        let _ = self.save();
        let then = plan.order.then.filter(|_| done);
        Some(End { plan, done, gave_up, then })
    }

    /// Сколько можно спать до ближайшего дела. То, что уже ждёт помощника, начнётся, когда он освободится.
    pub fn rest(&self, now: DateTime<Utc>) -> Option<std::time::Duration> {
        let ahead = self.plans.iter().filter(|plan| plan.on && plan.next > now);
        (ahead.map(|plan| plan.next).min()? - now).to_std().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Local> {
        let naive = NaiveDateTime::parse_from_str(text, "%d.%m.%Y %H:%M").unwrap();
        Local.from_local_datetime(&naive).unwrap()
    }

    /// Среда, полдень.
    fn noon() -> DateTime<Local> {
        at("23.12.2026 12:00")
    }

    fn order(words: Words) -> Order {
        Order::parse(&words, noon()).unwrap()
    }

    fn agenda() -> Agenda {
        Agenda::open(std::env::temp_dir().join(format!("{}.json", uuid::Uuid::new_v4())))
    }

    #[test]
    fn time_is_understood_the_way_people_and_models_write_it() {
        let said = |at: &str, minutes| {
            let order = order(Words { what: "чай", at, minutes, ..Words::default() });
            order.when(noon())
        };
        for (words, expected) in [
            ("18:30", "сегодня в 18:30"),
            ("9:00", "завтра в 09:00"),
            ("завтра в 9:05", "завтра в 09:05"),
            ("24.12.2026 09:00", "завтра в 09:00"),
            ("2026-12-31T23:59:00", "31 декабря в 23:59"),
            ("02.01 10:00", "2 января в 10:00"),
            ("в пятницу в 20:00", "25 декабря в 20:00"),
            ("среда 11:00", "30 декабря в 11:00"),
        ] {
            assert_eq!(said(words, None), expected, "{words}");
        }
        assert_eq!(said("", Some(90)), "сегодня в 13:30");
        for wrong in ["", "завтра", "25:00", "23.12.2026 11:00", "32.12.2026 10:00"] {
            let words = Words { what: "чай", at: wrong, ..Words::default() };
            assert!(Order::parse(&words, noon()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn repeating_things_come_back_on_their_days() {
        let mut agenda = agenda();
        let daily = Words { what: "новости", kind: "task", at: "09:00", ..Words::default() };
        let every = order(Words { repeat: "daily", ..daily.clone() });
        let work = order(Words { repeat: "weekdays", ..daily.clone() });
        let some = order(Words { repeat: "wed, сб", ..daily });
        assert_eq!(every.when(noon()), "каждый день в 09:00");
        assert_eq!(work.when(noon()), "по будням в 09:00");
        assert_eq!(some.when(noon()), "ср, сб в 09:00");
        let friday = at("25.12.2026 10:00").with_timezone(&Utc);
        assert_eq!(work.next(friday), at("28.12.2026 09:00").with_timezone(&Utc));
        assert_eq!(some.next(friday), at("26.12.2026 09:00").with_timezone(&Utc));

        agenda.add(every, "чат", true, noon()).unwrap();
        let morning = at("24.12.2026 09:00").with_timezone(&Utc);
        assert_eq!(agenda.due(morning - Duration::seconds(1), true), None);
        assert_eq!(agenda.due(morning, false), None, "помощник занят");
        assert!(matches!(agenda.due(morning, true), Some(Due::Run(plan)) if plan.free));
        assert!(agenda.finish(How::Well).unwrap().done);
        assert_eq!(agenda.due(morning, true), None);
        assert_eq!(agenda.plans()[0].next, at("25.12.2026 09:00").with_timezone(&Utc));
        let evening = at("25.12.2026 22:00").with_timezone(&Utc);
        assert!(matches!(agenda.due(evening, true), Some(Due::Missed(_))));
        assert_eq!(agenda.plans()[0].next, at("26.12.2026 09:00").with_timezone(&Utc));
    }

    #[test]
    fn a_reminder_is_told_once_even_after_a_restart() {
        let mut first = agenda();
        let tea = order(Words { what: "чай", minutes: Some(5), ..Words::default() });
        let text = first.add(tea.clone(), "чат", false, noon()).unwrap();
        assert!(text.contains("номером 1: сегодня в 12:05") && text.contains("только эти слова: «чай»"), "{text}");
        assert!(first.add(tea, "чат", false, noon()).unwrap().contains("уже есть"));
        let mut second = Agenda::open(first.path.clone());
        let hour = (noon() + Duration::hours(1)).with_timezone(&Utc);
        assert!(matches!(second.due(hour, false), Some(Due::Remind { late: true, .. })));
        assert!(second.plans().is_empty() && Agenda::open(first.path).plans().is_empty());
    }

    #[test]
    fn a_check_repeats_until_it_is_met() {
        let mut agenda = agenda();
        let game = Words { what: "докачалась ли игра", kind: "check", then: "shutdown", ..Words::default() };
        agenda.add(order(game), "чат", true, noon()).unwrap();
        assert!(agenda.meet().is_err(), "ничего не проверяется");
        let mut now = noon().with_timezone(&Utc);
        for _ in 0..2 {
            assert!(matches!(agenda.due(now, true), Some(Due::Run(_))));
            let end = agenda.finish(How::Well).unwrap();
            assert!(!end.done && end.then.is_none());
            assert_eq!(agenda.due(now, true), None);
            now += Duration::minutes(5);
        }
        assert!(agenda.due(now, true).is_some());
        agenda.meet().unwrap();
        assert_eq!(agenda.finish(How::Well).unwrap().then, Some(Power::Off));
        assert!(agenda.plans().is_empty());
    }

    #[test]
    fn a_stopped_check_does_not_come_back() {
        let mut agenda = agenda();
        let words = Words { what: "письмо", kind: "check", every: Some(1), ..Words::default() };
        agenda.add(order(words), "чат", true, noon()).unwrap();
        let now = noon().with_timezone(&Utc);
        agenda.due(now, true).unwrap();
        assert!(!agenda.finish(How::Failed).unwrap().gave_up && agenda.plans()[0].on);
        agenda.due(now + Duration::minutes(1), true).unwrap();
        assert!(agenda.finish(How::Stopped).unwrap().gave_up && !agenda.plans()[0].on);
        assert_eq!(agenda.due(now + Duration::hours(1), true), None);
    }

    #[test]
    fn the_computer_never_goes_off_late() {
        let mut agenda = agenda();
        let off = Words { minutes: Some(60), then: "shutdown", ..Words::default() };
        agenda.add(order(off), "чат", true, noon()).unwrap();
        let next_day = (noon() + Duration::hours(20)).with_timezone(&Utc);
        let Some(Due::Remind { plan, late: true }) = agenda.due(next_day, true) else { panic!() };
        assert_eq!((plan.order.what.as_str(), plan.order.then), ("выключить компьютер", None));
    }

    #[test]
    fn downloads_are_waited_for_only_while_they_go() {
        let mut agenda = agenda();
        let off = || order(Words { kind: "downloads", then: "shutdown", ..Words::default() });
        assert!(agenda.add(off(), "чат", true, noon()).is_err());
        agenda.loading = true;
        agenda.add(off(), "чат", true, noon()).unwrap();
        let now = noon().with_timezone(&Utc);
        assert_eq!((agenda.due(now, true), agenda.rest(now)), (None, None));
        agenda.loading = false;
        let Some(Due::Remind { plan, .. }) = agenda.due(now, true) else { panic!() };
        assert_eq!(plan.order.then, Some(Power::Off));
    }
}
