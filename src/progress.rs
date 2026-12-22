use std::sync::{
    Arc,
    mpsc::{self, Receiver},
};

pub type Part = (String, Option<f32>);

/// Куда долгое дело сообщает, что оно сейчас делает и какая часть готова.
#[derive(Clone)]
pub struct Progress(Arc<dyn Fn(String, Option<f32>) + Send + Sync>);

impl Progress {
    pub fn new(tell: impl Fn(String, Option<f32>) + Send + Sync + 'static) -> Self {
        Self(Arc::new(tell))
    }

    pub fn channel(wake: impl Fn() + Send + Sync + 'static) -> (Self, Receiver<Part>) {
        let (tx, rx) = mpsc::channel();
        let tell = move |label, part| {
            let _ = tx.send((label, part));
            wake();
        };
        (Self::new(tell), rx)
    }

    pub fn tell(&self, label: impl Into<String>, part: Option<f32>) {
        (self.0)(label.into(), part)
    }
}
