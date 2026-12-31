#!/usr/bin/env bash
set -euo pipefail

echo "==> rustfmt check"
cargo fmt --all -- --check

echo "==> clippy check"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> workspace tests"
cargo test --workspace

echo "==> secret hygiene scan"
if rg -n "pith_live_[A-Za-z0-9]{16,}|BEGIN (RSA|EC|OPENSSH|PRIVATE) KEY" \
  --glob '!target/**' --glob '!*.lock' .; then
  echo "ERROR: potential secret detected!" >&2
  exit 1
fi

if cargo audit --version >/dev/null 2>&1; then
  echo "==> cargo audit"
  cargo audit
else
  echo "WARN: cargo-audit is not installed locally; skipping local audit."
fi

echo "==> All checks completed."
