//! Долгие дела в фоне. Каждое идёт в своём потоке, разные не мешают друг другу.
use crate::progress::{Part, Progress};
use anyhow::{Result, anyhow};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
};

pub type Done = Result<Option<PathBuf>>;

pub struct Job<K> {
    kind: K,
    label: String,
    part: Option<f32>,
    stop: Arc<AtomicBool>,
    progress: Receiver<Part>,
    result: Receiver<Done>,
}

impl<K> Job<K> {
    pub fn label(&self) -> &str {
        if self.label.is_empty() { "Подключаюсь" } else { &self.label }
    }

    pub fn part(&self) -> f32 {
        self.part.unwrap_or(0.)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
}

pub struct Jobs<K> {
    list: Vec<Job<K>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl<K: Copy + PartialEq> Jobs<K> {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { list: Vec::new(), wake }
    }

    pub fn get(&self, kind: K) -> Option<&Job<K>> {
        self.find(|known| known == kind)
    }

    pub fn find(&self, fits: impl Fn(K) -> bool) -> Option<&Job<K>> {
        self.list.iter().find(|job| fits(job.kind))
    }

    /// `false` — такое дело уже идёт.
    pub fn start(
        &mut self,
        kind: K,
        work: impl FnOnce(&Progress, &AtomicBool) -> Done + Send + 'static,
    ) -> bool {
        if self.get(kind).is_some() {
            return false;
        }
        let stop = Arc::<AtomicBool>::default();
        let (flag, wake) = (stop.clone(), self.wake.clone());
        let (out, progress) = Progress::channel({
            let wake = wake.clone();
            move || wake()
        });
        let (tx, result) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work(&out, &flag));
            wake();
        });
        self.list.push(Job { kind, label: String::new(), part: None, stop, progress, result });
        true
    }

    /// Чем закончились дела. Те, что остановил пользователь, пропадают молча.
    pub fn finished(&mut self) -> Vec<(K, Done)> {
        let mut finished = Vec::new();
        self.list.retain_mut(|job| {
            while let Ok(part) = job.progress.try_recv() {
                (job.label, job.part) = part;
            }
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => Err(anyhow!("Внутренняя ошибка фоновой задачи")),
            };
            if result.is_ok() || !job.stop.load(Ordering::Acquire) {
                finished.push((job.kind, result));
            }
            false
        });
        finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait(jobs: &mut Jobs<u8>, count: usize) -> Vec<(u8, Done)> {
        let (mut all, start) = (Vec::new(), Instant::now());
        while all.len() < count && start.elapsed() < Duration::from_secs(5) {
            all.extend(jobs.finished());
            std::thread::sleep(Duration::from_millis(5));
        }
        all
    }

    #[test]
    fn different_jobs_run_side_by_side() {
        let mut jobs = Jobs::new(Arc::new(|| ()));
        let (open, gate) = mpsc::channel::<()>();
        assert!(jobs.start(1, move |out, _| {
            out.tell("половина", Some(0.5));
            gate.recv()?;
            Ok(Some("a".into()))
        }));
        assert!(!jobs.start(1, |_, _| Ok(None)), "такое дело уже идёт");
        assert!(jobs.start(2, |_, _| Err(anyhow!("сломалось"))));
        let first = wait(&mut jobs, 1);
        assert!(first[0].0 == 2 && first[0].1.is_err());
        let long = jobs.get(1).unwrap();
        assert_eq!((long.label(), long.part()), ("половина", 0.5));
        open.send(()).unwrap();
        let second = wait(&mut jobs, 1);
        assert_eq!((second[0].0, second[0].1.as_ref().unwrap()), (1, &Some("a".into())));
        assert!(jobs.start(1, |_, _| Ok(None)), "законченное можно начать снова");
    }

    #[test]
    fn a_stopped_job_leaves_quietly_and_a_broken_one_does_not() {
        let mut jobs = Jobs::new(Arc::new(|| ()));
        jobs.start(1, |_, stop| {
            while !stop.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            Err(anyhow!("остановлено"))
        });
        jobs.get(1).unwrap().stop();
        jobs.start(2, |_, _| panic!("нарочно"));
        let left = wait(&mut jobs, 1);
        assert!(left.len() == 1 && left[0].0 == 2 && left[0].1.is_err());
    }
}
