use std::time::Instant;

use chrono::Utc;
use serde::Serialize;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, System};
use tokio::task;

use rushdino_common::{AppError, Result};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostMetricsResponse {
    pub cpu_usage_percent: Option<f32>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub swap_used_bytes: Option<u64>,
    pub swap_total_bytes: Option<u64>,
    pub uptime_secs: Option<u64>,
    pub sampled_at: String,
}

#[derive(Default)]
struct HostMetricsSampler {
    system: System,
    cpu_initialized: bool,
    last_cpu_refresh: Option<Instant>,
    cpu_usage_percent: Option<f32>,
}

#[derive(Default)]
pub struct HostMetricsCollector {
    sampler: std::sync::Mutex<HostMetricsSampler>,
}

impl HostMetricsCollector {
    pub async fn sample(self: &std::sync::Arc<Self>) -> Result<HostMetricsResponse> {
        let collector = std::sync::Arc::clone(self);
        task::spawn_blocking(move || collector.sample_blocking())
            .await
            .map_err(|error| AppError::Agent(format!("host metrics worker failed: {error}")))?
    }

    fn sample_blocking(&self) -> Result<HostMetricsResponse> {
        let mut sampler = self
            .sampler
            .lock()
            .map_err(|_| AppError::Agent("host metrics sampler unavailable".to_owned()))?;
        sampler
            .system
            .refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram().with_swap());

        if sysinfo::IS_SUPPORTED_SYSTEM {
            let now = Instant::now();
            if !sampler.cpu_initialized {
                sampler
                    .system
                    .refresh_cpu_list(CpuRefreshKind::nothing().with_cpu_usage());
                sampler.cpu_initialized = true;
                sampler.last_cpu_refresh = Some(now);
            } else if sampler.last_cpu_refresh.is_some_and(|last| {
                now.duration_since(last) >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL
            }) {
                sampler.system.refresh_cpu_usage();
                sampler.last_cpu_refresh = Some(now);
                let usage = sampler.system.global_cpu_usage();
                sampler.cpu_usage_percent = (!sampler.system.cpus().is_empty()
                    && usage.is_finite())
                .then(|| usage.clamp(0.0, 100.0));
            }
        }

        let memory_total = sampler.system.total_memory();
        let supported = sysinfo::IS_SUPPORTED_SYSTEM;
        let uptime_secs = System::uptime();
        Ok(HostMetricsResponse {
            cpu_usage_percent: sampler.cpu_usage_percent,
            memory_used_bytes: (memory_total > 0).then(|| sampler.system.used_memory()),
            memory_total_bytes: (memory_total > 0).then_some(memory_total),
            swap_used_bytes: supported.then(|| sampler.system.used_swap()),
            swap_total_bytes: supported.then(|| sampler.system.total_swap()),
            uptime_secs: (uptime_secs > 0).then_some(uptime_secs),
            sampled_at: Utc::now().to_rfc3339(),
        })
    }
}
