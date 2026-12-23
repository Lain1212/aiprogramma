pub mod runtime {
    pub fn ensure() -> anyhow::Result<std::path::PathBuf> {
        anyhow::bail!("Управление окнами работает только в Windows")
    }
}

pub mod driver {
    use anyhow::{Result, bail};
    use serde_json::Value;
    use std::{
        path::Path,
        sync::{Arc, atomic::AtomicBool},
    };

    pub struct Driver;

    impl Driver {
        pub fn connect(_: &Path, _: Arc<AtomicBool>) -> Result<Self> {
            bail!("Управление окнами работает только в Windows")
        }
        pub fn alive(&mut self) -> bool {
            false
        }
        pub fn front(_: u64) -> bool {
            false
        }
        pub fn call(&mut self, _: &str, _: Value) -> Result<Value> {
            bail!("Управление окнами работает только в Windows")
        }
    }
}
