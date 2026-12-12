import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ArrowLeftRight,
  Camera,
  Check,
  Copy,
  Cpu,
  Download,
  Eye,
  EyeOff,
  Gauge,
  Globe,
  HardDrive,
  Layers,
  MessageSquareText,
  Mic,
  MicOff,
  Monitor,
  RefreshCw,
  Search,
  Send,
  Settings,
  Sliders,
  Trash2,
  User,
  Users,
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
  SpeakerRole,
  SttBackendKind,
  TranslateBackendKind,
  VisionBackendKind,
  WindowInfo,
} from "./types";

type Tab = "conversation" | "studio" | "providers" | "models" | "overlay";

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
  const [tab, setTab] = useState<Tab>("conversation");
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
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [windowSearch, setWindowSearch] = useState("");
  const [regionDraft, setRegionDraft] = useState({ x: 100, y: 100, width: 960, height: 540 });

  // Conversation composer state
  const [convSpeaker, setConvSpeaker] = useState<SpeakerRole>("person1");
  const [convDraft, setConvDraft] = useState("");

  // Quick translate test box
  const [manualInput, setManualInput] = useState("");
  const [manualOutput, setManualOutput] = useState<string | null>(null);

  const notify = useCallback((kind: "info" | "warn" | "err", text: string) => {
    setToast({ kind, text });
    setTimeout(() => setToast((cur) => (cur?.text === text ? null : cur)), 4200);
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
      notify("warn", `Could not refresh targets: ${String(e)}`);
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

  const handleCaptureOnce = useCallback(async () => {
    try {
      const res = await invoke<FeedItem | null>("capture_once", { overrideTarget: null });
      if (!res) notify("info", "No readable text detected in the isolated target");
    } catch (e) {
      notify("err", String(e));
    }
  }, [notify]);

  const handleToggleOverlay = useCallback(async () => {
    try {
      const visible = await invoke<boolean>("toggle_overlay", { visible: null });
      setOverlayVisible(visible);
    } catch (e) {
      notify("err", String(e));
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
        setConvSpeaker(c.conversation.active_speaker === "person2" ? "person2" : "person1");
      })
      .catch((e) => notify("err", String(e)));

    refreshTargets();
    refreshModels();

    const unlistenPipe = listen<PipelineEvent>("pipeline-event", (event) => {
      const p = event.payload;
      if (p.type === "feed_item") {
        setFeed((prev) => [p, ...prev].slice(0, 250));
      } else if (p.type === "status_changed") {
        setStatus((prev) =>
          prev
            ? {
                ...prev,
                audio_running: p.audio_running,
                vision_running: p.vision_running,
                conversation_running: p.conversation_running,
              }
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

    const unlistenHotkeys = listen<string>("hotkey-triggered", (e) => {
      if (e.payload === "snip_translate") {
        handleCaptureOnce();
      } else if (e.payload === "toggle_overlay") {
        handleToggleOverlay();
      }
    });

    return () => {
      unlistenPipe.then((f) => f());
      unlistenDl.then((f) => f());
      unlistenHotkeys.then((f) => f());
    };
  }, [handleCaptureOnce, handleToggleOverlay, notify, refreshModels, refreshTargets]);

  const updateConfig = async (next: AppConfig) => {
    setCfg(next);
    try {
      await invoke("save_config", { config: next });
    } catch (e) {
      notify("err", `Save failed: ${String(e)}`);
    }
  };

  const selectWindowTarget = async (win: WindowInfo) => {
    if (!cfg) return;
    await updateConfig({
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
    });
    notify("info", `Isolated to ${win.process_name} — ${win.title}`);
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
    notify("info", `Isolated screen to ${mon.name}`);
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
    notify("info", `Isolated to ${regionDraft.width}×${regionDraft.height} region`);
  };

  const toggleConversation = async () => {
    try {
      if (status?.conversation_running) {
        await invoke("stop_conversation");
      } else {
        await invoke("start_conversation");
      }
    } catch (e) {
      notify("err", String(e));
    }
  };

  const toggleAudio = async () => {
    try {
      if (status?.audio_running && !status?.conversation_running) {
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

  const handleSendConversation = async () => {
    if (!convDraft.trim()) return;
    const text = convDraft;
    setConvDraft("");
    try {
      await invoke("send_conversation_text", { speaker: convSpeaker, text });
    } catch (e) {
      notify("err", String(e));
    }
  };

  const swapConversationLanguages = async () => {
    if (!cfg) return;
    await updateConfig({
      ...cfg,
      conversation: {
        ...cfg.conversation,
        person1_language: cfg.conversation.person2_language,
        person2_language: cfg.conversation.person1_language,
      },
    });
  };

  const handleManualTranslate = async () => {
    if (!manualInput.trim()) return;
    try {
      const res = await invoke<{
        translated_text: string;
        provider: string;
        cached: boolean;
        latency_ms: number;
      }>("translate_manual", { text: manualInput });
      setManualOutput(
        `${res.translated_text}  ·  ${res.latency_ms}ms (${res.provider}${res.cached ? ", cached" : ""})`
      );
    } catch (e) {
      notify("err", String(e));
    }
  };

  const handleDownloadModel = async (modelId: string) => {
    try {
      notify("info", `Downloading ${modelId}…`);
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
    setTimeout(() => setCopiedId(null), 1400);
  };

  const filteredWindows = useMemo(() => {
    const q = windowSearch.trim().toLowerCase();
    if (!q) return windows;
    return windows.filter(
      (w) =>
        w.title.toLowerCase().includes(q) || w.process_name.toLowerCase().includes(q)
    );
  }, [windows, windowSearch]);

  const speechFeed = useMemo(
    () => feed.filter((f): f is Extract<FeedItem, { modality: "speech" }> => f.modality === "speech"),
    [feed]
  );

  const isolationSummary = useMemo(() => {
    if (!cfg) return "Not isolated";
    const v = cfg.isolation.visual_target;
    if (v?.kind === "window") return `Window: ${v.process_name}`;
    if (v?.kind === "monitor") return `Screen: ${v.name}`;
    if (v?.kind === "region") return `Region: ${v.rect.width}×${v.rect.height}`;
    if (cfg.isolation.audio_target.kind === "process_loopback") {
      return `App: ${cfg.isolation.audio_target.process_name}`;
    }
    return "No target selected";
  }, [cfg]);

  if (!cfg) {
    return (
      <div className="flex items-center justify-center h-screen bg-[#0D1117] text-slate-400 text-sm">
        Initializing BabelLens…
      </div>
    );
  }

  return (
    <div className="flex h-screen bg-[#0D1117] text-[#E6EDF3] overflow-hidden">
      {/* Left Rail */}
      <aside className="w-60 shrink-0 border-r border-[#232C3B] bg-[#11161F] flex flex-col">
        <div className="px-5 py-5 border-b border-[#232C3B] flex items-center gap-3">
          <div className="w-9 h-9 rounded-xl bg-gradient-to-br from-blue-500 via-cyan-500 to-amber-400 p-[1px] shadow-lg shadow-blue-500/15">
            <div className="w-full h-full rounded-[11px] bg-[#0D1117] flex items-center justify-center font-bold text-sm tracking-tight text-white">
              BL
            </div>
          </div>
          <div>
            <h1 className="font-semibold text-[15px] tracking-tight text-white">BabelLens</h1>
            <p className="text-[11px] text-slate-400">Local · Cloud · Vision</p>
          </div>
        </div>

        <nav className="flex-1 p-3 space-y-1">
          {[
            { id: "conversation", label: "Conversation", sub: "Person 1 ↔ 2", icon: Users },
            { id: "studio", label: "Screen & Audio", sub: "Isolated capture", icon: Monitor },
            { id: "providers", label: "Engines & APIs", sub: "Local / Custom", icon: Sliders },
            { id: "models", label: "Local Models", sub: "Qwen3-ASR / GGUF", icon: HardDrive },
            { id: "overlay", label: "Overlay & Keys", sub: "Click-through", icon: Layers },
          ].map(({ id, label, sub, icon: Icon }) => {
            const active = tab === id;
            return (
              <button
                key={id}
                onClick={() => setTab(id as Tab)}
                className={`w-full flex items-center gap-3 px-3 py-2.5 rounded-xl text-left transition ${
                  active
                    ? "bg-[#1C2534] text-white border border-[#2D3B52] shadow-sm"
                    : "text-slate-400 hover:text-slate-100 hover:bg-[#161D29] border border-transparent"
                }`}
              >
                <Icon className={`w-4 h-4 shrink-0 ${active ? "text-cyan-400" : "text-slate-500"}`} />
                <div className="min-w-0">
                  <div className="text-[13px] font-medium leading-tight">{label}</div>
                  <div className="text-[10px] text-slate-500 truncate">{sub}</div>
                </div>
              </button>
            );
          })}
        </nav>

        {/* Compact Telemetry Footer */}
        <div className="p-4 border-t border-[#232C3B] space-y-2 text-[11px]">
          <div className="flex items-center justify-between text-slate-400">
            <span>Isolation</span>
            <span className="font-mono-num text-slate-200 truncate max-w-[130px]" title={isolationSummary}>
              {isolationSummary}
            </span>
          </div>
          <div className="flex items-center justify-between text-slate-400">
            <span>2-Way Talk</span>
            <span
              className={`px-2 py-0.5 rounded-full font-mono-num font-medium ${
                status?.conversation_running
                  ? "bg-emerald-500/15 text-emerald-300 border border-emerald-500/30"
                  : "bg-[#1B2230] text-slate-500"
              }`}
            >
              {status?.conversation_running ? "ACTIVE" : "IDLE"}
            </span>
          </div>
          <div className="flex items-center justify-between text-slate-400">
            <span>Live Vision</span>
            <span
              className={`px-2 py-0.5 rounded-full font-mono-num font-medium ${
                status?.vision_running
                  ? "bg-cyan-500/15 text-cyan-300 border border-cyan-500/30"
                  : "bg-[#1B2230] text-slate-500"
              }`}
            >
              {status?.vision_running ? "LIVE" : "IDLE"}
            </span>
          </div>
        </div>
      </aside>

      {/* Main Workspace */}
      <main className="flex-1 flex flex-col min-w-0 overflow-hidden">
        {/* Precision Top Bar */}
        <header className="px-6 py-3 border-b border-[#232C3B] bg-[#11161F]/80 backdrop-blur-md flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <select
              value={cfg.source_language}
              onChange={(e) => updateConfig({ ...cfg, source_language: e.target.value })}
              className="bg-[#151B24] border border-[#232C3B] hover:border-[#344259] rounded-lg px-2.5 py-1.5 text-xs font-medium focus:outline-none focus:border-blue-500"
            >
              {LANGUAGES.map((l) => (
                <option key={l.code} value={l.code}>
                  {l.label}
                </option>
              ))}
            </select>
            <span className="text-slate-500 text-xs">→</span>
            <select
              value={cfg.target_language}
              onChange={(e) => updateConfig({ ...cfg, target_language: e.target.value })}
              className="bg-[#151B24] border border-[#232C3B] hover:border-[#344259] rounded-lg px-2.5 py-1.5 text-xs font-medium focus:outline-none focus:border-blue-500"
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
              onClick={toggleConversation}
              className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium transition cursor-pointer ${
                status?.conversation_running
                  ? "bg-rose-500/20 text-rose-200 border border-rose-500/40"
                  : "bg-blue-600 hover:bg-blue-500 text-white shadow-sm shadow-blue-600/20"
              }`}
            >
              <Users className="w-3.5 h-3.5" />
              {status?.conversation_running ? "Stop 2-Way" : "Start 2-Way"}
            </button>

            <button
              onClick={toggleAudio}
              className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium border transition cursor-pointer ${
                status?.audio_running && !status?.conversation_running
                  ? "bg-rose-500/20 text-rose-200 border-rose-500/40"
                  : "bg-[#151B24] hover:bg-[#1D2636] border-[#232C3B] text-slate-200"
              }`}
            >
              {status?.audio_running && !status?.conversation_running ? (
                <MicOff className="w-3.5 h-3.5" />
              ) : (
                <Mic className="w-3.5 h-3.5 text-blue-400" />
              )}
              {status?.audio_running && !status?.conversation_running ? "Stop Audio" : "Listen"}
            </button>

            <button
              onClick={toggleVision}
              className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium border transition cursor-pointer ${
                status?.vision_running
                  ? "bg-rose-500/20 text-rose-200 border-rose-500/40"
                  : "bg-[#151B24] hover:bg-[#1D2636] border-[#232C3B] text-slate-200"
              }`}
            >
              {status?.vision_running ? (
                <EyeOff className="w-3.5 h-3.5" />
              ) : (
                <Eye className="w-3.5 h-3.5 text-cyan-400" />
              )}
              {status?.vision_running ? "Stop Watch" : "Watch Screen"}
            </button>

            <button
              onClick={handleCaptureOnce}
              className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-[#151B24] hover:bg-[#1D2636] border border-[#232C3B] text-slate-200 cursor-pointer"
              title="Snip isolated target once (Ctrl+Shift+T)"
            >
              <Camera className="w-3.5 h-3.5 text-cyan-400" />
              Snip
            </button>

            <button
              onClick={handleToggleOverlay}
              className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium border transition cursor-pointer ${
                overlayVisible
                  ? "bg-emerald-500/15 border-emerald-500/40 text-emerald-300"
                  : "bg-[#151B24] hover:bg-[#1D2636] border-[#232C3B] text-slate-300"
              }`}
              title="Toggle click-through overlay (Ctrl+Shift+O)"
            >
              <Layers className="w-3.5 h-3.5" />
              Overlay
            </button>
          </div>
        </header>

        {toast && (
          <div
            className={`px-6 py-2 text-xs font-medium border-b ${
              toast.kind === "err"
                ? "bg-rose-950/70 border-rose-800/80 text-rose-200"
                : toast.kind === "warn"
                ? "bg-amber-950/60 border-amber-800/70 text-amber-200"
                : "bg-blue-950/50 border-blue-800/50 text-blue-200"
            }`}
          >
            {toast.text}
          </div>
        )}

        {/* Tab Body */}
        <div className="flex-1 overflow-y-auto p-6">
          {/* ==================== CONVERSATION (PERSON 1 <-> PERSON 2) ==================== */}
          {tab === "conversation" && (
            <div className="max-w-5xl mx-auto flex flex-col h-full gap-4">
              {/* Dual-Speaker Control Header */}
              <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-4 grid grid-cols-1 md:grid-cols-[1fr_auto_1fr] items-center gap-3">
                {/* Person 1 Card */}
                <div className="rounded-xl bg-blue-500/10 border border-blue-500/25 p-3 space-y-2">
                  <div className="flex items-center justify-between">
                    <span className="flex items-center gap-1.5 text-xs font-semibold text-blue-300">
                      <span className="w-2 h-2 rounded-full bg-blue-400" />
                      Person 1 · Microphone
                    </span>
                    <button
                      onClick={() => {
                        setConvSpeaker("person1");
                        updateConfig({
                          ...cfg,
                          conversation: { ...cfg.conversation, active_speaker: "person1" },
                        });
                      }}
                      className={`text-[10px] px-2 py-0.5 rounded-full cursor-pointer ${
                        convSpeaker === "person1"
                          ? "bg-blue-500 text-white font-semibold"
                          : "bg-[#1C2534] text-slate-400 hover:text-white"
                      }`}
                    >
                      {convSpeaker === "person1" ? "Speaking" : "Select"}
                    </button>
                  </div>
                  <div className="flex gap-2">
                    <input
                      value={cfg.conversation.person1_name}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          conversation: { ...cfg.conversation, person1_name: e.target.value },
                        })
                      }
                      className="flex-1 bg-[#0D1117] border border-[#232C3B] rounded-lg px-2.5 py-1.5 text-xs"
                    />
                    <select
                      value={cfg.conversation.person1_language}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          conversation: { ...cfg.conversation, person1_language: e.target.value },
                        })
                      }
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-2 py-1.5 text-xs"
                    >
                      {LANGUAGES.filter((l) => l.code !== "auto").map((l) => (
                        <option key={l.code} value={l.code}>
                          {l.label}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                {/* Swap Button */}
                <div className="flex flex-col items-center gap-1.5">
                  <button
                    onClick={swapConversationLanguages}
                    className="p-2.5 rounded-xl bg-[#1C2534] hover:bg-[#253145] border border-[#2D3B52] text-slate-200 cursor-pointer"
                    title="Swap Person 1 and Person 2 languages"
                  >
                    <ArrowLeftRight className="w-4 h-4" />
                  </button>
                  <label className="flex items-center gap-1.5 text-[10px] text-slate-400 cursor-pointer whitespace-nowrap">
                    <input
                      type="checkbox"
                      checked={cfg.conversation.dual_channel_windows}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          conversation: {
                            ...cfg.conversation,
                            dual_channel_windows: e.target.checked,
                          },
                        })
                      }
                      className="accent-blue-500"
                    />
                    Dual-Channel
                  </label>
                </div>

                {/* Person 2 Card */}
                <div className="rounded-xl bg-amber-500/10 border border-amber-500/25 p-3 space-y-2">
                  <div className="flex items-center justify-between">
                    <span className="flex items-center gap-1.5 text-xs font-semibold text-amber-300">
                      <span className="w-2 h-2 rounded-full bg-amber-400" />
                      Person 2 · Isolated App / Remote
                    </span>
                    <button
                      onClick={() => {
                        setConvSpeaker("person2");
                        updateConfig({
                          ...cfg,
                          conversation: { ...cfg.conversation, active_speaker: "person2" },
                        });
                      }}
                      className={`text-[10px] px-2 py-0.5 rounded-full cursor-pointer ${
                        convSpeaker === "person2"
                          ? "bg-amber-500 text-slate-950 font-semibold"
                          : "bg-[#1C2534] text-slate-400 hover:text-white"
                      }`}
                    >
                      {convSpeaker === "person2" ? "Speaking" : "Select"}
                    </button>
                  </div>
                  <div className="flex gap-2">
                    <input
                      value={cfg.conversation.person2_name}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          conversation: { ...cfg.conversation, person2_name: e.target.value },
                        })
                      }
                      className="flex-1 bg-[#0D1117] border border-[#232C3B] rounded-lg px-2.5 py-1.5 text-xs"
                    />
                    <select
                      value={cfg.conversation.person2_language}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          conversation: { ...cfg.conversation, person2_language: e.target.value },
                        })
                      }
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-2 py-1.5 text-xs"
                    >
                      {LANGUAGES.filter((l) => l.code !== "auto").map((l) => (
                        <option key={l.code} value={l.code}>
                          {l.label}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
              </div>

              {/* Dialogue Stream */}
              <div className="flex-1 min-h-[340px] rounded-2xl border border-[#232C3B] bg-[#151B24] flex flex-col overflow-hidden">
                <div className="px-4 py-2.5 border-b border-[#232C3B] flex items-center justify-between text-xs">
                  <span className="font-medium text-slate-300 flex items-center gap-2">
                    <MessageSquareText className="w-3.5 h-3.5 text-blue-400" />
                    Live Two-Way Dialogue
                  </span>
                  <button
                    onClick={() => {
                      invoke("clear_history");
                      setFeed([]);
                    }}
                    className="text-slate-500 hover:text-slate-200 flex items-center gap-1 cursor-pointer"
                  >
                    <Trash2 className="w-3.5 h-3.5" /> Clear
                  </button>
                </div>

                <div className="flex-1 overflow-y-auto p-5 space-y-3.5">
                  {speechFeed.length === 0 ? (
                    <div className="h-full flex flex-col items-center justify-center text-center text-slate-500 px-8">
                      <Users className="w-10 h-10 mb-3 opacity-30" />
                      <p className="text-sm text-slate-300 font-medium">
                        Ready for two-way translation
                      </p>
                      <p className="text-xs mt-1 max-w-md">
                        Press <strong>Start 2-Way</strong> to capture your microphone as{" "}
                        <span className="text-blue-400">Person 1</span> and your isolated app audio
                        (Zoom, Discord, browser) as{" "}
                        <span className="text-amber-400">Person 2</span> simultaneously — or type a
                        message below to test instantly.
                      </p>
                    </div>
                  ) : (
                    [...speechFeed].reverse().map((turn) => {
                      const isP1 = turn.speaker === "person1";
                      const isP2 = turn.speaker === "person2";
                      return (
                        <div
                          key={turn.id}
                          className={`flex flex-col ${
                            isP1 ? "items-end" : "items-start"
                          }`}
                        >
                          <div
                            className={`max-w-[78%] rounded-2xl px-4 py-3 border space-y-1.5 ${
                              isP1
                                ? "bg-blue-500/12 border-blue-500/30 rounded-br-sm"
                                : isP2
                                ? "bg-amber-500/12 border-amber-500/30 rounded-bl-sm"
                                : "bg-[#1B2230] border-[#2A3548]"
                            }`}
                          >
                            <div className="flex items-center justify-between gap-4 text-[11px]">
                              <span
                                className={`font-semibold flex items-center gap-1.5 ${
                                  isP1
                                    ? "text-blue-300"
                                    : isP2
                                    ? "text-amber-300"
                                    : "text-slate-300"
                                }`}
                              >
                                <User className="w-3 h-3" />
                                {turn.speaker_label}
                              </span>
                              <div className="flex items-center gap-2 text-slate-500 font-mono-num">
                                <span>{turn.latency.total_ms}ms</span>
                                <button
                                  onClick={() =>
                                    copyText(turn.id, turn.translation || turn.transcript)
                                  }
                                  className="hover:text-slate-200 cursor-pointer"
                                >
                                  {copiedId === turn.id ? (
                                    <Check className="w-3 h-3 text-emerald-400" />
                                  ) : (
                                    <Copy className="w-3 h-3" />
                                  )}
                                </button>
                              </div>
                            </div>
                            <p className="text-xs text-slate-400">{turn.transcript}</p>
                            {turn.translation && (
                              <p className="text-[15px] text-white font-medium leading-snug">
                                {turn.translation}
                              </p>
                            )}
                          </div>
                        </div>
                      );
                    })
                  )}
                </div>

                {/* Bottom Two-Way Composer */}
                <div className="p-3 border-t border-[#232C3B] bg-[#11161F] flex items-center gap-2">
                  <div className="flex rounded-lg border border-[#232C3B] bg-[#0D1117] p-0.5 shrink-0">
                    <button
                      onClick={() => setConvSpeaker("person1")}
                      className={`px-2.5 py-1 rounded-md text-xs font-medium cursor-pointer transition ${
                        convSpeaker === "person1"
                          ? "bg-blue-600 text-white"
                          : "text-slate-400 hover:text-slate-200"
                      }`}
                    >
                      Person 1
                    </button>
                    <button
                      onClick={() => setConvSpeaker("person2")}
                      className={`px-2.5 py-1 rounded-md text-xs font-medium cursor-pointer transition ${
                        convSpeaker === "person2"
                          ? "bg-amber-500 text-slate-950 font-semibold"
                          : "text-slate-400 hover:text-slate-200"
                      }`}
                    >
                      Person 2
                    </button>
                  </div>
                  <input
                    value={convDraft}
                    onChange={(e) => setConvDraft(e.target.value)}
                    onKeyDown={(e) => e.key === "Enter" && handleSendConversation()}
                    placeholder={`Type as ${
                      convSpeaker === "person1"
                        ? cfg.conversation.person1_name
                        : cfg.conversation.person2_name
                    } and press Enter to translate…`}
                    className="flex-1 bg-[#0D1117] border border-[#232C3B] focus:border-blue-500 rounded-lg px-3 py-1.5 text-sm focus:outline-none"
                  />
                  <button
                    onClick={handleSendConversation}
                    className="px-3.5 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-medium flex items-center gap-1.5 cursor-pointer"
                  >
                    <Send className="w-3.5 h-3.5" /> Send
                  </button>
                </div>
              </div>
            </div>
          )}

          {/* ==================== LIVE STUDIO (APP / WINDOW / SCREEN ISOLATION) ==================== */}
          {tab === "studio" && (
            <div className="grid grid-cols-1 lg:grid-cols-12 gap-5">
              {/* Target Isolation Picker */}
              <section className="lg:col-span-5 space-y-4">
                <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-4 space-y-4">
                  <div className="flex items-center justify-between">
                    <h2 className="text-sm font-semibold flex items-center gap-2 text-white">
                      <Monitor className="w-4 h-4 text-cyan-400" />
                      Isolate App, Window or Screen
                    </h2>
                    <button
                      onClick={refreshTargets}
                      className="p-1.5 rounded-lg bg-[#1C2534] hover:bg-[#253145] text-slate-300 cursor-pointer"
                      title="Refresh windows and apps"
                    >
                      <RefreshCw className="w-3.5 h-3.5" />
                    </button>
                  </div>

                  {/* Audio Isolation */}
                  <div className="space-y-1.5">
                    <label className="text-[11px] text-slate-400 font-medium">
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
                      className="w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-xs"
                    >
                      <option value="system_loopback">System Audio (All Apps)</option>
                      <option value="microphone">Microphone Only</option>
                      <optgroup label="Isolate Single App (.exe)">
                        {processes.map((p) => (
                          <option key={p.pid} value={`pid:${p.pid}`}>
                            {p.name} (PID {p.pid}) — {p.window_titles[0]?.slice(0, 30)}
                          </option>
                        ))}
                      </optgroup>
                    </select>
                  </div>

                  <label className="flex items-center gap-2 text-xs text-slate-300 cursor-pointer">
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
                      className="accent-cyan-500"
                    />
                    Automatically lock app audio to the selected window
                  </label>

                  {/* Window Search & List */}
                  <div className="space-y-2">
                    <div className="relative">
                      <Search className="w-3.5 h-3.5 text-slate-500 absolute left-3 top-2.5" />
                      <input
                        value={windowSearch}
                        onChange={(e) => setWindowSearch(e.target.value)}
                        placeholder={`Filter ${windows.length} open windows…`}
                        className="w-full bg-[#0D1117] border border-[#232C3B] rounded-lg pl-8 pr-3 py-1.5 text-xs focus:outline-none focus:border-cyan-500"
                      />
                    </div>
                    <div className="max-h-48 overflow-y-auto space-y-1.5 pr-1">
                      {filteredWindows.map((w) => {
                        const selected =
                          cfg.isolation.visual_target?.kind === "window" &&
                          cfg.isolation.visual_target.hwnd === w.hwnd;
                        return (
                          <button
                            key={w.hwnd}
                            onClick={() => selectWindowTarget(w)}
                            className={`w-full text-left px-3 py-2 rounded-xl text-xs border transition cursor-pointer ${
                              selected
                                ? "bg-cyan-500/12 border-cyan-500/50 text-white"
                                : "bg-[#0D1117]/80 border-[#232C3B] hover:border-[#344259] text-slate-300"
                            }`}
                          >
                            <div className="font-medium truncate">{w.title}</div>
                            <div className="text-[10px] text-slate-500 font-mono-num mt-0.5">
                              {w.process_name} · PID {w.pid} · {w.rect.width}×{w.rect.height}
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* Displays */}
                  <div className="space-y-1.5">
                    <label className="text-[11px] text-slate-400 font-medium">
                      Or Isolate Display Monitor
                    </label>
                    <div className="flex flex-wrap gap-1.5">
                      {monitors.map((m) => {
                        const selected =
                          cfg.isolation.visual_target?.kind === "monitor" &&
                          cfg.isolation.visual_target.id === m.id;
                        return (
                          <button
                            key={m.id}
                            onClick={() => selectMonitorTarget(m)}
                            className={`px-2.5 py-1.5 rounded-lg text-[11px] font-mono-num border cursor-pointer ${
                              selected
                                ? "bg-cyan-500/15 border-cyan-500/50 text-cyan-200"
                                : "bg-[#0D1117] border-[#232C3B] text-slate-300 hover:border-[#344259]"
                            }`}
                          >
                            {m.name.replace("\\\\.\\", "")} ({m.rect.width}×{m.rect.height})
                            {m.is_primary ? " ★" : ""}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* Custom Region */}
                  <div className="space-y-1.5 pt-2 border-t border-[#232C3B]">
                    <label className="text-[11px] text-slate-400 font-medium">
                      Or Custom Screen Region (px)
                    </label>
                    <div className="grid grid-cols-4 gap-1.5">
                      {(["x", "y", "width", "height"] as const).map((k) => (
                        <input
                          key={k}
                          type="number"
                          value={regionDraft[k]}
                          onChange={(e) =>
                            setRegionDraft((r) => ({ ...r, [k]: Number(e.target.value) }))
                          }
                          className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-2 py-1 text-xs font-mono-num"
                        />
                      ))}
                    </div>
                    <button
                      onClick={selectRegionTarget}
                      className="w-full py-1.5 rounded-lg bg-[#1C2534] hover:bg-[#253145] text-xs font-medium text-slate-200 cursor-pointer"
                    >
                      Apply Region
                    </button>
                  </div>
                </div>

                {/* Quick Translate Box */}
                <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-4 space-y-2.5">
                  <h3 className="text-xs font-semibold text-slate-300">Quick Translate Test</h3>
                  <div className="flex gap-2">
                    <input
                      value={manualInput}
                      onChange={(e) => setManualInput(e.target.value)}
                      onKeyDown={(e) => e.key === "Enter" && handleManualTranslate()}
                      placeholder="Test active translator…"
                      className="flex-1 bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-1.5 text-xs focus:outline-none focus:border-blue-500"
                    />
                    <button
                      onClick={handleManualTranslate}
                      className="px-3 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white cursor-pointer"
                    >
                      <Send className="w-3.5 h-3.5" />
                    </button>
                  </div>
                  {manualOutput && (
                    <div className="text-xs bg-[#0D1117] border border-[#232C3B] rounded-lg p-2.5 text-emerald-300 font-mono-num">
                      {manualOutput}
                    </div>
                  )}
                </div>
              </section>

              {/* Unified Live Feed with Latency Pills */}
              <section className="lg:col-span-7 rounded-2xl border border-[#232C3B] bg-[#151B24] flex flex-col min-h-[540px]">
                <div className="px-4 py-3 border-b border-[#232C3B] flex items-center justify-between">
                  <h2 className="text-sm font-semibold text-white flex items-center gap-2">
                    <Gauge className="w-4 h-4 text-emerald-400" />
                    Live Transcript & Screen Feed
                  </h2>
                  <button
                    onClick={() => {
                      invoke("clear_history");
                      setFeed([]);
                    }}
                    className="text-xs text-slate-400 hover:text-slate-200 flex items-center gap-1 cursor-pointer"
                  >
                    <Trash2 className="w-3.5 h-3.5" /> Clear
                  </button>
                </div>

                <div className="flex-1 overflow-y-auto p-4 space-y-3">
                  {feed.length === 0 ? (
                    <div className="h-full flex flex-col items-center justify-center text-slate-500 text-sm text-center px-8">
                      <Globe className="w-10 h-10 mb-3 opacity-25" />
                      <p className="text-slate-300 font-medium">Pick a window, app, or screen</p>
                      <p className="text-xs mt-1 max-w-sm">
                        Press <strong>Snip</strong> (<span className="font-mono-num">Ctrl+Shift+T</span>),{" "}
                        <strong>Watch Screen</strong>, or <strong>Listen</strong> to translate live with
                        millisecond telemetry.
                      </p>
                    </div>
                  ) : (
                    feed.map((item) => {
                      if (item.modality === "speech") {
                        return (
                          <div
                            key={item.id}
                            className="p-3.5 rounded-xl bg-[#0D1117] border border-[#232C3B] space-y-1.5"
                          >
                            <div className="flex items-center justify-between text-[11px] text-slate-500">
                              <div className="flex items-center gap-2">
                                <span className="px-2 py-0.5 rounded bg-blue-500/15 text-blue-300 font-medium">
                                  {item.speaker_label} · {item.stt_provider}
                                </span>
                                <span className="font-mono-num text-[10px] text-emerald-400">
                                  {item.latency.total_ms}ms
                                </span>
                              </div>
                              <button
                                onClick={() =>
                                  copyText(item.id, item.translation || item.transcript)
                                }
                                className="hover:text-slate-200 cursor-pointer"
                              >
                                {copiedId === item.id ? (
                                  <Check className="w-3.5 h-3.5 text-emerald-400" />
                                ) : (
                                  <Copy className="w-3.5 h-3.5" />
                                )}
                              </button>
                            </div>
                            <p className="text-xs text-slate-400">{item.transcript}</p>
                            {item.translation && (
                              <p className="text-sm text-white font-medium">{item.translation}</p>
                            )}
                          </div>
                        );
                      }
                      const lat = item.result.latency;
                      return (
                        <div
                          key={item.id}
                          className="p-3.5 rounded-xl bg-[#0D1117] border border-cyan-500/25 space-y-1.5"
                        >
                          <div className="flex items-center justify-between text-[11px] text-slate-500 flex-wrap gap-2">
                            <div className="flex items-center gap-2">
                              <span className="px-2 py-0.5 rounded bg-cyan-500/15 text-cyan-300 font-medium">
                                VISION · {item.result.provider} ({item.result.blocks.length} lines)
                              </span>
                              <span className="font-mono-num text-[10px] text-emerald-400">
                                cap {lat.capture_ms}ms · ocr {lat.inference_ms}ms · tr{" "}
                                {lat.translate_ms}ms
                                {lat.cache_hits > 0 ? ` · ${lat.cache_hits} cached` : ""}
                              </span>
                            </div>
                            <button
                              onClick={() =>
                                copyText(
                                  item.id,
                                  item.result.translated_full_text || item.result.full_text
                                )
                              }
                              className="hover:text-slate-200 cursor-pointer"
                            >
                              {copiedId === item.id ? (
                                <Check className="w-3.5 h-3.5 text-emerald-400" />
                              ) : (
                                <Copy className="w-3.5 h-3.5" />
                              )}
                            </button>
                          </div>
                          <p className="text-xs text-slate-400 whitespace-pre-wrap">
                            {item.result.full_text}
                          </p>
                          {item.result.translated_full_text && (
                            <p className="text-sm text-white font-medium whitespace-pre-wrap">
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

          {/* ==================== PROVIDERS & CUSTOM ENDPOINTS ==================== */}
          {tab === "providers" && (
            <div className="max-w-4xl mx-auto space-y-5">
              {/* STT */}
              <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-5 space-y-4">
                <h2 className="font-semibold text-sm flex items-center gap-2 text-white">
                  <Mic className="w-4 h-4 text-blue-400" /> Speech-to-Text Engine
                </h2>
                <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                  <div>
                    <label className="text-xs text-slate-400">Backend</label>
                    <select
                      value={cfg.stt.backend}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, backend: e.target.value as SttBackendKind },
                        })
                      }
                      className="mt-1 w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
                      <label className="text-xs text-slate-400">Local Model</label>
                      <select
                        value={cfg.stt.local_model_id}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            stt: { ...cfg.stt, local_model_id: e.target.value },
                          })
                        }
                        className="mt-1 w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                      >
                        <option value="qwen3-asr-0.6b">qwen3-asr-0.6b (Fast / Android)</option>
                        <option value="qwen3-asr-1.7b">qwen3-asr-1.7b (Max Accuracy)</option>
                      </select>
                    </div>
                  )}
                </div>

                {cfg.stt.backend === "custom_open_ai_compat" && (
                  <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                    <input
                      value={cfg.stt.custom.base_url}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, custom: { ...cfg.stt.custom, base_url: e.target.value } },
                        })
                      }
                      placeholder="Base URL (http://127.0.0.1:8081/v1)"
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      value={cfg.stt.custom.model}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, custom: { ...cfg.stt.custom, model: e.target.value } },
                        })
                      }
                      placeholder="Model ID"
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      type="password"
                      value={cfg.stt.custom.api_key}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, custom: { ...cfg.stt.custom, api_key: e.target.value } },
                        })
                      }
                      placeholder="API Key (optional)"
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
                          stt: { ...cfg.stt, openai: { ...cfg.stt.openai, api_key: e.target.value } },
                        })
                      }
                      placeholder="OpenAI API Key"
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      value={cfg.stt.openai.model}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, openai: { ...cfg.stt.openai, model: e.target.value } },
                        })
                      }
                      placeholder="gpt-4o-mini-transcribe"
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                    />
                    <input
                      value={cfg.stt.gemini_model}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          stt: { ...cfg.stt, gemini_model: e.target.value },
                        })
                      }
                      placeholder="gemini-2.5-flash"
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                    />
                  </div>
                )}
              </div>

              {/* Translation */}
              <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-5 space-y-4">
                <div className="flex items-center justify-between">
                  <h2 className="font-semibold text-sm flex items-center gap-2 text-white">
                    <Globe className="w-4 h-4 text-emerald-400" /> Translation Engine
                  </h2>
                  <label className="flex items-center gap-2 text-xs text-slate-300 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={cfg.translate.enabled}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          translate: { ...cfg.translate, enabled: e.target.checked },
                        })
                      }
                      className="accent-blue-500"
                    />
                    Enabled
                  </label>
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                  <div>
                    <label className="text-xs text-slate-400">Backend</label>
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
                      className="mt-1 w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
                      <label className="text-xs text-slate-400">Local Server URL</label>
                      <input
                        value={cfg.translate.local_server_url}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            translate: { ...cfg.translate, local_server_url: e.target.value },
                          })
                        }
                        className="mt-1 w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
                      placeholder="http://127.0.0.1:11434/v1"
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
                      placeholder="qwen3:1.7b"
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
                      className="bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
                      className="flex-1 bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                    />
                    <label className="text-xs flex items-center gap-1.5 cursor-pointer">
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

              {/* Vision */}
              <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-5 space-y-4">
                <h2 className="font-semibold text-sm flex items-center gap-2 text-white">
                  <Eye className="w-4 h-4 text-cyan-400" /> Screen Vision / OCR Engine
                </h2>
                <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                  <div>
                    <label className="text-xs text-slate-400">Engine</label>
                    <select
                      value={cfg.vision.backend}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          vision: { ...cfg.vision, backend: e.target.value as VisionBackendKind },
                        })
                      }
                      className="mt-1 w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                    >
                      <option value="native_ocr">Native Windows OCR (~30ms, batched)</option>
                      <option value="vision_llm_open_ai_compat">
                        Vision LLM (Local Qwen-VL / Custom)
                      </option>
                      <option value="vision_llm_gemini">Cloud — Gemini Vision</option>
                    </select>
                  </div>
                  <div>
                    <label className="text-xs text-slate-400">Poll Interval (ms)</label>
                    <input
                      type="number"
                      value={cfg.vision.live_interval_ms}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          vision: { ...cfg.vision, live_interval_ms: Number(e.target.value) },
                        })
                      }
                      className="mt-1 w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm font-mono-num"
                    />
                  </div>
                  <div>
                    <label className="text-xs text-slate-400">Windows OCR Language</label>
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
                      className="mt-1 w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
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
              </div>
            </div>
          )}

          {/* ==================== LOCAL MODELS ==================== */}
          {tab === "models" && (
            <div className="max-w-4xl mx-auto space-y-5">
              <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-4 flex items-center justify-between">
                <div className="space-y-1">
                  <div className="text-sm font-semibold flex items-center gap-2 text-white">
                    <Cpu className="w-4 h-4 text-cyan-400" /> Local Runtime Status
                  </div>
                  <p className="text-xs text-slate-400">
                    Managed llama-server:{" "}
                    <strong className="text-slate-200">
                      {localServer?.running ? "Running" : "Stopped"}
                    </strong>
                    {localServer?.detected_external && (
                      <> · Auto-detected: {localServer.detected_external}</>
                    )}
                  </p>
                </div>
                <button
                  onClick={refreshModels}
                  className="px-3 py-1.5 rounded-lg bg-[#1C2534] hover:bg-[#253145] text-xs flex items-center gap-1.5 cursor-pointer"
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
                      className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-4 flex flex-col justify-between gap-3"
                    >
                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <h3 className="font-semibold text-sm text-white">{m.entry.name}</h3>
                          <span className="text-[11px] font-mono-num px-2 py-0.5 rounded bg-[#0D1117] border border-[#232C3B] text-slate-300">
                            ~{m.entry.approx_size_mb} MB
                          </span>
                        </div>
                        <p className="text-xs text-slate-400">{m.entry.description}</p>
                        {m.entry.mobile_friendly && (
                          <span className="inline-block text-[10px] px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-300">
                            Android Ready
                          </span>
                        )}
                      </div>

                      {prog && (
                        <div className="space-y-1">
                          <div className="text-[11px] text-cyan-300 font-mono-num">
                            {prog.file} ({prog.file_index}/{prog.total_files})
                            {pct !== null ? ` — ${pct}%` : ""}
                          </div>
                          <div className="h-1.5 bg-[#0D1117] rounded-full overflow-hidden">
                            <div
                              className="h-full bg-cyan-500 transition-all"
                              style={{ width: `${pct ?? 25}%` }}
                            />
                          </div>
                        </div>
                      )}

                      <div className="flex items-center justify-between pt-1">
                        <span
                          className={`text-xs font-medium ${
                            m.installed ? "text-emerald-400" : "text-slate-500"
                          }`}
                        >
                          {m.installed ? "Installed locally" : "Not downloaded"}
                        </span>
                        {m.installed ? (
                          <button
                            onClick={() => handleDeleteModel(m.entry.id)}
                            className="px-2.5 py-1 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 text-rose-300 text-xs flex items-center gap-1 cursor-pointer"
                          >
                            <Trash2 className="w-3.5 h-3.5" /> Remove
                          </button>
                        ) : (
                          <button
                            onClick={() => handleDownloadModel(m.entry.id)}
                            disabled={Boolean(prog)}
                            className="px-3 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-50 text-white text-xs font-medium flex items-center gap-1.5 cursor-pointer"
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

          {/* ==================== OVERLAY & HOTKEYS ==================== */}
          {tab === "overlay" && (
            <div className="max-w-2xl mx-auto space-y-5">
              <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-5 space-y-4">
                <h2 className="font-semibold text-sm flex items-center gap-2 text-white">
                  <Settings className="w-4 h-4 text-cyan-400" /> Overlay & Anti-Feedback
                </h2>

                <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                  <div>
                    <label className="text-xs text-slate-400">Display Mode</label>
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
                      className="mt-1 w-full bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2 text-sm"
                    >
                      <option value="both">In-Place Boxes + Subtitle Bar</option>
                      <option value="in_place_boxes">In-Place Bounding Boxes Only</option>
                      <option value="subtitle_bar">Subtitle Bar Only</option>
                    </select>
                  </div>

                  <div>
                    <label className="text-xs text-slate-400 font-mono-num">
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
                      className="mt-2 w-full accent-cyan-500"
                    />
                  </div>
                </div>

                <label className="flex items-center gap-2.5 text-xs text-slate-200 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={cfg.overlay.click_through}
                    onChange={(e) =>
                      updateConfig({
                        ...cfg,
                        overlay: { ...cfg.overlay, click_through: e.target.checked },
                      })
                    }
                    className="accent-cyan-500"
                  />
                  Click-through overlay (mouse clicks pass directly to the underlying game/app)
                </label>

                <label className="flex items-center gap-2.5 text-xs text-slate-200 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={cfg.overlay.exclude_from_capture}
                    onChange={(e) =>
                      updateConfig({
                        ...cfg,
                        overlay: { ...cfg.overlay, exclude_from_capture: e.target.checked },
                      })
                    }
                    className="accent-cyan-500"
                  />
                  Exclude overlay from screen capture (WDA_EXCLUDEFROMCAPTURE — prevents OCR loops)
                </label>
              </div>

              <div className="rounded-2xl border border-[#232C3B] bg-[#151B24] p-5 space-y-3">
                <h3 className="font-semibold text-sm text-white">Active Global Hotkeys</h3>
                <div className="grid grid-cols-2 gap-3 text-xs">
                  <div className="flex items-center justify-between bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2">
                    <span className="text-slate-400">Snip Isolated Target</span>
                    <kbd className="font-mono-num text-cyan-300">{cfg.hotkeys.snip_translate}</kbd>
                  </div>
                  <div className="flex items-center justify-between bg-[#0D1117] border border-[#232C3B] rounded-lg px-3 py-2">
                    <span className="text-slate-400">Toggle Overlay</span>
                    <kbd className="font-mono-num text-cyan-300">{cfg.hotkeys.toggle_overlay}</kbd>
                  </div>
                </div>
              </div>
            </div>
          )}
        </div>
      </main>
    </div>
  );
}
