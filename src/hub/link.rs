//! Телефон слушают и показывают ему новое на каждом шаге помощника.
use super::{Hub, Kind};
use crate::{
    agenda::Power,
    phone::{Around, Ears, Hearing},
    storage::AppSettings,
};
use std::time::Duration;

impl Hub {
    pub(super) fn tune_phone(&mut self) {
        let on = self.desk.settings.phone;
        let AppSettings { away, relay, .. } = &self.desk.settings;
        let result = self.phone.as_mut().map_or(Ok(()), |phone| {
            phone.turn(on)?;
            phone.away(*away, relay);
            Ok(())
        });
        if result.is_err() {
            self.desk.settings.phone = false;
        }
        self.report(|_| result);
    }

    pub(super) fn serve_phone(&mut self) {
        let wishes = self.phone.as_mut().map(|phone| phone.serve(&mut self.desk)).unwrap_or_default();
        if wishes.stay {
            self.stay();
        }
        if wishes.voice && !self.talk.installed && self.jobs.get(Kind::Voice).is_none() {
            self.install_voice();
        }
    }

    pub(super) fn show_phone(&mut self) -> Option<Duration> {
        let loading = self.jobs.get(Kind::Voice);
        let state = match loading {
            Some(_) => Ears::Loading,
            None if self.talk.installed => Ears::Ready,
            None => Ears::Missing,
        };
        let voice = Hearing { state, part: loading.map(|job| job.part()) };
        let leaving = self.plans.leaving.map(|leaving| match leaving.power {
            Power::Off => "Компьютер вот-вот выключится".to_owned(),
            Power::Sleep => "Компьютер вот-вот уснёт".to_owned(),
        });
        self.phone.as_mut()?.show(&self.desk, &Around { voice, leaving })
    }
}
