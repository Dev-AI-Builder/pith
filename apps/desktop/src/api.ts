export type HardwareMetric<T> =
  | { state: "available"; value: T }
  | { state: "unavailable" };

export function fmtMetric<T>(
  m: HardwareMetric<T> | undefined,
  format: (v: T) => string = (v) => String(v)
): string {
  if (!m || m.state !== "available") return "Unavailable";
  return format(m.value);
}

export function fmtBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let val = bytes / 1024;
  let i = 0;
  while (val >= 1024 && i < units.length - 1) {
    val /= 1024;
    i++;
  }
  return `${val.toFixed(1)} ${units[i]}`;
}

export interface ServerStatus {
  version: string;
  bind_addr: string;
  base_url: string;
  lan_enabled: boolean;
  lan_only_enforced: boolean;
  require_auth_on_lan: boolean;
  mdns_service: string | null;
  openapi_enabled: boolean;
  uptime_secs: number;
  loaded_model_id: string | null;
  engine: {
    backend: string;
    backend_name: string;
    supports_streaming: boolean;
    supports_json_mode: boolean;
    supports_tool_calling: boolean;
    supports_kv_cache_reuse: boolean;
  };
  queue: {
    max_queue_depth: number;
    queued: number;
    running: number;
    peak_queue_depth: number;
    completed: number;
    cancelled: number;
    timed_out: number;
    failed: number;
  };
  requests: {
    total_requests: number;
    failed_requests: number;
    cancelled_requests: number;
    total_prompt_tokens: number;
    total_completion_tokens: number;
  };
}

export interface HardwareSnapshot {
  cpu_logical_cores: HardwareMetric<number>;
  cpu_usage_percent: HardwareMetric<number>;
  total_ram_bytes: HardwareMetric<number>;
  available_ram_bytes: HardwareMetric<number>;
  used_ram_bytes: HardwareMetric<number>;
  gpu_name: HardwareMetric<string>;
  gpu_vram_bytes: HardwareMetric<number>;
  thermal_celsius_x10: HardwareMetric<number>;
  active_backend: string;
  os_name: string;
  arch: string;
}

export interface ModelRecord {
  id: string;
  name: string;
  file_path: string;
  sha256: string | null;
  size_bytes: number;
  architecture: string | null;
  quantization: string | null;
  context_length: number | null;
  status: string;
}

export interface ApiKeySummary {
  id: string;
  name: string;
  key_prefix: string;
  scopes: string[];
  rpm_limit: number | null;
  tpm_limit: number | null;
  expires_at: string | null;
  revoked_at: string | null;
  last_used_at: string | null;
  total_requests: number;
  total_tokens: number;
}

export function getApiBase(): string {
  return localStorage.getItem("pith_api_base") || "http://127.0.0.1:1234";
}

export async function apiFetch<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${getApiBase()}${path}`, {
    ...init,
    headers: {
      "Content-Type": "application/json",
      ...(init?.headers ?? {}),
    },
  });
  if (!res.ok) {
    const text = await res.text();
    throw new Error(`HTTP ${res.status}: ${text}`);
  }
  return (await res.json()) as T;
}
