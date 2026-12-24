use super::{
    Config, Seat, identity,
    notes::{Notes, Rates},
};
use crate::{engine, model, monitor::ResourceMonitor, progress::Progress};
use anyhow::{Context, Result};
use std::sync::atomic::AtomicBool;

const READS: f32 = 3500.;
const WRITES: f32 = 300.;
const MOVING: f32 = 4.;
const GAIN: f32 = 0.8;
const SPARE_RAM: f64 = 3.;
const DISK: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    Own,
    Beside(Seat),
    Instead(Seat),
}

#[derive(Clone, Copy)]
struct Memory {
    ram: f64,
    card: f64,
    freed_ram: f64,
    freed_card: f64,
}

#[derive(Clone, Copy)]
struct Costs {
    load: f32,
    read: f32,
    write: f32,
}

impl Costs {
    fn guess(rates: Rates, seat: Seat, gib: f64) -> Self {
        let (read, write) = match seat {
            Seat::Card => (500., 30.),
            Seat::Processor => (40., 7.),
        };
        Self {
            load: rates.load.unwrap_or((gib / DISK) as f32),
            read: rates.read.unwrap_or(read),
            write: rates.write.unwrap_or(write),
        }
    }

    fn known(rates: Rates) -> Option<Self> {
        Some(Self { load: rates.load?, read: rates.read?, write: rates.write? })
    }

    fn takes(self, tasks: usize) -> f32 {
        tasks as f32 * (READS / self.read + WRITES / self.write)
    }
}

fn judge(memory: Memory, needs: f64, main: Costs, card: Costs, processor: Costs, tasks: usize) -> Verdict {
    let roomy = needs + SPARE_RAM;
    let beside = |costs: Costs| costs.load + costs.takes(tasks);
    let instead = |costs: Costs| beside(costs) + MOVING + main.load;
    [
        (memory.card >= needs, Verdict::Beside(Seat::Card), beside(card)),
        (memory.ram >= roomy, Verdict::Beside(Seat::Processor), beside(processor)),
        (memory.freed_card >= needs, Verdict::Instead(Seat::Card), instead(card)),
        (memory.freed_ram >= roomy, Verdict::Instead(Seat::Processor), instead(processor)),
    ]
    .into_iter()
    .filter(|(fits, _, seconds)| *fits && *seconds < main.takes(tasks) * GAIN)
    .min_by(|a, b| a.2.total_cmp(&b.2))
    .map_or(Verdict::Own, |(_, verdict, _)| verdict)
}

pub fn weigh(main: &Config, on_card: bool, light: &Config, tasks: usize) -> Result<Verdict> {
    let silent = Progress::new(|_, _| ());
    let exe = engine::prepare(&main.server, on_card, &silent, &AtomicBool::new(false))?;
    let notes = Notes::open(&exe).context("Нет папки движка")?;
    let (heavy, small) = (model::inspect(&main.model)?, model::inspect(&light.model)?);
    let rates = notes.rates(&identity(&heavy, on_card, main.gentle));
    let Some(main) = Costs::known(rates) else { return Ok(Verdict::Own) };
    let (ram, card) = ResourceMonitor::new().sample().free();
    let cuda = engine::has_cuda(&exe);
    let memory = Memory {
        ram,
        card: if cuda { card } else { 0. },
        freed_ram: ram + heavy.gib,
        freed_card: if cuda { f64::from(rates.room) } else { 0. },
    };
    let costs = |seat| {
        let rates = notes.rates(&identity(&small, seat == Seat::Card, light.gentle));
        Costs::guess(rates, seat, small.gib)
    };
    Ok(judge(memory, small.takes(), main, costs(Seat::Card), costs(Seat::Processor), tasks))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEEDS: f64 = 4.;
    const UNKNOWN: Rates = Rates { load: None, room: 0., read: None, write: None };

    fn heavy(write: f32, load: f32) -> Costs {
        Costs { load, read: 150., write }
    }

    fn guess(seat: Seat) -> Costs {
        Costs::guess(UNKNOWN, seat, 2.7)
    }

    fn told(ram: f64, card: f64, freed_card: f64, main: Costs, tasks: usize) -> Verdict {
        let memory = Memory { ram, card, freed_ram: ram, freed_card };
        judge(memory, NEEDS, main, guess(Seat::Card), guess(Seat::Processor), tasks)
    }

    #[test]
    fn a_slow_model_steps_aside_when_the_card_is_full() {
        assert_eq!(told(6., 1., 11., heavy(5., 25.), 3), Verdict::Instead(Seat::Card));
        assert_eq!(told(6., 1., 11., heavy(5., 25.), 1), Verdict::Instead(Seat::Card));
        assert_eq!(told(6., 1., 11., heavy(5., 90.), 1), Verdict::Own);
    }

    #[test]
    fn both_stay_when_the_card_has_room() {
        assert_eq!(told(6., 9., 24., heavy(5., 25.), 1), Verdict::Beside(Seat::Card));
    }

    #[test]
    fn a_fast_model_does_everything_itself() {
        let main = Costs { load: 6., read: 1500., write: 45. };
        assert_eq!(told(20., 1., 7., main, 3), Verdict::Own);
        assert_eq!(told(20., 9., 24., main, 1), Verdict::Own);
    }

    #[test]
    fn nothing_moves_where_it_does_not_fit() {
        assert_eq!(told(5., 1., 3., heavy(2., 10.), 5), Verdict::Own);
    }

    #[test]
    fn the_processor_is_kept_only_while_it_pays() {
        let main = Costs { load: 20., read: 30., write: 3. };
        assert_eq!(told(20., 0., 0., main, 3), Verdict::Beside(Seat::Processor));
        let measured = Costs { load: 5., read: 15., write: 4. };
        let memory = Memory { ram: 20., card: 0., freed_ram: 40., freed_card: 0. };
        assert_eq!(judge(memory, NEEDS, main, guess(Seat::Card), measured, 3), Verdict::Own);
        let cramped = Memory { ram: 4., ..memory };
        let swift = Costs { load: 5., read: 60., write: 12. };
        assert_eq!(judge(cramped, NEEDS, main, guess(Seat::Card), swift, 3), Verdict::Instead(Seat::Processor));
    }

    #[test]
    fn an_unmeasured_model_is_not_compared() {
        assert!(Costs::known(UNKNOWN).is_none());
        assert!(Costs::known(Rates { load: Some(1.), read: Some(1.), write: Some(1.), room: 0. }).is_some());
    }
}
