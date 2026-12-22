//! Модели, которые можно поставить одной кнопкой. Любую другую GGUF можно выбрать файлом.
use crate::{download, download::Asset, monitor::ResourceSnapshot, paths, runtime::Outbox};
use anyhow::{Context, Result};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

pub struct Item {
    pub title: &'static str,
    pub about: &'static str,
    folder: &'static str,
    /// Первым идёт файл самой модели.
    files: &'static [Asset],
}

pub const ITEMS: [Item; 3] = [
    Item {
        title: "Быстрая",
        about: "Qwen3.5 4B. Для ноутбуков и слабых видеокарт",
        folder: "Qwen3.5-4B",
        files: &[
            Asset {
                name: "Qwen3.5-4B-Q4_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf",
                bytes: 2_740_937_888,
                sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
            },
            Asset {
                name: "mmproj-F16.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/mmproj-F16.gguf",
                bytes: 672_423_616,
                sha256: "cd88edcf8d031894960bb0c9c5b9b7e1fea6ebee02b9f7ce925a00d12891f864",
            },
        ],
    },
    Item {
        title: "Универсальная",
        about: "Qwen3.5 9B. Для видеокарт от 8 ГБ",
        folder: "Qwen3.5-9B",
        files: &[
            Asset {
                name: "Qwen3.5-9B-Q4_K_M.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf",
                bytes: 5_680_522_464,
                sha256: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
            },
            Asset {
                name: "mmproj-F16.gguf",
                url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/mmproj-F16.gguf",
                bytes: 918_166_080,
                sha256: "f70dc3509053962b0d0d3ee8a7eacebf5d60aa560cad78254ae8698516ae029f",
            },
        ],
    },
    Item {
        title: "Умная",
        about: "Qwen4 35B. Нужно 32 ГБ оперативной памяти и видеокарта от 8 ГБ",
        folder: "Qwen4-35B-A3B",
        files: &[
            Asset {
                name: "Qwen4-35B-A3B-UD-IQ2_XS-00001-of-00002.gguf",
                url: "https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/resolve/3260a77d6f04ad2a5b227b1915b6a1d148140fad/UD-IQ2_XS/Qwen4-35B-A3B-UD-IQ2_XS-00001-of-00002.gguf",
                bytes: 12_954_108_000,
                sha256: "790e2aa968be66f52fd0a0c0d34d41f7f4c1695e63bdb6e72212027076a2b155",
            },
            Asset {
                name: "Qwen4-35B-A3B-UD-IQ2_XS-00002-of-00002.gguf",
                url: "https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/resolve/3260a77d6f04ad2a5b227b1915b6a1d148140fad/UD-IQ2_XS/Qwen4-35B-A3B-UD-IQ2_XS-00002-of-00002.gguf",
                bytes: 11_520_258_240,
                sha256: "419b93856e79a6f2338160d98d3b6b75042c57786af92c3010405b7b808dc4b4",
            },
            Asset {
                name: "mmproj-F16.gguf",
                url: "https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/resolve/3260a77d6f04ad2a5b227b1915b6a1d148140fad/mmproj-F16.gguf",
                bytes: 899_283_200,
                sha256: "3805de49141d2695d7d399ec67766b9f9d9b5f7b00050c1f3e78b3793be77ac6",
            },
        ],
    },
];

impl Item {
    pub fn gigabytes(&self) -> f64 {
        self.files.iter().map(|f| f.bytes).sum::<u64>() as f64 / 1e9
    }

    pub fn path(&self) -> PathBuf {
        paths::models().join(self.folder).join(self.files[0].name)
    }

    pub fn installed(&self) -> bool {
        let dir = paths::models().join(self.folder);
        self.files
            .iter()
            .all(|f| std::fs::metadata(dir.join(f.name)).is_ok_and(|m| m.len() == f.bytes))
    }

    pub fn install(&self, out: &Outbox, stop: &AtomicBool) -> Result<PathBuf> {
        let dir = paths::models().join(self.folder);
        std::fs::create_dir_all(&dir).with_context(|| format!("Нет доступа к {}", dir.display()))?;
        let total: u64 = self.files.iter().map(|f| f.bytes).sum();
        let mut done = 0;
        for file in self.files {
            download::fetch(file, &dir, stop, |n| {
                let n = done + n;
                out.progress(
                    format!("{:.1} из {:.1} ГБ", n as f64 / 1e9, total as f64 / 1e9),
                    Some((n as f64 / total as f64) as f32),
                )
            })?;
            done += file.bytes;
        }
        anyhow::ensure!(!stop.load(Ordering::Acquire), "Загрузка остановлена");
        Ok(self.path())
    }
}

/// Самая сильная модель, которая будет работать на этом компьютере без мучений.
pub fn recommended(pc: &ResourceSnapshot) -> usize {
    let vram = pc.vram_total_gib.unwrap_or(0.);
    if vram >= 7.5 && pc.ram_total_gib + vram >= 38. {
        2
    } else if vram >= 7.5 {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_pinned() {
        for f in ITEMS.iter().flat_map(|i| i.files) {
            // Закреплённая ревизия, а не ветка main: содержимое не подменится.
            let revision = f.url.split("/resolve/").nth(1).unwrap().split('/').next().unwrap();
            assert!(f.url.starts_with("https://huggingface.co/") && f.url.ends_with(f.name));
            assert_eq!((revision.len(), f.sha256.len()), (40, 64), "{}", f.name);
        }
    }

    #[test]
    fn recommendation_follows_memory() {
        let pc = |ram, vram| ResourceSnapshot {
            ram_total_gib: ram,
            vram_total_gib: vram,
            ..Default::default()
        };
        assert_eq!(recommended(&pc(16., None)), 0);
        assert_eq!(recommended(&pc(64., Some(4.))), 0);
        assert_eq!(recommended(&pc(15.9, Some(8.))), 1);
        assert_eq!(recommended(&pc(31.9, Some(8.))), 2);
    }
}
