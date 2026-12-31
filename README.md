# Pith

**Your AI. Your Device. Your Rules.**

**Pith** is an open-source (Apache-2.0), 100% offline-first, **LAN-only** local AI runtime and OpenAI-compatible API gateway built for coding agents (especially **OpenCode**), developer tools, and local clients.

## LAN-Only Guarantee (Zero Internet Exposure)

Pith enforces private-network-only serving directly in the Rust backend:

- **Default bind:** `127.0.0.1:1234` (loopback only on your host).
- **Non-bypassable lock:** `server.lan_only_enforced` cannot be disabled (`public_network_forbidden`).
- **Wildcard binds blocked:** `0.0.0.0` and `::` are always rejected (`wildcard_bind_forbidden`).
- **Private LAN only:** Only loopback (`127.0.0.0/8`, `::1`), RFC1918 IPv4 (`10/8`, `172.16/12`, `192.168/16`), and IPv6 ULA (`fc00::/7`) are allowed. Public IPs, CGNAT (`100.64.0.0/10`), and IPv4-mapped public IPv6 (`::ffff:8.8.8.8`) are blocked at both bind time and per-connection middleware.
- **Proxy-header guard:** Reverse-proxy headers (`X-Forwarded-For`, `Forwarded`, `X-Real-IP`, `CF-Connecting-IP`) with non-LAN IPs are rejected (`403`).
- **Mandatory auth on LAN:** Enabling LAN mode requires `pith_live_` API key authentication.
- **No tunnels or relays:** Zero UPnP, NAT-PMP, port forwarding, or cloud inference.

## What's Included (v0.1.0)

- **Rust Core & Gateway:** `pith-common`, `pith-storage` (SQLite + SQLx migrations), `pith-hardware` (`sysinfo` with honest `Unavailable` GPU/VRAM states), `pith-model-manager` (pure-Rust GGUF v2/v3 parser, memory estimator, SHA-256 importer), `pith-auth` (256-bit CSPRNG `pith_live_` keys, constant-time SHA-256 verifier, scopes, RPM/TPM rate limiting), `pith-runtime` (`llama-server` loopback worker adapter), `pith-scheduler` (bounded queue, timeouts, cancellation), `pith-api-server` (Axum P0/P1 OpenAI gateway, SSE streaming, cancel-on-disconnect, opt-in `/openapi.json`, QR pairing SVG, `/api/v1/*` admin API), `pith-core`.
- **CLI (`pith`):** `info`, `serve`, `models list|import|rm`, `keys create|list|revoke`, `status`, `chat`.
- **Desktop UI (`apps/desktop`):** React + TypeScript + Tailwind + Lucide + Vite with all 8 required screens and Tauri 2 config (`src-tauri/`).
- **Android (`apps/android`):** Kotlin + Jetpack Compose + Material 3 shell (API 30+, ARM64 primary, SAF GGUF picker, Foreground Service).
- **Docs & CI/CD:** [OpenCode guide](docs/opencode.md), [Architecture](docs/architecture.md), [Security](docs/security.md), [Contributing](CONTRIBUTING.md), [Changelog](CHANGELOG.md), and GitHub Actions workflows for Rust, Desktop (Win/Linux/macOS), Android, and Tag Releases with SHA-256 checksums.

## Quick Start

```bash
# Inspect host hardware & LAN-only configuration
pith info

# Import a local GGUF model (uses pure-Rust GGUF parser + SHA-256)
pith models import /path/to/model.gguf

# Create a scoped API key (secret printed once)
pith keys create --name opencode --scope inference --scope models:read --rpm 60

# Start loopback-only server (default)
pith serve

# Or explicit private LAN mode (API key mandatory; public internet blocked)
pith serve --lan --host 192.168.1.25 --port 1234
```

*Note: Local inference requires a `llama-server` binary (from `llama.cpp`) on your `PATH`; Pith binds that worker strictly to `127.0.0.1` on an ephemeral port.*

## Release Integrity & Signing

Every release ships with `SHA256SUMS.txt`. Platform code-signing certificates (Apple Developer ID, Windows Authenticode, Android release keystore) and personal GPG keys are intentionally not bundled in the open-source repo—sign release artifacts with your own keys or CI secrets.

## License

Apache-2.0 (`LICENSE`). Model weights are separate and carry their own licenses (`THIRD_PARTY_NOTICES.md`).
