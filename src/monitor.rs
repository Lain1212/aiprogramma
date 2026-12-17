use std::{process::Command, time::Instant};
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
    last_gpu_query: Instant,
    gpu_cache: (Option<f32>, Option<f64>, Option<f64>),
}

impl ResourceMonitor {
    pub fn new() -> Self {
        let mut system = System::new_all();
        system.refresh_all();
        Self {
            system,
            last_gpu_query: Instant::now() - std::time::Duration::from_secs(5),
            gpu_cache: (None, None, None),
        }
    }

    pub fn sample(&mut self, model_pid: Option<u32>) -> ResourceSnapshot {
        self.system.refresh_cpu_all();
        self.system.refresh_memory();
        if let Some(pid) = model_pid {
            let process_id = Pid::from_u32(pid);
            self.system.refresh_processes(ProcessesToUpdate::Some(&[process_id]), true);
        }

        if self.last_gpu_query.elapsed() >= std::time::Duration::from_secs(2) {
            self.gpu_cache = read_gpu_stats();
            self.last_gpu_query = Instant::now();
        }

        let used = self.system.used_memory() as f64 / 1024.0_f64.powi(3);
        let total = self.system.total_memory() as f64 / 1024.0_f64.powi(3);
        let (model_cpu_percent, model_ram_gib) = model_pid
            .and_then(|pid| self.system.process(Pid::from_u32(pid)))
            .map(|process| (Some(process.cpu_usage()), Some(process.memory() as f64 / 1024.0_f64.powi(3))))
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

fn read_gpu_stats() -> (Option<f32>, Option<f64>, Option<f64>) {
    let mut command = Command::new("nvidia-smi");
    command.args(["--query-gpu=utilization.gpu,memory.used,memory.total", "--format=csv,noheader,nounits"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let output = match command.output() {
        Ok(output) if output.status.success() => output,
        _ => return (None, None, None),
    };
    let Some(line) = String::from_utf8_lossy(&output.stdout).lines().next().map(str::trim).map(str::to_owned) else {
        return (None, None, None);
    };
    let mut fields = line.split(',').map(str::trim);
    let gpu = fields.next().and_then(|v| v.parse::<f32>().ok());
    let used = fields.next().and_then(|v| v.parse::<f64>().ok()).map(|mb| mb / 1024.0);
    let total = fields.next().and_then(|v| v.parse::<f64>().ok()).map(|mb| mb / 1024.0);
    (gpu, used, total)
}
