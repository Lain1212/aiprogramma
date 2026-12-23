use super::{Cause, TICK};
use std::time::Duration;

/// Столько движок может молчать и ничего не считать. Чтение длинного запроса сюда не попадает:
/// процессор при этом занят.
const HUSH: Duration = Duration::from_secs(if cfg!(test) { 20 } else { 90 });
/// Дольше ждать нет смысла, даже если процессор занят.
const LONGEST_READ: Duration = Duration::from_secs(1800);
const LONGEST_WORD: Duration = Duration::from_secs(300);
const SAMPLE: Duration = Duration::from_secs(5);
/// Меньше сотой доли одного ядра — это не работа.
const IDLE: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Again,
    Humbler,
}

/// Падения подряд, между которыми модель не дала ни одного ответа.
#[derive(Default)]
pub struct Falls(usize);

impl Falls {
    pub fn forget(&mut self) {
        self.0 = 0;
    }

    /// Случайный сбой прощается один раз, дальше каждый запуск скромнее прошлого.
    pub fn next(&mut self, cause: Cause, last_plan: bool) -> Option<Next> {
        self.0 += 1;
        if self.0 == 1 && (last_plan || cause == Cause::Unknown) {
            Some(Next::Again)
        } else {
            (!last_plan).then_some(Next::Humbler)
        }
    }

    /// После сбоя драйвера видеокарта возвращается не сразу.
    pub fn pause(&self) -> Duration {
        Duration::from_secs([1, 3, 8][self.0.clamp(1, 3) - 1])
    }
}

/// Отличает подвисший движок от медленного. Время считается по проверкам, а не по часам:
/// после сна компьютера часы уходят далеко вперёд.
#[derive(Default)]
pub struct Pulse {
    silent: Duration,
    idle: Duration,
    sampled: Duration,
    spent: Option<Duration>,
}

impl Pulse {
    /// Вызывается раз в `TICK`. `spent` — сколько времени процессора движок уже потратил.
    pub fn lost(&mut self, heard: bool, writes: bool, spent: impl FnOnce() -> Option<Duration>) -> bool {
        if heard {
            *self = Self::default();
            return false;
        }
        self.silent += TICK;
        self.sampled += TICK;
        if self.sampled >= SAMPLE {
            let now = spent();
            let still = now.zip(self.spent).is_some_and(|(now, before)| {
                now.saturating_sub(before) < self.sampled / IDLE
            });
            self.idle = if still { self.idle + self.sampled } else { Duration::ZERO };
            (self.spent, self.sampled) = (now, Duration::ZERO);
        }
        self.idle >= HUSH || self.silent >= if writes { LONGEST_WORD } else { LONGEST_READ }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chance_failure_is_forgiven_and_repeated_ones_ask_for_less() {
        use Next::*;
        let mut falls = Falls::default();
        let mut fall = |cause, last| (falls.next(cause, last), falls.pause().as_secs());
        assert_eq!(fall(Cause::Unknown, false), (Some(Again), 1));
        assert_eq!(fall(Cause::Unknown, false), (Some(Humbler), 3));
        assert_eq!(fall(Cause::Memory, false), (Some(Humbler), 8));
        assert_eq!(fall(Cause::Unknown, true).0, None);
        falls.forget();
        assert_eq!(falls.next(Cause::Memory, true), Some(Again));
        assert_eq!(falls.next(Cause::Memory, true), None);
        falls.forget();
        assert_eq!(falls.next(Cause::Memory, false), Some(Humbler));
    }

    fn lasts(limit: Duration, writes: bool, spent: impl Fn(Duration) -> Option<Duration>) -> Option<Duration> {
        let mut pulse = Pulse::default();
        let mut passed = Duration::ZERO;
        while passed < limit {
            passed += TICK;
            if pulse.lost(false, writes, || spent(passed)) {
                return Some(passed);
            }
        }
        None
    }

    #[test]
    fn slow_reading_is_not_a_hang() {
        let hour = Duration::from_secs(3600);
        let busy = |passed: Duration| Some(passed * 4);
        assert_eq!(lasts(Duration::from_secs(1700), false, busy), None);
        assert_eq!(lasts(hour, false, busy), Some(LONGEST_READ));
        assert_eq!(lasts(hour, true, busy), Some(LONGEST_WORD));
        assert_eq!(lasts(hour, false, |_| None), Some(LONGEST_READ));
        let stuck = lasts(hour, false, |_| Some(Duration::from_secs(7))).unwrap();
        assert!(stuck >= HUSH && stuck <= HUSH + SAMPLE * 2, "{stuck:?}");
        // Почти всё время ждёт диск, но работает.
        assert_eq!(lasts(Duration::from_secs(1700), false, |passed| Some(passed / 20)), None);
    }

    #[test]
    fn every_sign_of_life_starts_the_count_again() {
        let mut pulse = Pulse::default();
        for second in 0..3000u32 {
            for _ in 0..10 {
                assert!(!pulse.lost(second % 15 == 0, true, || Some(Duration::ZERO)), "{second}");
            }
        }
    }
}
