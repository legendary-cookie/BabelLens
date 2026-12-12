import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Camera,
  Check,
  Copy,
  Cpu,
  Download,
  Eye,
  EyeOff,
  Globe,
  HardDrive,
  Layers,
  Mic,
  MicOff,
  Monitor,
  RefreshCw,
  Send,
  Settings,
  Sliders,
  Trash2,
} from "lucide-react";
import type {
  AppConfig,
  DownloadProgress,
  FeedItem,
  LocalServerStatus,
  ModelStatus,
  MonitorInfo,
  PipelineEvent,
  ProcessInfo,
  RuntimeStatus,
  SttBackendKind,
  TranslateBackendKind,
  VisionBackendKind,
  WindowInfo,
} from "./types";

type Tab = "studio" | "providers" | "models" | "overlay";

const LANGUAGES = [
  { code: "auto", label: "Auto Detect" },
  { code: "en", label: "English" },
  { code: "zh", label: "Chinese (中文)" },
  { code: "ja", label: "Japanese (日本語)" },
  { code: "ko", label: "Korean (한국어)" },
  { code: "es", label: "Spanish (Español)" },
  { code: "fr", label: "French (Français)" },
  { code: "de", label: "German (Deutsch)" },
  { code: "ru", label: "Russian (Русский)" },
  { code: "ar", label: "Arabic (العربية)" },
  { code: "pt", label: "Portuguese" },
  { code: "vi", label: "Vietnamese" },
  { code: "th", label: "Thai" },
];

export default function App() {
  const [tab, setTab] = useState<Tab>("studio");
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [windows, setWindows] = useState<WindowInfo[]>([]);
  const [processes, setProcesses] = useState<ProcessInfo[]>([]);
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [ocrLangs, setOcrLangs] = useState<string[]>([]);
  const [feed, setFeed] = useState<FeedItem[]>([]);
  const [models, setModels] = useState<ModelStatus[]>([]);
  const [dlProgress, setDlProgress] = useState<Record<string, DownloadProgress>>({});
  const [localServer, setLocalServer] = useState<LocalServerStatus | null>(null);
  const [overlayVisible, setOverlayVisible] = useState(false);
  const [toast, setToast] = useState<{ kind: "info" | "warn" | "err"; text: string } | null>(null);
  const [manualInput, setManualInput] = useState("");
  const [manualOutput, setManualOutput] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [regionDraft, setRegionDraft] = useState({ x: 100, y: 100, width: 800, height: 450 });

  const notify = useCallback((kind: "info" | "warn" | "err", text: string) => {
    setToast({ kind, text });
    setTimeout(() => setToast((cur) => (cur?.text === text ? null : cur)), 4500);
  }, []);

  const refreshTargets = useCallback(async () => {
    try {
      const [w, p, m, o] = await Promise.all([
        invoke<WindowInfo[]>("list_windows"),
        invoke<ProcessInfo[]>("list_processes"),
        invoke<MonitorInfo[]>("list_monitors"),
        invoke<string[]>("list_ocr_languages"),
      ]);
      setWindows(w);
      setProcesses(p);
      setMonitors(m);
      setOcrLangs(o);
    } catch (e) {
      notify("warn", `Target refresh warning: ${String(e)}`);
    }
  }, [notify]);

  const refreshModels = useCallback(async () => {
    try {
      const [m, srv] = await Promise.all([
        invoke<ModelStatus[]>("list_models"),
        invoke<LocalServerStatus>("local_server_status"),
      ]);
      setModels(m);
      setLocalServer(srv);
    } catch (e) {
      notify("warn", String(e));
    }
  }, [notify]);

  useEffect(() => {
    Promise.all([
      invoke<AppConfig>("get_config"),
      invoke<RuntimeStatus>("get_runtime_status"),
      invoke<FeedItem[]>("get_history"),
    ])
      .then(([c, s, h]) => {
        setCfg(c);
        setStatus(s);
        setFeed(h.reverse());
      })
      .catch((e) => notify("err", String(e)));

    refreshTargets();
    refreshModels();

    const unlistenPipe = listen<PipelineEvent>("pipeline-event", (event) => {
      const p = event.payload;
      if (p.type === "feed_item") {
        setFeed((prev) => [p, ...prev].slice(0, 200));
      } else if (p.type === "status_changed") {
        setStatus((prev) =>
          prev
            ? { ...prev, audio_running: p.audio_running, vision_running: p.vision_running }
            : prev
        );
        notify("info", p.message);
      } else if (p.type === "warning") {
        notify("warn", p.message);
      } else if (p.type === "error") {
        notify("err", p.message);
      }
    });

    const unlistenDl = listen<DownloadProgress>("model-download-progress", (e) => {
      setDlProgress((prev) => ({ ...prev, [e.payload.model_id]: e.payload }));
    });

    return () => {
      unlistenPipe.then((f) => f());
      unlistenDl.then((f) => f());
    };
  }, [notify, refreshModels, refreshTargets]);

  const updateConfig = async (next: AppConfig) => {
    setCfg(next);
    try {
      await invoke("save_config", { config: next });
    } catch (e) {
      notify("err", `Save config failed: ${String(e)}`);
    }
  };

  const selectWindowTarget = async (win: WindowInfo) => {
    if (!cfg) return;
    const next: AppConfig = {
      ...cfg,
      isolation: {
        ...cfg.isolation,
        visual_target: {
          kind: "window",
          hwnd: win.hwnd,
          title: win.title,
          pid: win.pid,
          process_name: win.process_name,
        },
        audio_target: cfg.isolation.sync_audio_and_vision_target
          ? { kind: "process_loopback", pid: win.pid, process_name: win.process_name }
          : cfg.isolation.audio_target,
      },
    };
    await updateConfig(next);
    notify("info", `Isolated to window: ${win.process_name} — ${win.title}`);
  };

  const selectMonitorTarget = async (mon: MonitorInfo) => {
    if (!cfg) return;
    await updateConfig({
      ...cfg,
      isolation: {
        ...cfg.isolation,
        visual_target: { kind: "monitor", id: mon.id, name: mon.name, rect: mon.rect },
      },
    });
    notify("info", `Isolated vision to monitor ${mon.name}`);
  };

  const selectRegionTarget = async () => {
    if (!cfg) return;
    await updateConfig({
      ...cfg,
      isolation: {
        ...cfg.isolation,
        visual_target: { kind: "region", rect: regionDraft },
      },
    });
    notify("info", `Isolated vision to region ${regionDraft.width}×${regionDraft.height}`);
  };

  const toggleAudio = async () => {
    try {
      if (status?.audio_running) {
        await invoke("stop_audio");
      } else {
        await invoke("start_audio");
      }
    } catch (e) {
      notify("err", String(e));
    }
  };

  const toggleVision = async () => {
    try {
      if (status?.vision_running) {
        await invoke("stop_live_vision");
      } else {
        await invoke("start_live_vision");
      }
    } catch (e) {
      notify("err", String(e));
    }
  };

  const handleCaptureOnce = async () => {
    try {
      const res = await invoke<FeedItem | null>("capture_once", { overrideTarget: null });
      if (!res) notify("info", "No text detected in isolated target");
    } catch (e) {
      notify("err", String(e));
    }
  };

  const handleToggleOverlay = async () => {
    try {
      const visible = await invoke<boolean>("toggle_overlay", { visible: null });
      setOverlayVisible(visible);
    } catch (e) {
      notify("err", String(e));
    }
  };

  const handleManualTranslate = async () => {
    if (!manualInput.trim()) return;
    try {
      const res = await invoke<{ translated_text: string; provider: string; cached: boolean }>(
        "translate_manual",
        { text: manualInput }
      );
      setManualOutput(`${res.translated_text}  (${res.provider}${res.cached ? " · cached" : ""})`);
    } catch (e) {
      notify("err", String(e));
    }
  };

  const handleDownloadModel = async (modelId: string) => {
    try {
      notify("info", `Downloading ${modelId}...`);
      await invoke("download_model_cmd", { modelId });
      setDlProgress((prev) => {
        const copy = { ...prev };
        delete copy[modelId];
        return copy;
      });
      await refreshModels();
      notify("info", `Installed ${modelId}`);
    } catch (e) {
      notify("err", `Download failed: ${String(e)}`);
    }
  };

  const handleDeleteModel = async (modelId: string) => {
    try {
      await invoke("delete_model_cmd", { modelId });
      await refreshModels();
      notify("info", `Removed ${modelId}`);
    } catch (e) {
      notify("err", String(e));
    }
  };

  const copyText = (id: string, text: string) => {
    navigator.clipboard.writeText(text);
    setCopiedId(id);
    setTimeout(() => setCopiedId(null), 1500);
  };

  if (!cfg) {
    return (
      <div className="flex items-center justify-center h-screen text-zinc-400">
        Loading BabelLens...
      </div>
    );
  }

  return (
    <div className="flex h-screen bg-zinc-950 text-zinc-100 overflow-hidden">
      {/* Sidebar */}
      <aside className="w-60 border-r border-zinc-800/80 bg-zinc-900/50 flex flex-col">
        <div className="px-5 py-5 border-b border-zinc-800/80 flex items-center gap-3">
          <div className="w-9 h-9 rounded-xl bg-gradient-to-br from-indigo-500 to-sky-500 flex items-center justify-center font-bold text-white shadow-lg shadow-indigo-500/20">
            B
          </div>
          <div>
            <h1 className="font-semibold text-base tracking-tight">BabelLens</h1>
            <p className="text-[11px] text-zinc-400">Local & Cloud Translator</p>
          </div>
        </div>

        <nav className="flex-1 p-3 space-y-1">
          {[
            { id: "studio", label: "Live Studio", icon: Globe },
            { id: "providers", label: "Providers & Endpoints", icon: Sliders },
            { id: "models", label: "Local Models (Qwen3)", icon: HardDrive },
            { id: "overlay", label: "Overlay & Hotkeys", icon: Layers },
          ].map(({ id, label, icon: Icon }) => (
            <button
              key={id}
              onClick={() => setTab(id as Tab)}
              className={`w-full flex items-center gap-3 px-3.5 py-2.5 rounded-lg text-sm font-medium transition ${
                tab === id
                  ? "bg-indigo-500/15 text-indigo-300 border border-indigo-500/30"
                  : "text-zinc-400 hover:text-zinc-100 hover:bg-zinc-800/60"
              }`}
            >
              <Icon className="w-4 h-4" />
              {label}
            </button>
          ))}
        </nav>

        {/* Live Status Footer */}
        <div className="p-4 border-t border-zinc-800/80 text-xs space-y-2 text-zinc-400">
          <div className="flex items-center justify-between">
            <span>Audio Capture</span>
            <span
              className={`px-2 py-0.5 rounded-full font-medium ${
                status?.audio_running
                  ? "bg-emerald-500/20 text-emerald-300"
                  : "bg-zinc-800 text-zinc-400"
              }`}
            >
              {status?.audio_running ? "LIVE" : "IDLE"}
            </span>
          </div>
          <div className="flex items-center justify-between">
            <span>Vision Watcher</span>
            <span
              className={`px-2 py-0.5 rounded-full font-medium ${
                status?.vision_running
                  ? "bg-sky-500/20 text-sky-300"
                  : "bg-zinc-800 text-zinc-400"
              }`}
            >
              {status?.vision_running ? "LIVE" : "IDLE"}
            </span>
          </div>
        </div>
      </aside>

      {/* Main Content */}
      <main className="flex-1 flex flex-col overflow-hidden">
        {/* Top Action Bar */}
        <header className="px-6 py-3.5 border-b border-zinc-800/80 bg-zinc-900/30 flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <select
              value={cfg.source_language}
              onChange={(e) => updateConfig({ ...cfg, source_language: e.target.value })}
              className="bg-zinc-900 border border-zinc-700 rounded-lg px-2.5 py-1.5 text-sm"
            >
              {LANGUAGES.map((l) => (
                <option key={l.code} value={l.code}>
                  {l.label}
                </option>
              ))}
            </select>
            <span className="text-zinc-500 text-sm">→</span>
            <select
              value={cfg.target_language}
              onChange={(e) => updateConfig({ ...cfg, target_language: e.target.value })}
              className="bg-zinc-900 border border-zinc-700 rounded-lg px-2.5 py-1.5 text-sm"
            >
              {LANGUAGES.filter((l) => l.code !== "auto").map((l) => (
                <option key={l.code} value={l.code}>
                  {l.label}
                </option>
              ))}
            </select>
          </div>

          <div className="flex items-center gap-2">
            <button
              onClick={toggleAudio}
              className={`flex items-center gap-2 px-3.5 py-1.5 rounded-lg text-sm font-medium transition ${
                status?.audio_running
                  ? "bg-rose-500/20 text-rose-300 border border-rose-500/40"
                  : "bg-indigo-600 hover:bg-indigo-500 text-white"
              }`}
            >
              {status?.audio_running ? <MicOff className="w-4 h-4" /> : <Mic className="w-4 h-4" />}
              {status?.audio_running ? "Stop Audio" : "Start Audio"}
            </button>

            <button
              onClick={toggleVision}
              className={`flex items-center gap-2 px-3.5 py-1.5 rounded-lg text-sm font-medium transition ${
                status?.vision_running
                  ? "bg-rose-500/20 text-rose-300 border border-rose-500/40"
                  : "bg-sky-600 hover:bg-sky-500 text-white"
              }`}
            >
              {status?.vision_running ? (
                <EyeOff className="w-4 h-4" />
              ) : (
                <Eye className="w-4 h-4" />
              )}
              {status?.vision_running ? "Stop Vision" : "Live Vision"}
            </button>

            <button
              onClick={handleCaptureOnce}
              className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-sm bg-zinc-800 hover:bg-zinc-700 border border-zinc-700"
              title="Capture & translate the isolated target once"
            >
              <Camera className="w-4 h-4" />
              Snip Once
            </button>

            <button
              onClick={handleToggleOverlay}
              className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-sm border transition ${
                overlayVisible
                  ? "bg-emerald-500/15 border-emerald-500/40 text-emerald-300"
                  : "bg-zinc-800 hover:bg-zinc-700 border-zinc-700 text-zinc-200"
              }`}
            >
              <Layers className="w-4 h-4" />
              Overlay {overlayVisible ? "On" : "Off"}
            </button>
          </div>
        </header>

        {toast && (
          <div
            className={`px-6 py-2 text-xs font-medium border-b ${
              toast.kind === "err"
                ? "bg-rose-950/60 border-rose-800 text-rose-200"
                : toast.kind === "warn"
                ? "bg-amber-950/60 border-amber-800 text-amber-200"
                : "bg-indigo-950/50 border-indigo-800/60 text-indigo-200"
            }`}
          >
            {toast.text}
          </div>
        )}

        <div className="flex-1 overflow-y-auto p-6">
          {tab === "studio" && (
            <div className="grid grid-cols-1 lg:grid-cols-12 gap-6">
              {/* Target Isolation Panel */}
              <section className="lg:col-span-5 space-y-4">
                <div className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4 space-y-4">
                  <div className="flex items-center justify-between">
                    <h2 className="text-sm font-semibold flex items-center gap-2">
                      <Monitor className="w-4 h-4 text-indigo-400" />
                      Windows Isolation Target (App / Window / Screen)
                    </h2>
                    <button
                      onClick={refreshTargets}
                      className="p-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-zinc-300"
                      title="Refresh windows & processes"
                    >
                      <RefreshCw className="w-3.5 h-3.5" />
                    </button>
                  </div>

                  {/* Audio Source Selector */}
                  <div className="space-y-1.5">
                    <label className="text-xs text-zinc-400 font-medium">
                      Audio Isolation (WASAPI Process Loopback)
                    </label>
                    <select
                      value={
                        cfg.isolation.audio_target.kind === "process_loopback"
                          ? `pid:${cfg.isolation.audio_target.pid}`
                          : cfg.isolation.audio_target.kind
                      }
                      onChange={(e) => {
                        const v = e.target.value;
                        let audio_target = cfg.isolation.audio_target;
                        if (v === "system_loopback") {
                          audio_target = { kind: "system_loopback" };
                        } else if (v === "microphone") {
                          audio_target = { kind: "microphone", device_name: null };
                        } else if (v.startsWith("pid:")) {
                          const pid = Number(v.slice(4));
                          const proc = processes.find((p) => p.pid === pid);
                          audio_target = {
                            kind: "process_loopback",
                            pid,
                            process_name: proc?.name ?? `pid-${pid}`,
                          };
                        }
                        updateConfig({
                          ...cfg,
                          isolation: { ...cfg.isolation, audio_target },
                        });
                      }}
                      className="w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    >
                      <option value="system_loopback">System Audio (All Apps)</option>
                      <option value="microphone">Default Microphone</option>
                      <optgroup label="Isolate Single App (.exe)">
                        {processes.map((p) => (
                          <option key={p.pid} value={`pid:${p.pid}`}>
                            {p.name} (PID {p.pid}) — {p.window_titles[0]?.slice(0, 32)}
                          </option>
                        ))}
                      </optgroup>
                    </select>
                  </div>

                  <label className="flex items-center gap-2 text-xs text-zinc-300 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={cfg.isolation.sync_audio_and_vision_target}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          isolation: {
                            ...cfg.isolation,
                            sync_audio_and_vision_target: e.target.checked,
                          },
                        })
                      }
                      className="rounded accent-indigo-500"
                    />
                    Lock audio isolation to the selected window's app automatically
                  </label>

                  {/* Isolated Window Picker */}
                  <div className="space-y-1.5">
                    <label className="text-xs text-zinc-400 font-medium">
                      Isolate Vision to Window ({windows.length} detected)
                    </label>
                    <div className="max-h-48 overflow-y-auto space-y-1 pr-1">
                      {windows.map((w) => {
                        const selected =
                          cfg.isolation.visual_target?.kind === "window" &&
                          cfg.isolation.visual_target.hwnd === w.hwnd;
                        return (
                          <button
                            key={w.hwnd}
                            onClick={() => selectWindowTarget(w)}
                            className={`w-full text-left px-3 py-2 rounded-lg text-xs border transition ${
                              selected
                                ? "bg-indigo-500/15 border-indigo-500/50 text-indigo-200"
                                : "bg-zinc-950/60 border-zinc-800 hover:border-zinc-700 text-zinc-300"
                            }`}
                          >
                            <div className="font-medium truncate">{w.title}</div>
                            <div className="text-[11px] text-zinc-500">
                              {w.process_name} · PID {w.pid} · {w.rect.width}×{w.rect.height}
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* Monitor Picker */}
                  <div className="space-y-1.5">
                    <label className="text-xs text-zinc-400 font-medium">
                      Or Isolate to Display Monitor
                    </label>
                    <div className="flex flex-wrap gap-2">
                      {monitors.map((m) => {
                        const selected =
                          cfg.isolation.visual_target?.kind === "monitor" &&
                          cfg.isolation.visual_target.id === m.id;
                        return (
                          <button
                            key={m.id}
                            onClick={() => selectMonitorTarget(m)}
                            className={`px-3 py-1.5 rounded-lg text-xs border ${
                              selected
                                ? "bg-sky-500/15 border-sky-500/50 text-sky-200"
                                : "bg-zinc-950 border-zinc-800 text-zinc-300 hover:border-zinc-700"
                            }`}
                          >
                            {m.name} ({m.rect.width}×{m.rect.height})
                            {m.is_primary ? " ★" : ""}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* Custom Region */}
                  <div className="space-y-1.5 pt-2 border-t border-zinc-800">
                    <label className="text-xs text-zinc-400 font-medium">
                      Or Isolate to Screen Region (px)
                    </label>
                    <div className="grid grid-cols-4 gap-2">
                      {(["x", "y", "width", "height"] as const).map((k) => (
                        <input
                          key={k}
                          type="number"
                          value={regionDraft[k]}
                          onChange={(e) =>
                            setRegionDraft((r) => ({ ...r, [k]: Number(e.target.value) }))
                          }
                          placeholder={k}
                          className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1 text-xs"
                        />
                      ))}
                    </div>
                    <button
                      onClick={selectRegionTarget}
                      className="w-full py-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-xs font-medium"
                    >
                      Apply Region Target
                    </button>
                  </div>
                </div>

                {/* Quick Translation Test Box */}
                <div className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4 space-y-2.5">
                  <h3 className="text-xs font-semibold text-zinc-300">Quick Translate Test</h3>
                  <div className="flex gap-2">
                    <input
                      value={manualInput}
                      onChange={(e) => setManualInput(e.target.value)}
                      onKeyDown={(e) => e.key === "Enter" && handleManualTranslate()}
                      placeholder="Type text in any language to test your active translator..."
                      className="flex-1 bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-1.5 text-sm"
                    />
                    <button
                      onClick={handleManualTranslate}
                      className="px-3 py-1.5 rounded-lg bg-indigo-600 hover:bg-indigo-500 text-white"
                    >
                      <Send className="w-4 h-4" />
                    </button>
                  </div>
                  {manualOutput && (
                    <div className="text-xs bg-zinc-950 border border-zinc-800 rounded-lg p-2.5 text-emerald-300">
                      {manualOutput}
                    </div>
                  )}
                </div>
              </section>

              {/* Live Transcript & Vision Feed */}
              <section className="lg:col-span-7 rounded-xl border border-zinc-800 bg-zinc-900/50 flex flex-col min-h-[540px]">
                <div className="px-4 py-3 border-b border-zinc-800 flex items-center justify-between">
                  <h2 className="text-sm font-semibold">Live Transcript & Vision Feed</h2>
                  <button
                    onClick={() => {
                      invoke("clear_history");
                      setFeed([]);
                    }}
                    className="text-xs text-zinc-400 hover:text-zinc-200 flex items-center gap-1"
                  >
                    <Trash2 className="w-3.5 h-3.5" /> Clear
                  </button>
                </div>

                <div className="flex-1 overflow-y-auto p-4 space-y-3">
                  {feed.length === 0 ? (
                    <div className="h-full flex flex-col items-center justify-center text-zinc-500 text-sm text-center px-8">
                      <Globe className="w-10 h-10 mb-3 opacity-30" />
                      <p>Select an isolated App, Window, or Monitor on the left.</p>
                      <p className="text-xs mt-1">
                        Press <strong>Start Audio</strong>, <strong>Live Vision</strong>, or{" "}
                        <strong>Snip Once</strong> to see real-time transcriptions & translations.
                      </p>
                    </div>
                  ) : (
                    feed.map((item) => {
                      if (item.modality === "speech") {
                        return (
                          <div
                            key={item.id}
                            className="p-3.5 rounded-xl bg-zinc-950/80 border border-zinc-800 space-y-1.5"
                          >
                            <div className="flex items-center justify-between text-[11px] text-zinc-500">
                              <span className="px-2 py-0.5 rounded bg-indigo-500/15 text-indigo-300 font-medium">
                                SPEECH · {item.stt_provider}
                              </span>
                              <button
                                onClick={() =>
                                  copyText(item.id, item.translation || item.transcript)
                                }
                                className="hover:text-zinc-200"
                              >
                                {copiedId === item.id ? (
                                  <Check className="w-3.5 h-3.5 text-emerald-400" />
                                ) : (
                                  <Copy className="w-3.5 h-3.5" />
                                )}
                              </button>
                            </div>
                            <p className="text-xs text-zinc-400">{item.transcript}</p>
                            {item.translation && (
                              <p className="text-sm text-zinc-100 font-medium">
                                {item.translation}
                              </p>
                            )}
                          </div>
                        );
                      }
                      return (
                        <div
                          key={item.id}
                          className="p-3.5 rounded-xl bg-zinc-950/80 border border-sky-900/40 space-y-1.5"
                        >
                          <div className="flex items-center justify-between text-[11px] text-zinc-500">
                            <span className="px-2 py-0.5 rounded bg-sky-500/15 text-sky-300 font-medium">
                              VISION · {item.result.provider} ({item.result.blocks.length} blocks)
                            </span>
                            <button
                              onClick={() =>
                                copyText(
                                  item.id,
                                  item.result.translated_full_text || item.result.full_text
                                )
                              }
                              className="hover:text-zinc-200"
                            >
                              {copiedId === item.id ? (
                                <Check className="w-3.5 h-3.5 text-emerald-400" />
                              ) : (
                                <Copy className="w-3.5 h-3.5" />
                              )}
                            </button>
                          </div>
                          <p className="text-xs text-zinc-400 whitespace-pre-wrap">
                            {item.result.full_text}
                          </p>
                          {item.result.translated_full_text && (
                            <p className="text-sm text-zinc-100 font-medium whitespace-pre-wrap">
                              {item.result.translated_full_text}
                            </p>
                          )}
                        </div>
                      );
                    })
                  )}
                </div>
              </section>
            </div>
          )}

          {tab === "providers" && (
            <div className="max-w-4xl space-y-6">
              {/* STT Provider */}
              <div className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-5 space-y-4">
                <h2 className="font-semibold text-sm flex items-center gap-2">
                  <Mic className="w-4 h-4 text-indigo-400" /> Speech-to-Text (Transcription) Provider
                </h2>
                <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                  <div>
                    <label className="text-xs text-zinc-400">Backend</label>
                    <select
                      value={cfg.stt.backend}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, backend: e.target.value as SttBackendKind },
                        })
                      }
                      className="mt-1 w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    >
                      <option value="local_qwen3_asr">Local — Qwen3-ASR (sherpa-onnx)</option>
                      <option value="local_whisper">Local — Whisper (sherpa-onnx)</option>
                      <option value="open_ai">Cloud — OpenAI</option>
                      <option value="groq">Cloud — Groq</option>
                      <option value="gemini">Cloud — Google Gemini</option>
                      <option value="custom_open_ai_compat">Custom OpenAI-Compatible Endpoint</option>
                    </select>
                  </div>
                  {(cfg.stt.backend === "local_qwen3_asr" ||
                    cfg.stt.backend === "local_whisper") && (
                    <div>
                      <label className="text-xs text-zinc-400">Local Model ID</label>
                      <select
                        value={cfg.stt.local_model_id}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            stt: { ...cfg.stt, local_model_id: e.target.value },
                          })
                        }
                        className="mt-1 w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                      >
                        <option value="qwen3-asr-0.6b">qwen3-asr-0.6b (Fast / Mobile)</option>
                        <option value="qwen3-asr-1.7b">qwen3-asr-1.7b (Max Accuracy)</option>
                      </select>
                    </div>
                  )}
                </div>

                {cfg.stt.backend === "custom_open_ai_compat" && (
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-3 pt-2">
                    <input
                      value={cfg.stt.custom.base_url}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: {
                            ...cfg.stt,
                            custom: { ...cfg.stt.custom, base_url: e.target.value },
                          },
                        })
                      }
                      placeholder="Base URL (e.g. http://127.0.0.1:8081/v1)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      value={cfg.stt.custom.model}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: {
                            ...cfg.stt,
                            custom: { ...cfg.stt.custom, model: e.target.value },
                          },
                        })
                      }
                      placeholder="Model name"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      type="password"
                      value={cfg.stt.custom.api_key}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: {
                            ...cfg.stt,
                            custom: { ...cfg.stt.custom, api_key: e.target.value },
                          },
                        })
                      }
                      placeholder="API Key (optional)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                  </div>
                )}

                {cfg.stt.backend === "open_ai" && (
                  <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                    <input
                      type="password"
                      value={cfg.stt.openai.api_key}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: {
                            ...cfg.stt,
                            openai: { ...cfg.stt.openai, api_key: e.target.value },
                          },
                        })
                      }
                      placeholder="OpenAI API Key"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      value={cfg.stt.openai.model}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: {
                            ...cfg.stt,
                            openai: { ...cfg.stt.openai, model: e.target.value },
                          },
                        })
                      }
                      placeholder="Model (gpt-4o-mini-transcribe)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                  </div>
                )}

                {cfg.stt.backend === "gemini" && (
                  <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                    <input
                      type="password"
                      value={cfg.stt.gemini_api_key}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, gemini_api_key: e.target.value },
                        })
                      }
                      placeholder="Gemini API Key"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      value={cfg.stt.gemini_model}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, gemini_model: e.target.value },
                        })
                      }
                      placeholder="Model (gemini-2.5-flash)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                  </div>
                )}
              </div>

              {/* Translation Provider */}
              <div className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-5 space-y-4">
                <div className="flex items-center justify-between">
                  <h2 className="font-semibold text-sm flex items-center gap-2">
                    <Globe className="w-4 h-4 text-emerald-400" /> Translation Provider
                  </h2>
                  <label className="flex items-center gap-2 text-xs text-zinc-300">
                    <input
                      type="checkbox"
                      checked={cfg.translate.enabled}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          translate: { ...cfg.translate, enabled: e.target.checked },
                        })
                      }
                      className="accent-indigo-500"
                    />
                    Enable Translation
                  </label>
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                  <div>
                    <label className="text-xs text-zinc-400">Backend</label>
                    <select
                      value={cfg.translate.backend}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          translate: {
                            ...cfg.translate,
                            backend: e.target.value as TranslateBackendKind,
                          },
                        })
                      }
                      className="mt-1 w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    >
                      <option value="local_llama_server">Local — Managed llama.cpp (Qwen3 GGUF)</option>
                      <option value="custom_open_ai_compat">
                        Custom Endpoint (Ollama / LM Studio / 9Router / vLLM)
                      </option>
                      <option value="open_ai">Cloud — OpenAI</option>
                      <option value="gemini">Cloud — Google Gemini</option>
                      <option value="deep_l">Cloud — DeepL</option>
                    </select>
                  </div>
                  {cfg.translate.backend === "local_llama_server" && (
                    <div>
                      <label className="text-xs text-zinc-400">Local Server URL</label>
                      <input
                        value={cfg.translate.local_server_url}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            translate: { ...cfg.translate, local_server_url: e.target.value },
                          })
                        }
                        className="mt-1 w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                      />
                    </div>
                  )}
                </div>

                {cfg.translate.backend === "custom_open_ai_compat" && (
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                    <input
                      value={cfg.translate.custom.base_url}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          translate: {
                            ...cfg.translate,
                            custom: { ...cfg.translate.custom, base_url: e.target.value },
                          },
                        })
                      }
                      placeholder="Base URL (e.g. http://127.0.0.1:11434/v1)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      value={cfg.translate.custom.model}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          translate: {
                            ...cfg.translate,
                            custom: { ...cfg.translate.custom, model: e.target.value },
                          },
                        })
                      }
                      placeholder="Model (e.g. qwen3:1.7b)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      type="password"
                      value={cfg.translate.custom.api_key}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          translate: {
                            ...cfg.translate,
                            custom: { ...cfg.translate.custom, api_key: e.target.value },
                          },
                        })
                      }
                      placeholder="API Key (optional)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                  </div>
                )}

                {cfg.translate.backend === "deep_l" && (
                  <div className="flex gap-3 items-center">
                    <input
                      type="password"
                      value={cfg.translate.deepl_api_key}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          translate: { ...cfg.translate, deepl_api_key: e.target.value },
                        })
                      }
                      placeholder="DeepL Auth Key"
                      className="flex-1 bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <label className="text-xs flex items-center gap-1.5">
                      <input
                        type="checkbox"
                        checked={cfg.translate.deepl_free_tier}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            translate: { ...cfg.translate, deepl_free_tier: e.target.checked },
                          })
                        }
                      />
                      Free Tier
                    </label>
                  </div>
                )}
              </div>

              {/* Vision Provider */}
              <div className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-5 space-y-4">
                <h2 className="font-semibold text-sm flex items-center gap-2">
                  <Eye className="w-4 h-4 text-sky-400" /> Screen Vision / OCR Provider
                </h2>
                <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                  <div>
                    <label className="text-xs text-zinc-400">Vision Engine</label>
                    <select
                      value={cfg.vision.backend}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          vision: {
                            ...cfg.vision,
                            backend: e.target.value as VisionBackendKind,
                          },
                        })
                      }
                      className="mt-1 w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    >
                      <option value="native_ocr">Native OS OCR (Windows.Media.Ocr — Fastest)</option>
                      <option value="vision_llm_open_ai_compat">
                        Vision LLM (Local Qwen-VL / Custom OpenAI-Compat)
                      </option>
                      <option value="vision_llm_gemini">Cloud — Gemini Vision</option>
                    </select>
                  </div>
                  <div>
                    <label className="text-xs text-zinc-400">Live Poll Interval (ms)</label>
                    <input
                      type="number"
                      value={cfg.vision.live_interval_ms}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          vision: { ...cfg.vision, live_interval_ms: Number(e.target.value) },
                        })
                      }
                      className="mt-1 w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                  </div>
                  <div>
                    <label className="text-xs text-zinc-400">Windows OCR Language</label>
                    <select
                      value={cfg.vision.ocr_language ?? "auto"}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          vision: {
                            ...cfg.vision,
                            ocr_language: e.target.value === "auto" ? null : e.target.value,
                          },
                        })
                      }
                      className="mt-1 w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    >
                      <option value="auto">User Profile Default</option>
                      {ocrLangs.map((tag) => (
                        <option key={tag} value={tag}>
                          {tag}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                {cfg.vision.backend === "vision_llm_open_ai_compat" && (
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                    <input
                      value={cfg.vision.vlm_custom.base_url}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          vision: {
                            ...cfg.vision,
                            vlm_custom: { ...cfg.vision.vlm_custom, base_url: e.target.value },
                          },
                        })
                      }
                      placeholder="VLM Base URL"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      value={cfg.vision.vlm_custom.model}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          vision: {
                            ...cfg.vision,
                            vlm_custom: { ...cfg.vision.vlm_custom, model: e.target.value },
                          },
                        })
                      }
                      placeholder="VLM Model (qwen2.5vl:3b)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      type="password"
                      value={cfg.vision.vlm_custom.api_key}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          vision: {
                            ...cfg.vision,
                            vlm_custom: { ...cfg.vision.vlm_custom, api_key: e.target.value },
                          },
                        })
                      }
                      placeholder="API Key (optional)"
                      className="bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                    />
                  </div>
                )}
              </div>
            </div>
          )}

          {tab === "models" && (
            <div className="max-w-4xl space-y-5">
              <div className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4 flex items-center justify-between">
                <div className="space-y-1">
                  <div className="text-sm font-semibold flex items-center gap-2">
                    <Cpu className="w-4 h-4 text-indigo-400" /> Local Runtime Status
                  </div>
                  <p className="text-xs text-zinc-400">
                    Managed llama-server:{" "}
                    <strong>{localServer?.running ? "Running" : "Stopped"}</strong>
                    {localServer?.detected_external && (
                      <> · Detected local endpoint: {localServer.detected_external}</>
                    )}
                  </p>
                </div>
                <button
                  onClick={refreshModels}
                  className="px-3 py-1.5 rounded-lg bg-zinc-800 hover:bg-zinc-700 text-xs flex items-center gap-1.5"
                >
                  <RefreshCw className="w-3.5 h-3.5" /> Refresh
                </button>
              </div>

              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                {models.map((m) => {
                  const prog = dlProgress[m.entry.id];
                  const pct =
                    prog && prog.total_bytes
                      ? Math.round((prog.downloaded_bytes / prog.total_bytes) * 100)
                      : null;
                  return (
                    <div
                      key={m.entry.id}
                      className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4 flex flex-col justify-between gap-3"
                    >
                      <div className="space-y-1">
                        <div className="flex items-center justify-between gap-2">
                          <h3 className="font-semibold text-sm">{m.entry.name}</h3>
                          <span className="text-[11px] px-2 py-0.5 rounded bg-zinc-800 text-zinc-300">
                            ~{m.entry.approx_size_mb} MB
                          </span>
                        </div>
                        <p className="text-xs text-zinc-400">{m.entry.description}</p>
                        {m.entry.mobile_friendly && (
                          <span className="inline-block text-[10px] px-1.5 py-0.5 rounded bg-emerald-500/15 text-emerald-300">
                            Android Ready
                          </span>
                        )}
                      </div>

                      {prog && (
                        <div className="space-y-1">
                          <div className="text-[11px] text-indigo-300">
                            {prog.file} ({prog.file_index}/{prog.total_files})
                            {pct !== null ? ` — ${pct}%` : ""}
                          </div>
                          <div className="h-1.5 bg-zinc-800 rounded-full overflow-hidden">
                            <div
                              className="h-full bg-indigo-500 transition-all"
                              style={{ width: `${pct ?? 25}%` }}
                            />
                          </div>
                        </div>
                      )}

                      <div className="flex items-center justify-between pt-1">
                        <span
                          className={`text-xs font-medium ${
                            m.installed ? "text-emerald-400" : "text-zinc-500"
                          }`}
                        >
                          {m.installed ? "Installed locally" : "Not downloaded"}
                        </span>
                        {m.installed ? (
                          <button
                            onClick={() => handleDeleteModel(m.entry.id)}
                            className="px-2.5 py-1 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 text-rose-300 text-xs flex items-center gap-1"
                          >
                            <Trash2 className="w-3.5 h-3.5" /> Remove
                          </button>
                        ) : (
                          <button
                            onClick={() => handleDownloadModel(m.entry.id)}
                            disabled={Boolean(prog)}
                            className="px-3 py-1.5 rounded-lg bg-indigo-600 hover:bg-indigo-500 disabled:opacity-50 text-white text-xs font-medium flex items-center gap-1.5"
                          >
                            <Download className="w-3.5 h-3.5" /> Download
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {tab === "overlay" && (
            <div className="max-w-2xl rounded-xl border border-zinc-800 bg-zinc-900/50 p-5 space-y-4">
              <h2 className="font-semibold text-sm flex items-center gap-2">
                <Settings className="w-4 h-4 text-indigo-400" /> Overlay & Anti-Feedback Settings
              </h2>

              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                <div>
                  <label className="text-xs text-zinc-400">Display Mode</label>
                  <select
                    value={cfg.overlay.mode}
                    onChange={(e) =>
                      updateConfig({
                        ...cfg,
                        overlay: {
                          ...cfg.overlay,
                          mode: e.target.value as AppConfig["overlay"]["mode"],
                        },
                      })
                    }
                    className="mt-1 w-full bg-zinc-950 border border-zinc-700 rounded-lg px-3 py-2 text-sm"
                  >
                    <option value="both">Both (In-Place Boxes + Subtitle Bar)</option>
                    <option value="in_place_boxes">In-Place Bounding Boxes Only</option>
                    <option value="subtitle_bar">Subtitle Bar Only</option>
                  </select>
                </div>

                <div>
                  <label className="text-xs text-zinc-400">
                    Font Size ({cfg.overlay.font_size_px}px)
                  </label>
                  <input
                    type="range"
                    min={12}
                    max={36}
                    value={cfg.overlay.font_size_px}
                    onChange={(e) =>
                      updateConfig({
                        ...cfg,
                        overlay: { ...cfg.overlay, font_size_px: Number(e.target.value) },
                      })
                    }
                    className="mt-2 w-full accent-indigo-500"
                  />
                </div>
              </div>

              <label className="flex items-center gap-2.5 text-sm text-zinc-200 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.overlay.click_through}
                  onChange={(e) =>
                    updateConfig({
                      ...cfg,
                      overlay: { ...cfg.overlay, click_through: e.target.checked },
                    })
                  }
                  className="accent-indigo-500"
                />
                Click-through mode (mouse clicks pass directly to the isolated game/app)
              </label>

              <label className="flex items-center gap-2.5 text-sm text-zinc-200 cursor-pointer">
                <input
                  type="checkbox"
                  checked={cfg.overlay.exclude_from_capture}
                  onChange={(e) =>
                    updateConfig({
                      ...cfg,
                      overlay: { ...cfg.overlay, exclude_from_capture: e.target.checked },
                    })
                  }
                  className="accent-indigo-500"
                />
                Exclude overlay from screen capture (WDA_EXCLUDEFROMCAPTURE — prevents OCR feedback loops)
              </label>
            </div>
          )}
        </div>
      </main>
    </div>
  );
}
