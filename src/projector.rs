//! Portable Vision downloads first, then conservative sibling discovery.
//! Other models and ambiguous folders keep the explicit mmproj picker.
use crate::model::{header, number, skip};
use anyhow::{Result, ensure};
use std::{
    fs,
    io::{Read, Seek},
    path::{Component, Path, PathBuf},
};

mod download;
pub use download::{download, download_spec, vision_dir};

#[derive(Clone, Copy)]
pub struct DownloadSpec {
    pub name: &'static str,
    pub bytes: u64,
    model: &'static str,
    url: &'static str,
    sha256: &'static str,
    family: &'static Family,
}

struct Family {
    name: &'static str,
    architecture: &'static str,
    vision_width: u64,
}

const QWEN4: Family = Family {
    name: "qwen4-35b-a3b",
    architecture: "qwen4exp",
    vision_width: 1152,
};
const QWEN3_VL: Family = Family {
    name: "qwen3vl-2b-instruct",
    architecture: "qwen3vl",
    vision_width: 1024,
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

/// Only reject a known mismatch. Custom projectors still go through llama.cpp.
pub fn validate_pair(model: &Path, projector: &Path) -> Result<()> {
    download::verify_managed(projector)?;
    if let Some((family, _)) = model_family(model) {
        let other = if family.name == QWEN4.name {
            &QWEN3_VL
        } else {
            &QWEN4
        };
        ensure!(
            !compatible(projector, other, true).unwrap_or(false),
            "Выбран mmproj другой модели ({}). Выберите проектор для {} через «Найти» или «Выбрать».",
            other.name,
            family.name
        );
    }
    Ok(())
}

pub fn discover(model: &Path) -> Option<PathBuf> {
    if !model.is_absolute()
        || model.components().any(|c| c == Component::ParentDir)
        || !plain_file(model)
    {
        return None;
    }
    let (family, first) = model_family(model)?;
    if !compatible(&first, family, false).ok()? {
        return None;
    }
    // Keep multi-hundred-MB hashing on the worker, never on egui's UI thread.
    if let Some(path) = download::candidate(model) {
        return Some(path);
    }
    let mut result = None;
    for entry in fs::read_dir(model.parent()?).ok()? {
        let entry = entry.ok()?;
        let file = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let Some(stem) = file
            .strip_prefix("mmproj-")
            .and_then(|s| s.strip_suffix(".gguf"))
        else {
            continue;
        };
        if !matches_name(&stem.replace("qwen3-vl-", "qwen3vl-"), family) {
            continue;
        }
        let path = entry.path();
        if result.is_some() || !compatible(&path, family, true).ok()? {
            return None;
        }
        result = Some(path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_both_families_and_resolves_shards() {
        let path = Path::new("Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00002-of-00002.gguf");
        let (family, first) = model_family(path).unwrap();
        assert_eq!(download_spec(path).unwrap().bytes, 899_283_104);
        assert_eq!(
            download_spec(Path::new("Qwen3VL-2B-Instruct-Q4_K_M.gguf"))
                .unwrap()
                .bytes,
            445_053_216
        );
        assert_eq!(
            first,
            Path::new("Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00001-of-00002.gguf")
        );
        assert!(matches_name("qwen4-35b-a3b-f16", family));
        assert!(!matches_name("qwen3vl-2b-instruct-q8_0", family));
        let (vl, _) = model_family(Path::new("Qwen3VL-2B-Instruct-Q4_K_M.gguf")).unwrap();
        assert!(matches_name("qwen3vl-2b-instruct-q8_0", vl));
        assert!(!matches_name("qwen4-35b-a3b-f16", vl));
    }

    #[test]
    fn rejects_other_variants_and_invalid_parts() {
        for file in [
            "Qwen4-35B-A3B0-Q8_0.gguf",
            "Qwen4-35B-A3B-Other-Q8_0.gguf",
            "Qwen4-35B-A3B-IQ2_XS-00003-of-00002.gguf",
            "Qwen4-35B-A3B-IQ2_XS-00000-of-00002.gguf",
            "Qwen4-35B-A3B-IQ2_XS.gguf.bak",
            "mmproj-Qwen4-35B-A3B-F16.gguf",
            "Qwen3VL-8B-Instruct-Q8_0.gguf",
        ] {
            assert!(model_family(Path::new(file)).is_none(), "{file}");
        }
    }

    #[test]
    #[ignore = "Use TEST_GGUF and TEST_MMPROJ for a real GGUF pair"]
    fn installed_pair() {
        let path = PathBuf::from(std::env::var_os("TEST_GGUF").unwrap());
        let expected = PathBuf::from(std::env::var_os("TEST_MMPROJ").unwrap());
        validate_pair(&path, &expected).unwrap();
        if let Some(wrong) = std::env::var_os("TEST_WRONG_MMPROJ") {
            assert!(validate_pair(&path, Path::new(&wrong)).is_err());
        }
        let mut settings = crate::storage::AppSettings::default();
        settings.select_gguf(&path);
        assert_eq!(Path::new(&settings.mmproj), expected);
        settings.vision_disabled = true;
        settings.mmproj.clear();
        settings.find_projector();
        assert!(settings.mmproj.is_empty());
        assert_eq!(discover(&path), Some(expected));
    }
}
