//! Расписание в деле: вовремя начать, напомнить, выключить компьютер.
use super::{Hub, Kind};
use crate::{
    agenda::{Due, End, How, Order, Plan, Power, When, said},
    agent::Agent,
    front::Wish,
    platform,
    storage::{ChatMessage, Planned, Role},
};
use anyhow::Result;
use chrono::{Local, Utc};
use std::time::{Duration, Instant};

/// Столько времени есть, чтобы передумать.
const WARN: Duration = Duration::from_secs(60);
pub const SNOOZE: u32 = 10;

/// Напоминание, которое висит на экране, пока его не закроют.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub text: String,
    /// Можно попросить напомнить ещё раз.
    pub again: bool,
    chat: String,
}

/// Компьютер вот-вот выключится или уснёт.
#[derive(Clone, Copy, Debug)]
pub struct Leaving {
    pub power: Power,
    pub at: Instant,
}

#[derive(Default)]
pub struct Plans {
    pub cards: Vec<Card>,
    pub leaving: Option<Leaving>,
    /// Напоминания, которые ещё не записаны в свои чаты: там идёт работа.
    notes: Vec<(String, String)>,
}

fn how(agent: &Agent, answer: Option<&ChatMessage>) -> How {
    match answer {
        _ if agent.stopped => How::Stopped,
        Some(last) if last.role == Role::Assistant && last.notice.is_none() => How::Well,
        _ => How::Failed,
    }
}

impl Hub {
    /// Делает то, чему пришло время. Возвращает, когда заглянуть снова.
    pub(super) fn keep_time(&mut self) -> Option<Duration> {
        let quiet = |kind| matches!(kind, Kind::Door | Kind::Power | Kind::Paste);
        self.desk.agent.agenda.loading = self.jobs.find(|kind| !quiet(kind)).is_some();
        self.wind_up();
        let now = Utc::now();
        while let Some(due) = self.desk.agent.agenda.due(now, self.desk.agent.idle()) {
            match due {
                Due::Remind { plan, late } => self.remind(plan, late),
                Due::Run(plan) => self.carry_out(plan),
                Due::Missed(plan) if matches!(plan.order.when, When::Once(_)) => {
                    let title = format!("Не сделано, программа была закрыта {}", said(plan.next, Local::now()));
                    self.show_card(title, plan.order.what, plan.from, false);
                }
                Due::Missed(_) => (),
            }
        }
        self.write_notes();
        let ahead = self.desk.agent.agenda.rest(now);
        ahead.into_iter().chain(self.leave()).min()
    }

    fn carry_out(&mut self, plan: Plan) {
        let mut message = ChatMessage::new(Role::User, plan.order.what.clone());
        let check = matches!(plan.order.when, When::Check(_));
        message.planned = Some(if check { Planned::Check } else { Planned::Task });
        let started = self.begin_plan(&plan, message, check);
        match started {
            Ok(chat) => {
                self.desk.agent.agenda.settle(plan.id, &chat);
                if plan.free {
                    self.desk.agent.trust();
                }
            }
            Err(e) => {
                self.desk.agent.agenda.finish(How::Failed);
                self.show_card(format!("Не вышло начать: {e:#}"), plan.order.what, plan.from, false);
            }
        }
    }

    fn begin_plan(&mut self, plan: &Plan, message: ChatMessage, check: bool) -> Result<String> {
        if self.desk.chat(&plan.chat).is_none() {
            let project = self.desk.chat(&plan.from).map(|chat| chat.project.clone());
            return self.desk.start(&project.unwrap_or_default(), message);
        }
        if check {
            // Прошлая проверка уже ничего не значит, а чат рос бы без конца.
            self.desk.restart(&plan.chat, message)?;
        } else {
            self.desk.send(&plan.chat, message)?;
        }
        Ok(plan.chat.clone())
    }

    /// Помощник закончил дело из расписания.
    fn wind_up(&mut self) {
        let Some(chat) = self.desk.agent.agenda.running().map(|plan| plan.chat.clone()) else { return };
        if !self.desk.agent.idle() {
            return;
        }
        let reached = self.desk.chat(&chat).filter(|chat| !chat.goal.missed);
        let answer = reached.and_then(|chat| chat.messages.last());
        let how = how(&self.desk.agent, answer);
        let Some(End { plan, done, gave_up, then }) = self.desk.agent.agenda.finish(how) else { return };
        if gave_up {
            let title = "Больше не проверяю. Включить снова можно в расписании";
            self.show_card(title.into(), plan.order.what, plan.from, false);
        } else if !done && matches!(plan.order.when, When::Check(_)) {
            // Рассказывать о каждой пустой проверке незачем.
            self.told = true;
        }
        if let Some(power) = then {
            self.prepare_to_leave(power);
        }
    }

    fn remind(&mut self, plan: Plan, late: bool) {
        let Plan { order, from, next, .. } = plan;
        if let Some(power) = order.then {
            self.prepare_to_leave(power);
            if order.what == power.text() {
                return;
            }
        }
        let title = match late {
            true => format!("Напоминание. Должно было прийти {}", said(next, Local::now())),
            false => "Напоминание".to_owned(),
        };
        self.plans.notes.push((from.clone(), format!("{title}: {}", order.what)));
        self.show_card(title, order.what, from, true);
    }

    fn show_card(&mut self, title: String, text: String, chat: String, again: bool) {
        self.front.announce(&title, &text);
        self.plans.cards.push(Card { title, text, again, chat });
    }

    fn write_notes(&mut self) {
        let notes = std::mem::take(&mut self.plans.notes);
        for (chat, text) in notes {
            if self.desk.working_on(&chat) {
                self.plans.notes.push((chat, text));
            } else {
                self.report(|hub| hub.desk.note(&chat, text));
            }
        }
    }

    pub fn dismiss(&mut self, card: usize) {
        if card < self.plans.cards.len() {
            self.plans.cards.remove(card);
        }
    }

    pub fn snooze(&mut self, card: usize) {
        let Some(Card { text, chat, .. }) = self.plans.cards.get(card).cloned() else { return };
        self.dismiss(card);
        let when = When::Once(Utc::now() + chrono::Duration::minutes(SNOOZE.into()));
        let order = Order { what: text, remind: true, when, then: None };
        self.report(|hub| hub.desk.agent.agenda.add(order, &chat, true, Local::now()).map(drop));
    }

    fn prepare_to_leave(&mut self, power: Power) {
        self.plans.leaving = Some(Leaving { power, at: Instant::now() + WARN });
        let (title, text) = match power {
            Power::Off => ("Компьютер выключится через минуту", "Отменить можно в окне программы"),
            Power::Sleep => ("Компьютер уснёт через минуту", "Отменить можно в окне программы"),
        };
        self.front.announce(title, text);
        self.front.ask(Wish::Window);
    }

    /// Передумали выключать компьютер.
    pub fn stay(&mut self) {
        self.plans.leaving = None;
    }

    fn leave(&mut self) -> Option<Duration> {
        let Leaving { power, at } = self.plans.leaving?;
        let left = at.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            return Some(left);
        }
        self.plans.leaving = None;
        self.report(|hub| hub.desk.save());
        self.jobs.start(Kind::Power, move |_, _| platform::power(power == Power::Off).map(|()| None));
        None
    }
}
