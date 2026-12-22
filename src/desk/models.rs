use std::path::{Path, PathBuf};

pub fn scan(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![(root.to_owned(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if path.is_dir() && depth < 3 {
                pending.push((path, depth + 1));
            } else if name.ends_with(".gguf")
                && !name.contains("mmproj")
                && (!name.contains("-of-") || name.contains("-00001-of-"))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

pub fn name(path: &str) -> String {
    let stem = Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    match stem.find("-00001-of-") {
        Some(at) => stem[..at].to_owned(),
        None => stem,
    }
}

/// Имя без служебных хвостов: «Qwen3.5 9B» вместо «Qwen3.5-9B-Q4_K_M».
pub fn brief(name: &str) -> String {
    let service = |part: &str| {
        let part = part.to_uppercase();
        let packed = part.trim_start_matches('I').strip_prefix('Q');
        packed.is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            || ["UD", "MTP", "GGUF", "F16", "BF16", "INSTRUCT", "IT"].contains(&part.as_str())
    };
    let parts: Vec<_> = name.split(['-', ' ']).take_while(|part| !service(part)).collect();
    let short = if parts.is_empty() { name.to_owned() } else { parts.join(" ") };
    crate::text::clip(&short, 24)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_skips_projectors_and_later_shards() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        for file in ["m.gguf", "a/x-00001-of-00002.gguf", "a/x-00002-of-00002.gguf", "a/b/mmproj-F16.gguf", "a/t.gguf.part"] {
            std::fs::write(dir.join(file), b"").unwrap();
        }
        assert_eq!(scan(&dir), [dir.join("a/x-00001-of-00002.gguf"), dir.join("m.gguf")]);
        assert_eq!(name("D/x-00001-of-00002.gguf"), "x");
        assert_eq!(brief("Qwen3.5-9B-Q4_K_M"), "Qwen3.5 9B");
        assert_eq!(brief("Qwen4-35B-A3B-UD-IQ2_XS"), "Qwen4 35B A3B");
        assert_eq!(brief("Q4_K_M"), "Q4_K_M");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
