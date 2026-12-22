use anyhow::Result;
use std::time::Duration;

const NAP: Duration = Duration::from_millis(15);

#[cfg(windows)]
mod imp {
    use super::*;
    use anyhow::{Context, bail, ensure};
    use std::{
        collections::VecDeque,
        ptr::{null_mut, read_volatile},
        thread,
        time::Instant,
    };
    use windows_sys::Win32::Media::{Audio::*, MMSYSERR_BADDEVICEID, MMSYSERR_NODRIVER};

    const SIZE: u32 = size_of::<WAVEHDR>() as u32;
    const LOST: Duration = Duration::from_secs(3);

    fn format(rate: u32) -> WAVEFORMATEX {
        WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        }
    }

    struct Block {
        header: Box<WAVEHDR>,
        samples: Vec<i16>,
    }

    impl Block {
        fn new(mut samples: Vec<i16>) -> Self {
            let header = Box::new(WAVEHDR {
                lpData: samples.as_mut_ptr().cast(),
                dwBufferLength: (samples.len() * 2) as u32,
                ..Default::default()
            });
            Self { header, samples }
        }
        fn done(&self) -> bool {
            // SAFETY: заголовок жив, поле меняет драйвер звука из своего потока.
            unsafe { read_volatile(&raw const self.header.dwFlags) & WHDR_DONE != 0 }
        }
    }

    pub struct Microphone {
        device: HWAVEIN,
        blocks: VecDeque<Block>,
        fresh: Instant,
    }

    impl Microphone {
        pub fn open(rate: u32) -> Result<Self> {
            let mut device = null_mut();
            // SAFETY: устройство и формат живут до конца вызова, обратных вызовов нет.
            let code = unsafe {
                waveInOpen(&mut device, WAVE_MAPPER, &format(rate), 0, 0, CALLBACK_NULL)
            };
            match code {
                0 => (),
                MMSYSERR_BADDEVICEID | MMSYSERR_NODRIVER => {
                    bail!("Микрофон не найден. Подключите его и выберите в параметрах звука Windows")
                }
                code => bail!(
                    "Windows не дала включить микрофон, код {code}. Проверьте: Параметры → Конфиденциальность → Микрофон → доступ для классических приложений"
                ),
            }
            let mut mic = Self { device, blocks: VecDeque::new(), fresh: Instant::now() };
            for _ in 0..40 {
                let mut block = Block::new(vec![0; rate as usize / 20]);
                // SAFETY: блок лежит в куче и живёт, пока его не вернёт драйвер, см. Drop.
                let code = unsafe { waveInPrepareHeader(device, &mut *block.header, SIZE) };
                ensure!(code == 0, "Микрофон не принял настройки");
                mic.blocks.push_back(block);
                mic.give()?;
            }
            // SAFETY: устройство открыто.
            ensure!(unsafe { waveInStart(device) } == 0, "Микрофон не включился");
            Ok(mic)
        }

        fn give(&mut self) -> Result<()> {
            let block = self.blocks.back_mut().context("Нет буфера")?;
            // SAFETY: блок подготовлен и сейчас не у драйвера.
            let code = unsafe { waveInAddBuffer(self.device, &mut *block.header, SIZE) };
            ensure!(code == 0, "Микрофон отключился");
            Ok(())
        }

        pub fn read(&mut self) -> Result<Vec<i16>> {
            while !self.blocks.front().is_some_and(Block::done) {
                ensure!(self.fresh.elapsed() < LOST, "Микрофон отключился");
                thread::sleep(NAP);
            }
            self.fresh = Instant::now();
            let block = self.blocks.pop_front().context("Нет буфера")?;
            let got = block.header.dwBytesRecorded as usize / 2;
            let samples = block.samples[..got.min(block.samples.len())].to_vec();
            self.blocks.push_back(block);
            self.give()?;
            Ok(samples)
        }
    }

    impl Drop for Microphone {
        fn drop(&mut self) {
            // SAFETY: после waveInReset драйвер вернул все блоки, их можно освободить.
            unsafe {
                waveInReset(self.device);
                for block in &mut self.blocks {
                    waveInUnprepareHeader(self.device, &mut *block.header, SIZE);
                }
                waveInClose(self.device);
            }
        }
    }

    pub struct Speaker {
        device: HWAVEOUT,
        rate: u32,
        blocks: VecDeque<Block>,
    }

    impl Speaker {
        pub fn open(rate: u32) -> Result<Self> {
            let mut device = null_mut();
            // SAFETY: см. Microphone::open.
            let code = unsafe {
                waveOutOpen(&mut device, WAVE_MAPPER, &format(rate), 0, 0, CALLBACK_NULL)
            };
            ensure!(code == 0, "Не нашлось, куда вывести звук. Проверьте колонки или наушники");
            Ok(Self { device, rate, blocks: VecDeque::new() })
        }

        pub fn rate(&self) -> u32 {
            self.rate
        }

        pub fn play(&mut self, samples: &[i16], go: impl Fn() -> bool) -> Result<()> {
            for part in samples.chunks(self.rate as usize / 10) {
                self.wait(4, &go);
                if !go() {
                    break;
                }
                let mut block = Block::new(part.to_vec());
                // SAFETY: блок лежит в куче и живёт до waveOutUnprepareHeader.
                let code = unsafe {
                    waveOutPrepareHeader(self.device, &mut *block.header, SIZE);
                    waveOutWrite(self.device, &mut *block.header, SIZE)
                };
                ensure!(code == 0, "Колонки отключились");
                self.blocks.push_back(block);
            }
            Ok(())
        }

        pub fn drain(&mut self, go: impl Fn() -> bool) {
            self.wait(0, &go);
        }

        fn wait(&mut self, keep: usize, go: &impl Fn() -> bool) {
            let start = Instant::now();
            while self.blocks.len() > keep && start.elapsed() < LOST {
                if !go() {
                    // SAFETY: устройство открыто, вызов возвращает все блоки.
                    unsafe { waveOutReset(self.device) };
                }
                match self.blocks.front().is_some_and(Block::done) {
                    true => self.free(),
                    false => thread::sleep(NAP),
                }
            }
        }

        fn free(&mut self) {
            if let Some(mut block) = self.blocks.pop_front() {
                // SAFETY: блок уже вернулся от драйвера.
                unsafe { waveOutUnprepareHeader(self.device, &mut *block.header, SIZE) };
            }
        }
    }

    impl Drop for Speaker {
        fn drop(&mut self) {
            // SAFETY: после waveOutReset все блоки свободны.
            unsafe { waveOutReset(self.device) };
            while !self.blocks.is_empty() {
                self.free();
            }
            // SAFETY: блоков у драйвера не осталось.
            unsafe { waveOutClose(self.device) };
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    const ONLY: &str = "Голос работает только в Windows";

    pub struct Microphone;

    impl Microphone {
        pub fn open(_: u32) -> Result<Self> {
            anyhow::bail!(ONLY)
        }
        pub fn read(&mut self) -> Result<Vec<i16>> {
            std::thread::sleep(NAP);
            anyhow::bail!(ONLY)
        }
    }

    pub struct Speaker;

    impl Speaker {
        pub fn open(_: u32) -> Result<Self> {
            anyhow::bail!(ONLY)
        }
        pub fn rate(&self) -> u32 {
            0
        }
        pub fn play(&mut self, _: &[i16], _: impl Fn() -> bool) -> Result<()> {
            anyhow::bail!(ONLY)
        }
        pub fn drain(&mut self, _: impl Fn() -> bool) {}
    }
}

pub use imp::*;
