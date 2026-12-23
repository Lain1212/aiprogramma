use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// Звонок, на который просыпается помощник.
#[derive(Clone, Default)]
pub struct Bell(Arc<(Mutex<Rung>, Condvar)>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rung {
    /// Нужно посмотреть, что нового.
    pub look: bool,
    /// Что-то точно произошло: это должно быть видно в окне.
    pub news: bool,
    pub over: bool,
}

impl Bell {
    fn rung(&self) -> MutexGuard<'_, Rung> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Rung)) {
        change(&mut self.rung());
        self.0.1.notify_all();
    }

    /// Снаружи пришло новое: ответ модели, звук, телефон, загрузка.
    pub fn ring(&self) {
        self.change(|rung| (rung.look, rung.news) = (true, true));
    }

    /// Окно могло что-то поменять. Само оно это уже видит.
    pub fn nudge(&self) {
        self.change(|rung| rung.look = true);
    }

    pub fn finish(&self) {
        self.change(|rung| rung.over = true);
    }

    pub fn wait(&self, longest: Duration) -> Rung {
        let quiet = |rung: &mut Rung| *rung == Rung::default();
        let waited = self.0.1.wait_timeout_while(self.rung(), longest, quiet);
        let (mut rung, _) = waited.unwrap_or_else(PoisonError::into_inner);
        let over = rung.over;
        std::mem::replace(&mut *rung, Rung { over, ..Rung::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_is_never_missed_and_never_heard_twice() {
        let bell = Bell::default();
        assert_eq!(bell.wait(Duration::ZERO), Rung::default());
        bell.nudge();
        assert_eq!(bell.wait(Duration::from_secs(5)), Rung { look: true, ..Rung::default() });
        bell.nudge();
        bell.ring();
        assert!(bell.wait(Duration::from_secs(5)).news);
        assert_eq!(bell.wait(Duration::ZERO), Rung::default());
        bell.finish();
        assert!(bell.wait(Duration::from_secs(5)).over && bell.wait(Duration::from_secs(5)).over);
    }
}
