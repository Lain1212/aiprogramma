use anyhow::{Context, Result, bail};
use std::{
    fs::File,
    io::{BufReader, Read, Seek},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub path: PathBuf,
    pub gib: f64,
    pub trained_context: usize,
    pub kv_bytes: f64,
    pub draft: bool,
    pub experts: bool,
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
            meta.draft = val
        } else if ends(".full_attention_interval") {
            meta.interval = val
        } else if ends(".expert_count") {
            meta.experts = val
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
        draft: meta.draft > 0,
        experts: meta.experts > 0,
    })
}

const GIB: f64 = 1073741824.;
const COMPUTE_GIB: f64 = 0.5;
const SPARE_GIB: f64 = 1.;
const LEAST_GIB: f64 = 0.5;
const VISION_GIB: f64 = 1.3;
const BESIDE_CONTEXT: usize = 12288;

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
    draft: u64,
    interval: u64,
    experts: u64,
}

impl Meta {
    fn kv_bytes(&self) -> f64 {
        let heads = self.heads.max(1);
        let size = |n: u64| if n > 0 { n } else { self.embedding / heads } as f64;
        let layers = match self.interval {
            0 | 1 => self.layers,
            interval => self.layers / interval + self.draft,
        };
        let total = match (self.kv_heads, self.kv_heads_total) {
            (n, true) => n as f64,
            (0, false) => (heads * layers) as f64,
            (n, false) => (n * layers) as f64,
        };
        (total * (size(self.key) + size(self.value)) * 2.).clamp(1024., 4e6)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub ctx: usize,
    pub gpu: bool,
    pub margin: usize,
    pub batch: usize,
    pub vision_on_gpu: bool,
    pub draft: bool,
}

impl Model {
    pub fn tight(&self, ram: f64, vram: f64) -> bool {
        self.gib > (ram + (vram - 1.).max(0.)) * 0.8
    }

    fn needs(&self, ctx: usize) -> f64 {
        self.gib + self.kv_bytes * ctx as f64 / GIB + COMPUTE_GIB
    }

    pub fn takes(&self) -> f64 {
        self.needs(BESIDE_CONTEXT) + LEAST_GIB
    }

    pub fn beside(&self, card: bool, vram: f64) -> Option<Plan> {
        let plan = Plan {
            ctx: BESIDE_CONTEXT.min(self.trained_context),
            gpu: card,
            margin: 512,
            batch: 512,
            vision_on_gpu: false,
            draft: false,
        };
        (!card || self.takes() <= vram).then_some(plan)
    }

    fn context(&self, ram: f64, vram: f64, wanted: usize) -> usize {
        if wanted > 0 {
            return wanted.clamp(2048, self.trained_context.max(2048));
        }
        let kv = |ctx: usize| self.kv_bytes * ctx as f64 / GIB;
        let whole = |ctx| self.needs(ctx) + SPARE_GIB <= vram;
        let pool = if vram > 2. { vram } else { ram };
        let long = kv(32768) < pool * 0.12 && (whole(32768) || !whole(16384));
        let ctx = if !self.tight(ram, vram) && long {
            32768
        } else if !whole(16384) && self.needs(16384) + LEAST_GIB > vram && self.needs(12288) + LEAST_GIB <= vram {
            12288
        } else if kv(16384) < pool * 0.25 {
            16384
        } else {
            8192
        };
        ctx.min(self.trained_context)
    }

    pub fn plans(&self, ram: f64, vram: f64, wanted: usize) -> Vec<Plan> {
        let ctx = self.context(ram, vram, wanted);
        let less = (ctx / 2).max(4096).min(ctx);
        let left = vram - self.needs(ctx);
        let (margin, vision_on_gpu) = match left {
            left if left >= SPARE_GIB + VISION_GIB => (1024, true),
            left if left >= SPARE_GIB => (1024, false),
            left if left >= LEAST_GIB => (512, false),
            _ => (1024, true),
        };
        let batch = if self.experts && left < LEAST_GIB { 1024 } else { 512 };
        let cpu = |ctx| Plan { ctx, gpu: false, margin: 0, batch: 256, vision_on_gpu: false, draft: false };
        let mut plans = if vram > 0. {
            vec![
                Plan { ctx, gpu: true, margin, batch, vision_on_gpu, draft: false },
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
        Model { gib: 22.6, trained_context: 262144, kv_bytes: 22528., experts: true, ..Default::default() }
    }

    #[test]
    fn a_model_that_fits_the_gpu_is_not_limited_by_free_ram() {
        let m = Model { gib: 18., trained_context: 131072, kv_bytes: 81920., ..Default::default() };
        let plans = m.plans(20., 23., 0);
        assert_eq!((plans[0].ctx, plans[0].batch, plans[0].gpu), (32768, 512, true));
    }

    #[test]
    fn big_moe_on_a_small_gpu_keeps_a_usable_context_and_batch() {
        let plans = moe35().plans(11., 7., 0);
        assert!(moe35().tight(11., 7.));
        assert_eq!((plans[0].ctx, plans[0].batch), (16384, 1024));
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
    fn a_model_that_almost_fits_goes_to_the_card_whole() {
        let m = Model { gib: 5.47, trained_context: 262144, kv_bytes: 36864., ..Default::default() };
        let plan = |vram| m.plans(20., vram, 0).remove(0);
        assert_eq!((plan(7.1).ctx, plan(7.1).margin, plan(7.1).vision_on_gpu), (16384, 512, false));
        assert_eq!((plan(6.95).ctx, plan(6.95).margin), (12288, 512));
        assert_eq!((plan(11.).ctx, plan(11.).margin, plan(11.).vision_on_gpu), (32768, 1024, true));
        assert_eq!((plan(5.5).ctx, plan(5.5).margin, plan(5.5).batch), (16384, 1024, 512));
    }

    #[test]
    fn history_lives_only_in_some_layers_of_a_mixed_model() {
        let mixed = Meta { layers: 33, heads: 16, kv_heads: 4, key: 256, value: 256, draft: 1, interval: 4, ..Default::default() };
        assert_eq!(mixed.kv_bytes(), 36864.);
        assert_eq!(Meta { interval: 0, ..mixed }.kv_bytes(), 135168.);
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
