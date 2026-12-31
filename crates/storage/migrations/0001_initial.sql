-- Pith initial schema (v1)
-- Enforces foreign keys, keeps GGUF weights outside SQLite, stores only
-- one-way API key verifiers, and omits prompt/response bodies by default.

CREATE TABLE IF NOT EXISTS models (
    id              TEXT PRIMARY KEY NOT NULL,
    name            TEXT NOT NULL,
    file_path       TEXT NOT NULL UNIQUE,
    sha256          TEXT,
    size_bytes      INTEGER NOT NULL CHECK (size_bytes >= 0),
    architecture    TEXT,
    quantization    TEXT,
    context_length  INTEGER CHECK (context_length IS NULL OR context_length > 0),
    chat_template   TEXT,
    status          TEXT NOT NULL DEFAULT 'ready'
                    CHECK (status IN ('ready', 'loading', 'loaded', 'error', 'missing')),
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_models_status ON models (status);
CREATE INDEX IF NOT EXISTS idx_models_name ON models (name);

CREATE TABLE IF NOT EXISTS model_presets (
    id                  TEXT PRIMARY KEY NOT NULL,
    model_id            TEXT NOT NULL,
    name                TEXT NOT NULL,
    system_prompt       TEXT,
    temperature         REAL CHECK (temperature IS NULL OR (temperature >= 0.0 AND temperature <= 2.0)),
    top_p               REAL CHECK (top_p IS NULL OR (top_p > 0.0 AND top_p <= 1.0)),
    max_tokens          INTEGER CHECK (max_tokens IS NULL OR max_tokens > 0),
    stop_sequences_json TEXT NOT NULL DEFAULT '[]',
    context_length      INTEGER CHECK (context_length IS NULL OR context_length > 0),
    kv_cache_quant      TEXT,
    gpu_layers          INTEGER CHECK (gpu_layers IS NULL OR gpu_layers >= 0),
    is_default          INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1)),
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    FOREIGN KEY (model_id) REFERENCES models (id) ON DELETE CASCADE,
    UNIQUE (model_id, name)
);

CREATE INDEX IF NOT EXISTS idx_model_presets_model_id ON model_presets (model_id);

-- Plaintext API keys are NEVER stored in SQLite; only one-way cryptographic verifiers.
CREATE TABLE IF NOT EXISTS api_keys (
    id                    TEXT PRIMARY KEY NOT NULL,
    name                  TEXT NOT NULL,
    key_prefix            TEXT NOT NULL,
    key_hash              TEXT NOT NULL UNIQUE,
    hash_algorithm        TEXT NOT NULL,
    scopes_json           TEXT NOT NULL,
    model_allowlist_json  TEXT,
    rpm_limit             INTEGER CHECK (rpm_limit IS NULL OR rpm_limit > 0),
    tpm_limit             INTEGER CHECK (tpm_limit IS NULL OR tpm_limit > 0),
    expires_at            TEXT,
    revoked_at            TEXT,
    last_used_at          TEXT,
    total_requests        INTEGER NOT NULL DEFAULT 0 CHECK (total_requests >= 0),
    total_tokens          INTEGER NOT NULL DEFAULT 0 CHECK (total_tokens >= 0),
    created_at            TEXT NOT NULL,
    updated_at            TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_api_keys_prefix ON api_keys (key_prefix);
CREATE INDEX IF NOT EXISTS idx_api_keys_revoked ON api_keys (revoked_at);

CREATE TABLE IF NOT EXISTS settings (
    key         TEXT PRIMARY KEY NOT NULL,
    value_json  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS server_sessions (
    id               TEXT PRIMARY KEY NOT NULL,
    bind_addr        TEXT NOT NULL,
    port             INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    lan_enabled      INTEGER NOT NULL DEFAULT 0 CHECK (lan_enabled IN (0, 1)),
    started_at       TEXT NOT NULL,
    stopped_at       TEXT,
    uptime_ms        INTEGER CHECK (uptime_ms IS NULL OR uptime_ms >= 0),
    total_requests   INTEGER NOT NULL DEFAULT 0 CHECK (total_requests >= 0),
    failed_requests  INTEGER NOT NULL DEFAULT 0 CHECK (failed_requests >= 0),
    peak_queue_depth INTEGER NOT NULL DEFAULT 0 CHECK (peak_queue_depth >= 0)
);

CREATE INDEX IF NOT EXISTS idx_server_sessions_started_at ON server_sessions (started_at);

-- Request telemetry omits prompt and response bodies by design for offline privacy.
CREATE TABLE IF NOT EXISTS requests (
    id                TEXT PRIMARY KEY NOT NULL,
    session_id        TEXT,
    api_key_id        TEXT,
    model_id          TEXT,
    endpoint          TEXT NOT NULL,
    status            TEXT NOT NULL CHECK (status IN ('ok', 'error', 'cancelled')),
    http_status       INTEGER NOT NULL CHECK (http_status BETWEEN 100 AND 599),
    error_code        TEXT,
    ttft_ms           INTEGER CHECK (ttft_ms IS NULL OR ttft_ms >= 0),
    duration_ms       INTEGER NOT NULL CHECK (duration_ms >= 0),
    prompt_tokens     INTEGER CHECK (prompt_tokens IS NULL OR prompt_tokens >= 0),
    completion_tokens INTEGER CHECK (completion_tokens IS NULL OR completion_tokens >= 0),
    client_is_lan     INTEGER NOT NULL DEFAULT 0 CHECK (client_is_lan IN (0, 1)),
    created_at        TEXT NOT NULL,
    FOREIGN KEY (session_id) REFERENCES server_sessions (id) ON DELETE SET NULL,
    FOREIGN KEY (api_key_id) REFERENCES api_keys (id) ON DELETE SET NULL,
    FOREIGN KEY (model_id) REFERENCES models (id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS idx_requests_created_at ON requests (created_at);
CREATE INDEX IF NOT EXISTS idx_requests_status ON requests (status);
CREATE INDEX IF NOT EXISTS idx_requests_api_key_id ON requests (api_key_id);
