mod words;

use crate::platform::write_atomic;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Datelike, Days, Duration, Local, NaiveTime, Utc, Weekday};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use words::exact;
pub use words::said;

const MOST: usize = 50;
const CHECKS: u32 = 200;
const STALE: Duration = Duration::hours(12);
const LATE: Duration = Duration::minutes(10);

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
    Days { time: NaiveTime, days: Vec<Weekday> },
    Every(u32),
    Check(u32),
    Loaded,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub what: String,
    pub remind: bool,
    pub when: When,
    pub then: Option<Power>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub spoken: String,
}

#[derive(Clone, Debug, Default)]
pub struct Words<'a> {
    pub what: &'a str,
    pub who: &'a str,
    pub when: &'a str,
    pub then: &'a str,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub id: u32,
    pub order: Order,
    pub from: String,
    #[serde(default)]
    pub chat: String,
    pub free: bool,
    pub on: bool,
    pub next: DateTime<Utc>,
    #[serde(default)]
    pub runs: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Add(Order),
    Remove(u32),
    List,
    Met,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Due {
    Remind { plan: Plan, late: bool },
    Run(Plan),
    Missed(Plan),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Well,
    Failed,
    Stopped,
}

#[derive(Clone, Debug, PartialEq)]
pub struct End {
    pub plan: Plan,
    pub done: bool,
    pub gave_up: bool,
    pub then: Option<Power>,
}

#[derive(Default)]
pub struct Agenda {
    path: PathBuf,
    plans: Vec<Plan>,
    pub loading: bool,
    running: Option<Plan>,
    met: bool,
}

fn power(word: &str) -> Result<Power> {
    Ok(match word.trim() {
        "shutdown" => Power::Off,
        "sleep" => Power::Sleep,
        other => bail!("Действия «{other}» нет. Есть shutdown и sleep"),
    })
}

impl Order {
    pub fn parse(words: &Words, now: DateTime<Local>) -> Result<Self> {
        let own = match words.who.trim() {
            "user" => false,
            "assistant" => true,
            other => bail!("Непонятно, чьё это дело: «{other}». В who пишется user или assistant"),
        };
        let what = words.what.trim();
        ensure!(!what.is_empty(), "Не хватает поля what: о чём напомнить или что сделать");
        let then = match words.then.trim() {
            "" | "none" => None,
            then => Some(power(then)?),
        };
        let when = words::parse(words.when, now)?;
        let remind = !own && !matches!(when, When::Check(_));
        let spoken = words.when.trim().to_lowercase();
        Ok(Self { what: crate::text::clip(what, 2000), remind, when, then, spoken })
    }

    pub fn off(how: &str, when: &str, now: DateTime<Local>) -> Result<Self> {
        let power = power(how)?;
        let spoken = when.trim().to_lowercase();
        let when = words::parse(when, now)?;
        ensure!(
            !matches!(when, When::Check(_) | When::Every(_)),
            "Само событие проверяет schedule: запиши проверку туда, а в pc_after — что сделать с компьютером"
        );
        Ok(Self { what: power.text().into(), remind: true, when, then: Some(power), spoken })
    }

    fn repeats(&self, other: &Self) -> bool {
        let named = !self.spoken.is_empty() && self.spoken == other.spoken;
        (&self.what, self.remind, self.then) == (&other.what, other.remind, other.then)
            && (named || self.when == other.when)
    }

    pub fn power(&self) -> Option<Power> {
        self.then.filter(|then| self.what != then.text())
    }

    pub fn when(&self, now: DateTime<Local>) -> String {
        words::told(&self.when, now)
    }

    fn next(&self, after: DateTime<Utc>) -> DateTime<Utc> {
        match &self.when {
            When::Once(at) => *at,
            When::Loaded => after,
            When::Every(minutes) | When::Check(minutes) => after + Duration::minutes((*minutes).into()),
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

    pub fn same(&self, order: &Order, from: &str) -> Option<&Plan> {
        self.plans.iter().find(|plan| plan.on && plan.from == from && plan.order.repeats(order))
    }

    pub fn add(&mut self, order: Order, from: &str, free: bool, now: DateTime<Local>) -> Result<String> {
        ensure!(self.plans.len() < MOST, "В расписании уже {MOST} дел. Сначала убери лишние");
        ensure!(
            order.when != When::Loaded || self.loading,
            "Приложение сейчас ничего не скачивает. Если загрузка идёт в другой программе, запиши в schedule проверку: when — «раз в 5 минут, пока не случится», what — как это узнать"
        );
        if let Some(same) = self.same(&order, from) {
            return Ok(format!(
                "Такое дело уже есть, номер {}: {}. Второй раз не записано. Если время нужно другое, сначала убери прежнее через plans",
                same.id,
                same.order.when(now)
            ));
        }
        let id = self.plans.iter().map(|plan| plan.id).max().unwrap_or(0) + 1;
        let next = match order.when {
            When::Check(_) => now.with_timezone(&Utc),
            _ => order.next(now.with_timezone(&Utc)),
        };
        let mut text = format!("Записано под номером {id}: {}", order.when(now));
        if let Some(then) = order.then {
            text.push_str(&format!(", потом {}", then.text()));
        }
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
            } else if matches!(plan.order.when, When::Days { .. } | When::Every(_)) {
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

    pub fn meet(&mut self) -> Result<String> {
        let waits = self.running.as_ref().is_some_and(|plan| matches!(plan.order.when, When::Check(_)));
        ensure!(waits, "Сейчас нет проверки по расписанию, закрывать нечего");
        self.met = true;
        Ok("Проверка закончена, больше она не повторится".into())
    }

    pub fn waits(&self) -> bool {
        self.plans.iter().any(|plan| plan.on && matches!(plan.order.when, When::Check(_) | When::Loaded))
    }

    pub fn running(&self) -> Option<&Plan> {
        self.running.as_ref()
    }

    pub fn settle(&mut self, id: u32, chat: &str) {
        let known = self.plans.iter_mut().chain(&mut self.running).filter(|plan| plan.id == id);
        known.for_each(|plan| plan.chat = chat.to_owned());
        let _ = self.save();
    }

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
            When::Once(_) | When::Days { .. } | When::Every(_) => now - plan.next,
            When::Check(_) | When::Loaded => Duration::zero(),
        };
        if late > LATE {
            plan.order.then = None;
        }
        match plan.order.when {
            When::Once(_) | When::Loaded => drop(self.plans.remove(at)),
            When::Days { .. } | When::Every(_) | When::Check(_) => {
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

    pub fn finish(&mut self, how: How) -> Option<End> {
        let plan = self.running.take()?;
        let check = matches!(plan.order.when, When::Check(_));
        let done = if check { self.met } else { how == How::Well };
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

    pub fn rest(&self, now: DateTime<Utc>) -> Option<std::time::Duration> {
        let ahead = self.plans.iter().filter(|plan| plan.on && plan.next > now);
        (ahead.map(|plan| plan.next).min()? - now).to_std().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDateTime, TimeZone};

    fn at(text: &str) -> DateTime<Local> {
        let naive = NaiveDateTime::parse_from_str(text, "%d.%m.%Y %H:%M").unwrap();
        Local.from_local_datetime(&naive).unwrap()
    }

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
    fn repeating_things_come_back_on_their_days() {
        let mut agenda = agenda();
        let news = |when| order(Words { what: "новости", who: "assistant", when, ..Words::default() });
        let every = news("каждый день 09:00");
        let work = news("по будням 09:00");
        let some = news("каждые ср и сб 09:00");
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
        let tea = order(Words { what: "чай", who: "user", when: "через 5 минут", ..Words::default() });
        let text = first.add(tea.clone(), "чат", false, noon()).unwrap();
        assert!(text.contains("номером 1: сегодня в 12:05") && text.contains("только эти слова: «чай»"), "{text}");
        assert!(first.add(tea, "чат", false, noon()).unwrap().contains("уже есть"));
        let mut second = Agenda::open(first.path.clone());
        let hour = (noon() + Duration::hours(1)).with_timezone(&Utc);
        assert!(matches!(second.due(hour, false), Some(Due::Remind { late: true, .. })));
        assert!(second.plans().is_empty() && Agenda::open(first.path).plans().is_empty());
    }

    #[test]
    fn the_same_words_said_again_are_the_same_thing() {
        let mut agenda = agenda();
        let tea = |when, now| Order::parse(&Words { what: "чай", who: "user", when, ..Words::default() }, now).unwrap();
        let later = noon() + Duration::minutes(2);
        agenda.add(tea("через 5 минут", noon()), "чат", true, noon()).unwrap();
        let text = agenda.add(tea("Через 5 минут", later), "чат", true, later).unwrap();
        assert!(text.contains("уже есть, номер 1: сегодня в 12:05"), "{text}");
        assert!(agenda.add(tea("через 10 минут", later), "чат", true, later).unwrap().contains("номером 2"));
        assert!(agenda.add(tea("через 5 минут", later), "другой чат", true, later).unwrap().contains("номером 3"));
        let old = r#"{"what":"чай","remind":true,"when":"loaded","then":null}"#;
        assert_eq!(serde_json::from_str::<Order>(old).unwrap().spoken, "");
    }

    #[test]
    fn a_reminder_can_come_every_hour() {
        let mut agenda = agenda();
        let stretch = Words { what: "размяться", who: "user", when: "каждый час", ..Words::default() };
        agenda.add(order(stretch), "чат", true, noon()).unwrap();
        assert!(!agenda.waits(), "ради разминки компьютер не бодрствует");
        for hour in 1..=3 {
            let now = (noon() + Duration::hours(hour)).with_timezone(&Utc);
            assert_eq!(agenda.due(now - Duration::seconds(1), true), None);
            assert!(matches!(agenda.due(now, false), Some(Due::Remind { late: false, .. })));
        }
        assert!(agenda.list(noon()).contains("каждый час, следующий раз сегодня в 16:00"), "{}", agenda.list(noon()));
    }

    #[test]
    fn whose_work_it_is_decides_what_happens() {
        let made = |who, when, then| order(Words { what: "собрать проект", who, when, then });
        assert!(made("user", "18:00", "").remind);
        let night = made("assistant", "03:00", "shutdown");
        assert_eq!((night.remind, night.power()), (false, Some(Power::Off)));
        let wait = made("user", "раз в 10 минут, пока не соберётся", "");
        assert_eq!((wait.remind, wait.when), (false, When::Check(10)), "ждать события может только помощник");
        for (who, then) in [("", ""), ("кот", ""), ("assistant", "restart")] {
            let words = Words { what: "чай", who, when: "18:00", then };
            assert!(Order::parse(&words, noon()).is_err(), "{who} {then}");
        }

        let off = Order::off("sleep", "23:30", noon()).unwrap();
        assert_eq!((off.remind, off.what.as_str(), off.power()), (true, "усыпить компьютер", None));
        assert_eq!(Order::off("shutdown", "сейчас", noon()).unwrap().when, When::Once(noon().into()));
        let wrong = Order::off("shutdown", "раз в 5 минут, пока не случится", noon()).unwrap_err();
        assert!(wrong.to_string().contains("pc_after"), "{wrong}");
    }

    #[test]
    fn a_check_repeats_until_it_is_met() {
        let mut agenda = agenda();
        let wait = "раз в 5 минут, пока не случится";
        let game = Words { what: "докачалась ли игра", who: "assistant", when: wait, then: "shutdown" };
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
        let wait = "каждую минуту, пока не придёт";
        let words = Words { what: "письмо", who: "assistant", when: wait, ..Words::default() };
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
        let off = Order::off("shutdown", "через час", noon()).unwrap();
        agenda.add(off, "чат", true, noon()).unwrap();
        let next_day = (noon() + Duration::hours(20)).with_timezone(&Utc);
        let Some(Due::Remind { plan, late: true }) = agenda.due(next_day, true) else { panic!() };
        assert_eq!((plan.order.what.as_str(), plan.order.then), ("выключить компьютер", None));
    }

    #[test]
    fn downloads_are_waited_for_only_while_they_go() {
        let mut agenda = agenda();
        let off = || Order::off("shutdown", "после загрузок", noon()).unwrap();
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
