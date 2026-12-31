import { useCallback, useEffect, useRef, useState } from "react";
import {
  Activity,
  Box,
  Copy,
  FileText,
  KeyRound,
  LayoutDashboard,
  MessageSquare,
  Moon,
  QrCode,
  RefreshCw,
  Server,
  Settings as SettingsIcon,
  ShieldCheck,
  Square,
  Sun,
  Trash2,
} from "lucide-react";
import {
  apiFetch,
  ApiKeySummary,
  fmtBytes,
  fmtMetric,
  getApiBase,
  HardwareSnapshot,
  ModelRecord,
  ServerStatus,
} from "./api";

type Screen =
  | "dashboard"
  | "models"
  | "server"
  | "keys"
  | "playground"
  | "performance"
  | "logs"
  | "settings";

const NAV_ITEMS: { id: Screen; label: string; icon: typeof LayoutDashboard }[] = [
  { id: "dashboard", label: "Dashboard", icon: LayoutDashboard },
  { id: "models", label: "Models", icon: Box },
  { id: "server", label: "API Server", icon: Server },
  { id: "keys", label: "API Keys", icon: KeyRound },
  { id: "playground", label: "Playground", icon: MessageSquare },
  { id: "performance", label: "Performance", icon: Activity },
  { id: "logs", label: "Logs", icon: FileText },
  { id: "settings", label: "Settings", icon: SettingsIcon },
];

export default function App() {
  const [screen, setScreen] = useState<Screen>("dashboard");
  const [dark, setDark] = useState(true);
  const [status, setStatus] = useState<ServerStatus | null>(null);
  const [hw, setHw] = useState<HardwareSnapshot | null>(null);
  const [models, setModels] = useState<ModelRecord[]>([]);
  const [keys, setKeys] = useState<ApiKeySummary[]>([]);
  const [connError, setConnError] = useState<string | null>(null);
  const [qrSvg, setQrSvg] = useState<string | null>(null);
  const [newKeySecret, setNewKeySecret] = useState<string | null>(null);
  const [keyName, setKeyName] = useState("opencode");
  const [keyRpm, setKeyRpm] = useState("60");
  const [importPath, setImportPath] = useState("");
  const [actionMsg, setActionMsg] = useState<string | null>(null);

  // Playground state
  const [systemPrompt, setSystemPrompt] = useState("You are a helpful local coding assistant.");
  const [userPrompt, setUserPrompt] = useState("");
  const [selectedModel, setSelectedModel] = useState("");
  const [temperature, setTemperature] = useState("0.2");
  const [maxTokens, setMaxTokens] = useState("512");
  const [streaming, setStreaming] = useState(true);
  const [reply, setReply] = useState("");
  const [ttftMs, setTtftMs] = useState<number | null>(null);
  const [tps, setTps] = useState<number | null>(null);
  const [inspectOut, setInspectOut] = useState<{ rendered_prompt: string; estimated_tokens: number } | null>(null);
  const abortRef = useRef<AbortController | null>(null);

  // Settings
  const [apiBaseInput, setApiBaseInput] = useState(getApiBase());

  const refresh = useCallback(async () => {
    try {
      const [st, h, m, k] = await Promise.all([
        apiFetch<ServerStatus>("/api/v1/status"),
        apiFetch<HardwareSnapshot>("/api/v1/hardware"),
        apiFetch<ModelRecord[]>("/api/v1/models"),
        apiFetch<ApiKeySummary[]>("/api/v1/keys"),
      ]);
      setStatus(st);
      setHw(h);
      setModels(m);
      setKeys(k);
      if (!selectedModel && m.length > 0) setSelectedModel(m[0].name);
      setConnError(null);
    } catch (err) {
      setStatus(null);
      setHw(null);
      setConnError(err instanceof Error ? err.message : "Cannot reach local Pith server");
    }
  }, [selectedModel]);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark);
  }, [dark]);

  useEffect(() => {
    void refresh();
    const t = window.setInterval(() => {
      void refresh();
    }, 5000);
    return () => window.clearInterval(t);
  }, [refresh]);

  async function handleCreateKey() {
    setActionMsg(null);
    try {
      const res = await apiFetch<{ secret_once: string; key_prefix: string }>("/api/v1/keys", {
        method: "POST",
        body: JSON.stringify({
          name: keyName.trim() || "local-client",
          scopes: ["inference", "models:read"],
          rpm_limit: Number(keyRpm) > 0 ? Number(keyRpm) : null,
        }),
      });
      setNewKeySecret(res.secret_once);
      await refresh();
    } catch (e) {
      setActionMsg(e instanceof Error ? e.message : "Failed to create key");
    }
  }

  async function handleRevokeKey(id: string) {
    try {
      await apiFetch(`/api/v1/keys/${id}/revoke`, { method: "POST" });
      await refresh();
    } catch (e) {
      setActionMsg(e instanceof Error ? e.message : "Failed to revoke key");
    }
  }

  async function handleImportModel() {
    setActionMsg(null);
    try {
      await apiFetch("/api/v1/models/import", {
        method: "POST",
        body: JSON.stringify({ file_path: importPath.trim() }),
      });
      setImportPath("");
      setActionMsg("Model imported into local SQLite catalog.");
      await refresh();
    } catch (e) {
      setActionMsg(e instanceof Error ? e.message : "Import failed");
    }
  }

  async function handleDeleteModel(id: string) {
    try {
      await apiFetch(`/api/v1/models/${id}`, { method: "DELETE" });
      await refresh();
    } catch (e) {
      setActionMsg(e instanceof Error ? e.message : "Delete failed");
    }
  }

  async function handleLoadModel(id: string) {
    setActionMsg(null);
    try {
      await apiFetch(`/api/v1/models/${id}/load`, { method: "POST" });
      setActionMsg("Model loaded via llama.cpp loopback worker.");
      await refresh();
    } catch (e) {
      setActionMsg(e instanceof Error ? e.message : "Load failed");
    }
  }

  async function handleGenerateQr() {
    try {
      const res = await apiFetch<{ svg: string }>("/api/v1/pairing-qr", {
        method: "POST",
        body: JSON.stringify({}),
      });
      setQrSvg(res.svg);
    } catch (e) {
      setActionMsg(e instanceof Error ? e.message : "QR generation failed");
    }
  }

  async function handleInspectPrompt() {
    try {
      const res = await apiFetch<{ rendered_prompt: string; estimated_tokens: number }>(
        "/api/v1/inspect-prompt",
        {
          method: "POST",
          body: JSON.stringify({
            messages: [
              { role: "system", content: systemPrompt },
              { role: "user", content: userPrompt },
            ],
          }),
        }
      );
      setInspectOut(res);
    } catch (e) {
      setActionMsg(e instanceof Error ? e.message : "Prompt inspection failed");
    }
  }

  async function handleSendChat() {
    if (!selectedModel || !userPrompt.trim()) return;
    abortRef.current?.abort();
    const ctrl = new AbortController();
    abortRef.current = ctrl;
    setReply("");
    setTtftMs(null);
    setTps(null);
    const start = performance.now();
    let chunks = 0;

    try {
      const res = await fetch(`${getApiBase()}/v1/chat/completions`, {
        method: "POST",
        signal: ctrl.signal,
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          model: selectedModel,
          stream: streaming,
          temperature: Number(temperature),
          max_tokens: Number(maxTokens),
          messages: [
            { role: "system", content: systemPrompt },
            { role: "user", content: userPrompt },
          ],
        }),
      });
      if (!res.ok) {
        setReply(`Error HTTP ${res.status}: ${await res.text()}`);
        return;
      }
      if (!streaming) {
        const json = await res.json();
        setReply(json?.choices?.[0]?.message?.content ?? "");
        return;
      }
      const reader = res.body?.getReader();
      if (!reader) return;
      const decoder = new TextDecoder();
      let buf = "";
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        buf += decoder.decode(value, { stream: true });
        let idx = buf.indexOf("\n");
        while (idx !== -1) {
          const line = buf.slice(0, idx).trim();
          buf = buf.slice(idx + 1);
          if (line.startsWith("data:")) {
            const payload = line.slice(5).trim();
            if (payload !== "[DONE]") {
              try {
                const parsed = JSON.parse(payload);
                const delta = parsed?.choices?.[0]?.delta?.content;
                if (typeof delta === "string" && delta.length > 0) {
                  if (chunks === 0) setTtftMs(Math.round(performance.now() - start));
                  chunks++;
                  setReply((prev) => prev + delta);
                  const elapsedSec = (performance.now() - start) / 1000;
                  if (elapsedSec > 0) setTps(Number((chunks / elapsedSec).toFixed(1)));
                }
              } catch {
                // ignore non-JSON keepalive lines
              }
            }
          }
          idx = buf.indexOf("\n");
        }
      }
    } catch (e) {
      if ((e as Error).name !== "AbortError") {
        setReply(e instanceof Error ? e.message : "Request failed");
      }
    }
  }

  async function handleClearHistory() {
    try {
      const res = await apiFetch<{ cleared: number }>("/api/v1/history", { method: "DELETE" });
      setActionMsg(`Cleared ${res.cleared} request metric record(s).`);
      await refresh();
    } catch (e) {
      setActionMsg(e instanceof Error ? e.message : "Failed to clear history");
    }
  }

  const cardCls =
    "rounded-xl border border-line bg-surface/90 p-4 dark:bg-surface dark:border-line bg-white border-slate-200";

  return (
    <div className="flex min-h-screen bg-slate-50 text-slate-900 dark:bg-obsidian dark:text-slate-100">
      <aside className="flex w-60 shrink-0 flex-col border-r border-slate-200 bg-white p-4 dark:border-line dark:bg-surface/60">
        <div className="mb-6 flex items-center gap-2.5">
          <div className="flex h-9 w-9 items-center justify-center rounded-lg bg-accent/20 text-accent">
            <ShieldCheck className="h-5 w-5" />
          </div>
          <div>
            <div className="text-base font-semibold tracking-tight">Pith</div>
            <div className="text-xs text-slate-500 dark:text-slate-400">LAN-Only AI Runtime</div>
          </div>
        </div>
        <nav className="flex flex-1 flex-col gap-1">
          {NAV_ITEMS.map(({ id, label, icon: Icon }) => (
            <button
              key={id}
              onClick={() => setScreen(id)}
              className={`flex items-center gap-2.5 rounded-lg px-3 py-2 text-sm transition ${
                screen === id
                  ? "bg-accent/15 font-medium text-accent"
                  : "text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-line/40"
              }`}
            >
              <Icon className="h-4 w-4" />
              {label}
            </button>
          ))}
        </nav>
        <div className="mt-4 flex items-center justify-between border-t border-slate-200 pt-3 dark:border-line">
          <span className="text-xs text-emerald-500">
            {status ? "LAN-Only Active" : "Offline / Disconnected"}
          </span>
          <button
            aria-label="Toggle theme"
            onClick={() => setDark((d) => !d)}
            className="rounded-md p-1.5 hover:bg-slate-100 dark:hover:bg-line/50"
          >
            {dark ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
          </button>
        </div>
      </aside>

      <main className="flex-1 overflow-y-auto p-6">
        <header className="mb-6 flex items-center justify-between">
          <div>
            <h1 className="text-xl font-semibold capitalize">{screen}</h1>
            <p className="text-xs text-slate-500 dark:text-slate-400">
              Your AI. Your Device. Your Rules. — Public internet access blocked in backend.
            </p>
          </div>
          <button
            onClick={() => void refresh()}
            className="flex items-center gap-1.5 rounded-lg border border-slate-300 px-3 py-1.5 text-xs hover:bg-slate-100 dark:border-line dark:hover:bg-line/40"
          >
            <RefreshCw className="h-3.5 w-3.5" /> Refresh
          </button>
        </header>

        {connError && (
          <div
            role="alert"
            className="mb-4 rounded-lg border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-xs text-amber-300"
          >
            Start the local daemon (`pith serve`) to view live metrics. Detail: {connError}
          </div>
        )}
        {actionMsg && (
          <div className="mb-4 rounded-lg border border-accent/40 bg-accent/10 px-4 py-2 text-xs">
            {actionMsg}
          </div>
        )}

        {screen === "dashboard" && (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
            <div className={cardCls}>
              <div className="text-xs text-slate-400">API Base URL</div>
              <div className="mt-1 flex items-center gap-2 font-mono text-sm">
                <span>{status?.base_url ?? "Unavailable"}</span>
                {status && (
                  <button
                    onClick={() => void navigator.clipboard.writeText(status.base_url)}
                    aria-label="Copy URL"
                    className="text-slate-400 hover:text-accent"
                  >
                    <Copy className="h-3.5 w-3.5" />
                  </button>
                )}
              </div>
            </div>
            <div className={cardCls}>
              <div className="text-xs text-slate-400">RAM Usage</div>
              <div className="mt-1 text-lg font-semibold">
                {fmtMetric(hw?.used_ram_bytes, fmtBytes)} / {fmtMetric(hw?.total_ram_bytes, fmtBytes)}
              </div>
            </div>
            <div className={cardCls}>
              <div className="text-xs text-slate-400">GPU / VRAM</div>
              <div className="mt-1 text-lg font-semibold">
                {fmtMetric(hw?.gpu_name)}
              </div>
            </div>
            <div className={cardCls}>
              <div className="text-xs text-slate-400">CPU Cores / Load</div>
              <div className="mt-1 text-lg font-semibold">
                {fmtMetric(hw?.cpu_logical_cores)} cores ({fmtMetric(hw?.cpu_usage_percent, (v) => `${v}%`)})
              </div>
            </div>
            <div className={cardCls}>
              <div className="text-xs text-slate-400">Requests (Total / Failed)</div>
              <div className="mt-1 text-lg font-semibold">
                {status ? `${status.requests.total_requests} / ${status.requests.failed_requests}` : "Unavailable"}
              </div>
            </div>
            <div className={cardCls}>
              <div className="text-xs text-slate-400">Loaded Model</div>
              <div className="mt-1 font-mono text-sm">
                {status?.loaded_model_id ?? "None loaded"}
              </div>
            </div>
          </div>
        )}

        {screen === "models" && (
          <div className="space-y-4">
            <div className={cardCls}>
              <div className="mb-2 text-sm font-medium">Import Local GGUF Model</div>
              <div className="flex gap-2">
                <input
                  value={importPath}
                  onChange={(e) => setImportPath(e.target.value)}
                  placeholder="/path/to/model.gguf"
                  className="flex-1 rounded-lg border border-slate-300 bg-transparent px-3 py-2 text-sm dark:border-line"
                />
                <button
                  onClick={() => void handleImportModel()}
                  className="rounded-lg bg-accent px-4 py-2 text-sm font-medium text-white"
                >
                  Import
                </button>
              </div>
            </div>
            <div className={cardCls}>
              <div className="mb-3 text-sm font-medium">Installed Library ({models.length})</div>
              {models.length === 0 ? (
                <p className="text-xs text-slate-400">No models imported yet.</p>
              ) : (
                <div className="space-y-2">
                  {models.map((m) => (
                    <div
                      key={m.id}
                      className="flex items-center justify-between rounded-lg border border-line/60 p-3 text-sm"
                    >
                      <div>
                        <div className="font-medium">{m.name}</div>
                        <div className="text-xs text-slate-400">
                          {m.quantization ?? "Unknown"} · {fmtBytes(m.size_bytes)} · {m.file_path}
                        </div>
                      </div>
                      <div className="flex gap-2">
                        <button
                          onClick={() => void handleLoadModel(m.id)}
                          className="rounded bg-accent/20 px-2.5 py-1 text-xs text-accent"
                        >
                          Load
                        </button>
                        <button
                          onClick={() => void handleDeleteModel(m.id)}
                          aria-label="Delete model"
                          className="rounded bg-red-500/10 p-1.5 text-red-400"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}

        {screen === "server" && (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            <div className={cardCls}>
              <h2 className="mb-3 text-sm font-medium">Network & LAN-Only Security</h2>
              <ul className="space-y-2 text-xs text-slate-300">
                <li>Bind Address: <span className="font-mono">{status?.bind_addr ?? "Unavailable"}</span></li>
                <li>LAN-Only Lock: <span className="text-emerald-400">{status?.lan_only_enforced ? "Enforced" : "Unavailable"}</span></li>
                <li>LAN Mode Enabled: {status ? String(status.lan_enabled) : "Unavailable"}</li>
                <li>Auth Required on LAN: {status ? String(status.require_auth_on_lan) : "Unavailable"}</li>
                <li>mDNS Discovery: {status?.mdns_service ?? "Disabled"}</li>
                <li>Active Queue: {status ? `${status.queue.running} running / ${status.queue.queued} queued` : "Unavailable"}</li>
              </ul>
              <button
                onClick={() => void handleGenerateQr()}
                className="mt-4 flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-medium text-white"
              >
                <QrCode className="h-3.5 w-3.5" /> Generate LAN Pairing QR
              </button>
            </div>
            <div className={cardCls}>
              <h2 className="mb-3 text-sm font-medium">QR Code Pairing</h2>
              {qrSvg ? (
                <div className="inline-block rounded-lg p-2" dangerouslySetInnerHTML={{ __html: qrSvg }} />
              ) : (
                <p className="text-xs text-slate-400">
                  Click Generate LAN Pairing QR to render a pairing code encoding the local URL.
                </p>
              )}
            </div>
          </div>
        )}

        {screen === "keys" && (
          <div className="space-y-4">
            <div className={cardCls}>
              <div className="mb-2 text-sm font-medium">Create Scoped API Key</div>
              <div className="flex flex-wrap gap-2">
                <input
                  value={keyName}
                  onChange={(e) => setKeyName(e.target.value)}
                  placeholder="Key name (e.g. opencode)"
                  className="rounded-lg border border-line bg-transparent px-3 py-1.5 text-sm"
                />
                <input
                  value={keyRpm}
                  onChange={(e) => setKeyRpm(e.target.value)}
                  placeholder="RPM limit"
                  className="w-28 rounded-lg border border-line bg-transparent px-3 py-1.5 text-sm"
                />
                <button
                  onClick={() => void handleCreateKey()}
                  className="rounded-lg bg-accent px-4 py-1.5 text-sm font-medium text-white"
                >
                  Create Key
                </button>
              </div>
              {newKeySecret && (
                <div className="mt-3 rounded-lg border border-emerald-500/40 bg-emerald-500/10 p-3 text-xs">
                  <div className="mb-1 font-medium text-emerald-300">
                    Copy now — this secret is shown only once:
                  </div>
                  <code className="break-all font-mono">{newKeySecret}</code>
                </div>
              )}
            </div>
            <div className={cardCls}>
              <div className="mb-2 text-sm font-medium">API Keys ({keys.length})</div>
              <div className="space-y-2 text-xs">
                {keys.map((k) => (
                  <div key={k.id} className="flex items-center justify-between rounded border border-line/60 p-2.5">
                    <div>
                      <span className="font-medium">{k.name}</span>{" "}
                      <span className="font-mono text-slate-400">{k.key_prefix}</span>{" "}
                      <span className="text-slate-500">
                        · {k.revoked_at ? "Revoked" : "Active"} · {k.total_requests} reqs
                      </span>
                    </div>
                    {!k.revoked_at && (
                      <button
                        onClick={() => void handleRevokeKey(k.id)}
                        className="rounded bg-red-500/15 px-2.5 py-1 text-red-400"
                      >
                        Revoke
                      </button>
                    )}
                  </div>
                ))}
              </div>
            </div>
          </div>
        )}

        {screen === "playground" && (
          <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
            <div className={`${cardCls} lg:col-span-2 space-y-3`}>
              <textarea
                value={systemPrompt}
                onChange={(e) => setSystemPrompt(e.target.value)}
                rows={2}
                placeholder="System prompt"
                className="w-full rounded-lg border border-line bg-transparent p-2.5 text-xs"
              />
              <textarea
                value={userPrompt}
                onChange={(e) => setUserPrompt(e.target.value)}
                rows={4}
                placeholder="Ask your local model..."
                className="w-full rounded-lg border border-line bg-transparent p-2.5 text-sm"
              />
              <div className="flex flex-wrap items-center gap-2">
                <select
                  value={selectedModel}
                  onChange={(e) => setSelectedModel(e.target.value)}
                  className="rounded-lg border border-line bg-surface px-2.5 py-1.5 text-xs"
                >
                  {models.length === 0 && <option value="">No models</option>}
                  {models.map((m) => (
                    <option key={m.id} value={m.name}>{m.name}</option>
                  ))}
                </select>
                <input
                  value={temperature}
                  onChange={(e) => setTemperature(e.target.value)}
                  className="w-16 rounded border border-line bg-transparent px-2 py-1 text-xs"
                  title="Temperature"
                />
                <input
                  value={maxTokens}
                  onChange={(e) => setMaxTokens(e.target.value)}
                  className="w-20 rounded border border-line bg-transparent px-2 py-1 text-xs"
                  title="Max tokens"
                />
                <label className="flex items-center gap-1 text-xs">
                  <input type="checkbox" checked={streaming} onChange={(e) => setStreaming(e.target.checked)} />
                  Stream
                </label>
                <button
                  onClick={() => void handleSendChat()}
                  className="rounded-lg bg-accent px-4 py-1.5 text-xs font-medium text-white"
                >
                  Send
                </button>
                <button
                  onClick={() => abortRef.current?.abort()}
                  className="flex items-center gap-1 rounded-lg border border-line px-3 py-1.5 text-xs"
                >
                  <Square className="h-3 w-3" /> Stop
                </button>
                <button
                  onClick={() => void handleInspectPrompt()}
                  className="rounded-lg border border-line px-3 py-1.5 text-xs"
                >
                  Inspect Prompt
                </button>
              </div>
              <div className="min-h-[120px] whitespace-pre-wrap rounded-lg border border-line/60 bg-obsidian/40 p-3 font-mono text-xs">
                {reply || "Response output will stream here."}
              </div>
              <div className="text-xs text-slate-400">
                TTFT: {ttftMs !== null ? `${ttftMs} ms` : "Unavailable"} · TPS: {tps !== null ? `${tps} tok/s` : "Unavailable"}
              </div>
            </div>
            <div className={cardCls}>
              <h2 className="mb-2 text-sm font-medium">Prompt / Token Inspector</h2>
              {inspectOut ? (
                <>
                  <div className="mb-2 text-xs text-slate-400">
                    Estimated tokens: {inspectOut.estimated_tokens}
                  </div>
                  <pre className="max-h-72 overflow-auto rounded bg-obsidian/60 p-2 text-[11px]">
                    {inspectOut.rendered_prompt}
                  </pre>
                </>
              ) : (
                <p className="text-xs text-slate-400">
                  Click Inspect Prompt to view the exact rendered template and token estimate.
                </p>
              )}
            </div>
          </div>
        )}

        {screen === "performance" && (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            <div className={cardCls}>
              <div className="text-xs text-slate-400">Host Hardware</div>
              <div className="mt-2 space-y-1 text-sm">
                <div>CPU Cores: {fmtMetric(hw?.cpu_logical_cores)}</div>
                <div>CPU Usage: {fmtMetric(hw?.cpu_usage_percent, (v) => `${v}%`)}</div>
                <div>RAM Used: {fmtMetric(hw?.used_ram_bytes, fmtBytes)}</div>
                <div>RAM Available: {fmtMetric(hw?.available_ram_bytes, fmtBytes)}</div>
                <div>Thermal: {fmtMetric(hw?.thermal_celsius_x10, (v) => `${(v / 10).toFixed(1)} °C`)}</div>
                <div>GPU: {fmtMetric(hw?.gpu_name)}</div>
              </div>
            </div>
            <div className={cardCls}>
              <div className="text-xs text-slate-400">Scheduler & Throughput</div>
              <div className="mt-2 space-y-1 text-sm">
                <div>Running / Queued: {status ? `${status.queue.running} / ${status.queue.queued}` : "Unavailable"}</div>
                <div>Peak Queue Depth: {status ? status.queue.peak_queue_depth : "Unavailable"}</div>
                <div>Completed / Cancelled: {status ? `${status.queue.completed} / ${status.queue.cancelled}` : "Unavailable"}</div>
                <div>Prompt / Completion Tokens: {status ? `${status.requests.total_prompt_tokens} / ${status.requests.total_completion_tokens}` : "Unavailable"}</div>
              </div>
            </div>
          </div>
        )}

        {screen === "logs" && (
          <div className={cardCls}>
            <div className="mb-2 text-sm font-medium">Redacted Request Telemetry</div>
            <p className="mb-3 text-xs text-slate-400">
              Prompt bodies, response bodies, and API key secrets are never persisted or logged by default.
            </p>
            <pre className="rounded bg-obsidian/60 p-3 text-xs">
              {status ? JSON.stringify(status.requests, null, 2) : "Unavailable"}
            </pre>
          </div>
        )}

        {screen === "settings" && (
          <div className="space-y-4">
            <div className={cardCls}>
              <div className="mb-2 text-sm font-medium">Local Daemon Endpoint</div>
              <div className="flex gap-2">
                <input
                  value={apiBaseInput}
                  onChange={(e) => setApiBaseInput(e.target.value)}
                  className="flex-1 rounded-lg border border-line bg-transparent px-3 py-1.5 text-sm"
                />
                <button
                  onClick={() => {
                    localStorage.setItem("pith_api_base", apiBaseInput.trim());
                    void refresh();
                  }}
                  className="rounded-lg bg-accent px-4 py-1.5 text-xs font-medium text-white"
                >
                  Save
                </button>
              </div>
            </div>
            <div className={cardCls}>
              <div className="mb-2 text-sm font-medium">Privacy</div>
              <button
                onClick={() => void handleClearHistory()}
                className="rounded-lg bg-red-500/15 px-3 py-1.5 text-xs text-red-400"
              >
                Clear Local Request History
              </button>
            </div>
            <div className={cardCls}>
              <div className="mb-1 text-sm font-medium">About Pith</div>
              <p className="text-xs text-slate-400">
                Pith v0.1.0 — Apache-2.0 License. Model weights carry separate upstream licenses.
              </p>
            </div>
          </div>
        )}
      </main>
    </div>
  );
}
