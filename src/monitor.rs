use nvml_wrapper::Nvml;
use std::time::Instant;
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Clone, Debug, Default)]
pub struct ResourceSnapshot {
    pub cpu_percent: f32,
    pub ram_used_gib: f64,
    pub ram_total_gib: f64,
    pub model_cpu_percent: Option<f32>,
    pub model_ram_gib: Option<f64>,
    pub gpu_percent: Option<f32>,
    pub vram_used_gib: Option<f64>,
    pub vram_total_gib: Option<f64>,
}

pub struct ResourceMonitor {
    system: System,
    nvml: Option<Nvml>,
    last_gpu_query: Instant,
    gpu_cache: (Option<f32>, Option<f64>, Option<f64>),
}

impl ResourceMonitor {
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_cpu_all();
        system.refresh_memory();
        Self {
            system,
            nvml: init_nvml(),
            last_gpu_query: Instant::now() - std::time::Duration::from_secs(5),
            gpu_cache: (None, None, None),
        }
    }

    pub fn sample(&mut self, model_pid: Option<u32>) -> ResourceSnapshot {
        self.system.refresh_cpu_all();
        self.system.refresh_memory();
        if let Some(pid) = model_pid {
            let process_id = Pid::from_u32(pid);
            self.system
                .refresh_processes(ProcessesToUpdate::Some(&[process_id]), true);
        }

        if self.last_gpu_query.elapsed() >= std::time::Duration::from_secs(2) {
            self.gpu_cache = self
                .nvml
                .as_ref()
                .and_then(read_gpu_stats)
                .unwrap_or_default();
            self.last_gpu_query = Instant::now();
        }

        let used = self.system.used_memory() as f64 / 1024.0_f64.powi(3);
        let total = self.system.total_memory() as f64 / 1024.0_f64.powi(3);
        let (model_cpu_percent, model_ram_gib) = model_pid
            .and_then(|pid| self.system.process(Pid::from_u32(pid)))
            .map(|process| {
                (
                    Some(process.cpu_usage()),
                    Some(process.memory() as f64 / 1024.0_f64.powi(3)),
                )
            })
            .unwrap_or((None, None));

        ResourceSnapshot {
            cpu_percent: self.system.global_cpu_usage(),
            ram_used_gib: used,
            ram_total_gib: total,
            model_cpu_percent,
            model_ram_gib,
            gpu_percent: self.gpu_cache.0,
            vram_used_gib: self.gpu_cache.1,
            vram_total_gib: self.gpu_cache.2,
        }
    }
}

fn init_nvml() -> Option<Nvml> {
    // Load the installed driver by absolute path, without spawning nvidia-smi.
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

fn read_gpu_stats(nvml: &Nvml) -> Option<(Option<f32>, Option<f64>, Option<f64>)> {
    let device = nvml.device_by_index(0).ok()?;
    let gpu = device
        .utilization_rates()
        .ok()
        .map(|rates| rates.gpu as f32);
    let memory = device.memory_info().ok();
    let gib = 1024.0_f64.powi(3);
    Some((
        gpu,
        memory.as_ref().map(|m| m.used as f64 / gib),
        memory.map(|m| m.total as f64 / gib),
    ))
}
