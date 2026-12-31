# Third-Party Notices

Pith is licensed under the Apache License, Version 2.0. See `LICENSE`.

## Model Weights Notice

**Important:** Model weights (GGUF files and any other downloaded or imported
model artifacts) are **not** bundled with Pith and are **not** covered by
Pith's Apache-2.0 license. Each model carries its own upstream license
(e.g., Apache-2.0, MIT, Llama Community License, Gemma Terms of Use, etc.).
Users are responsible for reviewing and complying with the license terms of
any model weights they download, import, or serve.

## Planned / Bundled Open-Source Components

- **Tokio** (MIT) — Asynchronous runtime for Rust.
- **SQLx** (MIT / Apache-2.0) — Async SQLite database toolkit and migrations.
- **Serde / serde_json / toml** (MIT / Apache-2.0) — Serialization and config parsing.
- **thiserror** (MIT / Apache-2.0) — Structured error derivation.
- **tracing / tracing-subscriber** (MIT) — Structured diagnostics and logging.
- **clap** (MIT / Apache-2.0) — Command-line argument parsing.
- **uuid / chrono / dirs** (MIT / Apache-2.0) — Identifiers, timestamps, OS paths.
- **llama.cpp** (MIT, planned for Milestone 2) — Local GGUF inference engine.
- **Axum / utoipa** (MIT / Apache-2.0, planned for Milestone 3) — HTTP/SSE API server & OpenAPI.
- **Tauri 2 / React / Lucide** (MIT / Apache-2.0 / ISC, planned for Milestone 4) — Desktop UI.
- **Jetpack Compose / Material 3 / UniFFI** (Apache-2.0 / MPL-2.0, planned for Milestone 5) — Android UI & Rust bridge.

Full dependency license audit will be regenerated prior to Milestone 7 public release.
