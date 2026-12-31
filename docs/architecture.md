# Pith Architecture

Pith shares a single Rust core across Desktop (Tauri 2), Android (Kotlin + Jetpack Compose via UniFFI/JNI), and Headless CLI (`pith-cli`).

## Crate Dependency Graph (Acyclic)

```text
pith-common
├── pith-storage
├── pith-hardware
├── pith-auth
├── pith-model-manager (depends on pith-storage)
├── pith-runtime (depends on pith-hardware, pith-model-manager)
├── pith-scheduler (depends on pith-runtime)
├── pith-api-server (depends on pith-auth, pith-storage, pith-model-manager, pith-scheduler, pith-hardware)
└── pith-core (orchestrates all crates above)
    └── apps/cli, apps/desktop (M4), apps/android (M5)
```

## Honest Metrics & Offline-First Design

- Hardware metrics use `HardwareMetric<T>` (`Available(T)` | `Unavailable`). Missing stats are never faked as `0`.
- `privacy.offline_only` defaults to `true`.
- `privacy.log_prompt_bodies` defaults to `false`; the SQLite `requests` table intentionally has no prompt/response body columns.
- GGUF model files live outside SQLite on platform-appropriate storage directories.
