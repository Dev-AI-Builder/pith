# Security Policy

## Reporting a Vulnerability

Please report security issues privately through GitHub Security Advisories on this repository rather than opening a public issue.

## Security Guarantees

- **Strict LAN-Only Serving:** `server.lan_only_enforced` cannot be disabled. Wildcard binds (`0.0.0.0`, `::`), public IPs, CGNAT (`100.64.0.0/10`), non-LAN peer IPs, and public `X-Forwarded-For` / `Forwarded` headers are rejected in Rust middleware.
- **Zero Plaintext Key Storage:** `pith_live_` API keys (256-bit CSPRNG) are shown once at creation and stored as SHA-256 verifiers checked in constant time (`subtle`).
- **Offline Privacy:** Prompt and response bodies are never persisted in SQLite by default.
- **Release Integrity & Signing:** Releases publish `SHA256SUMS.txt`. For cryptographic signatures, verify with your own GPG/Cosign key or OS platform signing pipeline (see `CHANGELOG.md` and release workflow notes).
