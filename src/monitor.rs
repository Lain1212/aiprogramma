use nvml_wrapper::Nvml;
use sysinfo::System;

const GIB: f64 = 1073741824.;

#[derive(Clone, Debug, Default)]
pub struct ResourceSnapshot {
    pub ram_used_gib: f64,
    pub ram_total_gib: f64,
    pub vram_used_gib: Option<f64>,
    pub vram_total_gib: Option<f64>,
}

impl ResourceSnapshot {
    pub fn free(&self) -> (f64, f64) {
        let card = self.vram_total_gib.unwrap_or(0.) - self.vram_used_gib.unwrap_or(0.);
        (self.ram_total_gib - self.ram_used_gib, card)
    }
}

pub struct ResourceMonitor {
    system: System,
    nvml: Option<Nvml>,
}

impl ResourceMonitor {
    pub fn new() -> Self {
        Self { system: System::new(), nvml: init_nvml() }
    }

    pub fn sample(&mut self) -> ResourceSnapshot {
        self.system.refresh_memory();
        let memory = self
            .nvml
            .as_ref()
            .and_then(|n| n.device_by_index(0).ok())
            .and_then(|device| device.memory_info().ok());
        ResourceSnapshot {
            ram_used_gib: self.system.used_memory() as f64 / GIB,
            ram_total_gib: self.system.total_memory() as f64 / GIB,
            vram_used_gib: memory.as_ref().map(|m| m.used as f64 / GIB),
            vram_total_gib: memory.map(|m| m.total as f64 / GIB),
        }
    }
}

fn init_nvml() -> Option<Nvml> {
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot")?);
    let dll = system.join(r"System32\nvml.dll");
    Nvml::builder()
        .lib_path(dll.as_os_str())
        .init()
        .ok()
        .or_else(|| {
            let legacy = std::path::PathBuf::from(std::env::var_os("ProgramFiles")?)
                .join(r"NVIDIA Corporation\NVSMI\nvml.dll");
            Nvml::builder().lib_path(legacy.as_os_str()).init().ok()
        })
}
