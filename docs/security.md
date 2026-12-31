# Pith Security Model (LAN-Only & Offline-First)

## Preventing Public Internet Access

Pith enforces a multi-layer LAN-only boundary inside `crates/common/src/network.rs`:

1. **Non-bypassable config lock:** `server.lan_only_enforced` must be `true`; setting it to `false` fails startup with `public_network_forbidden`.
2. **Literal bind address validation:** Wildcard binds (`0.0.0.0`, `::`), arbitrary hostnames, CGNAT (`100.64.0.0/10`), and all public IPv4/IPv6 addresses are rejected. Only loopback (`127.0.0.0/8`, `::1`), RFC1918 IPv4 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), and IPv6 ULA (`fc00::/7`) are permitted.
3. **Mandatory authentication in LAN mode:** Enabling `server.lan_enabled = true` requires `server.require_auth_on_lan = true`. API keys use prefix `pith_live_`, are shown once at creation, and only one-way verifiers are persisted in SQLite.
4. **Per-connection peer guard (enforced in M3 API server):** Every accepted TCP socket is checked against `NetworkPolicy::validate_peer`, normalizing IPv4-mapped IPv6 addresses (`::ffff:...`) so public peers cannot sneak in.
5. **Forwarded-header guard:** Reverse-proxy headers (`X-Forwarded-For`, `Forwarded`, `X-Real-IP`) containing non-LAN IPs are rejected.
6. **Zero tunnels/relays:** Pith never configures UPnP, NAT-PMP, port forwarding, or cloud relays.

## Additional Hardening

- **Path traversal protection:** `validate_path_within` blocks `..`, null bytes, absolute escapes, and symlink escapes outside the allowed directory.
- **Secret redaction:** `Redacted<T>` hides secrets in `Debug`/`Display`, and `scrub_secrets` redacts `pith_live_...` keys and `Bearer ...` tokens from errors and logs.
- **Unsafe code forbidden:** Workspace lints set `unsafe_code = "forbid"` (except explicit FFI boundaries introduced later if strictly required).
