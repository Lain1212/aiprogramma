use super::*;
use std::sync::atomic::AtomicU64;

fn sandbox() -> Result<PathBuf> {
    let path = std::env::temp_dir().join(format!("LocalPC Vision тест {}", uuid::Uuid::new_v4()));
    fs::create_dir(&path)?;
    Ok(path.join("Vision"))
}

// Minimal GGUF header for tests. The production digest pins the entire file.
fn fixture() -> (DownloadSpec, Vec<u8>) {
    fn string(out: &mut Vec<u8>, value: &str) {
        out.extend((value.len() as u64).to_le_bytes());
        out.extend(value.as_bytes());
    }
    let mut b = b"GGUF".to_vec();
    b.extend(3u32.to_le_bytes());
    b.extend(1u64.to_le_bytes());
    b.extend(6u64.to_le_bytes());
    for (key, value) in [
        ("general.architecture", "clip"),
        ("general.type", "mmproj"),
        ("general.name", "Qwen4-35B-A3B"),
    ] {
        string(&mut b, key);
        b.extend(8u32.to_le_bytes());
        string(&mut b, value);
    }
    string(&mut b, "clip.has_vision_encoder");
    b.extend(7u32.to_le_bytes());
    b.push(1);
    for (key, value) in [
        ("clip.vision.embedding_length", 1152u32),
        ("clip.vision.projection_dim", 2048u32),
    ] {
        string(&mut b, key);
        b.extend(4u32.to_le_bytes());
        b.extend(value.to_le_bytes());
    }
    b.push(0);
    let spec = DownloadSpec {
        bytes: 274,
        sha256: "51a425aa3e626df54b50b02177ad3edcc161a910c6da7644d9d2d7700da6e22d",
        ..CATALOGUE[0]
    };
    (spec, b)
}

#[test]
fn pins_sources_and_resolves_shards() {
    let model = Path::new("Qwen4-35B-A3B-Uncensored-AD-IQ2_XS-00002-of-00002.gguf");
    assert_eq!(download_spec(model).unwrap().name, CATALOGUE[0].name);
    assert!(download_spec(Path::new("Qwen4-35B-A3B-Uncensored-AD-Q4_K_M.gguf")).is_none());
    for spec in CATALOGUE {
        assert!(trusted(&reqwest::Url::parse(spec.url).unwrap()));
        assert!(spec.url.contains(spec.name));
        assert!(spec.sha256.len() == 64);
    }
    assert!(trusted(
        &reqwest::Url::parse("https://us.aws.cdn.hf.co/file").unwrap()
    ));
    for bad in [
        "http://huggingface.co",
        "https://not-huggingface.co",
        "https://hf.co.example.com",
        "https://huggingface.co:8080",
        "https://user@huggingface.co",
    ] {
        assert!(!trusted(&reqwest::Url::parse(bad).unwrap()));
    }
}

#[test]
fn publishes_only_after_validation_and_reuses_cached_file() -> Result<()> {
    let dir = sandbox()?;
    let (spec, data) = fixture();
    let flag = AtomicBool::new(false);
    let mut received = 0u64;
    let path = install(
        &dir,
        spec,
        &flag,
        |n| received = n,
        |feed| {
            feed(&data[..126])?;
            assert!(!dir.join(spec.name).exists());
            feed(&data[126..])
        },
    )?;
    assert_eq!(fs::read(&path)?, data);
    assert_eq!(received, spec.bytes);
    assert_eq!(
        install(
            &dir,
            spec,
            &flag,
            |_| {},
            |_| panic!("network should not be used")
        )?,
        path
    );
    assert_eq!(fs::read_dir(dir)?.count(), 1);
    Ok(())
}

#[test]
fn cancellation_truncation_overflow_or_tampering_never_publish() -> Result<()> {
    let dir = sandbox()?;
    let (spec, data) = fixture();
    for failure in [
        "cancel",
        "short",
        "overflow",
        "tampered",
        "network",
        "wrong-family",
    ] {
        let flag = AtomicBool::new(false);
        let variant = if failure == "wrong-family" {
            DownloadSpec {
                family: &QWEN3_VL,
                ..spec
            }
        } else {
            spec
        };
        let result = install(
            &dir,
            variant,
            &flag,
            |_| {},
            |feed| {
                feed(&data[..data.len() - 1])?;
                match failure {
                    "cancel" => {
                        flag.store(true, Ordering::Release);
                        feed(&[0])
                    }
                    "short" => Ok(()),
                    "overflow" => feed(&[0, 1]),
                    "tampered" => feed(&[1]),
                    "network" => bail!("network disconnected"),
                    _ => feed(&[0]),
                }
            },
        );
        assert!(result.is_err(), "{failure}");
        assert_eq!(fs::read_dir(&dir)?.count(), 0, "{failure}");
    }
    Ok(())
}

#[test]
fn existing_files_are_never_overwritten() -> Result<()> {
    let dir = sandbox()?;
    let (spec, data) = fixture();
    let flag = AtomicBool::new(false);
    let other = dir.join(spec.name);
    let result = install(
        &dir,
        spec,
        &flag,
        |_| {},
        |feed| {
            // Simulate a competing writer after the first existence check.
            fs::write(&other, b"keep me")?;
            feed(&data)
        },
    );
    assert!(result.is_err());
    assert!(install(&dir, spec, &flag, |_| {}, |_| panic!("must not fetch")).is_err());
    assert_eq!(fs::read(other)?, b"keep me");
    Ok(())
}

#[test]
#[ignore = "Downloads the projector for TEST_GGUF into an isolated folder by the test executable"]
fn real_vision_download() -> Result<()> {
    let model = PathBuf::from(std::env::var_os("TEST_GGUF").context("TEST_GGUF missing")?);
    let spec = download_spec(&model).context("Unsupported GGUF")?;
    let parent = std::env::current_exe()?.with_file_name(format!("qa-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&parent)?;
    let dir = parent.join("Vision");
    let flag = AtomicBool::new(false);
    let bytes = AtomicU64::new(0);
    let path = download_to(&dir, &model, &flag, |n| {
        assert!(n >= bytes.swap(n, Ordering::Relaxed) && n <= spec.bytes);
    })?;
    assert_eq!(bytes.load(Ordering::Relaxed), spec.bytes);
    assert_eq!(path, dir.join(spec.name));
    assert_eq!(
        install(&dir, spec, &flag, |_| {}, |_| panic!("cache miss"))?,
        path
    );
    eprintln!("Verified {} bytes in {}", spec.bytes, path.display());
    Ok(())
}
