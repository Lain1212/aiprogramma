//! Подбор модуля зрения (mmproj) к модели.
use crate::{
    download::{self, Asset},
    model::{header, number, skip},
    paths,
    runtime::Outbox,
};
use anyhow::{Result, ensure};
use std::{
    fs,
    io::{Read, Seek},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

struct Family {
    name: &'static str,
    architecture: &'static str,
    vision_width: u64,
    projector: Asset<'static>,
}

static QWEN4: Family = Family {
    name: "qwen4-35b-a3b",
    architecture: "qwen4exp",
    vision_width: 1152,
    projector: Asset {
        name: "mmproj-Qwen4-35B-A3B-F16.gguf",
        bytes: 899_283_104,
        url: "https://huggingface.co/AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF/resolve/95e7771c7eddf10c46201b6f425bf03d353b175c/mmproj-Qwen4-35B-A3B-F16.gguf",
        sha256: "2cbab98319622627295d8bc182e79e504e5417c868633119fe1c0037561f1855",
    },
};
static QWEN3_VL: Family = Family {
    name: "qwen3vl-2b-instruct",
    architecture: "qwen3vl",
    vision_width: 1024,
    projector: Asset {
        name: "mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf",
        bytes: 445_053_216,
        url: "https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/52d6c8ffea26cc873ac5ad116f8631268d7eb503/mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf",
        sha256: "f9a68fabba69c3b81e153367b2c7521030b0fa8bb0de400c9599c8e6725f9c82",
    },
};

fn matches_name(stem: &str, family: &Family) -> bool {
    let Some(suffix) = stem.strip_prefix(family.name) else {
        return false;
    };
    if suffix.is_empty() {
        return true;
    }
    let Some(quant) = suffix.strip_prefix('-') else {
        return false;
    };
    let quant = quant.strip_prefix("ud-").unwrap_or(quant);
    if matches!(quant, "bf16" | "fp16" | "f16" | "f32") {
        return true;
    }
    // IQ2_XS, Q4_K_M, Q8_0 and related quantizations. Do not ignore
    // unrecognized model variants or treat part of a size as a match.
    quant
        .strip_prefix("iq")
        .or_else(|| quant.strip_prefix('q'))
        .is_some_and(|s| {
            matches!(s.as_bytes(), [b'1'..=b'8'] | [b'1'..=b'8', b'_', ..])
                && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
}

fn model_family(path: &Path) -> Option<(&'static Family, PathBuf)> {
    let file = path.file_name()?.to_str()?;
    let (stem, ext) = file.rsplit_once('.')?;
    if !ext.eq_ignore_ascii_case("gguf") {
        return None;
    }
    let mut first = path.to_owned();
    let mut base = stem;
    if let Some((left, total)) = stem.rsplit_once("-of-") {
        let (prefix, index) = left.rsplit_once('-')?;
        if total.len() != 5
            || index.len() != 5
            || !total
                .bytes()
                .chain(index.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let count = total.parse::<usize>().ok()?;
        if count > 1024 || !(1..=count).contains(&index.parse().ok()?) {
            return None;
        }
        // Only the first shard carries the full model metadata. model::inspect
        // validates the complete set of shards before the server starts.
        first = path.with_file_name(format!("{prefix}-00001-of-{total}.{ext}"));
        base = prefix;
    }
    let stem = base.to_ascii_lowercase().replace("qwen3-vl-", "qwen3vl-");
    let base4 = stem
        .strip_prefix("qwen4-35b-a3b-uncensored-ad-")
        .map(|q| format!("{}-{q}", QWEN4.name));
    if matches_name(base4.as_deref().unwrap_or(&stem), &QWEN4) {
        Some((&QWEN4, first))
    } else if matches_name(&stem, &QWEN3_VL) {
        Some((&QWEN3_VL, first))
    } else {
        None
    }
}

fn plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !m.is_symlink())
}

fn string(r: &mut impl Read) -> Result<String> {
    let len = number(r, 8)?;
    ensure!(len <= 1024);
    let mut bytes = vec![0; len as usize];
    r.read_exact(&mut bytes)?;
    Ok(String::from_utf8(bytes)?.to_ascii_lowercase())
}

// Inspect just the identifying keys, never tokenizer arrays or weights on the
// UI thread. Both variants project to 2048, so that dimension alone is unsafe.
fn compatible(path: &Path, family: &Family, projector: bool) -> Result<bool> {
    ensure!(plain_file(path));
    let (mut r, len) = header(path)?;
    ensure!(number(&mut r, 8)? > 0);
    let fields = number(&mut r, 8)?;
    let mut arch = String::new();
    let mut kind = String::new();
    let mut name = String::new();
    let mut vision = false;
    let mut width = None;
    let mut projection = None;
    let embedding_key = format!("{}.embedding_length", family.architecture);
    for _ in 0..fields.min(16) {
        ensure!(r.stream_position()? < 64 * 1024);
        let key = string(&mut r)?;
        let ty = number(&mut r, 4)?;
        match (key.as_str(), ty) {
            ("general.architecture", 8) => arch = string(&mut r)?,
            ("general.type", 8) => kind = string(&mut r)?,
            ("general.name", 8) => name = string(&mut r)?.replace(' ', "-"),
            ("clip.has_vision_encoder", 7) => vision = number(&mut r, 1)? == 1,
            ("clip.vision.embedding_length", 4) => width = Some(number(&mut r, 4)?),
            ("clip.vision.projection_dim", 4) => projection = Some(number(&mut r, 4)?),
            (k, 4) if !projector && k == embedding_key => projection = Some(number(&mut r, 4)?),
            (_, 9) => {
                let element = number(&mut r, 4)?;
                let count = number(&mut r, 8)?;
                ensure!(count <= 128);
                skip(&mut r, element, count)?;
            }
            _ => {
                skip(&mut r, ty, 1)?;
            }
        }
        if projection.is_some() && (!projector || width.is_some()) {
            break;
        }
    }
    ensure!(r.stream_position()? < len);
    Ok(projection == Some(2048)
        && if projector {
            arch == "clip"
                && kind == "mmproj"
                && name == family.name
                && vision
                && width == Some(family.vision_width)
        } else {
            arch == family.architecture && kind == "model"
        })
}

fn vision_dir() -> PathBuf {
    paths::root().join("Vision")
}

/// Модуль зрения для известной модели, который можно скачать.
pub fn downloadable(model: &Path) -> Option<&'static Asset<'static>> {
    let (family, first) = model_family(model)?;
    compatible(&first, family, false).unwrap_or(false).then_some(&family.projector)
}

pub fn install(asset: &Asset, out: &Outbox, stop: &AtomicBool) -> Result<PathBuf> {
    download::fetch(asset, &vision_dir(), stop, |n| {
        out.progress(
            format!("{} из {} МБ", n / 1_000_000, asset.bytes / 1_000_000),
            Some(n as f32 / asset.bytes as f32),
        )
    })
}

#[derive(Default)]
struct Card {
    name: String,
    clip: bool,
    embedding: Option<u64>,
}

/// Основные сведения из начала GGUF, без словаря и весов.
fn card(path: &Path) -> Result<Card> {
    let (mut r, _) = header(path)?;
    number(&mut r, 8)?;
    let fields = number(&mut r, 8)?;
    let mut card = Card::default();
    for _ in 0..fields.min(64) {
        let key = string(&mut r)?;
        let ty = number(&mut r, 4)?;
        match (key.as_str(), ty) {
            ("general.architecture", 8) => card.clip = string(&mut r)? == "clip",
            ("general.name", 8) => card.name = string(&mut r)?.replace([' ', '_'], "-"),
            // Модули для картинок и звука называют размер по-разному.
            (k, 4) if k.ends_with("projection_dim") || k.ends_with(".embedding_length") => {
                let n = number(&mut r, 4)?;
                if k.ends_with("projection_dim") || !k.starts_with("clip.") {
                    card.embedding = Some(n);
                }
            }
            (k, _) if k.starts_with("tokenizer.") => break,
            (_, 9) => {
                let element = number(&mut r, 4)?;
                let count = number(&mut r, 8)?;
                skip(&mut r, element, count)?;
            }
            _ => {
                skip(&mut r, ty, 1)?;
            }
        }
    }
    Ok(card)
}

/// Модуль рядом с моделью. Чужой не берётся: размер должен совпасть, а если
/// подходящих несколько, то и название.
fn sibling(model: &Path) -> Option<PathBuf> {
    let own = card(model).ok()?;
    let mut found: Vec<(PathBuf, Card)> = Vec::new();
    for entry in fs::read_dir(model.parent()?).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.contains("mmproj") && name.ends_with(".gguf") {
            let path = entry.path();
            if let Ok(c) = card(&path)
                && c.clip
                && c.embedding == own.embedding
            {
                found.push((path, c));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    if found.len() > 1 && !own.name.is_empty() {
        found.retain(|(_, c)| c.name == own.name);
    }
    // Варианты одного модуля отличаются только точностью.
    let same = found.iter().all(|(_, c)| c.name == found[0].1.name);
    found.into_iter().next().filter(|_| same).map(|(path, _)| path)
}

/// Выбранный пользователем модуль, иначе подходящий рядом с моделью или в папке Vision.
pub fn choose(model: &Path, configured: &str) -> Option<PathBuf> {
    let configured = Path::new(configured.trim());
    if configured.is_file() && allowed(model, configured) {
        return Some(configured.to_owned());
    }
    known(model).or_else(|| sibling(model).filter(|path| allowed(model, path)))
}

fn known(model: &Path) -> Option<PathBuf> {
    let (family, first) = model_family(model)?;
    if !compatible(&first, family, false).unwrap_or(false) {
        return None;
    }
    let ready = vision_dir().join(family.projector.name);
    if compatible(&ready, family, true).unwrap_or(false) {
        return Some(ready);
    }
    let fits = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        name.starts_with("mmproj") && compatible(path, family, true).unwrap_or(false)
    };
    let mut all: Vec<_> =
        fs::read_dir(model.parent()?).ok()?.flatten().map(|e| e.path()).filter(fits).collect();
    all.sort();
    all.into_iter().next()
}

/// Отсекает только заведомо чужой модуль. Остальное проверит llama.cpp.
fn allowed(model: &Path, projector: &Path) -> bool {
    let Some((family, _)) = model_family(model) else {
        return true;
    };
    let other = if family.name == QWEN4.name { &QWEN3_VL } else { &QWEN4 };
    !compatible(projector, other, true).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Маленький GGUF с нужными полями.
    fn gguf(path: &Path, fields: &[(&str, Result<u32, &str>)]) {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(1u64.to_le_bytes());
        b.extend((fields.len() as u64).to_le_bytes());
        for (key, value) in fields {
            b.extend((key.len() as u64).to_le_bytes());
            b.extend(key.as_bytes());
            match value {
                Ok(n) => {
                    b.extend(4u32.to_le_bytes());
                    b.extend(n.to_le_bytes());
                }
                Err(s) => {
                    b.extend(8u32.to_le_bytes());
                    b.extend((s.len() as u64).to_le_bytes());
                    b.extend(s.as_bytes());
                }
            }
        }
        b.extend([0; 64]);
        fs::write(path, b).unwrap();
    }

    fn clip(path: &Path, name: &str, size: u32) {
        gguf(
            path,
            &[
                ("general.architecture", Err("clip")),
                ("general.name", Err(name)),
                ("clip.vision.embedding_length", Ok(1024)),
                ("clip.vision.projection_dim", Ok(size)),
            ],
        );
    }

    #[test]
    fn picks_a_matching_neighbour_and_ignores_strangers() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let model = dir.join("My-Model-Q4.gguf");
        gguf(
            &model,
            &[
                ("general.architecture", Err("llama")),
                ("general.name", Err("My Model")),
                ("llama.embedding_length", Ok(2560)),
            ],
        );
        assert_eq!(choose(&model, ""), None);
        clip(&dir.join("mmproj-other.gguf"), "Other", 4096);
        assert_eq!(choose(&model, ""), None);
        let mine = dir.join("mmproj-F16.gguf");
        clip(&mine, "Whatever", 2560);
        assert_eq!(choose(&model, ""), Some(mine.clone()));
        // Второй подходящий по размеру: решает название.
        let exact = dir.join("mmproj-my.gguf");
        clip(&exact, "My_Model", 2560);
        assert_eq!(choose(&model, ""), Some(exact));
        assert_eq!(choose(&model, mine.to_str().unwrap()), Some(mine));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recognizes_known_families_and_resolves_shards() {
        let path = Path::new("Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00002-of-00002.gguf");
        let (family, first) = model_family(path).unwrap();
        assert_eq!(family.name, QWEN4.name);
        assert_eq!(first, Path::new("Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00001-of-00002.gguf"));
        assert!(!matches_name("qwen3vl-2b-instruct-q8_0", family));
        let (vl, _) = model_family(Path::new("Qwen3VL-2B-Instruct-Q4_K_M.gguf")).unwrap();
        assert!(matches_name("qwen3vl-2b-instruct-q8_0", vl));
        for file in [
            "Qwen4-35B-A3B0-Q8_0.gguf",
            "Qwen4-35B-A3B-Other-Q8_0.gguf",
            "Qwen4-35B-A3B-IQ2_XS-00003-of-00002.gguf",
            "Qwen4-35B-A3B-IQ2_XS.gguf.bak",
            "mmproj-Qwen4-35B-A3B-F16.gguf",
            "Qwen3VL-8B-Instruct-Q8_0.gguf",
        ] {
            assert!(model_family(Path::new(file)).is_none(), "{file}");
        }
    }

    #[test]
    #[ignore = "Use TEST_GGUF and TEST_MMPROJ for a real GGUF pair in one folder"]
    fn installed_pair() {
        let model = PathBuf::from(std::env::var_os("TEST_GGUF").unwrap());
        let expected = PathBuf::from(std::env::var_os("TEST_MMPROJ").unwrap());
        assert_eq!(choose(&model, ""), Some(expected));
    }
}
