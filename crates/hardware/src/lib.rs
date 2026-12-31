use pith_common::HardwareMetric;
use serde::{Deserialize, Serialize};
use sysinfo::{Components, System};

/// Verified acceleration backend types supported when probed on target hardware.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccelerationBackend {
    Cpu,
    Cuda,
    Metal,
    Vulkan,
    OpenCl,
    Hexagon,
}

/// Honest snapshot of host hardware metrics.
///
/// Any unprobed or unsupported stat is explicitly `HardwareMetric::Unavailable`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HardwareSnapshot {
    pub cpu_logical_cores: HardwareMetric<u32>,
    pub cpu_usage_percent: HardwareMetric<f32>,
    pub total_ram_bytes: HardwareMetric<u64>,
    pub available_ram_bytes: HardwareMetric<u64>,
    pub used_ram_bytes: HardwareMetric<u64>,
    pub gpu_name: HardwareMetric<String>,
    pub gpu_vram_bytes: HardwareMetric<u64>,
    pub thermal_celsius_x10: HardwareMetric<i32>,
    pub active_backend: AccelerationBackend,
    pub os_name: String,
    pub arch: String,
}

impl HardwareSnapshot {
    /// Returns a conservative baseline snapshot without inventing metrics.
    pub fn unprobed_cpu_baseline() -> Self {
        Self {
            cpu_logical_cores: HardwareMetric::Unavailable,
            cpu_usage_percent: HardwareMetric::Unavailable,
            total_ram_bytes: HardwareMetric::Unavailable,
            available_ram_bytes: HardwareMetric::Unavailable,
            used_ram_bytes: HardwareMetric::Unavailable,
            gpu_name: HardwareMetric::Unavailable,
            gpu_vram_bytes: HardwareMetric::Unavailable,
            thermal_celsius_x10: HardwareMetric::Unavailable,
            active_backend: AccelerationBackend::Cpu,
            os_name: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
        }
    }
}

/// Trait implemented by platform hardware probes.
pub trait HardwareProbe: Send + Sync {
    fn probe(&self) -> HardwareSnapshot;
}

/// Real cross-platform hardware probe using `sysinfo`.
///
/// Never invents GPU/VRAM/thermal numbers when the platform does not expose them.
#[derive(Debug, Default)]
pub struct SystemHardwareProbe;

impl SystemHardwareProbe {
    pub fn new() -> Self {
        Self
    }

    /// Recommends a conservative CPU thread count leaving headroom for the OS and UI.
    pub fn recommended_threads(snapshot: &HardwareSnapshot) -> u32 {
        match snapshot.cpu_logical_cores {
            HardwareMetric::Available(cores) if cores > 2 => (cores - 1).max(1),
            HardwareMetric::Available(cores) => cores.max(1),
            HardwareMetric::Unavailable => 1,
        }
    }
}

impl HardwareProbe for SystemHardwareProbe {
    fn probe(&self) -> HardwareSnapshot {
        let mut sys = System::new();
        sys.refresh_memory();
        sys.refresh_cpu_all();

        let cores = sys.cpus().len();
        let cpu_logical_cores = if cores > 0 {
            HardwareMetric::Available(cores as u32)
        } else {
            HardwareMetric::Unavailable
        };

        let avg_cpu = if cores > 0 {
            let sum: f32 = sys.cpus().iter().map(|c| c.cpu_usage()).sum();
            let pct = (sum / cores as f32).clamp(0.0, 100.0);
            HardwareMetric::Available((pct * 10.0).round() / 10.0)
        } else {
            HardwareMetric::Unavailable
        };

        let total_ram = sys.total_memory();
        let available_ram = sys.available_memory();
        let used_ram = sys.used_memory();

        let total_ram_bytes = if total_ram > 0 {
            HardwareMetric::Available(total_ram)
        } else {
            HardwareMetric::Unavailable
        };
        let available_ram_bytes = if total_ram > 0 {
            HardwareMetric::Available(available_ram)
        } else {
            HardwareMetric::Unavailable
        };
        let used_ram_bytes = if total_ram > 0 {
            HardwareMetric::Available(used_ram)
        } else {
            HardwareMetric::Unavailable
        };

        let components = Components::new_with_refreshed_list();
        let max_temp = components
            .iter()
            .filter_map(|c| c.temperature())
            .filter(|t| t.is_finite() && *t > -40.0 && *t < 150.0)
            .fold(None::<f32>, |acc, t| Some(acc.map_or(t, |m| m.max(t))));
        let thermal_celsius_x10 = match max_temp {
            Some(c) => HardwareMetric::Available((c * 10.0).round() as i32),
            None => HardwareMetric::Unavailable,
        };

        HardwareSnapshot {
            cpu_logical_cores,
            cpu_usage_percent: avg_cpu,
            total_ram_bytes,
            available_ram_bytes,
            used_ram_bytes,
            // GPU/VRAM probing is explicitly left Unavailable until backend-verified
            // (CUDA/Metal/Vulkan/OpenCL/Hexagon) on the target device.
            gpu_name: HardwareMetric::Unavailable,
            gpu_vram_bytes: HardwareMetric::Unavailable,
            thermal_celsius_x10,
            active_backend: AccelerationBackend::Cpu,
            os_name: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unprobed_baseline_reports_unavailable_not_zero() {
        let snap = HardwareSnapshot::unprobed_cpu_baseline();
        assert_eq!(snap.active_backend, AccelerationBackend::Cpu);
        assert_eq!(snap.total_ram_bytes.display_or_unavailable(), "Unavailable");
        assert_eq!(snap.gpu_vram_bytes.display_or_unavailable(), "Unavailable");
    }

    #[test]
    fn system_probe_reads_real_host_cpu_and_memory() {
        let probe = SystemHardwareProbe::new();
        let snap = probe.probe();
        assert!(snap.cpu_logical_cores.is_available());
        assert!(snap.total_ram_bytes.is_available());
        assert_eq!(snap.gpu_name, HardwareMetric::Unavailable);
        assert!(SystemHardwareProbe::recommended_threads(&snap) >= 1);
    }
}
