use crate::{download, download::Asset, monitor::ResourceSnapshot, paths, progress::Progress};
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub struct Item {
    pub title: &'static str,
    pub about: &'static str,
    pub card: f64,
    pub builds: [Build; 2],
}

pub struct Build {
    folder: &'static str,
    files: &'static [Asset<'static>],
}

pub static ITEMS: [Item; 3] = [
    Item {
        title: "Быстрая",
        about: "Qwen3.5 4B. Для ноутбуков и слабых видеокарт",
        card: 5.,
        builds: [
            Build {
                folder: "Qwen3.5-4B-MTP",
                files: &[
                    Asset {
                        name: "Qwen3.5-4B-Q4_K_M.gguf",
                        url: "https://huggingface.co/unsloth/Qwen3.5-4B-MTP-GGUF/resolve/86835bf9949e4d14d6860f7910b1340ad4f271a9/Qwen3.5-4B-Q4_K_M.gguf",
                        bytes: 2_834_975_040,
                        sha256: "3874209241c9a397e2f62cd3f70f80fd2dfbf0dfccb6838416bdb48a714e8630",
                    },
                    Asset {
                        name: "mmproj-F16.gguf",
                        url: "https://huggingface.co/unsloth/Qwen3.5-4B-MTP-GGUF/resolve/86835bf9949e4d14d6860f7910b1340ad4f271a9/mmproj-F16.gguf",
                        bytes: 672_423_488,
                        sha256: "d63b1a847fe9cd52e8e1525008cd33703821299f5a9eae40b2865426208767e7",
                    },
                ],
            },
            Build {
                folder: "Qwen3.5-4B-Uncensored",
                files: &[
                    Asset {
                        name: "Qwen3.5-4B-Uncensored-HauhauCS-Aggressive-Q4_K_M.gguf",
                        url: "https://huggingface.co/HauhauCS/Qwen3.5-4B-Uncensored-HauhauCS-Aggressive/resolve/c09cdbcdb1fefad6d335809d445621b5f5ba0c6e/Qwen3.5-4B-Uncensored-HauhauCS-Aggressive-Q4_K_M.gguf",
                        bytes: 2_707_513_696,
                        sha256: "79e28ecacf84e75b6056cf4059636d435aa9eb67795780f7b7dbc7d32a962741",
                    },
                    Asset {
                        name: "mmproj-F16.gguf",
                        url: "https://huggingface.co/unsloth/Qwen3.5-4B-MTP-GGUF/resolve/86835bf9949e4d14d6860f7910b1340ad4f271a9/mmproj-F16.gguf",
                        bytes: 672_423_488,
                        sha256: "d63b1a847fe9cd52e8e1525008cd33703821299f5a9eae40b2865426208767e7",
                    },
                ],
            },
        ],
    },
    Item {
        title: "Универсальная",
        about: "Qwen3.5 9B. Для видеокарт от 8 ГБ",
        card: 7.5,
        builds: [
            Build {
                folder: "Qwen3.5-9B-MTP",
                files: &[
                    Asset {
                        name: "Qwen3.5-9B-Q4_K_M.gguf",
                        url: "https://huggingface.co/unsloth/Qwen3.5-9B-MTP-GGUF/resolve/9716a636ee4bddc3fed678220b7a33dd2a4160ae/Qwen3.5-9B-Q4_K_M.gguf",
                        bytes: 5_868_826_976,
                        sha256: "e8dd94817e95d6c0939102049d068418269978377b13616c4726235e232841fe",
                    },
                    Asset {
                        name: "mmproj-F16.gguf",
                        url: "https://huggingface.co/unsloth/Qwen3.5-9B-MTP-GGUF/resolve/9716a636ee4bddc3fed678220b7a33dd2a4160ae/mmproj-F16.gguf",
                        bytes: 918_165_984,
                        sha256: "5a40d1f771686432172a4981018a0d30d03a5aaf5793a5badd5416573362a232",
                    },
                ],
            },
            Build {
                folder: "Qwen3.5-9B-Uncensored",
                files: &[
                    Asset {
                        name: "Qwen3.5-9B-Uncensored-HauhauCS-Aggressive-Q4_K_M.gguf",
                        url: "https://huggingface.co/HauhauCS/Qwen3.5-9B-Uncensored-HauhauCS-Aggressive/resolve/0a41c68809d375475f954be12ba7c40efa56c2a9/Qwen3.5-9B-Uncensored-HauhauCS-Aggressive-Q4_K_M.gguf",
                        bytes: 5_627_044_224,
                        sha256: "2ca636d9e81d3d23ca9b60c234fe185d30ec082eeba69ce770fdb0c76559a4f5",
                    },
                    Asset {
                        name: "mmproj-F16.gguf",
                        url: "https://huggingface.co/unsloth/Qwen3.5-9B-MTP-GGUF/resolve/9716a636ee4bddc3fed678220b7a33dd2a4160ae/mmproj-F16.gguf",
                        bytes: 918_165_984,
                        sha256: "5a40d1f771686432172a4981018a0d30d03a5aaf5793a5badd5416573362a232",
                    },
                ],
            },
        ],
    },
    Item {
        title: "Умная",
        about: "Qwen4 35B, нужно 32 ГБ оперативной памяти. Целиком влезает только в видеокарту на 32 ГБ, на других часть считает процессор, и ответы заметно медленнее",
        card: 27.,
        builds: [
            Build {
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
            Build {
                folder: "Qwen4-35B-A3B-Uncensored",
                files: &[
                    Asset {
                        name: "Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00001-of-00002.gguf",
                        url: "https://huggingface.co/AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF/resolve/e2b8f44da7572a0aab765d53989773b6e73eac43/Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00001-of-00002.gguf",
                        bytes: 12_709_689_632,
                        sha256: "ea8aebb0039f5473b6c36191a45b71465df6c14935201aea24a77a38cac508ba",
                    },
                    Asset {
                        name: "Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00002-of-00002.gguf",
                        url: "https://huggingface.co/AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF/resolve/e2b8f44da7572a0aab765d53989773b6e73eac43/Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00002-of-00002.gguf",
                        bytes: 11_520_258_240,
                        sha256: "49b857ad091ade192fedea77effbb613853803ec78cfef2a021d0502106ad089",
                    },
                    Asset {
                        name: "mmproj-Qwen4-35B-A3B-F16.gguf",
                        url: "https://huggingface.co/AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF/resolve/e2b8f44da7572a0aab765d53989773b6e73eac43/mmproj-Qwen4-35B-A3B-F16.gguf",
                        bytes: 899_283_104,
                        sha256: "2cbab98319622627295d8bc182e79e504e5417c868633119fe1c0037561f1855",
                    },
                ],
            },
        ],
    },
];

impl Build {
    pub fn gigabytes(&self) -> f64 {
        self.files.iter().map(|f| f.bytes).sum::<u64>() as f64 / 1e9
    }

    fn weight(&self) -> u64 {
        self.files.iter().filter(|f| !f.name.starts_with("mmproj")).map(|f| f.bytes).sum()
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

    pub fn place(&self, models: &[PathBuf]) -> Option<PathBuf> {
        let (own, main) = (self.path(), &self.files[0]);
        if self.installed() {
            return Some(own);
        }
        let same = |path: &&PathBuf| {
            **path != own
                && path.file_name().is_some_and(|name| name == main.name)
                && std::fs::metadata(path).is_ok_and(|m| m.len() == main.bytes)
        };
        models.iter().find(same).cloned()
    }

    pub fn install(&self, out: &Progress, stop: &AtomicBool) -> Result<PathBuf> {
        let dir = paths::models().join(self.folder);
        std::fs::create_dir_all(&dir).with_context(|| format!("Нет доступа к {}", dir.display()))?;
        let total: u64 = self.files.iter().map(|f| f.bytes).sum();
        let mut done = 0;
        for file in self.files {
            download::fetch(file, &dir, stop, |n| {
                let n = done + n;
                out.tell(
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

pub fn title(path: &Path) -> Option<String> {
    ITEMS.iter().find_map(|item| {
        let [usual, free] = &item.builds;
        if usual.path() == path {
            Some(item.title.to_owned())
        } else {
            (free.path() == path).then(|| format!("{} без цензуры", item.title))
        }
    })
}

pub fn uncensored(name: &str) -> bool {
    let name = name.to_lowercase();
    ["uncensored", "abliterated", "heretic"].iter().any(|word| name.contains(word))
}

fn weight(path: &Path) -> Option<u64> {
    let size = |path: &Path| std::fs::metadata(path).map(|m| m.len()).ok();
    let name = path.file_name()?.to_str()?;
    let Some((head, tail)) = name.split_once("-00001-of-") else { return size(path) };
    let parts: usize = tail.split('.').next()?.parse().ok()?;
    let part = |i| size(&path.with_file_name(format!("{head}-{i:05}-of-{tail}")));
    (1..=parts.min(1024)).map(part).sum()
}

pub fn lighter(main: &Path, models: &[PathBuf]) -> Option<PathBuf> {
    let free = main.file_name().is_some_and(|name| uncensored(&name.to_string_lossy()));
    smallest(weight(main)? / 2, free, |build| build.place(models))
}

fn smallest(limit: u64, free: bool, have: impl Fn(&Build) -> Option<PathBuf>) -> Option<PathBuf> {
    let fit = |build: &Build| have(build).filter(|_| build.weight() <= limit);
    ITEMS.iter().find_map(|item| {
        let [usual, other] = &item.builds;
        free.then_some(other).and_then(fit).or_else(|| fit(usual))
    })
}

pub fn recommended(pc: &ResourceSnapshot) -> usize {
    let vram = pc.vram_total_gib.unwrap_or(0.);
    ITEMS.iter().rposition(|item| item.card <= vram).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_pinned() {
        for f in ITEMS.iter().flat_map(|i| &i.builds).flat_map(|b| b.files) {
            let revision = f.url.split("/resolve/").nth(1).unwrap().split('/').next().unwrap();
            assert!(f.url.starts_with("https://huggingface.co/") && f.url.ends_with(f.name));
            assert_eq!((revision.len(), f.sha256.len()), (40, 64), "{}", f.name);
        }
    }

    #[test]
    fn every_build_has_its_own_folder_and_name() {
        let builds: Vec<_> = ITEMS.iter().flat_map(|i| &i.builds).collect();
        let folders: std::collections::HashSet<_> = builds.iter().map(|b| b.folder).collect();
        assert_eq!(folders.len(), builds.len());
        assert_eq!(title(&ITEMS[0].builds[0].path()).as_deref(), Some("Быстрая"));
        assert_eq!(title(&ITEMS[2].builds[1].path()).as_deref(), Some("Умная без цензуры"));
        assert_eq!(title(Path::new("m.gguf")), None);
        assert_eq!(builds[0].place(&[builds[0].path()]), None);
    }

    #[test]
    fn a_lighter_model_is_at_least_twice_as_small_and_of_the_same_kind() {
        let all = |build: &Build| Some(PathBuf::from(build.folder));
        let pick = |main: &Build, free| smallest(main.weight() / 2, free, all).map(|p| p.display().to_string());
        let [fast, middle, smart] = &ITEMS;
        assert_eq!(pick(&smart.builds[0], false).as_deref(), Some("Qwen3.5-4B-MTP"));
        assert_eq!(pick(&smart.builds[1], true).as_deref(), Some("Qwen3.5-4B-Uncensored"));
        assert_eq!(pick(&middle.builds[0], false).as_deref(), Some("Qwen3.5-4B-MTP"));
        assert_eq!(pick(&fast.builds[0], false), None);
        let usual = |build: &Build| (!uncensored(build.folder)).then(|| PathBuf::from(build.folder));
        let found = smallest(smart.builds[1].weight() / 2, true, usual);
        assert_eq!(found, Some("Qwen3.5-4B-MTP".into()));
    }

    #[test]
    fn every_part_of_a_split_model_counts() {
        let dir = std::env::temp_dir().join(format!("Части {}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("m-00001-of-00002.gguf"), [0; 5]).unwrap();
        assert_eq!(weight(&dir.join("m-00001-of-00002.gguf")), None);
        std::fs::write(dir.join("m-00002-of-00002.gguf"), [0; 7]).unwrap();
        assert_eq!(weight(&dir.join("m-00001-of-00002.gguf")), Some(12));
        assert_eq!(weight(&dir.join("m-00002-of-00002.gguf")), Some(7));
        std::fs::remove_dir_all(dir).unwrap();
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
        assert_eq!(recommended(&pc(31.9, Some(12.))), 1);
        assert_eq!(recommended(&pc(64., Some(24.))), 1);
        assert_eq!(recommended(&pc(64., Some(31.9))), 2);
    }
}
