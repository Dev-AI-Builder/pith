# Changelog

## v0.1.0 (2026-12-31)

### Added
- Complete Rust workspace (`common`, `storage`, `hardware`, `auth`, `model-manager`, `runtime`, `scheduler`, `api-server`, `core`, `pith-cli`).
- Strict **LAN-only enforcement** blocking `0.0.0.0`, `::`, public IPs, CGNAT, non-LAN peers, and spoofed public forwarding headers.
- Pure-Rust GGUF v2/v3 metadata parser, memory estimator, SHA-256 hashing, and SQLite importer.
- Real host CPU/RAM/thermal probing via `sysinfo` with honest `Unavailable` GPU/VRAM states.
- CSPRNG `pith_live_` API keys with constant-time SHA-256 verification, scopes, expiry, revocation, and sliding-window RPM/TPM rate limiting.
- Bounded single-model scheduler with timeout, cancellation, and live queue counters.
- Axum OpenAI-compatible gateway (`/health`, `/v1/models`, `/v1/chat/completions` SSE + cancel-on-disconnect, `/v1/completions`, opt-in `/openapi.json`), QR pairing SVG, and `/api/v1/*` local admin API.
- `llama-server` loopback worker adapter (`LlamaServerEngine`) with zero external exposure.
- Full `pith` CLI (`info`, `serve`, `models`, `keys`, `status`, `chat`).
- React + TypeScript + Tailwind + Lucide Desktop UI with all 8 screens and Tauri 2 config.
- Kotlin + Jetpack Compose + Material 3 Android app scaffold (API 30+, SAF GGUF picker, Foreground Service).
- GitHub Actions CI/CD workflows and SHA-256 checksummed release packaging.
