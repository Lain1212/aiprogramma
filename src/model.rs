use anyhow::{Context, Result, bail};
use std::{
    fs::File,
    io::{BufReader, Read, Seek},
    path::{Path, PathBuf},
};

/// Сведения из заголовка GGUF, нужные для запуска.
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub path: PathBuf,
    pub gib: f64,
    pub trained_context: usize,
    /// Байт памяти диалога на один токен при f16.
    pub kv_bytes: f64,
    /// В файле есть слой, который угадывает следующие слова (MTP).
    pub draft: bool,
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
    let mut meta = Meta::default();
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
            // У гибридных моделей число голов задано для каждого слоя.
            if key.ends_with(b".attention.head_count_kv") && matches!(t, 4 | 5) && count <= 1024 {
                for _ in 0..count {
                    meta.kv_heads += number(&mut r, 4)?;
                }
                meta.kv_heads_total = true;
            } else {
                skip(&mut r, t, count)?;
            }
            continue;
        }
        let val = skip(&mut r, ty, 1)?.unwrap_or(0);
        let ends = |s: &str| key.ends_with(s.as_bytes());
        if ends(".block_count") {
            meta.layers = val
        } else if ends(".context_length") {
            meta.context = val
        } else if ends(".embedding_length") {
            meta.embedding = val
        } else if ends(".attention.head_count") {
            meta.heads = val
        } else if ends(".attention.head_count_kv") {
            meta.kv_heads = val
        } else if ends(".attention.key_length") {
            meta.key = val
        } else if ends(".attention.value_length") {
            meta.value = val
        } else if ends(".nextn_predict_layers") {
            meta.draft = val > 0
        }
        if key == b"split.count" && val > 1 && val != parts as u64 {
            bail!("GGUF требует {val} частей. Сохраните исходные имена файлов.")
        }
    }
    if r.stream_position()? >= len {
        bail!("Файл GGUF обрезан")
    }
    Ok(Model {
        path: std::path::absolute(path)?,
        gib: total as f64 / GIB,
        trained_context: if (512..=1 << 24).contains(&meta.context) {
            meta.context as usize
        } else {
            8192
        },
        kv_bytes: meta.kv_bytes(),
        draft: meta.draft,
    })
}

const GIB: f64 = 1073741824.;
/// Видеопамять сверх самой модели: запас системе и рабочие буферы.
const RESERVE: f64 = 1.5;
/// Модуль зрения вместе с его буферами.
const SIGHT: f64 = 1.3;

#[derive(Default)]
struct Meta {
    layers: u64,
    context: u64,
    embedding: u64,
    heads: u64,
    kv_heads: u64,
    kv_heads_total: bool,
    key: u64,
    value: u64,
    draft: bool,
}

impl Meta {
    fn kv_bytes(&self) -> f64 {
        let heads = self.heads.max(1);
        let size = |n: u64| if n > 0 { n } else { self.embedding / heads } as f64;
        let total = match (self.kv_heads, self.kv_heads_total) {
            (n, true) => n as f64,
            (0, false) => (heads * self.layers) as f64,
            (n, false) => (n * self.layers) as f64,
        };
        // Поломанные метаданные не должны давать ни ноль, ни бесконечность.
        (total * (size(self.key) + size(self.value)) * 2.).clamp(1024., 4e6)
    }
}

/// Один вариант запуска. Раскладку слоёв по видеопамяти считает сам llama.cpp
/// (`--fit`): он знает точные размеры тензоров, а приложение может только гадать.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub ctx: usize,
    pub gpu: bool,
    /// Сколько видеопамяти оставить системе, МиБ.
    pub margin: usize,
    pub batch: usize,
    pub vision_on_gpu: bool,
    /// Угадывать слова наперёд и проверять их пачкой.
    pub draft: bool,
}

impl Model {
    /// Памяти хватает впритык: лишние кэши в RAM только навредят.
    pub fn tight(&self, ram: f64, vram: f64) -> bool {
        self.gib > (ram + (vram - 1.).max(0.)) * 0.8
    }

    fn context(&self, ram: f64, vram: f64, wanted: usize) -> usize {
        if wanted > 0 {
            return wanted.clamp(2048, self.trained_context.max(2048));
        }
        let kv = |ctx: usize| self.kv_bytes * ctx as f64 / GIB;
        // Память диалога лежит там же, где слои: на видеокарте либо в RAM.
        let pool = if vram > 2. { vram } else { ram };
        let ctx = if !self.tight(ram, vram) && kv(32768) < pool * 0.12 {
            32768
        } else if kv(16384) < pool * 0.25 {
            16384
        } else {
            8192
        };
        ctx.min(self.trained_context)
    }

    /// Варианты по убыванию скорости. Следующий берётся, если предыдущему не хватило памяти.
    pub fn plans(&self, ram: f64, vram: f64, wanted: usize) -> Vec<Plan> {
        let ctx = self.context(ram, vram, wanted);
        let less = (ctx / 2).max(4096).min(ctx);
        // Зрение занимает больше гигабайта. Если из-за него модель перестаёт
        // помещаться целиком, картинки пусть читает процессор: они нужны редко,
        // а отвечает модель постоянно.
        let need = self.gib + self.kv_bytes * ctx as f64 / GIB + RESERVE;
        let vision_on_gpu = need + SIGHT <= vram || need > vram;
        let cpu = |ctx| Plan { ctx, gpu: false, margin: 0, batch: 256, vision_on_gpu: false, draft: false };
        let mut plans = if vram > 0. {
            vec![
                Plan { ctx, gpu: true, margin: 1024, batch: 512, vision_on_gpu, draft: false },
                Plan { ctx: less, gpu: true, margin: 2560, batch: 256, vision_on_gpu: false, draft: false },
            ]
        } else {
            vec![Plan { batch: 512, ..cpu(ctx) }]
        };
        plans.push(cpu(less.min(8192)));
        plans
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moe35() -> Model {
        // 40 слоёв, 4 KV-головы по 128.
        Model { gib: 22.6, trained_context: 262144, kv_bytes: 81920., ..Default::default() }
    }

    #[test]
    fn a_model_that_fits_the_gpu_is_not_limited_by_free_ram() {
        // Раньше при 20 ГиБ свободной RAM такая модель получала 1024 токена.
        let m = Model { gib: 18., trained_context: 131072, kv_bytes: 81920., ..Default::default() };
        let plans = m.plans(20., 23., 0);
        assert_eq!((plans[0].ctx, plans[0].batch, plans[0].gpu), (32768, 512, true));
    }

    #[test]
    fn big_moe_on_a_small_gpu_keeps_a_usable_context_and_batch() {
        let plans = moe35().plans(11., 7., 0);
        assert!(moe35().tight(11., 7.));
        assert_eq!((plans[0].ctx, plans[0].batch), (16384, 512));
        assert_eq!((plans[1].ctx, plans[1].vision_on_gpu), (8192, false));
        assert!(!plans[2].gpu && plans[2].ctx >= 4096);
        assert!(moe35().plans(11., 0., 0).iter().all(|p| !p.gpu));
    }

    #[test]
    fn vision_leaves_the_card_only_to_let_the_whole_model_in() {
        let m = Model { gib: 5.5, trained_context: 131072, kv_bytes: 20000., ..Default::default() };
        let sees = |vram| m.plans(20., vram, 16384)[0].vision_on_gpu;
        assert!(sees(11.) && !sees(7.5) && sees(5.));
    }

    #[test]
    fn context_respects_the_user_and_the_model() {
        assert_eq!(moe35().plans(11., 7., 4096)[0].ctx, 4096);
        let small = Model { gib: 1., trained_context: 4096, kv_bytes: 1024., ..Default::default() };
        assert!(small.plans(16., 0., 0).iter().all(|p| p.ctx == 4096));
        assert_eq!(small.plans(16., 0., 65536)[0].ctx, 4096);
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

    #[test]
    #[ignore = "Set TEST_GGUF"]
    fn reads_a_real_header() {
        let m = inspect(&std::env::var("TEST_GGUF").unwrap()).unwrap();
        println!("{m:?} {:?}", m.plans(12., 8., 0));
        assert!(m.gib > 0.1 && m.trained_context >= 8192 && m.kv_bytes > 1024.);
    }
}
