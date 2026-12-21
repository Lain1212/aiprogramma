use anyhow::{Context, Result, bail};
use std::{
    fs::File,
    io::{BufReader, Read, Seek},
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Model {
    pub path: PathBuf,
    pub gib: f64,
    pub layers: usize,
    pub moe: bool,
}

pub(crate) fn number(r: &mut impl Read, n: usize) -> Result<u64> {
    let mut b = [0; 8];
    r.read_exact(&mut b[..n])?;
    Ok(u64::from_le_bytes(b))
}
pub(crate) fn skip(r: &mut BufReader<File>, ty: u64, count: u64) -> Result<Option<u64>> {
    if ty == 8 {
        if count > 2_000_000 {
            bail!("Слишком большой словарь GGUF")
        }
        for _ in 0..count {
            let n = number(r, 8)?;
            if n > 256 * 1024 * 1024 {
                bail!("Некорректная строка GGUF")
            }
            r.seek_relative(n as i64)?;
        }
        return Ok(None);
    }
    let size = match ty {
        0 | 1 | 7 => 1,
        2 | 3 => 2,
        4..=6 => 4,
        10..=12 => 8,
        _ => bail!("Тип метаданных GGUF {ty} не поддерживается"),
    };
    if count == 1 {
        return Ok(Some(number(r, size)?));
    }
    let bytes = count
        .checked_mul(size as u64)
        .context("Повреждён массив GGUF")?;
    r.seek_relative(bytes.try_into()?)?;
    Ok(None)
}
pub(crate) fn header(path: &Path) -> Result<(BufReader<File>, u64)> {
    let mut r = BufReader::new(File::open(path)?);
    let len = r.get_ref().metadata()?.len();
    let mut magic = [0; 4];
    r.read_exact(&mut magic)?;
    if &magic != b"GGUF" || !matches!(number(&mut r, 4)?, 2 | 3) || len < 32 {
        bail!("Повреждён файл или неподдерживаемая версия GGUF")
    }
    Ok((r, len))
}
pub fn inspect(name: &str) -> Result<Model> {
    let input = Path::new(name.trim().trim_matches('"'));
    if !input
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("gguf"))
    {
        bail!("Выберите файл .gguf")
    }
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Неверное имя GGUF")?;
    let mut path = input.to_owned();
    let mut total = 0u64;
    let mut parts = 1;
    if let Some((prefix, n)) = stem.rsplit_once("-of-").and_then(|(left, n)| {
        left.rsplit_once('-')
            .filter(|(_, i)| i.len() == 5 && i.parse::<usize>().is_ok() && n.len() == 5)
            .map(|(p, _)| (p, n))
    }) {
        parts = n.parse::<usize>()?;
        if !(1..=1024).contains(&parts) {
            bail!("Некорректное число частей GGUF")
        }
        for i in 1..=parts {
            let file = input.with_file_name(format!("{prefix}-{i:05}-of-{parts:05}.gguf"));
            total = total
                .checked_add(
                    header(&file)
                        .with_context(|| {
                            format!("Нет или повреждена часть {i}/{parts}: {}", file.display())
                        })?
                        .1,
                )
                .context("Некорректный размер GGUF")?;
            if i == 1 {
                path = file;
            }
        }
    }
    let (mut r, len) =
        header(&path).with_context(|| format!("Не удалось прочитать {}", path.display()))?;
    if total == 0 {
        total = len
    }
    let tensors = number(&mut r, 8)?;
    let fields = number(&mut r, 8)?;
    if tensors == 0 || fields > 100_000 {
        bail!("Повреждён заголовок GGUF")
    }
    let mut layers = 0;
    let mut experts = 0;
    for _ in 0..fields {
        let n = number(&mut r, 8)?;
        if n > 4096 {
            bail!("Некорректный ключ GGUF")
        }
        let mut key = vec![0; n as usize];
        r.read_exact(&mut key)?;
        let ty = number(&mut r, 4)?;
        if ty == 9 {
            let t = number(&mut r, 4)?;
            let count = number(&mut r, 8)?;
            skip(&mut r, t, count)?;
            continue;
        }
        let val = skip(&mut r, ty, 1)?.unwrap_or(0);
        if key.ends_with(b".block_count") {
            layers = val
        }
        if key.ends_with(b".expert_count") {
            experts = val
        }
        if key == b"split.count" && val > 1 && val != parts as u64 {
            bail!("GGUF требует {val} частей. Сохраните исходные имена файлов.")
        }
    }
    if r.stream_position()? >= len {
        bail!("Файл GGUF обрезан")
    }
    let lower = stem.to_lowercase();
    Ok(Model {
        path: std::path::absolute(path)?,
        gib: total as f64 / 1073741824.,
        layers: if (1..=1024).contains(&layers) {
            layers as usize
        } else {
            40
        },
        moe: experts > 1 || lower.contains("a3b") || lower.contains("moe"),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub ctx: usize,
    pub gpu: usize,
    pub cpu_moe: usize,
    pub batch: usize,
    pub threads: usize,
    pub fit_mib: Option<usize>,
}
impl Model {
    /// Multimodal MoE weights may include large, unevenly sized embeddings
    /// (e.g. Qwen4's second shard). Let llama.cpp measure actual tensor sizes.
    pub fn session_plans(
        &self,
        ram: f64,
        vram: f64,
        manual: Option<(usize, usize)>,
        vision: bool,
    ) -> Vec<Plan> {
        let mut plans = self.plans(ram, vram, manual);
        if self.moe && vision && manual.is_none() && vram >= 4.0 {
            let mut first = plans[0].clone();
            first.fit_mib = Some(if vram >= 8.0 { 2560 } else { 1024 });
            first.ctx = if vram >= 7.0 && ram >= 10.0 {
                12288
            } else {
                8192
            };
            first.batch = 128;
            first.threads = first.threads.min(8);
            plans.insert(0, first);
        }
        plans
    }

    pub fn plans(&self, ram: f64, vram: f64, manual: Option<(usize, usize)>) -> Vec<Plan> {
        let threads = std::thread::available_parallelism()
            .map_or(2, |x| x.get().saturating_sub(2).clamp(1, 12));
        let tight = self.gib > ram * 0.75;
        let budget = (vram - 1.6).max(0.) * 0.86;
        let layers = self.layers;
        let fraction = (budget / self.gib.max(0.01)).min(1.);
        let (ctx, gpu) = manual.unwrap_or_else(|| {
            let gpu = if fraction >= 1. {
                layers + 1
            } else if self.moe && fraction > 0.16 {
                layers
            } else {
                (fraction * layers as f64) as usize
            };
            (
                if tight {
                    4096
                } else if ram < 12. {
                    4096
                } else {
                    8192
                },
                gpu,
            )
        });
        let gpu = if vram > 0. { gpu.min(layers + 1) } else { 0 };
        // For MoE, reserve a share of VRAM for non-expert tensors on all layers.
        let experts = ((fraction - 0.16).max(0.) / 0.84 * layers as f64).floor() as usize;
        let cpu_moe = if self.moe && gpu > 0 && fraction < 1. && manual.is_none() {
            layers.saturating_sub(experts)
        } else {
            0
        };
        let first = Plan {
            fit_mib: None,
            ctx: ctx.clamp(512, 32768),
            gpu,
            cpu_moe,
            batch: if tight { 32 } else { 128 },
            threads,
        };
        let second_ctx = (first.ctx / 2).clamp(512, 4096);
        let third_ctx = (second_ctx / 2).clamp(512, 2048);
        let second = Plan {
            fit_mib: None,
            ctx: second_ctx,
            gpu: gpu / 2,
            cpu_moe: if self.moe && gpu > 1 { layers } else { 0 },
            batch: 16,
            threads,
        };
        let mut plans = vec![
            first,
            second,
            Plan {
                ctx: third_ctx,
                fit_mib: None,
                gpu: 0,
                cpu_moe: 0,
                batch: 16,
                threads,
            },
            Plan {
                ctx: 512,
                fit_mib: None,
                gpu: 0,
                cpu_moe: 0,
                batch: 16,
                threads,
            },
        ];
        plans.dedup();
        plans
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plans_for_35b() {
        let m = Model {
            path: PathBuf::new(),
            gib: 22.6,
            layers: 40,
            moe: true,
        };
        let plans = m.plans(11., 7., None);
        assert_eq!(plans.len(), 4);
        assert_eq!(plans[0].ctx, 4096);
        assert_eq!(plans[1].ctx, 2048);
        assert_eq!(plans[2].ctx, 1024);
        assert_eq!(plans[3].ctx, 512);
        assert!(plans[0].gpu > 0 && plans[0].cpu_moe > 0 && plans[0].cpu_moe < 40);
        assert!(plans[1].gpu < plans[0].gpu && plans[1].cpu_moe > plans[0].cpu_moe);
        assert_eq!(plans[2].gpu, 0);
        assert_eq!(plans[3].gpu, 0);
        assert!(m.plans(11., 0., None).iter().all(|p| p.gpu == 0));
        let vision = m.session_plans(15., 9., None, true);
        assert_eq!((vision[0].ctx, vision[0].fit_mib), (12288, Some(2560)));
        assert_eq!(vision[1..], m.plans(15., 9., None));
        assert!(
            m.session_plans(15., 9., Some((8192, 5)), true)[0]
                .fit_mib
                .is_none()
        );
        assert!(
            m.session_plans(15., 0., None, true)
                .iter()
                .all(|p| p.gpu == 0 && p.fit_mib.is_none())
        );
    }
    #[test]
    fn default_context_is_8192_when_memory_is_not_tight() {
        let m = Model {
            path: PathBuf::new(),
            gib: 4.0,
            layers: 32,
            moe: false,
        };
        let plans = m.plans(16.0, 0.0, None);
        assert_eq!(plans[0].ctx, 8192);
    }

    #[test]
    fn manual_context_is_clamped_to_32768() {
        let m = Model {
            path: PathBuf::new(),
            gib: 4.0,
            layers: 32,
            moe: false,
        };
        let plans = m.plans(16.0, 0.0, Some((65536, 0)));
        assert_eq!(plans[0].ctx, 32768);
    }

    #[test]
    fn missing_shard() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let first = dir.join("Qwen-00001-of-00002.gguf");
        let mut bytes = [0; 64];
        bytes[..4].copy_from_slice(b"GGUF");
        bytes[4] = 3;
        std::fs::write(&first, bytes).unwrap();
        let e = inspect(first.to_str().unwrap()).unwrap_err().to_string();
        assert!(e.contains("00002-of-00002.gguf"), "{e}");
        std::fs::remove_dir_all(dir).unwrap()
    }
}
