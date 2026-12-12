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
  Globe,
  HardDrive,
  Layers,
  Mic,
  MicOff,
  Monitor,
  Play,
  RefreshCw,
  Search,
  Send,
  Sliders,
  Square,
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

type MainView = "conversation" | "capture" | "settings";
type SettingsPane = "speech" | "translate" | "vision" | "models" | "overlay";

const LANGUAGES = [
  { code: "auto", label: "Auto Detect" },
  { code: "en", label: "English" },
  { code: "zh", label: "Chinese (中文)" },
  { code: "ja", label: "Japanese (日本語)" },
  { code: "ko", label: "Korean (한국어)" },
  { code: "es", label: "Spanish" },
  { code: "fr", label: "French" },
  { code: "de", label: "German" },
  { code: "ru", label: "Russian" },
  { code: "ar", label: "Arabic" },
  { code: "pt", label: "Portuguese" },
  { code: "vi", label: "Vietnamese" },
  { code: "th", label: "Thai" },
];

const IS_TAURI = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const PREVIEW_CONFIG: AppConfig = {
  source_language: "auto",
  target_language: "en",
  stt: {
    backend: "local_qwen3_asr",
    local_model_id: "qwen3-asr-0.6b",
    use_vad: true,
    vad_threshold: 0.45,
    max_chunk_secs: 8,
    openai: { base_url: "https://api.openai.com/v1", api_key: "", model: "gpt-4o-mini-transcribe", extra_headers: {}, timeout_secs: 30 },
    groq: { base_url: "https://api.groq.com/openai/v1", api_key: "", model: "whisper-large-v3-turbo", extra_headers: {}, timeout_secs: 30 },
    gemini_api_key: "",
    gemini_model: "gemini-2.5-flash",
    custom: { base_url: "http://127.0.0.1:8081/v1", api_key: "", model: "qwen3-asr-0.6b", extra_headers: {}, timeout_secs: 30 },
  },
  translate: {
    enabled: true,
    backend: "local_llama_server",
    local_model_id: "qwen3-1.7b-q4_k_m",
    local_server_url: "http://127.0.0.1:18421/v1",
    system_prompt: "Translate naturally and concisely.",
    openai: { base_url: "https://api.openai.com/v1", api_key: "", model: "gpt-4o-mini", extra_headers: {}, timeout_secs: 30 },
    gemini_api_key: "",
    gemini_model: "gemini-2.5-flash",
    deepl_api_key: "",
    deepl_free_tier: true,
    custom: { base_url: "http://127.0.0.1:11434/v1", api_key: "", model: "qwen3:1.7b", extra_headers: {}, timeout_secs: 30 },
  },
  vision: {
    backend: "native_ocr",
    live_interval_ms: 1000,
    change_threshold: 0.02,
    ocr_language: null,
    vlm_custom: { base_url: "http://127.0.0.1:11434/v1", api_key: "", model: "qwen2.5vl:3b", extra_headers: {}, timeout_secs: 30 },
    gemini_api_key: "",
    gemini_model: "gemini-2.5-flash",
  },
  isolation: {
    audio_target: { kind: "system_loopback" },
    visual_target: null,
    sync_audio_and_vision_target: true,
  },
  conversation: {
    person1_name: "Person 1 (You)",
    person1_language: "en",
    person2_name: "Person 2",
    person2_language: "ja",
    dual_channel_windows: true,
    active_speaker: "person1",
  },
  overlay: {
    enabled: true,
    mode: "both",
    click_through: true,
    exclude_from_capture: true,
    font_size_px: 18,
    opacity: 0.88,
  },
  hotkeys: {
    snip_translate: "Ctrl+Shift+T",
    toggle_live_vision: "Ctrl+Shift+V",
    toggle_audio: "Ctrl+Shift+A",
    toggle_overlay: "Ctrl+Shift+O",
  },
  models_dir: null,
};

export default function App() {
  const [view, setView] = useState<MainView>("conversation");
  const [settingsPane, setSettingsPane] = useState<SettingsPane>("speech");
  const [cfg, setCfg] = useState<AppConfig | null>(IS_TAURI ? null : PREVIEW_CONFIG);
  const [status, setStatus] = useState<RuntimeStatus>({
    audio_running: false,
    vision_running: false,
    conversation_running: false,
    platform: "windows",
    local_sherpa_compiled: false,
  });
  const [windows, setWindows] = useState<WindowInfo[]>([]);
  const [processes, setProcesses] = useState<ProcessInfo[]>([]);
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [ocrLangs, setOcrLangs] = useState<string[]>([]);
  const [feed, setFeed] = useState<FeedItem[]>([]);
  const [models, setModels] = useState<ModelStatus[]>([]);
  const [dlProgress, setDlProgress] = useState<Record<string, DownloadProgress>>({});
  const [localServer, setLocalServer] = useState<LocalServerStatus | null>(null);
  const [llamaBinPath, setLlamaBinPath] = useState("llama-server.exe");
  const [overlayVisible, setOverlayVisible] = useState(false);
  const [toast, setToast] = useState<{ kind: "info" | "warn" | "err"; text: string } | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [windowSearch, setWindowSearch] = useState("");
  const [regionDraft, setRegionDraft] = useState({ x: 100, y: 100, width: 960, height: 540 });
  const [audioLevels, setAudioLevels] = useState<{ p1: number; p2: number; main: number }>({
    p1: 0,
    p2: 0,
    main: 0,
  });

  // Conversation composer
  const [convSpeaker, setConvSpeaker] = useState<SpeakerRole>("person1");
  const [convDraft, setConvDraft] = useState("");

  // Quick translator test
  const [testResult, setTestResult] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);

  const notify = useCallback((kind: "info" | "warn" | "err", text: string) => {
    setToast({ kind, text });
    setTimeout(() => setToast((cur) => (cur?.text === text ? null : cur)), 4200);
  }, []);

  const refreshTargets = useCallback(async () => {
    if (!IS_TAURI) return;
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
      notify("warn", `Target refresh: ${String(e)}`);
    }
  }, [notify]);

  const refreshModels = useCallback(async () => {
    if (!IS_TAURI) return;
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
    if (!IS_TAURI) return;
    try {
      const res = await invoke<FeedItem | null>("capture_once", { overrideTarget: null });
      if (!res) notify("info", "No readable text found in target");
    } catch (e) {
      notify("err", String(e));
    }
  }, [notify]);

  const handleToggleOverlay = useCallback(async () => {
    if (!IS_TAURI) return;
    try {
      const visible = await invoke<boolean>("toggle_overlay", { visible: null });
      setOverlayVisible(visible);
    } catch (e) {
      notify("err", String(e));
    }
  }, [notify]);

  useEffect(() => {
    if (!IS_TAURI) return;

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
        setFeed((prev) => [p.item, ...prev].slice(0, 250));
      } else if (p.type === "audio_level") {
        const pct = Math.min(100, Math.round(p.rms * 420));
        setAudioLevels((prev) => ({
          p1: p.speaker === "person1" ? pct : prev.p1,
          p2: p.speaker === "person2" ? pct : prev.p2,
          main: p.speaker === "unknown" ? pct : prev.main,
        }));
      } else if (p.type === "status_changed") {
        setStatus((prev) => ({
          ...prev,
          audio_running: p.audio_running,
          vision_running: p.vision_running,
          conversation_running: p.conversation_running,
        }));
        if (!p.audio_running) {
          setAudioLevels({ p1: 0, p2: 0, main: 0 });
        }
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
      if (e.payload === "snip_translate") handleCaptureOnce();
      else if (e.payload === "toggle_overlay") handleToggleOverlay();
    });

    return () => {
      unlistenPipe.then((f) => f());
      unlistenDl.then((f) => f());
      unlistenHotkeys.then((f) => f());
    };
  }, [handleCaptureOnce, handleToggleOverlay, notify, refreshModels, refreshTargets]);

  const updateConfig = async (next: AppConfig) => {
    setCfg(next);
    if (!IS_TAURI) return;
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
    notify("info", `Isolated to ${win.process_name}`);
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
    notify("info", `Isolated to ${mon.name.replace("\\\\.\\", "")}`);
  };

  const applyRegionPreset = async (preset: "subtitles" | "center" | "custom") => {
    if (!cfg) return;
    const primary = monitors.find((m) => m.is_primary) ?? monitors[0];
    const mw = primary?.rect.width ?? 1920;
    const mh = primary?.rect.height ?? 1080;
    const mx = primary?.rect.x ?? 0;
    const my = primary?.rect.y ?? 0;

    const rect =
      preset === "subtitles"
        ? {
            x: mx + Math.round(mw * 0.12),
            y: my + Math.round(mh * 0.74),
            width: Math.round(mw * 0.76),
            height: Math.round(mh * 0.22),
          }
        : preset === "center"
        ? {
            x: mx + Math.round(mw * 0.2),
            y: my + Math.round(mh * 0.2),
            width: Math.round(mw * 0.6),
            height: Math.round(mh * 0.6),
          }
        : regionDraft;

    setRegionDraft(rect);
    await updateConfig({
      ...cfg,
      isolation: { ...cfg.isolation, visual_target: { kind: "region", rect } },
    });
    notify("info", `Region locked (${rect.width}×${rect.height})`);
  };

  const toggleConversation = async () => {
    if (!IS_TAURI) return;
    try {
      if (status.conversation_running) await invoke("stop_conversation");
      else await invoke("start_conversation");
    } catch (e) {
      notify("err", String(e));
    }
  };

  const toggleAudio = async () => {
    if (!IS_TAURI) return;
    try {
      if (status.audio_running && !status.conversation_running) await invoke("stop_audio");
      else await invoke("start_audio");
    } catch (e) {
      notify("err", String(e));
    }
  };

  const toggleVision = async () => {
    if (!IS_TAURI) return;
    try {
      if (status.vision_running) await invoke("stop_live_vision");
      else await invoke("start_live_vision");
    } catch (e) {
      notify("err", String(e));
    }
  };

  const handleSendConversation = async () => {
    if (!convDraft.trim() || !IS_TAURI) return;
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

  const handleTestTranslator = async () => {
    if (!IS_TAURI) return;
    setTesting(true);
    setTestResult(null);
    try {
      const res = await invoke<{
        translated_text: string;
        provider: string;
        cached: boolean;
        latency_ms: number;
      }>("translate_manual", { text: "Hello, how are you today?" });
      setTestResult(
        `OK (${res.latency_ms}ms · ${res.provider}): "${res.translated_text}"`
      );
    } catch (e) {
      setTestResult(`Error: ${String(e)}`);
    } finally {
      setTesting(false);
    }
  };

  const handleStartLocalServer = async () => {
    if (!cfg || !IS_TAURI) return;
    try {
      notify("info", `Starting local llama-server (${cfg.translate.local_model_id})…`);
      const srv = await invoke<LocalServerStatus>("start_local_server", {
        llamaServerBin: llamaBinPath,
        modelId: cfg.translate.local_model_id,
      });
      setLocalServer(srv);
      notify("info", `Local llama-server online at ${srv.base_url}`);
    } catch (e) {
      notify("err", String(e));
    }
  };

  const handleStopLocalServer = async () => {
    if (!IS_TAURI) return;
    const srv = await invoke<LocalServerStatus>("stop_local_server");
    setLocalServer(srv);
    notify("info", "Local llama-server stopped");
  };

  const handleDownloadModel = async (modelId: string) => {
    if (!IS_TAURI) return;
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
    if (!IS_TAURI) return;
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
      (w) => w.title.toLowerCase().includes(q) || w.process_name.toLowerCase().includes(q)
    );
  }, [windows, windowSearch]);

  const speechFeed = useMemo(
    () =>
      feed.filter((f): f is Extract<FeedItem, { modality: "speech" }> => f.modality === "speech"),
    [feed]
  );

  const isolationBadge = useMemo(() => {
    if (!cfg) return "Primary Display";
    const v = cfg.isolation.visual_target;
    if (v?.kind === "window") return v.process_name;
    if (v?.kind === "monitor") return v.name.replace("\\\\.\\", "");
    if (v?.kind === "region") return `${v.rect.width}×${v.rect.height} region`;
    return "Primary Display";
  }, [cfg]);

  if (!cfg) {
    return (
      <div className="flex items-center justify-center min-h-[100dvh] bg-[#0B0E14] text-slate-400 text-sm">
        Starting BabelLens…
      </div>
    );
  }

  return (
    <div className="flex flex-col h-screen bg-[#0B0E14] text-[#F0F4F8] overflow-hidden">
      {/* Clean Single-Line Top Bar (64px) */}
      <header className="h-16 shrink-0 px-5 border-b border-[#1E2532] bg-[#0F131B] flex items-center justify-between gap-4">
        {/* Brand + 3-Item Segmented Nav */}
        <div className="flex items-center gap-6">
          <div className="flex items-center gap-2.5">
            <div className="w-8 h-8 rounded-lg bg-blue-600 flex items-center justify-center font-bold text-xs tracking-tight text-white">
              BL
            </div>
            <span className="font-semibold text-[15px] tracking-tight text-white">BabelLens</span>
          </div>

          <nav className="flex items-center bg-[#0B0E14] p-1 rounded-xl border border-[#1E2532]">
            {(
              [
                { id: "conversation", label: "Conversation", icon: Users },
                { id: "capture", label: "Screen & Audio", icon: Monitor },
                { id: "settings", label: "Engines & Models", icon: Sliders },
              ] as const
            ).map(({ id, label, icon: Icon }) => {
              const active = view === id;
              return (
                <button
                  key={id}
                  onClick={() => setView(id)}
                  className={`flex items-center gap-2 px-3.5 py-1.5 rounded-lg text-xs font-medium whitespace-nowrap transition cursor-pointer active:scale-[0.98] ${
                    active
                      ? "bg-[#1A2230] text-white shadow-sm"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  <Icon className={`w-3.5 h-3.5 ${active ? "text-blue-400" : "text-slate-500"}`} />
                  {label}
                </button>
              );
            })}
          </nav>
        </div>

        {/* Primary Quick Controls (Zero wrapping, clear contrast) */}
        <div className="flex items-center gap-2">
          <button
            onClick={toggleConversation}
            className={`flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg text-xs font-medium whitespace-nowrap transition cursor-pointer active:scale-[0.98] ${
              status.conversation_running
                ? "bg-rose-600 hover:bg-rose-500 text-white"
                : "bg-blue-600 hover:bg-blue-500 text-white"
            }`}
          >
            <Users className="w-3.5 h-3.5" />
            {status.conversation_running ? "Stop 2-Way" : "Start 2-Way"}
          </button>

          <button
            onClick={toggleVision}
            className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium whitespace-nowrap border transition cursor-pointer active:scale-[0.98] ${
              status.vision_running
                ? "bg-rose-600/20 border-rose-500/50 text-rose-200"
                : "bg-[#151B26] hover:bg-[#1C2433] border-[#252F40] text-slate-200"
            }`}
          >
            {status.vision_running ? <EyeOff className="w-3.5 h-3.5" /> : <Eye className="w-3.5 h-3.5" />}
            {status.vision_running ? "Stop Watch" : "Watch"}
          </button>

          <button
            onClick={handleCaptureOnce}
            className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium whitespace-nowrap bg-[#151B26] hover:bg-[#1C2433] border border-[#252F40] text-slate-200 transition cursor-pointer active:scale-[0.98]"
            title="Snip isolated target (Ctrl+Shift+T)"
          >
            <Camera className="w-3.5 h-3.5" />
            Snip
          </button>

          <button
            onClick={handleToggleOverlay}
            className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium whitespace-nowrap border transition cursor-pointer active:scale-[0.98] ${
              overlayVisible
                ? "bg-blue-600/20 border-blue-500/50 text-blue-200"
                : "bg-[#151B26] hover:bg-[#1C2433] border-[#252F40] text-slate-300"
            }`}
            title="Toggle click-through overlay (Ctrl+Shift+O)"
          >
            <Layers className="w-3.5 h-3.5" />
            Overlay
          </button>
        </div>
      </header>

      {/* Transient Status Banner */}
      {toast && (
        <div
          className={`px-6 py-2 text-xs font-medium border-b ${
            toast.kind === "err"
              ? "bg-rose-950/80 border-rose-800/80 text-rose-100"
              : toast.kind === "warn"
              ? "bg-amber-950/70 border-amber-800/70 text-amber-100"
              : "bg-blue-950/60 border-blue-800/50 text-blue-100"
          }`}
        >
          {toast.text}
        </div>
      )}

      {/* Main Canvas */}
      <main className="flex-1 overflow-y-auto">
        {/* ===================== VIEW 1: CONVERSATION (PERSON 1 <-> PERSON 2) ===================== */}
        {view === "conversation" && (
          <div className="max-w-4xl mx-auto h-full flex flex-col p-6 gap-5">
            {/* Dual-Speaker Bar */}
            <div className="grid grid-cols-1 md:grid-cols-[1fr_auto_1fr] items-center gap-3">
              {/* Person 1 */}
              <div className="rounded-xl bg-[#12161F] border border-[#1E2532] p-3.5 space-y-2.5">
                <div className="flex items-center justify-between">
                  <span className="flex items-center gap-2 text-xs font-semibold text-blue-400">
                    <span className="w-2 h-2 rounded-full bg-blue-500" />
                    Person 1 · Mic
                  </span>
                  <div className="w-20 h-1.5 bg-[#0B0E14] rounded-full overflow-hidden">
                    <div
                      className="h-full bg-blue-500 transition-all duration-75"
                      style={{ width: `${audioLevels.p1}%` }}
                    />
                  </div>
                </div>
                <div className="flex gap-2">
                  <input
                    aria-label="Person 1 name"
                    value={cfg.conversation.person1_name}
                    onChange={(e) =>
                      updateConfig({
                        ...cfg,
                        conversation: { ...cfg.conversation, person1_name: e.target.value },
                      })
                    }
                    className="flex-1 min-w-0 bg-[#0B0E14] border border-[#232B3A] focus:border-blue-500 rounded-lg px-2.5 py-1.5 text-xs focus:outline-none"
                  />
                  <select
                    aria-label="Person 1 language"
                    value={cfg.conversation.person1_language}
                    onChange={(e) =>
                      updateConfig({
                        ...cfg,
                        conversation: { ...cfg.conversation, person1_language: e.target.value },
                      })
                    }
                    className="bg-[#0B0E14] border border-[#232B3A] rounded-lg px-2.5 py-1.5 text-xs"
                  >
                    {LANGUAGES.filter((l) => l.code !== "auto").map((l) => (
                      <option key={l.code} value={l.code}>
                        {l.label}
                      </option>
                    ))}
                  </select>
                </div>
              </div>

              {/* Center Swap + Dual Channel */}
              <div className="flex md:flex-col items-center justify-center gap-2">
                <button
                  onClick={swapConversationLanguages}
                  className="p-2.5 rounded-xl bg-[#12161F] hover:bg-[#1A2230] border border-[#1E2532] text-slate-300 cursor-pointer active:scale-[0.97]"
                  title="Swap languages"
                >
                  <ArrowLeftRight className="w-4 h-4" />
                </button>
                <label className="flex items-center gap-1.5 text-[11px] text-slate-400 cursor-pointer whitespace-nowrap">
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

              {/* Person 2 */}
              <div className="rounded-xl bg-[#12161F] border border-[#1E2532] p-3.5 space-y-2.5">
                <div className="flex items-center justify-between">
                  <span className="flex items-center gap-2 text-xs font-semibold text-amber-400">
                    <span className="w-2 h-2 rounded-full bg-amber-400" />
                    Person 2 · App Audio
                  </span>
                  <div className="w-20 h-1.5 bg-[#0B0E14] rounded-full overflow-hidden">
                    <div
                      className="h-full bg-amber-400 transition-all duration-75"
                      style={{ width: `${audioLevels.p2}%` }}
                    />
                  </div>
                </div>
                <div className="flex gap-2">
                  <input
                    aria-label="Person 2 name"
                    value={cfg.conversation.person2_name}
                    onChange={(e) =>
                      updateConfig({
                        ...cfg,
                        conversation: { ...cfg.conversation, person2_name: e.target.value },
                      })
                    }
                    className="flex-1 min-w-0 bg-[#0B0E14] border border-[#232B3A] focus:border-amber-400 rounded-lg px-2.5 py-1.5 text-xs focus:outline-none"
                  />
                  <select
                    aria-label="Person 2 language"
                    value={cfg.conversation.person2_language}
                    onChange={(e) =>
                      updateConfig({
                        ...cfg,
                        conversation: { ...cfg.conversation, person2_language: e.target.value },
                      })
                    }
                    className="bg-[#0B0E14] border border-[#232B3A] rounded-lg px-2.5 py-1.5 text-xs"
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

            {/* Clean Dialogue Stream */}
            <div className="flex-1 min-h-[340px] rounded-xl border border-[#1E2532] bg-[#12161F] flex flex-col overflow-hidden">
              <div className="px-4 py-2.5 border-b border-[#1E2532] flex items-center justify-between text-xs text-slate-400">
                <span>
                  Isolated target:{" "}
                  <strong className="text-slate-200 font-mono-num">{isolationBadge}</strong>
                </span>
                {speechFeed.length > 0 && (
                  <button
                    onClick={() => {
                      if (IS_TAURI) invoke("clear_history");
                      setFeed([]);
                    }}
                    className="hover:text-slate-200 flex items-center gap-1 cursor-pointer"
                  >
                    <Trash2 className="w-3.5 h-3.5" /> Clear
                  </button>
                )}
              </div>

              <div className="flex-1 overflow-y-auto p-5 space-y-3.5">
                {speechFeed.length === 0 ? (
                  <div className="h-full flex flex-col items-center justify-center text-center px-6">
                    <div className="w-11 h-11 rounded-2xl bg-[#1A2230] border border-[#252F40] flex items-center justify-center mb-3.5">
                      <Users className="w-5 h-5 text-blue-400" />
                    </div>
                    <p className="text-sm font-medium text-white">
                      Two-way live interpreter
                    </p>
                    <p className="text-xs text-slate-400 mt-1.5 max-w-md leading-relaxed">
                      Click <strong className="text-slate-200">Start 2-Way</strong> to listen to your
                      microphone as <span className="text-blue-400">Person 1</span> and your isolated
                      app audio as <span className="text-amber-400">Person 2</span>, or type below to
                      translate a turn immediately.
                    </p>
                  </div>
                ) : (
                  [...speechFeed].reverse().map((turn) => {
                    const isP1 = turn.speaker === "person1";
                    const isP2 = turn.speaker === "person2";
                    return (
                      <div
                        key={turn.id}
                        className={`flex flex-col ${isP1 ? "items-end" : "items-start"}`}
                      >
                        <div
                          className={`max-w-[78%] rounded-2xl px-4 py-3 border space-y-1 ${
                            isP1
                              ? "bg-blue-500/12 border-blue-500/30 rounded-br-sm"
                              : isP2
                              ? "bg-amber-500/12 border-amber-500/30 rounded-bl-sm"
                              : "bg-[#1A2230] border-[#252F40]"
                          }`}
                        >
                          <div className="flex items-center justify-between gap-4 text-[11px]">
                            <span
                              className={`font-semibold flex items-center gap-1.5 ${
                                isP1
                                  ? "text-blue-400"
                                  : isP2
                                  ? "text-amber-400"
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
                                title="Copy translation"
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

              {/* Minimal Bottom Composer */}
              <div className="p-3 border-t border-[#1E2532] bg-[#0F131B] flex items-center gap-2">
                <div className="flex rounded-lg border border-[#232B3A] bg-[#0B0E14] p-0.5 shrink-0">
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
                  placeholder={`Message as ${
                    convSpeaker === "person1"
                      ? cfg.conversation.person1_name
                      : cfg.conversation.person2_name
                  }…`}
                  className="flex-1 bg-[#0B0E14] border border-[#232B3A] focus:border-blue-500 rounded-lg px-3 py-1.5 text-sm focus:outline-none"
                />
                <button
                  onClick={handleSendConversation}
                  className="px-3.5 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-medium flex items-center gap-1.5 cursor-pointer active:scale-[0.98]"
                >
                  <Send className="w-3.5 h-3.5" /> Send
                </button>
              </div>
            </div>
          </div>
        )}

        {/* ===================== VIEW 2: SCREEN & AUDIO ISOLATION ===================== */}
        {view === "capture" && (
          <div className="max-w-6xl mx-auto p-6 grid grid-cols-1 lg:grid-cols-12 gap-6">
            {/* Left: Isolation Controls */}
            <section className="lg:col-span-5 space-y-4">
              <div className="rounded-xl border border-[#1E2532] bg-[#12161F] p-4 space-y-4">
                <div className="flex items-center justify-between">
                  <h2 className="text-sm font-semibold text-white">Target Isolation</h2>
                  <button
                    onClick={refreshTargets}
                    className="p-1.5 rounded-lg bg-[#1A2230] hover:bg-[#232D3F] text-slate-300 cursor-pointer"
                    title="Refresh apps and windows"
                  >
                    <RefreshCw className="w-3.5 h-3.5" />
                  </button>
                </div>

                {/* Global Translation Direction */}
                <div className="grid grid-cols-2 gap-2">
                  <div>
                    <label className="text-[11px] text-slate-400">From</label>
                    <select
                      value={cfg.source_language}
                      onChange={(e) => updateConfig({ ...cfg, source_language: e.target.value })}
                      className="mt-1 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-2.5 py-1.5 text-xs"
                    >
                      {LANGUAGES.map((l) => (
                        <option key={l.code} value={l.code}>
                          {l.label}
                        </option>
                      ))}
                    </select>
                  </div>
                  <div>
                    <label className="text-[11px] text-slate-400">To</label>
                    <select
                      value={cfg.target_language}
                      onChange={(e) => updateConfig({ ...cfg, target_language: e.target.value })}
                      className="mt-1 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-2.5 py-1.5 text-xs"
                    >
                      {LANGUAGES.filter((l) => l.code !== "auto").map((l) => (
                        <option key={l.code} value={l.code}>
                          {l.label}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                {/* Audio Source */}
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between">
                    <label className="text-[11px] text-slate-400">Audio Source</label>
                    <button
                      onClick={toggleAudio}
                      className={`text-[11px] font-medium px-2.5 py-0.5 rounded-full cursor-pointer ${
                        status.audio_running && !status.conversation_running
                          ? "bg-rose-600 text-white"
                          : "bg-blue-600/20 text-blue-300 hover:bg-blue-600/30"
                      }`}
                    >
                      {status.audio_running && !status.conversation_running ? "Stop Audio" : "Listen"}
                    </button>
                  </div>
                  <select
                    value={
                      cfg.isolation.audio_target.kind === "process_loopback"
                        ? `pid:${cfg.isolation.audio_target.pid}`
                        : cfg.isolation.audio_target.kind
                    }
                    onChange={(e) => {
                      const v = e.target.value;
                      let audio_target = cfg.isolation.audio_target;
                      if (v === "system_loopback") audio_target = { kind: "system_loopback" };
                      else if (v === "microphone")
                        audio_target = { kind: "microphone", device_name: null };
                      else if (v.startsWith("pid:")) {
                        const pid = Number(v.slice(4));
                        const proc = processes.find((p) => p.pid === pid);
                        audio_target = {
                          kind: "process_loopback",
                          pid,
                          process_name: proc?.name ?? `pid-${pid}`,
                        };
                      }
                      updateConfig({ ...cfg, isolation: { ...cfg.isolation, audio_target } });
                    }}
                    className="w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-2.5 py-2 text-xs"
                  >
                    <option value="system_loopback">System Audio (All Apps)</option>
                    <option value="microphone">Microphone</option>
                    <optgroup label="Single App (WASAPI Process Loopback)">
                      {processes.map((p) => (
                        <option key={p.pid} value={`pid:${p.pid}`}>
                          {p.name} (PID {p.pid})
                        </option>
                      ))}
                    </optgroup>
                  </select>
                </div>

                {/* Window Picker */}
                <div className="space-y-2">
                  <label className="text-[11px] text-slate-400">
                    Isolate Window ({windows.length})
                  </label>
                  <div className="relative">
                    <Search className="w-3.5 h-3.5 text-slate-500 absolute left-2.5 top-2.5" />
                    <input
                      value={windowSearch}
                      onChange={(e) => setWindowSearch(e.target.value)}
                      placeholder="Filter open windows…"
                      className="w-full bg-[#0B0E14] border border-[#232B3A] focus:border-blue-500 rounded-lg pl-8 pr-3 py-1.5 text-xs focus:outline-none"
                    />
                  </div>
                  <div className="max-h-44 overflow-y-auto space-y-1 pr-1">
                    {filteredWindows.map((w) => {
                      const selected =
                        cfg.isolation.visual_target?.kind === "window" &&
                        cfg.isolation.visual_target.hwnd === w.hwnd;
                      return (
                        <button
                          key={w.hwnd}
                          onClick={() => selectWindowTarget(w)}
                          className={`w-full text-left px-3 py-2 rounded-lg text-xs border transition cursor-pointer ${
                            selected
                              ? "bg-blue-600/15 border-blue-500/60 text-white"
                              : "bg-[#0B0E14] border-[#1E2532] hover:border-[#2E394D] text-slate-300"
                          }`}
                        >
                          <div className="font-medium truncate">{w.title}</div>
                          <div className="text-[10px] text-slate-500 font-mono-num">
                            {w.process_name} · {w.rect.width}×{w.rect.height}
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Monitors & Region Presets */}
                <div className="space-y-2 pt-2 border-t border-[#1E2532]">
                  <label className="text-[11px] text-slate-400">Display or Quick Region</label>
                  <div className="flex flex-wrap gap-1.5">
                    {monitors.map((m) => (
                      <button
                        key={m.id}
                        onClick={() => selectMonitorTarget(m)}
                        className={`px-2.5 py-1 rounded-lg text-[11px] font-mono-num border cursor-pointer ${
                          cfg.isolation.visual_target?.kind === "monitor" &&
                          cfg.isolation.visual_target.id === m.id
                            ? "bg-blue-600/20 border-blue-500 text-blue-200"
                            : "bg-[#0B0E14] border-[#232B3A] text-slate-300 hover:border-[#344259]"
                        }`}
                      >
                        {m.name.replace("\\\\.\\", "")} ({m.rect.width}×{m.rect.height})
                      </button>
                    ))}
                    <button
                      onClick={() => applyRegionPreset("subtitles")}
                      className="px-2.5 py-1 rounded-lg text-[11px] bg-[#1A2230] hover:bg-[#232D3F] text-slate-200 cursor-pointer"
                    >
                      Subtitle Strip
                    </button>
                    <button
                      onClick={() => applyRegionPreset("center")}
                      className="px-2.5 py-1 rounded-lg text-[11px] bg-[#1A2230] hover:bg-[#232D3F] text-slate-200 cursor-pointer"
                    >
                      Center Box
                    </button>
                  </div>
                </div>
              </div>
            </section>

            {/* Right: Live Feed */}
            <section className="lg:col-span-7 rounded-xl border border-[#1E2532] bg-[#12161F] flex flex-col min-h-[540px]">
              <div className="px-4 py-3 border-b border-[#1E2532] flex items-center justify-between">
                <span className="text-sm font-semibold text-white">Live Output</span>
                <button
                  onClick={() => {
                    if (IS_TAURI) invoke("clear_history");
                    setFeed([]);
                  }}
                  className="text-xs text-slate-400 hover:text-slate-200 flex items-center gap-1 cursor-pointer"
                >
                  <Trash2 className="w-3.5 h-3.5" /> Clear
                </button>
              </div>
              <div className="flex-1 overflow-y-auto p-4 space-y-3">
                {feed.length === 0 ? (
                  <div className="h-full flex flex-col items-center justify-center text-center text-slate-400 px-8">
                    <Camera className="w-8 h-8 mb-3 opacity-30" />
                    <p className="text-sm text-slate-200 font-medium">Ready to capture</p>
                    <p className="text-xs mt-1 max-w-sm">
                      Click <strong>Snip</strong> (<span className="font-mono-num">Ctrl+Shift+T</span>)
                      to translate your isolated window or primary display in one click.
                    </p>
                  </div>
                ) : (
                  feed.map((item) => {
                    if (item.modality === "speech") {
                      return (
                        <div
                          key={item.id}
                          className="p-3.5 rounded-xl bg-[#0B0E14] border border-[#1E2532] space-y-1"
                        >
                          <div className="flex items-center justify-between text-[11px] text-slate-500">
                            <span className="text-blue-400 font-medium">
                              {item.speaker_label} · {item.stt_provider}
                            </span>
                            <span className="font-mono-num">{item.latency.total_ms}ms</span>
                          </div>
                          <p className="text-xs text-slate-400">{item.transcript}</p>
                          {item.translation && (
                            <p className="text-sm text-white font-medium">{item.translation}</p>
                          )}
                        </div>
                      );
                    }
                    const l = item.result.latency;
                    return (
                      <div
                        key={item.id}
                        className="p-3.5 rounded-xl bg-[#0B0E14] border border-[#1E2532] space-y-1.5"
                      >
                        <div className="flex items-center justify-between text-[11px] text-slate-500 gap-2 flex-wrap">
                          <span className="text-blue-400 font-medium">
                            Screen · {item.result.blocks.length} lines
                          </span>
                          <div className="flex items-center gap-2 font-mono-num">
                            <span>
                              cap {l.capture_ms}ms · ocr {l.inference_ms}ms · tr {l.translate_ms}ms
                              {l.cache_hits > 0 ? ` · ${l.cache_hits} cached` : ""}
                            </span>
                            <button
                              onClick={() =>
                                copyText(
                                  item.id,
                                  item.result.translated_full_text || item.result.full_text
                                )
                              }
                              className="hover:text-white cursor-pointer"
                            >
                              {copiedId === item.id ? (
                                <Check className="w-3.5 h-3.5 text-emerald-400" />
                              ) : (
                                <Copy className="w-3.5 h-3.5" />
                              )}
                            </button>
                          </div>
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

        {/* ===================== VIEW 3: ENGINES, MODELS & OVERLAY ===================== */}
        {view === "settings" && (
          <div className="max-w-5xl mx-auto p-6 grid grid-cols-1 md:grid-cols-[200px_1fr] gap-6">
            {/* Clean Sub-Nav */}
            <aside className="space-y-1">
              {(
                [
                  { id: "speech", label: "Speech (STT)", icon: Mic },
                  { id: "translate", label: "Translation", icon: Globe },
                  { id: "vision", label: "Screen Vision", icon: Eye },
                  { id: "models", label: "Local Models", icon: HardDrive },
                  { id: "overlay", label: "Overlay & Keys", icon: Layers },
                ] as const
              ).map(({ id, label, icon: Icon }) => (
                <button
                  key={id}
                  onClick={() => setSettingsPane(id)}
                  className={`w-full flex items-center gap-2.5 px-3 py-2 rounded-lg text-xs font-medium cursor-pointer transition ${
                    settingsPane === id
                      ? "bg-[#1A2230] text-white"
                      : "text-slate-400 hover:text-slate-200 hover:bg-[#12161F]"
                  }`}
                >
                  <Icon
                    className={`w-3.5 h-3.5 ${
                      settingsPane === id ? "text-blue-400" : "text-slate-500"
                    }`}
                  />
                  {label}
                </button>
              ))}
            </aside>

            {/* Settings Content */}
            <div className="rounded-xl border border-[#1E2532] bg-[#12161F] p-6 space-y-5">
              {settingsPane === "speech" && (
                <>
                  <div>
                    <h2 className="text-base font-semibold text-white">Speech-to-Text Engine</h2>
                    <p className="text-xs text-slate-400 mt-0.5">
                      Run fully offline with Qwen3-ASR or connect any cloud / custom endpoint.
                    </p>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                    <div>
                      <label className="text-xs text-slate-300 font-medium">Backend</label>
                      <select
                        value={cfg.stt.backend}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            stt: { ...cfg.stt, backend: e.target.value as SttBackendKind },
                          })
                        }
                        className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                      >
                        <option value="local_qwen3_asr">Local — Qwen3-ASR (sherpa-onnx)</option>
                        <option value="local_whisper">Local — Whisper (sherpa-onnx)</option>
                        <option value="open_ai">Cloud — OpenAI</option>
                        <option value="groq">Cloud — Groq (Whisper v3 Turbo)</option>
                        <option value="gemini">Cloud — Google Gemini</option>
                        <option value="custom_open_ai_compat">Custom OpenAI-Compatible URL</option>
                      </select>
                    </div>
                    {(cfg.stt.backend === "local_qwen3_asr" ||
                      cfg.stt.backend === "local_whisper") && (
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Local Model</label>
                        <select
                          value={cfg.stt.local_model_id}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, local_model_id: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        >
                          <option value="qwen3-asr-0.6b">qwen3-asr-0.6b (Fast · Windows & Android)</option>
                          <option value="qwen3-asr-1.7b">qwen3-asr-1.7b (Max Accuracy)</option>
                        </select>
                      </div>
                    )}
                  </div>

                  {cfg.stt.backend === "open_ai" && (
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">OpenAI API Key</label>
                        <input
                          type="password"
                          value={cfg.stt.openai.api_key}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, openai: { ...cfg.stt.openai, api_key: e.target.value } },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Model</label>
                        <input
                          value={cfg.stt.openai.model}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, openai: { ...cfg.stt.openai, model: e.target.value } },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}

                  {cfg.stt.backend === "groq" && (
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Groq API Key</label>
                        <input
                          type="password"
                          value={cfg.stt.groq.api_key}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, groq: { ...cfg.stt.groq, api_key: e.target.value } },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Model</label>
                        <input
                          value={cfg.stt.groq.model}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, groq: { ...cfg.stt.groq, model: e.target.value } },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}

                  {cfg.stt.backend === "gemini" && (
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Gemini API Key</label>
                        <input
                          type="password"
                          value={cfg.stt.gemini_api_key}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, gemini_api_key: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Model</label>
                        <input
                          value={cfg.stt.gemini_model}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, gemini_model: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}

                  {cfg.stt.backend === "custom_open_ai_compat" && (
                    <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Base URL</label>
                        <input
                          value={cfg.stt.custom.base_url}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, custom: { ...cfg.stt.custom, base_url: e.target.value } },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Model</label>
                        <input
                          value={cfg.stt.custom.model}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, custom: { ...cfg.stt.custom, model: e.target.value } },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">API Key (optional)</label>
                        <input
                          type="password"
                          value={cfg.stt.custom.api_key}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, custom: { ...cfg.stt.custom, api_key: e.target.value } },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}
                </>
              )}

              {settingsPane === "translate" && (
                <>
                  <div className="flex items-center justify-between">
                    <div>
                      <h2 className="text-base font-semibold text-white">Translation Engine</h2>
                      <p className="text-xs text-slate-400 mt-0.5">
                        Multi-line screen OCR is automatically batched into a single fast request.
                      </p>
                    </div>
                    <label className="flex items-center gap-2 text-xs text-slate-200 cursor-pointer">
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
                      <label className="text-xs text-slate-300 font-medium">Backend</label>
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
                        className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                      >
                        <option value="local_llama_server">Local — Managed llama-server (Qwen3 GGUF)</option>
                        <option value="custom_open_ai_compat">
                          Custom Endpoint (Ollama / LM Studio / 9Router)
                        </option>
                        <option value="open_ai">Cloud — OpenAI</option>
                        <option value="gemini">Cloud — Google Gemini</option>
                        <option value="deep_l">Cloud — DeepL</option>
                      </select>
                    </div>

                    {cfg.translate.backend === "local_llama_server" && (
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Local Server URL</label>
                        <input
                          value={cfg.translate.local_server_url}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              translate: { ...cfg.translate, local_server_url: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    )}
                  </div>

                  {cfg.translate.backend === "open_ai" && (
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">OpenAI API Key</label>
                        <input
                          type="password"
                          value={cfg.translate.openai.api_key}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              translate: {
                                ...cfg.translate,
                                openai: { ...cfg.translate.openai, api_key: e.target.value },
                              },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Model</label>
                        <input
                          value={cfg.translate.openai.model}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              translate: {
                                ...cfg.translate,
                                openai: { ...cfg.translate.openai, model: e.target.value },
                              },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}

                  {cfg.translate.backend === "gemini" && (
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Gemini API Key</label>
                        <input
                          type="password"
                          value={cfg.translate.gemini_api_key}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              translate: { ...cfg.translate, gemini_api_key: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Model</label>
                        <input
                          value={cfg.translate.gemini_model}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              translate: { ...cfg.translate, gemini_model: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}

                  {cfg.translate.backend === "deep_l" && (
                    <div className="grid grid-cols-1 md:grid-cols-[1fr_auto] gap-4 items-end">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">DeepL Auth Key</label>
                        <input
                          type="password"
                          value={cfg.translate.deepl_api_key}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              translate: { ...cfg.translate, deepl_api_key: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <label className="flex items-center gap-2 text-xs text-slate-300 pb-2.5 cursor-pointer">
                        <input
                          type="checkbox"
                          checked={cfg.translate.deepl_free_tier}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              translate: { ...cfg.translate, deepl_free_tier: e.target.checked },
                            })
                          }
                          className="accent-blue-500"
                        />
                        Free Tier API
                      </label>
                    </div>
                  )}

                  {cfg.translate.backend === "custom_open_ai_compat" && (
                    <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Base URL</label>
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
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Model</label>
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
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">API Key (optional)</label>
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
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}

                  {/* Live Connection Test */}
                  <div className="pt-3 border-t border-[#1E2532] flex flex-wrap items-center gap-3">
                    <button
                      onClick={handleTestTranslator}
                      disabled={testing}
                      className="px-3.5 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 disabled:opacity-50 text-white text-xs font-medium cursor-pointer"
                    >
                      {testing ? "Testing…" : "Test Connection"}
                    </button>
                    {testResult && (
                      <span className="text-xs font-mono-num text-slate-300">{testResult}</span>
                    )}
                  </div>
                </>
              )}

              {settingsPane === "vision" && (
                <>
                  <div>
                    <h2 className="text-base font-semibold text-white">Screen Vision & OCR</h2>
                    <p className="text-xs text-slate-400 mt-0.5">
                      Use built-in Windows OCR for ~30ms speed or a Vision LLM for stylized fonts and
                      vertical manga.
                    </p>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                    <div>
                      <label className="text-xs text-slate-300 font-medium">Vision Engine</label>
                      <select
                        value={cfg.vision.backend}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            vision: { ...cfg.vision, backend: e.target.value as VisionBackendKind },
                          })
                        }
                        className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                      >
                        <option value="native_ocr">Native Windows OCR (Fastest)</option>
                        <option value="vision_llm_open_ai_compat">Vision LLM (Local / Custom)</option>
                        <option value="vision_llm_gemini">Cloud — Gemini Vision</option>
                      </select>
                    </div>
                    <div>
                      <label className="text-xs text-slate-300 font-medium">Poll Interval (ms)</label>
                      <input
                        type="number"
                        value={cfg.vision.live_interval_ms}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            vision: { ...cfg.vision, live_interval_ms: Number(e.target.value) },
                          })
                        }
                        className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm font-mono-num"
                      />
                    </div>
                    <div>
                      <label className="text-xs text-slate-300 font-medium">OCR Language</label>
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
                        className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                      >
                        <option value="auto">System Default</option>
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
                      <div>
                        <label className="text-xs text-slate-300 font-medium">VLM Base URL</label>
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
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">VLM Model</label>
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
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">API Key (optional)</label>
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
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}

                  {cfg.vision.backend === "vision_llm_gemini" && (
                    <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Gemini API Key</label>
                        <input
                          type="password"
                          value={cfg.vision.gemini_api_key}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              vision: { ...cfg.vision, gemini_api_key: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                      <div>
                        <label className="text-xs text-slate-300 font-medium">Model</label>
                        <input
                          value={cfg.vision.gemini_model}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              vision: { ...cfg.vision, gemini_model: e.target.value },
                            })
                          }
                          className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                        />
                      </div>
                    </div>
                  )}
                </>
              )}

              {settingsPane === "models" && (
                <div className="space-y-5">
                  <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-[#1E2532]">
                    <div>
                      <h2 className="text-base font-semibold text-white flex items-center gap-2">
                        <Cpu className="w-4 h-4 text-blue-400" /> Local Offline Models
                      </h2>
                      <p className="text-xs text-slate-400 mt-0.5">
                        Server:{" "}
                        <strong className="text-slate-200">
                          {localServer?.running ? "Running" : "Stopped"}
                        </strong>
                        {localServer?.detected_external && (
                          <> · Detected: {localServer.detected_external}</>
                        )}
                      </p>
                    </div>
                    <div className="flex items-center gap-2">
                      <input
                        value={llamaBinPath}
                        onChange={(e) => setLlamaBinPath(e.target.value)}
                        placeholder="llama-server.exe"
                        className="w-40 bg-[#0B0E14] border border-[#232B3A] rounded-lg px-2.5 py-1.5 text-xs font-mono-num"
                      />
                      {localServer?.running ? (
                        <button
                          onClick={handleStopLocalServer}
                          className="px-3 py-1.5 rounded-lg bg-rose-600 text-white text-xs font-medium flex items-center gap-1 cursor-pointer"
                        >
                          <Square className="w-3 h-3" /> Stop
                        </button>
                      ) : (
                        <button
                          onClick={handleStartLocalServer}
                          className="px-3 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-white text-xs font-medium flex items-center gap-1 cursor-pointer"
                        >
                          <Play className="w-3 h-3" /> Start Server
                        </button>
                      )}
                    </div>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
                    {models.map((m) => {
                      const prog = dlProgress[m.entry.id];
                      const pct =
                        prog && prog.total_bytes
                          ? Math.round((prog.downloaded_bytes / prog.total_bytes) * 100)
                          : null;
                      return (
                        <div
                          key={m.entry.id}
                          className="rounded-xl border border-[#1E2532] bg-[#0B0E14] p-4 flex flex-col justify-between gap-3"
                        >
                          <div className="space-y-1">
                            <div className="flex items-center justify-between gap-2">
                              <span className="font-medium text-sm text-white">{m.entry.name}</span>
                              <span className="text-[11px] font-mono-num text-slate-400">
                                ~{m.entry.approx_size_mb} MB
                              </span>
                            </div>
                            <p className="text-xs text-slate-400">{m.entry.description}</p>
                          </div>

                          {prog && (
                            <div className="space-y-1">
                              <div className="text-[11px] text-blue-300 font-mono-num">
                                {prog.file} ({prog.file_index}/{prog.total_files})
                                {pct !== null ? ` · ${pct}%` : ""}
                              </div>
                              <div className="h-1.5 bg-[#1A2230] rounded-full overflow-hidden">
                                <div
                                  className="h-full bg-blue-500 transition-all"
                                  style={{ width: `${pct ?? 25}%` }}
                                />
                              </div>
                            </div>
                          )}

                          <div className="flex items-center justify-between">
                            <span
                              className={`text-xs ${
                                m.installed ? "text-emerald-400 font-medium" : "text-slate-500"
                              }`}
                            >
                              {m.installed ? "Installed" : "Not installed"}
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

              {settingsPane === "overlay" && (
                <div className="space-y-5">
                  <div>
                    <h2 className="text-base font-semibold text-white">Overlay & Global Hotkeys</h2>
                    <p className="text-xs text-slate-400 mt-0.5">
                      Transparent click-through translations floating cleanly over games and apps.
                    </p>
                  </div>

                  <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                    <div>
                      <label className="text-xs text-slate-300 font-medium">Overlay Mode</label>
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
                        className="mt-1.5 w-full bg-[#0B0E14] border border-[#232B3A] rounded-lg px-3 py-2 text-sm"
                      >
                        <option value="both">In-Place Boxes + Subtitle Bar</option>
                        <option value="in_place_boxes">In-Place Boxes Only</option>
                        <option value="subtitle_bar">Subtitle Bar Only</option>
                      </select>
                    </div>
                    <div>
                      <label className="text-xs text-slate-300 font-medium font-mono-num">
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
                        className="mt-3 w-full accent-blue-500"
                      />
                    </div>
                  </div>

                  <div className="space-y-2.5">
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
                        className="accent-blue-500"
                      />
                      Click-through mode (mouse clicks pass through to the target app)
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
                        className="accent-blue-500"
                      />
                      Exclude overlay from screen capture (WDA_EXCLUDEFROMCAPTURE)
                    </label>
                  </div>

                  <div className="pt-4 border-t border-[#1E2532] grid grid-cols-2 gap-3 text-xs">
                    <div className="flex items-center justify-between bg-[#0B0E14] border border-[#1E2532] rounded-lg px-3 py-2">
                      <span className="text-slate-400">Snip Isolated Target</span>
                      <kbd className="font-mono-num text-blue-400">{cfg.hotkeys.snip_translate}</kbd>
                    </div>
                    <div className="flex items-center justify-between bg-[#0B0E14] border border-[#1E2532] rounded-lg px-3 py-2">
                      <span className="text-slate-400">Toggle Overlay</span>
                      <kbd className="font-mono-num text-blue-400">{cfg.hotkeys.toggle_overlay}</kbd>
                    </div>
                  </div>
                </div>
              )}
            </div>
          </div>
        )}
      </main>
    </div>
  );
}
