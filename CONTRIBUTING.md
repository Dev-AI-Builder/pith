# Contributing to Pith

Thank you for contributing to Pith!

## Local Checks

```bash
./scripts/check.sh
cd apps/desktop && npm ci && npm run typecheck && npm run build
```

## Rules

- **Zero Fake Features:** Never mock production inference or fabricate hardware metrics (`Unavailable` instead of `0`).
- **LAN-Only Invariant:** All networking changes must preserve strict loopback/RFC1918/ULA enforcement and mandatory auth on LAN.
- **License:** Contributions are licensed under Apache-2.0.
