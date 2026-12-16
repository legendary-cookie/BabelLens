import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Aperture,
  ArrowClockwise,
  ArrowsLeftRight,
  Camera,
  ChatsCircle,
  Check,
  Copy,
  DownloadSimple,
  Eye,
  EyeSlash,
  Headphones,
  Image as ImageIcon,
  MagnifyingGlass,
  PaperPlaneRight,
  Play,
  SidebarSimple,
  SlidersHorizontal,
  SpeakerHigh,
  SplitVertical,
  Stop,
  Trash,
} from "@phosphor-icons/react";
import pkg from "../package.json";
import { LanguagePicker } from "./components/LanguagePicker";
import { SelectMenu } from "./components/SelectMenu";
import { UI_LANGUAGES, createTranslator } from "./i18n";
import type {
  AppConfig,
  DownloadProgress,
  FeedItem,
  HardwareRecommendation,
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

type MainView = "listen" | "conversation" | "lens" | "preferences";
type PrefSection = "speech" | "translate" | "vision" | "models" | "overlay";

type AndroidPhotoOcrPayload = {
  imageDataUrl: string;
  width: number;
  height: number;
  blocks: Array<{
    text: string;
    x: number;
    y: number;
    w: number;
    h: number;
    nx: number;
    ny: number;
    nw: number;
    nh: number;
  }>;
};

type PhotoLensState = {
  imageDataUrl: string;
  blocks: Array<{
    text: string;
    translated: string;
    nx: number;
    ny: number;
    nw: number;
    nh: number;
  }>;
};

declare global {
  interface Window {
    BabelAndroid?: {
      hasAudioPermission?: () => boolean;
      requestAudioPermission?: () => void;
      openAppSettings?: () => void;
      speak?: (text: string, langCode: string, rate: number) => void;
      stopSpeaking?: () => void;
      translateOnDevice?: (reqId: string, text: string, srcLang: string, dstLang: string) => void;
      startNativeSpeech?: (langTag: string, mode: string) => string;
      stopNativeSpeech?: () => void;
      startMicCapture?: (mode: string) => string;
      stopMicCapture?: () => void;
      captureScreenOnce?: (script: string) => void;
      captureCameraPhoto?: (script: string) => void;
      pickGalleryPhoto?: (script: string) => void;
      hasOverlayPermission?: () => boolean;
      requestOverlayPermission?: () => void;
      showOverlaySubtitle?: (text: string) => void;
      hideOverlay?: () => void;
    };
    __BABEL_ANDROID_PCM__?: (b64: string) => void;
    __BABEL_ANDROID_AUDIO_PERM__?: (granted: boolean) => void;
    __BABEL_ANDROID_MIC_STATE__?: (state: string, mode: string) => void;
    __BABEL_ANDROID_TRANSCRIPT__?: (text: string, mode: string) => void;
    __BABEL_ANDROID_TRANSLATE_RES__?: (
      reqId: string,
      translated: string | null,
      err: string | null
    ) => void;
    __BABEL_ANDROID_OCR__?: (json: string, width: number, height: number) => void;
    __BABEL_ANDROID_OCR_ERR__?: (err: string) => void;
    __BABEL_ANDROID_PHOTO_OCR__?: (payloadJson: string) => void;
  }
}

const IS_TAURI = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const pendingAndroidTr = new Map<string, (val: string | null) => void>();

function translateWithAndroidMlKit(
  text: string,
  srcLang: string,
  dstLang: string
): Promise<string | null> {
  return new Promise((resolve) => {
    if (!window.BabelAndroid?.translateOnDevice) {
      resolve(null);
      return;
    }
    const id = `tr_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;
    pendingAndroidTr.set(id, resolve);
    window.BabelAndroid.translateOnDevice(id, text, srcLang || "auto", dstLang || "en");
    setTimeout(() => {
      if (pendingAndroidTr.has(id)) {
        pendingAndroidTr.delete(id);
        resolve(null);
      }
    }, 12000);
  });
}

const PREVIEW_CONFIG: AppConfig = {
  ui_language: "en",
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
    deepseek: { base_url: "https://api.deepseek.com/v1", api_key: "", model: "deepseek-chat", extra_headers: {}, timeout_secs: 30 },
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
    audio_target: { kind: "microphone", device_name: null },
    visual_target: null,
    sync_audio_and_vision_target: false,
  },
  conversation: {
    person1_name: "Person 1",
    person1_language: "en",
    person2_name: "Person 2",
    person2_language: "ja",
    dual_channel_windows: true,
    auto_detect_speaker: true,
    active_speaker: "person1",
  },
  overlay: {
    enabled: true,
    mode: "both",
    click_through: true,
    exclude_from_capture: true,
    font_size_px: 18,
    opacity: 0.9,
  },
  window: {
    hide_from_capture: false,
    always_on_top: false,
    opacity: 1.0,
    close_to_tray: true,
  },
  tts: {
    enabled: false,
    rate: 1.0,
  },
  hotkeys: {
    snip_translate: "Ctrl+Shift+T",
    toggle_live_vision: "Ctrl+Shift+V",
    toggle_audio: "Ctrl+Shift+A",
    toggle_overlay: "Ctrl+Shift+O",
  },
  models_dir: null,
};

/** Minimal stepped ziggurat mark — Tower of Babel architectural geometry. */
function ZigguratMark({ size = "sm" }: { size?: "sm" | "lg" }) {
  if (size === "lg") {
    return (
      <div className="flex flex-col items-center gap-1.5 opacity-25" aria-hidden="true">
        <span className="block h-[2px] w-4 bg-[#F4F3F0]" />
        <span className="block h-[2px] w-7 bg-[#F4F3F0]" />
        <span className="block h-[2px] w-10 bg-[#D95D39]" />
        <span className="block h-[2px] w-14 bg-[#F4F3F0]" />
      </div>
    );
  }
  return (
    <div className="flex flex-col items-center gap-[3px] shrink-0" aria-hidden="true">
      <span className="block h-[2px] w-2 bg-[#F4F3F0]" />
      <span className="block h-[2px] w-3.5 bg-[#D95D39]" />
      <span className="block h-[2px] w-5 bg-[#F4F3F0]" />
    </div>
  );
}

export default function App() {
  const [view, setView] = useState<MainView>("listen");
  const [prefSection, setPrefSection] = useState<PrefSection>("speech");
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
  const [hwRec, setHwRec] = useState<HardwareRecommendation | null>(null);
  const [dlProgress, setDlProgress] = useState<Record<string, DownloadProgress>>({});
  const [installingStack, setInstallingStack] = useState(false);
  const [localServer, setLocalServer] = useState<LocalServerStatus | null>(null);
  const [startingEngine, setStartingEngine] = useState(false);
  const [overlayVisible, setOverlayVisible] = useState(false);
  const [notice, setNotice] = useState<{ kind: "info" | "err"; text: string } | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [windowSearch, setWindowSearch] = useState("");
  const [audioLevels, setAudioLevels] = useState<{ p1: number; p2: number; listen: number }>({
    p1: 0,
    p2: 0,
    listen: 0,
  });
  const [convSpeaker, setConvSpeaker] = useState<SpeakerRole>("person1");
  const [convDraft, setConvDraft] = useState("");
  const [faceToFace, setFaceToFace] = useState(false);
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [androidMicOk, setAndroidMicOk] = useState(true);
  const [testResult, setTestResult] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [photoLens, setPhotoLens] = useState<PhotoLensState | null>(null);
  const [photoLensLoading, setPhotoLensLoading] = useState(false);
  const [photoLensShowOriginal, setPhotoLensShowOriginal] = useState(false);

  const photoLensReqRef = useRef(0);
  const photoLensRef = useRef<PhotoLensState | null>(null);
  photoLensRef.current = photoLens;
  const photoLensLangPairRef = useRef<string>("");
  const saveConfigPromiseRef = useRef<Promise<void>>(Promise.resolve());
  const cfgRef = useRef<AppConfig | null>(null);
  cfgRef.current = cfg;
  const statusRef = useRef<RuntimeStatus>(status);
  statusRef.current = status;

  const uiLang = cfg?.ui_language ?? "en";
  const { t, isRtl } = useMemo(() => createTranslator(uiLang), [uiLang]);

  useEffect(() => {
    document.documentElement.dir = isRtl ? "rtl" : "ltr";
    document.documentElement.lang = uiLang;
  }, [isRtl, uiLang]);

  const speakText = useCallback((text: string, langCode: string) => {
    const clean = text.trim();
    if (!clean) return;
    const rate = cfgRef.current?.tts?.rate ?? 1.0;
    if (window.BabelAndroid?.speak) {
      window.BabelAndroid.speak(clean, langCode || "en", rate);
      return;
    }
    if (typeof window !== "undefined" && "speechSynthesis" in window) {
      try {
        window.speechSynthesis.cancel();
        const u = new SpeechSynthesisUtterance(clean);
        if (langCode && langCode !== "auto") u.lang = langCode;
        u.rate = rate;
        window.speechSynthesis.speak(u);
      } catch {
        // ignore speech synthesis errors
      }
    }
  }, []);

  const notify = useCallback((kind: "info" | "err", text: string) => {
    setNotice({ kind, text });
    setTimeout(() => setNotice((cur) => (cur?.text === text ? null : cur)), 3800);
  }, []);

  const translatePhotoLensBlocks = useCallback(
    async (
      imageDataUrl: string,
      rawBlocks: Array<{ text: string; nx: number; ny: number; nw: number; nh: number }>,
      srcLang: string,
      dstLang: string
    ) => {
      const reqId = ++photoLensReqRef.current;
      const c = cfgRef.current;
      const enabled = Boolean(c?.translate.enabled);
      const backend = c?.translate.backend ?? "android_ml_kit";
      photoLensLangPairRef.current = `${srcLang}|${dstLang}|${enabled ? "1" : "0"}|${backend}`;

      const cleanBlocks = rawBlocks.map((b) => ({
        text: (b.text ?? "").trim(),
        translated: "",
        nx: b.nx,
        ny: b.ny,
        nw: b.nw,
        nh: b.nh,
      }));

      if (cleanBlocks.length === 0) {
        setPhotoLens({ imageDataUrl, blocks: [] });
        setPhotoLensLoading(false);
        return;
      }

      setPhotoLensLoading(true);
      try {
        if (backend !== "android_ml_kit") {
          await saveConfigPromiseRef.current;
        }
        const translatedBlocks = await Promise.all(
          cleanBlocks.map(async (b) => {
            if (!b.text || !enabled) {
              return { ...b, translated: b.text };
            }
            try {
              if (backend === "android_ml_kit") {
                const tr = await translateWithAndroidMlKit(b.text, srcLang, dstLang);
                return { ...b, translated: tr?.trim() || b.text };
              }
              const res = await invoke<{ translated_text?: string }>("translate_manual", {
                text: b.text,
              });
              return { ...b, translated: res?.translated_text?.trim() || b.text };
            } catch {
              return { ...b, translated: b.text };
            }
          })
        );

        if (photoLensReqRef.current !== reqId) return;
        setPhotoLens({
          imageDataUrl,
          blocks: translatedBlocks,
        });
        setPhotoLensLoading(false);
      } catch (e) {
        if (photoLensReqRef.current !== reqId) return;
        setPhotoLensLoading(false);
        notify("err", String(e));
      }
    },
    [notify]
  );

  const photoSrcLang = cfg?.source_language;
  const photoDstLang = cfg?.target_language;
  const photoTrEnabled = cfg?.translate.enabled;
  const photoTrBackend = cfg?.translate.backend;

  useEffect(() => {
    if (
      photoSrcLang === undefined ||
      photoDstLang === undefined ||
      photoTrEnabled === undefined ||
      photoTrBackend === undefined
    ) {
      return;
    }
    const current = photoLensRef.current;
    if (!current || current.blocks.length === 0) return;
    const srcLang = photoSrcLang || "auto";
    const dstLang = photoDstLang || "en";
    const nextPair = `${srcLang}|${dstLang}|${photoTrEnabled ? "1" : "0"}|${photoTrBackend}`;
    if (photoLensLangPairRef.current === nextPair) return;
    setPhotoLensShowOriginal(false);
    void translatePhotoLensBlocks(current.imageDataUrl, current.blocks, srcLang, dstLang);
  }, [photoSrcLang, photoDstLang, photoTrEnabled, photoTrBackend, translatePhotoLensBlocks]);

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
      notify("err", String(e));
    }
  }, [notify]);

  const refreshModels = useCallback(async () => {
    if (!IS_TAURI) return;
    try {
      const [m, srv, rec] = await Promise.all([
        invoke<ModelStatus[]>("list_models"),
        invoke<LocalServerStatus>("local_server_status"),
        invoke<HardwareRecommendation>("recommend_models_cmd"),
      ]);
      setModels(m);
      setLocalServer(srv);
      setHwRec(rec);
    } catch (e) {
      notify("err", String(e));
    }
  }, [notify]);

  const handleCaptureOnce = useCallback(async () => {
    if (!IS_TAURI) return;
    if (status.platform === "android" && window.BabelAndroid?.captureScreenOnce) {
      window.BabelAndroid.captureScreenOnce(cfg?.source_language ?? "latin");
      notify("info", "Approve screen capture to scan text…");
      return;
    }
    try {
      const res = await invoke<FeedItem | null>("capture_once", { overrideTarget: null });
      if (!res) {
        notify("info", "No readable text found in target");
      } else if (res.modality === "vision") {
        // Results only render in Lens; snipping from Listen/Conversation used to give no feedback.
        setView("lens");
        notify("info", `Snipped ${res.result.blocks.length} lines`);
      }
    } catch (e) {
      notify("err", String(e));
    }
  }, [cfg?.source_language, notify, status.platform]);

  const handleCaptureCamera = useCallback(() => {
    if (window.BabelAndroid?.captureCameraPhoto) {
      window.BabelAndroid.captureCameraPhoto(cfg?.source_language ?? "latin");
    } else {
      notify("err", "Camera capture is only available on Android.");
    }
  }, [cfg?.source_language, notify]);

  const handlePickGallery = useCallback(() => {
    if (window.BabelAndroid?.pickGalleryPhoto) {
      window.BabelAndroid.pickGalleryPhoto(cfg?.source_language ?? "latin");
    } else {
      notify("err", "Photo gallery picker is only available on Android.");
    }
  }, [cfg?.source_language, notify]);

  const handleToggleOverlay = useCallback(async () => {
    if (!IS_TAURI) return;
    if (status.platform === "android" && window.BabelAndroid) {
      if (!window.BabelAndroid.hasOverlayPermission?.()) {
        window.BabelAndroid.requestOverlayPermission?.();
        notify("info", "Enable 'Display over other apps' for BabelLens, then tap Overlay again.");
        return;
      }
      if (overlayVisible) {
        window.BabelAndroid.hideOverlay?.();
        setOverlayVisible(false);
        notify("info", "Floating overlay hidden");
      } else {
        window.BabelAndroid.showOverlaySubtitle?.("BabelLens · Floating subtitles active");
        setOverlayVisible(true);
        notify("info", "Floating overlay active");
      }
      return;
    }
    try {
      const visible = await invoke<boolean>("toggle_overlay", { visible: null });
      setOverlayVisible(visible);
    } catch (e) {
      notify("err", String(e));
    }
  }, [notify, overlayVisible, status.platform]);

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
        const cur = cfgRef.current;
        if (cur?.tts?.enabled && p.item.modality === "speech" && p.item.translation) {
          speakText(p.item.translation, p.item.target_language);
        }
      } else if (p.type === "audio_level") {
        const pct = Math.min(100, Math.round(p.rms * 420));
        setAudioLevels((prev) => ({
          p1: p.speaker === "person1" ? pct : prev.p1,
          p2: p.speaker === "person2" ? pct : prev.p2,
          listen: p.speaker === "unknown" ? pct : prev.listen,
        }));
      } else if (p.type === "status_changed") {
        setStatus((prev) => ({
          ...prev,
          audio_running: p.audio_running,
          vision_running: p.vision_running,
          conversation_running: p.conversation_running,
        }));
        if (!p.audio_running) setAudioLevels({ p1: 0, p2: 0, listen: 0 });
        notify("info", p.message);
      } else if (p.type === "warning" || p.type === "error") {
        notify("err", p.message);
      }
    });

    const unlistenDl = listen<DownloadProgress>("model-download-progress", (e) => {
      setDlProgress((prev) => ({ ...prev, [e.payload.model_id]: e.payload }));
    });

    const unlistenLocalSrv = listen<LocalServerStatus>("local-server-status", (e) => {
      setLocalServer(e.payload);
    });

    const unlistenHotkeys = listen<string>("hotkey-triggered", (e) => {
      if (e.payload === "snip_translate") handleCaptureOnce();
      else if (e.payload === "toggle_overlay") handleToggleOverlay();
    });

    window.__BABEL_ANDROID_PCM__ = (b64: string) => {
      invoke("push_mobile_audio_pcm", { pcmB64: b64 }).catch(() => {});
    };
    if (window.BabelAndroid?.hasAudioPermission) {
      setAndroidMicOk(Boolean(window.BabelAndroid.hasAudioPermission()));
    }
    window.__BABEL_ANDROID_AUDIO_PERM__ = (granted: boolean) => {
      setAndroidMicOk(granted);
    };

    window.__BABEL_ANDROID_MIC_STATE__ = (micState: string, mode: string) => {
      if (micState === "started_native") {
        setAndroidMicOk(true);
        setStatus((prev) => ({
          ...prev,
          audio_running: true,
          conversation_running: mode === "conversation",
        }));
        notify("info", "Android speech recognition active");
      } else if (micState === "started") {
        setAndroidMicOk(true);
        const cmd = mode === "conversation" ? "start_conversation" : "start_audio";
        invoke(cmd).catch((e) => notify("err", String(e)));
      } else if (micState === "denied") {
        setAndroidMicOk(false);
        notify("err", "Microphone permission needed — tap 'Allow Microphone' or 'App Settings'.");
      } else {
        notify("err", "Could not initialize Android microphone.");
      }
    };

    window.__BABEL_ANDROID_TRANSLATE_RES__ = (
      reqId: string,
      translated: string | null,
      err: string | null
    ) => {
      const resolve = pendingAndroidTr.get(reqId);
      pendingAndroidTr.delete(reqId);
      if (err) notify("err", `Android ML Kit Translate: ${err}`);
      resolve?.(translated);
    };

    window.__BABEL_ANDROID_TRANSCRIPT__ = (text: string, mode: string) => {
      const c = cfgRef.current;
      const isConv = mode === "conversation";
      const isAndroidNow = statusRef.current.platform === "android" || Boolean(window.BabelAndroid);
      const useMlKit =
        isAndroidNow &&
        Boolean(c?.translate.enabled) &&
        c?.translate.backend === "android_ml_kit";

      const run = async () => {
        let preTranslated: string | null = null;
        if (useMlKit && c) {
          if (isConv) {
            const p1 = c.conversation.person1_language || "en";
            const p2 = c.conversation.person2_language || "en";
            if (c.conversation.auto_detect_speaker) {
              let res = await translateWithAndroidMlKit(text, "auto", p2);
              if (!res || res.trim() === text.trim()) {
                res = await translateWithAndroidMlKit(text, "auto", p1);
              }
              preTranslated = res;
            } else {
              const isP1 = c.conversation.active_speaker !== "person2";
              preTranslated = await translateWithAndroidMlKit(
                text,
                isP1 ? p1 : p2,
                isP1 ? p2 : p1
              );
            }
          } else {
            const src = c.source_language || "auto";
            const dst = c.target_language || "en";
            preTranslated = await translateWithAndroidMlKit(text, src, dst);
          }
        }
        const item = await invoke<FeedItem | null>("submit_mobile_transcript", {
          text,
          conversationMode: isConv,
          preTranslated,
        });
        if (item && item.modality === "speech" && window.BabelAndroid?.hasOverlayPermission?.()) {
          const sub = item.translation || item.transcript;
          if (sub) window.BabelAndroid.showOverlaySubtitle?.(sub);
        }
      };
      run().catch((e) => notify("err", String(e)));
    };

    window.__BABEL_ANDROID_OCR__ = (json: string, width: number, height: number) => {
      const c = cfgRef.current;
      const isAndroidNow = statusRef.current.platform === "android" || Boolean(window.BabelAndroid);
      const useMlKit =
        isAndroidNow &&
        Boolean(c?.translate.enabled) &&
        c?.translate.backend === "android_ml_kit";

      const run = async () => {
        let preTranslatedTexts: string[] | null = null;
        if (useMlKit && c) {
          try {
            const parsed = JSON.parse(json) as Array<{ text?: string }>;
            if (Array.isArray(parsed) && parsed.length > 0) {
              const src = c.source_language || "auto";
              const dst = c.target_language || "en";
              preTranslatedTexts = await Promise.all(
                parsed.map(async (b) => {
                  const raw = (b.text ?? "").trim();
                  if (!raw) return "";
                  const tr = await translateWithAndroidMlKit(raw, src, dst);
                  return tr ?? raw;
                })
              );
            }
          } catch {
            // fallback to backend if JSON parsing fails
          }
        }
        const item = await invoke<FeedItem | null>("submit_mobile_ocr_blocks", {
          blocksJson: json,
          width,
          height,
          preTranslatedTexts,
        });
        if (!item) {
          notify("info", "No readable text detected on screen");
        } else if (item.modality === "vision") {
          const sub = item.result.translated_full_text || item.result.full_text;
          if (sub && window.BabelAndroid?.hasOverlayPermission?.()) {
            window.BabelAndroid.showOverlaySubtitle?.(sub);
          }
        }
      };
      run().catch((e) => notify("err", String(e)));
    };
    window.__BABEL_ANDROID_OCR_ERR__ = (err: string) => {
      notify("err", err);
    };

    window.__BABEL_ANDROID_PHOTO_OCR__ = (payloadJson: string) => {
      let payload: AndroidPhotoOcrPayload;
      try {
        payload = JSON.parse(payloadJson) as AndroidPhotoOcrPayload;
      } catch (e) {
        notify("err", `Invalid photo OCR payload: ${String(e)}`);
        return;
      }

      const rawBlocks = Array.isArray(payload.blocks) ? payload.blocks : [];
      const initialBlocks = rawBlocks.map((b) => ({
        text: (b.text ?? "").trim(),
        translated: "",
        nx: b.nx,
        ny: b.ny,
        nw: b.nw,
        nh: b.nh,
      }));

      setPhotoLensShowOriginal(false);
      setPhotoLens({
        imageDataUrl: payload.imageDataUrl,
        blocks: initialBlocks,
      });

      const c = cfgRef.current;
      const srcLang = c?.source_language || "auto";
      const dstLang = c?.target_language || "en";
      void translatePhotoLensBlocks(payload.imageDataUrl, initialBlocks, srcLang, dstLang);
    };

    return () => {
      unlistenPipe.then((f) => f());
      unlistenDl.then((f) => f());
      unlistenLocalSrv.then((f) => f());
      unlistenHotkeys.then((f) => f());
      delete window.__BABEL_ANDROID_PCM__;
      delete window.__BABEL_ANDROID_AUDIO_PERM__;
      delete window.__BABEL_ANDROID_MIC_STATE__;
      delete window.__BABEL_ANDROID_TRANSCRIPT__;
      delete window.__BABEL_ANDROID_TRANSLATE_RES__;
      delete window.__BABEL_ANDROID_OCR__;
      delete window.__BABEL_ANDROID_OCR_ERR__;
      delete window.__BABEL_ANDROID_PHOTO_OCR__;
    };
  }, [
    handleCaptureOnce,
    handleToggleOverlay,
    notify,
    refreshModels,
    refreshTargets,
    speakText,
    translatePhotoLensBlocks,
  ]);

  const updateConfig = async (next: AppConfig) => {
    setCfg(next);
    if (!IS_TAURI) return;
    const p = invoke<void>("save_config", { config: next }).catch((e) => {
      notify("err", String(e));
    });
    saveConfigPromiseRef.current = p;
    await p;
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
    notify(
      "info",
      cfg.isolation.sync_audio_and_vision_target
        ? `Isolated to ${win.process_name} · audio source also set to ${win.process_name}`
        : `Isolated to ${win.process_name}`
    );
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

  const applyRegionPreset = async (preset: "subtitles" | "center") => {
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
        : {
            x: mx + Math.round(mw * 0.2),
            y: my + Math.round(mh * 0.2),
            width: Math.round(mw * 0.6),
            height: Math.round(mh * 0.6),
          };

    await updateConfig({
      ...cfg,
      isolation: { ...cfg.isolation, visual_target: { kind: "region", rect } },
    });
    notify("info", `Region locked (${rect.width}×${rect.height})`);
  };

  const toggleConversation = async () => {
    if (!IS_TAURI) return;
    try {
      if (status.conversation_running) {
        window.BabelAndroid?.stopNativeSpeech?.();
        window.BabelAndroid?.stopMicCapture?.();
        await invoke("stop_conversation");
        setStatus((prev) => ({ ...prev, audio_running: false, conversation_running: false }));
      } else if (
        status.platform === "android" &&
        cfg?.stt.backend === "android_native_speech" &&
        window.BabelAndroid?.startNativeSpeech
      ) {
        const res = window.BabelAndroid.startNativeSpeech("auto", "conversation");
        if (res === "permission_requested") {
          notify("info", "Please tap Allow on the Microphone popup…");
        } else if (res === "started") {
          setAndroidMicOk(true);
          setStatus((prev) => ({ ...prev, audio_running: true, conversation_running: true }));
          notify("info", "Conversation listening started");
        } else if (res === "fallback_pcm") {
          setAndroidMicOk(true);
          await invoke("start_conversation");
        } else {
          notify("err", "Android SpeechRecognizer unavailable on this device.");
        }
      } else if (status.platform === "android" && window.BabelAndroid?.startMicCapture) {
        const res = window.BabelAndroid.startMicCapture("conversation");
        if (res === "permission_requested") {
          notify("info", "Please allow Microphone permission on your device…");
        } else if (res === "started") {
          await invoke("start_conversation");
        } else {
          notify("err", "Could not start Android microphone.");
        }
      } else {
        await invoke("start_conversation");
      }
    } catch (e) {
      notify("err", String(e));
    }
  };

  const toggleListen = async () => {
    if (!IS_TAURI) return;
    try {
      if (status.audio_running && !status.conversation_running) {
        window.BabelAndroid?.stopNativeSpeech?.();
        window.BabelAndroid?.stopMicCapture?.();
        await invoke("stop_audio");
        setStatus((prev) => ({ ...prev, audio_running: false, conversation_running: false }));
      } else if (
        status.platform === "android" &&
        cfg?.stt.backend === "android_native_speech" &&
        window.BabelAndroid?.startNativeSpeech
      ) {
        const res = window.BabelAndroid.startNativeSpeech(
          cfg?.source_language ?? "auto",
          "listen"
        );
        if (res === "permission_requested") {
          notify("info", "Please tap Allow on the Microphone popup…");
        } else if (res === "started") {
          setAndroidMicOk(true);
          setStatus((prev) => ({ ...prev, audio_running: true, conversation_running: false }));
          notify("info", "Microphone listening started");
        } else if (res === "fallback_pcm") {
          setAndroidMicOk(true);
          await invoke("start_audio");
        } else {
          notify("err", "Android SpeechRecognizer unavailable on this device.");
        }
      } else if (status.platform === "android" && window.BabelAndroid?.startMicCapture) {
        const res = window.BabelAndroid.startMicCapture("listen");
        if (res === "permission_requested") {
          notify("info", "Please allow Microphone permission on your device…");
        } else if (res === "started") {
          await invoke("start_audio");
        } else {
          notify("err", "Could not start Android microphone.");
        }
      } else {
        await invoke("start_audio");
      }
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
      const c = cfgRef.current;
      const isAndroidNow = statusRef.current.platform === "android";
      let preTranslated: string | null = null;
      if (
        isAndroidNow &&
        c?.translate.enabled &&
        c.translate.backend === "android_ml_kit"
      ) {
        const srcLang =
          convSpeaker === "person1"
            ? c.conversation.person1_language
            : c.conversation.person2_language;
        const dstLang =
          convSpeaker === "person1"
            ? c.conversation.person2_language
            : c.conversation.person1_language;
        preTranslated = await translateWithAndroidMlKit(text, srcLang, dstLang);
      }
      await invoke("send_conversation_text", {
        speaker: convSpeaker,
        text,
        preTranslated,
      });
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
      const c = cfgRef.current;
      if (
        statusRef.current.platform === "android" &&
        c?.translate.backend === "android_ml_kit"
      ) {
        const dst = c.target_language === "en" ? "es" : c.target_language;
        const t0 = performance.now();
        const translated = await translateWithAndroidMlKit(
          "Hello, BabelLens is ready.",
          "en",
          dst
        );
        const ms = Math.round(performance.now() - t0);
        if (translated) {
          setTestResult(`${ms}ms · "${translated}"`);
        } else {
          setTestResult("Android ML Kit translation timed out or unavailable");
        }
        return;
      }
      const res = await invoke<{
        translated_text: string;
        provider: string;
        latency_ms: number;
      }>("translate_manual", { text: "Hello, how are you today?" });
      setTestResult(`${res.latency_ms}ms · "${res.translated_text}"`);
    } catch (e) {
      setTestResult(String(e));
    } finally {
      setTesting(false);
    }
  };

  const handleStartLocalServer = async () => {
    if (!cfg || !IS_TAURI || startingEngine) return;
    setStartingEngine(true);
    try {
      notify(
        "info",
        localServer?.bundled_bin
          ? `Starting offline engine (${cfg.translate.local_model_id})…`
          : `Downloading & starting offline engine (${cfg.translate.local_model_id})…`
      );
      const srv = await invoke<LocalServerStatus>("start_local_server", {
        llamaServerBin: "",
        modelId: cfg.translate.local_model_id,
      });
      setLocalServer(srv);
      setDlProgress((prev) => {
        const copy = { ...prev };
        delete copy["llama-server-runtime"];
        delete copy[cfg.translate.local_model_id];
        return copy;
      });
      await refreshModels();
      notify("info", `Offline translation engine ready`);
    } catch (e) {
      notify("err", String(e));
    } finally {
      setStartingEngine(false);
    }
  };

  const handleStopLocalServer = async () => {
    if (!IS_TAURI) return;
    const srv = await invoke<LocalServerStatus>("stop_local_server");
    setLocalServer(srv);
    notify("info", "llama-server stopped");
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
      notify("err", String(e));
    }
  };

  const handleInstallOfflineStack = async (modelIds: string[], label: string) => {
    if (!IS_TAURI || !cfg || installingStack) return;
    setInstallingStack(true);
    try {
      const installedSet = new Set(models.filter((m) => m.installed).map((m) => m.entry.id));
      const missing = modelIds.filter((id) => !installedSet.has(id));
      for (const id of missing) {
        notify("info", `Downloading ${id} (${label})…`);
        await invoke("download_model_cmd", { modelId: id });
        setDlProgress((prev) => {
          const copy = { ...prev };
          delete copy[id];
          return copy;
        });
      }

      const sttId = modelIds.find((id) => id.startsWith("qwen3-asr")) ?? "qwen3-asr-0.6b";
      const translateId =
        modelIds.find((id) => id.endsWith("q4_k_m")) ?? "qwen3-0.6b-q4_k_m";
      const nextCfg: AppConfig = {
        ...cfg,
        stt: {
          ...cfg.stt,
          backend: "local_qwen3_asr",
          local_model_id: sttId,
        },
        vision: {
          ...cfg.vision,
          backend: "local_paddle_ocr",
        },
        translate: {
          ...cfg.translate,
          enabled: true,
          backend: "local_llama_server",
          local_model_id: translateId,
        },
      };
      await updateConfig(nextCfg);

      try {
        const srv = await invoke<LocalServerStatus>("start_local_server", {
          llamaServerBin: "",
          modelId: translateId,
        });
        setLocalServer(srv);
        setDlProgress((prev) => {
          const copy = { ...prev };
          delete copy["llama-server-runtime"];
          return copy;
        });
      } catch (e) {
        notify("err", String(e));
      }

      await refreshModels();
      notify("info", `${label} ready — full offline STT, OCR & Translation active`);
    } catch (e) {
      notify("err", String(e));
    } finally {
      setInstallingStack(false);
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
    setTimeout(() => setCopiedId(null), 1300);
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

  const listenFeed = useMemo(
    () => speechFeed.filter((f) => f.speaker === "unknown"),
    [speechFeed]
  );

  const conversationFeed = useMemo(
    () => speechFeed.filter((f) => f.speaker === "person1" || f.speaker === "person2"),
    [speechFeed]
  );

  const visionFeed = useMemo(
    () =>
      feed.filter((f): f is Extract<FeedItem, { modality: "vision" }> => f.modality === "vision"),
    [feed]
  );

  const activeTargetLabel = useMemo(() => {
    if (!cfg) return "Primary Display";
    const v = cfg.isolation.visual_target;
    if (v?.kind === "window") return v.process_name;
    if (v?.kind === "monitor") return v.name.replace("\\\\.\\", "");
    if (v?.kind === "region") return `${v.rect.width}×${v.rect.height}`;
    return "Primary Display";
  }, [cfg]);

  if (!cfg) {
    return (
      <div className="flex items-center justify-center min-h-[100dvh] bg-[#0A0A0B] text-[#8B8B90] text-sm">
        Starting BabelLens…
      </div>
    );
  }

  const isListenActive = status.audio_running && !status.conversation_running;
  const isAndroid = status.platform === "android";
  const arrowGlyph = isRtl ? "←" : "→";
  const viewLabel =
    view === "listen"
      ? t("listen")
      : view === "conversation"
        ? t("conversation")
        : view === "lens"
          ? t("lens")
          : t("preferences");

  return (
    <div
      dir={isRtl ? "rtl" : "ltr"}
      className="flex flex-col md:flex-row h-[100dvh] bg-[#0A0A0B] text-[#F4F3F0] overflow-hidden select-none"
    >
      {/* Mobile Top Safe-Area Brand Strip */}
      <div className="md:hidden shrink-0 bg-[#0F0F11] border-b border-white/[0.06] px-4 pt-[max(env(safe-area-inset-top),32px)] pb-2.5 flex items-center justify-between">
        <div className="flex items-center gap-2.5">
          <ZigguratMark />
          <span className="text-[15px] font-semibold tracking-[-0.02em] text-[#F4F3F0]">
            BabelLens
          </span>
          <span className="text-[10px] font-mono-num text-[#6E6E75] tracking-tight">
            v{pkg.version}
          </span>
        </div>
        <span className="text-[11px] font-mono-num text-[#6E6E75] uppercase">
          {viewLabel}
        </span>
      </div>

      {/* Slim Arc / Linear Left Rail (Desktop, collapsible) */}
      <aside
        className={`hidden md:flex shrink-0 bg-[#0F0F11] flex-col justify-between py-5 transition-all duration-150 ${
          sidebarCollapsed ? "w-[60px] px-2 items-center" : "w-[208px] px-3"
        }`}
      >
        <div className="space-y-6 w-full">
          {/* Ziggurat Brand Mark + Collapse Toggle */}
          <div
            className={`flex items-center ${
              sidebarCollapsed ? "flex-col gap-3" : "justify-between gap-2 px-2.5"
            }`}
          >
            <div
              className="flex items-center gap-2.5 min-w-0"
              title={`BabelLens v${pkg.version}`}
            >
              <ZigguratMark />
              {!sidebarCollapsed && (
                <div className="flex flex-col leading-tight min-w-0">
                  <span className="text-[15px] font-semibold tracking-[-0.02em] text-[#F4F3F0] truncate">
                    BabelLens
                  </span>
                  <span className="text-[10px] font-mono-num text-[#6E6E75] leading-none mt-0.5">
                    v{pkg.version}
                  </span>
                </div>
              )}
            </div>
            <button
              onClick={() => setSidebarCollapsed((c) => !c)}
              className="shrink-0 p-1 rounded-md text-[#6E6E75] hover:text-[#F4F3F0] hover:bg-white/[0.05] transition cursor-pointer"
              title={sidebarCollapsed ? "Expand sidebar" : "Minimize sidebar"}
            >
              <SidebarSimple size={15} />
            </button>
          </div>

          {/* 4 Clear Destinations */}
          <nav className="space-y-0.5 w-full">
            {(
              [
                { id: "listen", label: t("listen"), icon: Headphones },
                { id: "conversation", label: t("conversation"), icon: ChatsCircle },
                { id: "lens", label: t("lens"), icon: Aperture },
                { id: "preferences", label: t("preferences"), icon: SlidersHorizontal },
              ] as const
            ).map(({ id, label, icon: Icon }) => {
              const active = view === id;
              return (
                <button
                  key={id}
                  onClick={() => setView(id)}
                  title={label}
                  className={`w-full flex items-center rounded-lg text-[13px] transition cursor-pointer ${
                    sidebarCollapsed ? "justify-center py-2.5 px-0" : "gap-2.5 px-2.5 py-2"
                  } ${
                    active
                      ? "bg-[#1A1A1E] text-[#F4F3F0] font-medium"
                      : "text-[#8B8B90] hover:text-[#F4F3F0] hover:bg-white/[0.03]"
                  }`}
                >
                  <Icon
                    size={16}
                    weight={active ? "fill" : "regular"}
                    className={active ? "text-[#D95D39]" : "text-[#6E6E75]"}
                  />
                  {!sidebarCollapsed && label}
                </button>
              );
            })}
          </nav>
        </div>

        {/* Quiet Bottom Utility Strip */}
        {sidebarCollapsed ? (
          <div className="flex flex-col items-center gap-1.5 pt-4 border-t border-white/[0.06] w-full">
            <button
              onClick={() =>
                updateConfig({
                  ...cfg,
                  window: { ...cfg.window, hide_from_capture: !cfg.window.hide_from_capture },
                })
              }
              className={`w-9 h-8 rounded-md flex items-center justify-center transition cursor-pointer ${
                cfg.window.hide_from_capture
                  ? "bg-[#D95D39]/20 text-[#F28C6E]"
                  : "bg-[#18181C] hover:bg-[#222228] text-[#9E9EA6]"
              }`}
              title="Toggle Stealth (Hide from OBS, Zoom, Meet, VooV)"
            >
              {cfg.window.hide_from_capture ? <EyeSlash size={15} /> : <Eye size={15} />}
            </button>
            <button
              onClick={() => {
                const isGlass = cfg.window.always_on_top && cfg.window.opacity < 0.95;
                updateConfig({
                  ...cfg,
                  window: {
                    ...cfg.window,
                    always_on_top: !isGlass,
                    opacity: isGlass ? 1.0 : 0.72,
                  },
                });
              }}
              className={`w-9 h-8 rounded-md text-[10px] font-mono-num font-medium flex items-center justify-center transition cursor-pointer ${
                cfg.window.always_on_top && cfg.window.opacity < 0.95
                  ? "bg-[#D95D39]/20 text-[#F28C6E]"
                  : "bg-[#18181C] hover:bg-[#222228] text-[#9E9EA6]"
              }`}
              title="Toggle See-Through Glass + Always on Top"
            >
              {Math.round(cfg.window.opacity * 100)}%
            </button>
          </div>
        ) : (
        <div className="px-2.5 space-y-2.5 pt-4 border-t border-white/[0.06]">
          <div className="flex items-center justify-between text-[11px] text-[#6E6E75]">
            <span>{t("target")}</span>
            <span
              className="font-mono-num text-[#B4B4BA] truncate max-w-[110px]"
              title={activeTargetLabel}
            >
              {activeTargetLabel}
            </span>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              onClick={() =>
                updateConfig({
                  ...cfg,
                  window: { ...cfg.window, hide_from_capture: !cfg.window.hide_from_capture },
                })
              }
              className={`flex-1 py-1.5 rounded-md text-[11px] font-medium transition cursor-pointer active:scale-[0.98] ${
                cfg.window.hide_from_capture
                  ? "bg-[#D95D39]/20 text-[#F28C6E]"
                  : "bg-[#18181C] hover:bg-[#222228] text-[#9E9EA6]"
              }`}
              title="Hide BabelLens from OBS, Zoom, Google Meet, VooV, Discord"
            >
              {cfg.window.hide_from_capture ? t("hidden") : t("stealth")}
            </button>
            <button
              onClick={() => {
                const isGlass = cfg.window.always_on_top && cfg.window.opacity < 0.95;
                updateConfig({
                  ...cfg,
                  window: {
                    ...cfg.window,
                    always_on_top: !isGlass,
                    opacity: isGlass ? 1.0 : 0.72,
                  },
                });
              }}
              className={`flex-1 py-1.5 rounded-md text-[11px] font-medium transition cursor-pointer active:scale-[0.98] ${
                cfg.window.always_on_top && cfg.window.opacity < 0.95
                  ? "bg-[#D95D39]/20 text-[#F28C6E]"
                  : "bg-[#18181C] hover:bg-[#222228] text-[#9E9EA6]"
              }`}
              title="See-through BabelLens window floating above other apps (configurable opacity + Always on Top)"
            >
              {cfg.window.always_on_top && cfg.window.opacity < 0.95 ? t("glassOn") : t("glass")}
            </button>
          </div>
          {cfg.window.always_on_top && cfg.window.opacity < 0.95 && (
            <div className="flex items-center gap-2 pt-0.5">
              <input
                type="range"
                min={30}
                max={95}
                value={Math.round(cfg.window.opacity * 100)}
                onChange={(e) =>
                  updateConfig({
                    ...cfg,
                    window: { ...cfg.window, opacity: Number(e.target.value) / 100 },
                  })
                }
                className="flex-1 h-1 accent-[#D95D39]"
                title="Adjust Glass opacity"
              />
              <span className="text-[10px] font-mono-num text-[#8B8B90] w-7 text-end">
                {Math.round(cfg.window.opacity * 100)}%
              </span>
            </div>
          )}
          <div className="flex items-center gap-1.5">
            <button
              onClick={handleCaptureOnce}
              className="flex-1 py-1.5 rounded-md text-[12px] font-medium bg-[#18181C] hover:bg-[#222228] text-[#E4E3DF] transition cursor-pointer active:scale-[0.98]"
              title="Snip target (Ctrl+Shift+T)"
            >
              {t("snip")}
            </button>
            <button
              onClick={handleToggleOverlay}
              className={`flex-1 py-1.5 rounded-md text-[12px] font-medium transition cursor-pointer active:scale-[0.98] ${
                overlayVisible
                  ? "bg-[#D95D39]/20 text-[#F28C6E]"
                  : "bg-[#18181C] hover:bg-[#222228] text-[#9E9EA6]"
              }`}
              title="Toggle overlay (Ctrl+Shift+O)"
            >
              {t("overlay")}
            </button>
          </div>
        </div>
        )}
      </aside>

      {/* Main Stage */}
      <main className="flex-1 flex flex-col min-w-0 bg-[#0A0A0B] overflow-hidden relative">
        {notice && (
          <div
            role="status"
            aria-live="polite"
            /* Bottom placement + pointer-events-none: a toast must never swallow clicks on the
               header buttons (E2E 2026-12-15: it covered "Snip Once" after picking a window). */
            className={`pointer-events-none absolute bottom-6 end-6 z-50 max-w-[min(28rem,calc(100%-3rem))] px-3.5 py-2 rounded-lg text-xs font-medium backdrop-blur-md transition ${
              notice.kind === "err"
                ? "bg-[#2A1412]/95 text-[#FCA5A5] border border-[#5B211C]"
                : "bg-[#18181C]/95 text-[#E4E3DF] border border-white/10"
            }`}
          >
            {notice.text}
          </div>
        )}

        {/* ============================= 1. LISTEN (SINGLE SOURCE) ============================= */}
        {view === "listen" && (
          <div className="flex-1 flex flex-col min-h-0">
            <header className="min-h-14 shrink-0 px-4 md:px-8 py-2.5 border-b border-white/[0.06] flex flex-wrap items-center justify-between gap-2.5">
              <div className="flex flex-wrap items-center gap-2 min-w-0">
                {/* Single Audio Source Selector */}
                {!isAndroid ? (
                  <>
                    <SelectMenu
                      ariaLabel="Audio input source"
                      searchable
                      searchPlaceholder="Search audio sources…"
                      align="start"
                      triggerClassName="px-2.5 py-1.5 max-w-[200px] text-[#E4E3DF]"
                      menuClassName="w-72"
                      value={
                        cfg.isolation.audio_target.kind === "process_loopback"
                          ? `pid:${cfg.isolation.audio_target.pid}`
                          : cfg.isolation.audio_target.kind
                      }
                      placeholder={
                        cfg.isolation.audio_target.kind === "process_loopback"
                          ? cfg.isolation.audio_target.process_name
                          : undefined
                      }
                      onChange={(v) => {
                        let audio_target = cfg.isolation.audio_target;
                        if (v === "microphone") audio_target = { kind: "microphone", device_name: null };
                        else if (v === "system_loopback") audio_target = { kind: "system_loopback" };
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
                      options={[
                        { value: "microphone", label: t("microphone") },
                        { value: "system_loopback", label: t("allSystemAudio") },
                        ...(cfg.isolation.audio_target.kind === "process_loopback"
                          ? (() => {
                              const target = cfg.isolation.audio_target;
                              return processes.some((p) => p.pid === target.pid)
                                ? []
                                : [
                                    {
                                      value: `pid:${target.pid}`,
                                      label: target.process_name,
                                      group: "Isolated App (.exe)",
                                    },
                                  ];
                            })()
                          : []),
                        ...processes.map((p) => ({
                          value: `pid:${p.pid}`,
                          label: p.name,
                          group: "Isolated App (.exe)",
                        })),
                      ]}
                    />

                    <button
                      onClick={refreshTargets}
                      className="p-1.5 rounded-md text-[#6E6E75] hover:text-[#F4F3F0] cursor-pointer"
                      title="Refresh audio apps"
                    >
                      <ArrowClockwise size={13} />
                    </button>

                    <span className="hidden sm:inline-block h-4 w-px bg-white/10 mx-1" />
                  </>
                ) : (
                  <span className="px-2.5 py-1 rounded-lg bg-[#141417] text-xs text-[#B4B4BA]">
                    {t("microphone")}
                  </span>
                )}

                <div className="flex items-center gap-1.5 flex-wrap">
                  <LanguagePicker
                    value={cfg.source_language}
                    onChange={(code) => updateConfig({ ...cfg, source_language: code })}
                    allowAuto
                    searchPlaceholder={t("searchLanguages")}
                    noMatchLabel={t("noMatch")}
                    autoDetectLabel={t("autoDetect")}
                  />
                  <span className="text-[#5C5C62] text-xs">{arrowGlyph}</span>
                  <LanguagePicker
                    value={cfg.target_language}
                    onChange={(code) => updateConfig({ ...cfg, target_language: code })}
                    searchPlaceholder={t("searchLanguages")}
                    noMatchLabel={t("noMatch")}
                  />
                </div>
              </div>

              <div className="flex items-center gap-3">
                {listenFeed.length > 0 && (
                  <button
                    onClick={() => {
                      if (IS_TAURI) invoke("clear_history", { scope: "listen" });
                      setFeed((prev) =>
                        prev.filter((f) => !(f.modality === "speech" && f.speaker === "unknown"))
                      );
                    }}
                    className="text-xs text-[#6E6E75] hover:text-[#F4F3F0] cursor-pointer"
                  >
                    {t("clear")}
                  </button>
                )}
                <button
                  onClick={toggleListen}
                  className={`px-4 py-1.5 rounded-lg text-xs font-medium whitespace-nowrap transition cursor-pointer active:scale-[0.98] ${
                    isListenActive
                      ? "bg-[#222228] text-[#F4F3F0] hover:bg-[#2C2C34]"
                      : "bg-[#D95D39] hover:bg-[#E56A46] text-white"
                  }`}
                >
                  {isListenActive ? t("stopListening") : t("startListening")}
                </button>
              </div>
            </header>

            {isAndroid && !androidMicOk && (
              <div className="px-4 py-2.5 bg-[#2A1412]/80 border-b border-[#5B211C] flex flex-wrap items-center justify-between gap-2 text-xs">
                <span className="text-[#FCA5A5]">{t("micPermissionRequired")}</span>
                <div className="flex items-center gap-2">
                  <button
                    onClick={() => window.BabelAndroid?.requestAudioPermission?.()}
                    className="px-2.5 py-1 rounded-md bg-[#D95D39] text-white font-medium cursor-pointer"
                  >
                    {t("allowMic")}
                  </button>
                  <button
                    onClick={() => window.BabelAndroid?.openAppSettings?.()}
                    className="px-2.5 py-1 rounded-md bg-[#18181C] text-[#E4E3DF] font-medium cursor-pointer"
                  >
                    {t("appSettings")}
                  </button>
                </div>
              </div>
            )}

            {isListenActive && (
              <div className="h-[2px] w-full bg-white/[0.04]">
                <div
                  className="h-full bg-[#D95D39] transition-all duration-75"
                  style={{ width: `${Math.max(4, audioLevels.listen)}%` }}
                />
              </div>
            )}

            <div className="flex-1 overflow-y-auto px-4 md:px-8 py-6 md:py-8 select-text">
              <div className="max-w-2xl mx-auto h-full flex flex-col">
                {listenFeed.length === 0 ? (
                  <div className="my-auto flex flex-col items-center text-center py-16">
                    <ZigguratMark size="lg" />
                    <h2 className="mt-6 text-lg font-medium tracking-[-0.02em] text-[#F4F3F0]">
                      {t("listenHeroTitle")}
                    </h2>
                    <p className="mt-2 text-[13px] text-[#8B8B90] max-w-sm leading-relaxed">
                      {t("listenHeroDesc")}
                    </p>
                  </div>
                ) : (
                  <div className="divide-y divide-white/[0.06]">
                    {listenFeed.map((item) => (
                      <article key={item.id} className="py-5 first:pt-0 group space-y-1.5">
                        <div className="flex items-center justify-between text-[11px] text-[#6E6E75]">
                          <div className="flex items-center gap-2">
                            {item.source_language && (
                              <span className="text-[#D95D39] font-medium">
                                {cfg.source_language === "auto"
                                  ? `Detected · ${item.source_language}`
                                  : item.source_language}
                              </span>
                            )}
                            <span className="font-mono-num">{item.stt_provider}</span>
                          </div>
                          <div className="flex items-center gap-2.5 font-mono-num">
                            <span>{item.latency.total_ms}ms</span>
                            <button
                              onClick={() =>
                                speakText(
                                  item.translation || item.transcript,
                                  item.translation ? item.target_language : "auto"
                                )
                              }
                              className="opacity-60 sm:opacity-0 group-hover:opacity-100 hover:text-[#F4F3F0] transition cursor-pointer"
                              title="Speak out loud (TTS)"
                            >
                              <SpeakerHigh size={13} />
                            </button>
                            <button
                              onClick={() =>
                                copyText(item.id, item.translation || item.transcript)
                              }
                              className="opacity-60 sm:opacity-0 group-hover:opacity-100 hover:text-[#F4F3F0] transition cursor-pointer"
                              title={t("copy")}
                            >
                              {copiedId === item.id ? <Check size={12} /> : <Copy size={12} />}
                            </button>
                          </div>
                        </div>
                        <p className="text-[13px] text-[#8B8B90] leading-relaxed">
                          {item.transcript}
                        </p>
                        {item.translation && (
                          <p className="text-[16px] text-[#F4F3F0] font-medium tracking-[-0.01em] leading-snug">
                            {item.translation}
                          </p>
                        )}
                      </article>
                    ))}
                  </div>
                )}
              </div>
            </div>
          </div>
        )}

        {/* ============================= 2. CONVERSATION (PERSON 1 <-> 2) ============================= */}
        {view === "conversation" && (
          <div className="flex-1 flex flex-col min-h-0">
            <header className="min-h-14 shrink-0 px-4 md:px-8 py-2.5 border-b border-white/[0.06] flex flex-wrap items-center justify-between gap-2.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <LanguagePicker
                  labelPrefix={t("person1")}
                  value={cfg.conversation.person1_language}
                  onChange={(code) =>
                    updateConfig({
                      ...cfg,
                      conversation: { ...cfg.conversation, person1_language: code },
                    })
                  }
                  searchPlaceholder={t("searchLanguages")}
                  noMatchLabel={t("noMatch")}
                />
                <button
                  onClick={swapConversationLanguages}
                  className="p-1.5 rounded-md text-[#6E6E75] hover:text-[#F4F3F0] hover:bg-white/[0.05] transition cursor-pointer"
                  title="Swap languages"
                >
                  <ArrowsLeftRight size={14} />
                </button>
                <LanguagePicker
                  labelPrefix={t("person2")}
                  value={cfg.conversation.person2_language}
                  onChange={(code) =>
                    updateConfig({
                      ...cfg,
                      conversation: { ...cfg.conversation, person2_language: code },
                    })
                  }
                  searchPlaceholder={t("searchLanguages")}
                  noMatchLabel={t("noMatch")}
                />
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <button
                  onClick={() => setFaceToFace((v) => !v)}
                  className={`px-2.5 py-1.5 rounded-lg text-xs font-medium flex items-center gap-1.5 transition cursor-pointer ${
                    faceToFace
                      ? "bg-[#D95D39]/20 text-[#F28C6E]"
                      : "bg-[#141417] text-[#9E9EA6] hover:text-[#F4F3F0]"
                  }`}
                  title="Face-to-Face split view (flips top side 180° in portrait or side-by-side in landscape)"
                >
                  <SplitVertical size={14} />
                  {faceToFace ? t("exitSplit") : t("faceToFace")}
                </button>

                {!isAndroid && (
                  <div className="flex items-center bg-[#141417] rounded-lg p-0.5 text-[11px]">
                    <button
                      onClick={() =>
                        updateConfig({
                          ...cfg,
                          conversation: { ...cfg.conversation, dual_channel_windows: true },
                        })
                      }
                      className={`px-2.5 py-1 rounded-md font-medium transition cursor-pointer ${
                        cfg.conversation.dual_channel_windows
                          ? "bg-[#222228] text-[#F4F3F0]"
                          : "text-[#6E6E75] hover:text-[#B4B4BA]"
                      }`}
                    >
                      {t("callMode")}
                    </button>
                    <button
                      onClick={() =>
                        updateConfig({
                          ...cfg,
                          conversation: { ...cfg.conversation, dual_channel_windows: false },
                        })
                      }
                      className={`px-2.5 py-1 rounded-md font-medium transition cursor-pointer ${
                        !cfg.conversation.dual_channel_windows
                          ? "bg-[#222228] text-[#F4F3F0]"
                          : "text-[#6E6E75] hover:text-[#B4B4BA]"
                      }`}
                    >
                      {t("inPersonMode")}
                    </button>
                  </div>
                )}

                {conversationFeed.length > 0 && (
                  <button
                    onClick={() => {
                      if (IS_TAURI) invoke("clear_history", { scope: "conversation" });
                      setFeed((prev) =>
                        prev.filter(
                          (f) =>
                            !(
                              f.modality === "speech" &&
                              (f.speaker === "person1" || f.speaker === "person2")
                            )
                        )
                      );
                    }}
                    className="text-xs text-[#6E6E75] hover:text-[#F4F3F0] px-1.5 cursor-pointer"
                  >
                    {t("clear")}
                  </button>
                )}

                <button
                  onClick={toggleConversation}
                  className={`px-4 py-1.5 rounded-lg text-xs font-medium whitespace-nowrap transition cursor-pointer active:scale-[0.98] ${
                    status.conversation_running
                      ? "bg-[#222228] text-[#F4F3F0] hover:bg-[#2C2C34]"
                      : "bg-[#D95D39] hover:bg-[#E56A46] text-white"
                  }`}
                >
                  {status.conversation_running ? t("stop") : t("startConversation")}
                </button>
              </div>
            </header>

            {/* Clear Mode Bar */}
            <div className="px-4 md:px-8 py-2 border-b border-white/[0.04] bg-[#0D0D0F] flex flex-wrap items-center justify-between gap-2 text-[11px] text-[#8B8B90]">
              {!isAndroid && cfg.conversation.dual_channel_windows ? (
                <span>
                  <strong className="text-[#E4E3DF] font-medium">{t("callMode")}:</strong>{" "}
                  {t("microphone")} {arrowGlyph} {cfg.conversation.person1_name} · Isolated App (
                  {activeTargetLabel}) {arrowGlyph} {cfg.conversation.person2_name}
                </span>
              ) : (
                <div className="flex flex-wrap items-center justify-between w-full gap-2">
                  <label className="flex items-center gap-2 cursor-pointer text-[#E4E3DF]">
                    <input
                      type="checkbox"
                      checked={cfg.conversation.auto_detect_speaker}
                      onChange={(e) =>
                        updateConfig({
                          ...cfg,
                          conversation: {
                            ...cfg.conversation,
                            auto_detect_speaker: e.target.checked,
                          },
                        })
                      }
                      className="accent-[#D95D39]"
                    />
                    <span>{t("autoDetectSpeaker")}</span>
                  </label>
                  {!cfg.conversation.auto_detect_speaker && (
                    <div className="flex items-center gap-1.5">
                      <button
                        onClick={() => {
                          setConvSpeaker("person1");
                          updateConfig({
                            ...cfg,
                            conversation: { ...cfg.conversation, active_speaker: "person1" },
                          });
                        }}
                        className={`px-2.5 py-0.5 rounded-md font-medium cursor-pointer ${
                          cfg.conversation.active_speaker === "person1"
                            ? "bg-[#D95D39] text-white"
                            : "bg-[#18181C] text-[#8B8B90]"
                        }`}
                      >
                        {t("person1")}
                      </button>
                      <button
                        onClick={() => {
                          setConvSpeaker("person2");
                          updateConfig({
                            ...cfg,
                            conversation: { ...cfg.conversation, active_speaker: "person2" },
                          });
                        }}
                        className={`px-2.5 py-0.5 rounded-md font-medium cursor-pointer ${
                          cfg.conversation.active_speaker === "person2"
                            ? "bg-[#D95D39] text-white"
                            : "bg-[#18181C] text-[#8B8B90]"
                        }`}
                      >
                        {t("person2")}
                      </button>
                    </div>
                  )}
                </div>
              )}
            </div>

            {status.conversation_running && (
              <div className="h-[2px] w-full bg-white/[0.04]">
                <div
                  className="h-full bg-[#D95D39] transition-all duration-75"
                  style={{ width: `${Math.max(4, Math.max(audioLevels.p1, audioLevels.p2))}%` }}
                />
              </div>
            )}

            {faceToFace ? (
              <div className="flex-1 flex flex-col landscape:flex-row md:flex-row min-h-0 divide-y landscape:divide-y-0 landscape:divide-x md:divide-y-0 md:divide-x divide-white/[0.08] select-text">
                {(() => {
                  const latestForP2 = conversationFeed.find((t) => t.speaker === "person1");
                  const latestForP1 = conversationFeed.find((t) => t.speaker === "person2");
                  return (
                    <>
                      <div className="flex-1 flex flex-col justify-between p-5 bg-[#0D0D0F] rotate-180 landscape:rotate-0 md:rotate-0 min-h-0 overflow-y-auto">
                        <div className="flex items-center justify-between text-xs text-[#8B8B90]">
                          <span className="font-medium text-[#F4F3F0]">
                            {cfg.conversation.person2_name} ·{" "}
                            <span className="text-[#D95D39] uppercase">
                              {cfg.conversation.person2_language}
                            </span>
                          </span>
                          {latestForP2 && (
                            <button
                              onClick={() =>
                                speakText(
                                  latestForP2.translation || latestForP2.transcript,
                                  cfg.conversation.person2_language
                                )
                              }
                              className="p-1.5 rounded-md bg-[#18181C] text-[#E4E3DF] cursor-pointer"
                              title="Speak out loud"
                            >
                              <SpeakerHigh size={14} />
                            </button>
                          )}
                        </div>
                        <div className="my-auto py-4 text-center space-y-2">
                          <p className="text-xl sm:text-2xl font-medium text-[#F4F3F0] leading-snug">
                            {latestForP2
                              ? latestForP2.translation || latestForP2.transcript
                              : t("waitingForPerson1")}
                          </p>
                          {latestForP2?.translation && (
                            <p className="text-xs text-[#6E6E75]">{latestForP2.transcript}</p>
                          )}
                        </div>
                        <div className="flex justify-center">
                          <button
                            onClick={toggleConversation}
                            className={`px-5 py-2 rounded-full text-xs font-medium cursor-pointer ${
                              status.conversation_running
                                ? "bg-[#222228] text-[#F4F3F0]"
                                : "bg-[#D95D39] text-white"
                            }`}
                          >
                            {status.conversation_running ? t("listeningAuto") : t("tapToSpeak")}
                          </button>
                        </div>
                      </div>

                      <div className="flex-1 flex flex-col justify-between p-5 bg-[#0A0A0B] min-h-0 overflow-y-auto">
                        <div className="flex items-center justify-between text-xs text-[#8B8B90]">
                          <span className="font-medium text-[#F4F3F0]">
                            {cfg.conversation.person1_name} ·{" "}
                            <span className="text-[#D95D39] uppercase">
                              {cfg.conversation.person1_language}
                            </span>
                          </span>
                          {latestForP1 && (
                            <button
                              onClick={() =>
                                speakText(
                                  latestForP1.translation || latestForP1.transcript,
                                  cfg.conversation.person1_language
                                )
                              }
                              className="p-1.5 rounded-md bg-[#18181C] text-[#E4E3DF] cursor-pointer"
                              title="Speak out loud"
                            >
                              <SpeakerHigh size={14} />
                            </button>
                          )}
                        </div>
                        <div className="my-auto py-4 text-center space-y-2">
                          <p className="text-xl sm:text-2xl font-medium text-[#F4F3F0] leading-snug">
                            {latestForP1
                              ? latestForP1.translation || latestForP1.transcript
                              : t("waitingForPerson2")}
                          </p>
                          {latestForP1?.translation && (
                            <p className="text-xs text-[#6E6E75]">{latestForP1.transcript}</p>
                          )}
                        </div>
                        <div className="flex justify-center">
                          <button
                            onClick={toggleConversation}
                            className={`px-5 py-2 rounded-full text-xs font-medium cursor-pointer ${
                              status.conversation_running
                                ? "bg-[#222228] text-[#F4F3F0]"
                                : "bg-[#D95D39] text-white"
                            }`}
                          >
                            {status.conversation_running ? t("listeningAuto") : t("tapToSpeak")}
                          </button>
                        </div>
                      </div>
                    </>
                  );
                })()}
              </div>
            ) : (
            <div className="flex-1 overflow-y-auto px-4 md:px-8 py-6 md:py-8 select-text">
              <div className="max-w-2xl mx-auto h-full flex flex-col">
                {conversationFeed.length === 0 ? (
                  <div className="my-auto flex flex-col items-center text-center py-16">
                    <ZigguratMark size="lg" />
                    <h2 className="mt-6 text-lg font-medium tracking-[-0.02em] text-[#F4F3F0]">
                      {t("convHeroTitle")}
                    </h2>
                    <p className="mt-2 text-[13px] text-[#8B8B90] max-w-sm leading-relaxed">
                      {isAndroid ? t("mobileConvHeroDesc") : t("convHeroDesc")}
                    </p>
                  </div>
                ) : (
                  <div className="space-y-6 pb-8">
                    {[...conversationFeed].reverse().map((turn) => {
                      const isP1 = turn.speaker === "person1";
                      return (
                        <div
                          key={turn.id}
                          className={`group flex flex-col ${isP1 ? "items-end" : "items-start"}`}
                        >
                          <div
                            className={`max-w-[82%] ${
                              isP1
                                ? "bg-[#151518] border-e-2 border-[#D95D39] rounded-s-xl rounded-te-xl px-4 py-3 text-end"
                                : "ps-3 border-s border-white/15 py-0.5 text-start"
                            }`}
                          >
                            <div
                              className={`flex items-center gap-2 text-[11px] text-[#6E6E75] mb-1 ${
                                isP1 ? "justify-end" : "justify-start"
                              }`}
                            >
                              <span className="font-medium text-[#9E9EA6]">
                                {turn.speaker_label}
                              </span>
                              {turn.source_language && (
                                <span className="text-[#D95D39]">{turn.source_language}</span>
                              )}
                              <span className="font-mono-num opacity-0 group-hover:opacity-100 transition">
                                {turn.latency.total_ms}ms
                              </span>
                              <button
                                onClick={() =>
                                  copyText(turn.id, turn.translation || turn.transcript)
                                }
                                className="opacity-0 group-hover:opacity-100 hover:text-[#F4F3F0] transition cursor-pointer"
                                title={t("copy")}
                              >
                                {copiedId === turn.id ? <Check size={12} /> : <Copy size={12} />}
                              </button>
                            </div>
                            <p className="text-[13px] text-[#8B8B90] leading-relaxed">
                              {turn.transcript}
                            </p>
                            {turn.translation && (
                              <p className="mt-1 text-[16px] text-[#F4F3F0] font-medium tracking-[-0.01em] leading-snug">
                                {turn.translation}
                              </p>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            </div>
            )}

            {!faceToFace && (
            <div className="shrink-0 px-3 sm:px-4 md:px-8 pb-4 md:pb-6 pt-2 w-full max-w-full min-w-0">
              <div className="w-full max-w-2xl mx-auto min-w-0 bg-[#141417] border border-white/[0.08] focus-within:border-white/[0.18] rounded-xl px-2 py-1.5 flex items-center gap-1.5 sm:gap-2 transition overflow-hidden">
                <div className="flex items-center bg-[#0A0A0B] rounded-lg p-0.5 shrink-0">
                  <button
                    onClick={() => setConvSpeaker("person1")}
                    className={`px-2 sm:px-2.5 py-1 rounded-md text-xs sm:text-[11px] font-medium transition cursor-pointer shrink-0 whitespace-nowrap ${
                      convSpeaker === "person1"
                        ? "bg-[#222228] text-[#F4F3F0]"
                        : "text-[#6E6E75] hover:text-[#B4B4BA]"
                    }`}
                  >
                    {t("person1")}
                  </button>
                  <button
                    onClick={() => setConvSpeaker("person2")}
                    className={`px-2 sm:px-2.5 py-1 rounded-md text-xs sm:text-[11px] font-medium transition cursor-pointer shrink-0 whitespace-nowrap ${
                      convSpeaker === "person2"
                        ? "bg-[#222228] text-[#F4F3F0]"
                        : "text-[#6E6E75] hover:text-[#B4B4BA]"
                    }`}
                  >
                    {t("person2")}
                  </button>
                </div>

                <input
                  value={convDraft}
                  onChange={(e) => setConvDraft(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && handleSendConversation()}
                  placeholder={`${t("writeAs")} ${
                    convSpeaker === "person1"
                      ? cfg.conversation.person1_name
                      : cfg.conversation.person2_name
                  }…`}
                  className="min-w-0 flex-1 bg-transparent text-[13px] text-[#F4F3F0] placeholder:text-[#5C5C62] px-1.5 sm:px-2 py-1.5 focus:outline-none"
                />

                <button
                  onClick={handleSendConversation}
                  className="p-2 rounded-lg bg-[#D95D39] hover:bg-[#E56A46] text-white transition cursor-pointer active:scale-[0.96] shrink-0"
                  title={t("send")}
                >
                  <PaperPlaneRight size={14} weight="fill" />
                </button>
              </div>
            </div>
            )}
          </div>
        )}

        {/* ============================= 3. LENS (SCREEN VISION) ============================= */}
        {view === "lens" && (
          <div className="flex-1 flex flex-col min-h-0">
            <header className="min-h-14 shrink-0 px-4 md:px-8 py-2.5 border-b border-white/[0.06] flex flex-wrap items-center justify-between gap-2.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <LanguagePicker
                  value={cfg.source_language}
                  onChange={(code) => updateConfig({ ...cfg, source_language: code })}
                  allowAuto
                  searchPlaceholder={t("searchLanguages")}
                  noMatchLabel={t("noMatch")}
                  autoDetectLabel={t("autoDetect")}
                />
                <span className="text-[#5C5C62] text-xs">{arrowGlyph}</span>
                <LanguagePicker
                  value={cfg.target_language}
                  onChange={(code) => updateConfig({ ...cfg, target_language: code })}
                  searchPlaceholder={t("searchLanguages")}
                  noMatchLabel={t("noMatch")}
                />
              </div>

              <div className="flex items-center gap-2">
                {isAndroid ? (
                  <>
                    <button
                      onClick={handleCaptureCamera}
                      className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-[#D95D39] hover:bg-[#E56A46] text-white text-xs font-medium transition cursor-pointer active:scale-[0.98]"
                    >
                      <Camera size={14} weight="fill" />
                      {t("cameraLens")}
                    </button>
                    <button
                      onClick={handlePickGallery}
                      className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-[#18181C] hover:bg-[#222228] text-[#E4E3DF] text-xs font-medium transition cursor-pointer active:scale-[0.98]"
                    >
                      <ImageIcon size={14} />
                      {t("galleryPhoto")}
                    </button>
                    <button
                      onClick={handleCaptureOnce}
                      className="px-3 py-1.5 rounded-lg bg-[#18181C] hover:bg-[#222228] text-[#E4E3DF] text-xs font-medium transition cursor-pointer active:scale-[0.98]"
                    >
                      {t("screenSnip")}
                    </button>
                  </>
                ) : (
                  <>
                    <button
                      onClick={toggleVision}
                      className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium transition cursor-pointer ${
                        status.vision_running
                          ? "bg-[#222228] text-[#F4F3F0]"
                          : "text-[#9E9EA6] hover:text-[#F4F3F0] hover:bg-white/[0.04]"
                      }`}
                    >
                      {status.vision_running ? <EyeSlash size={14} /> : <Eye size={14} />}
                      {status.vision_running ? t("stopWatch") : t("liveWatch")}
                    </button>
                    <button
                      onClick={handleCaptureOnce}
                      className="px-3.5 py-1.5 rounded-lg bg-[#D95D39] hover:bg-[#E56A46] text-white text-xs font-medium transition cursor-pointer active:scale-[0.98]"
                    >
                      {t("snipOnce")}
                    </button>
                  </>
                )}
              </div>
            </header>

            <div
              className={`flex-1 grid overflow-hidden ${
                isAndroid ? "grid-cols-1" : "grid-cols-1 md:grid-cols-[272px_1fr]"
              }`}
            >
              {!isAndroid && (
              <div className="border-e border-white/[0.06] p-5 overflow-y-auto space-y-6">
                <div className="space-y-2">
                  <div className="flex items-center justify-between">
                    <span className="text-[11px] uppercase tracking-[0.08em] text-[#6E6E75] font-medium">
                      {t("windows")} ({windows.length})
                    </span>
                    <button
                      onClick={refreshTargets}
                      className="text-[#6E6E75] hover:text-[#F4F3F0] cursor-pointer"
                    >
                      <ArrowClockwise size={13} />
                    </button>
                  </div>
                  <div className="relative">
                    <MagnifyingGlass
                      size={13}
                      className="text-[#5C5C62] absolute start-2.5 top-2.5"
                    />
                    <input
                      value={windowSearch}
                      onChange={(e) => setWindowSearch(e.target.value)}
                      placeholder={t("filterPlaceholder")}
                      className="w-full bg-[#141417] rounded-lg ps-8 pe-2.5 py-1.5 text-xs text-[#F4F3F0] placeholder:text-[#5C5C62] focus:outline-none"
                    />
                  </div>
                  <div className="space-y-0.5 max-h-60 overflow-y-auto">
                    {filteredWindows.map((w) => {
                      const selected =
                        cfg.isolation.visual_target?.kind === "window" &&
                        cfg.isolation.visual_target.hwnd === w.hwnd;
                      return (
                        <button
                          key={w.hwnd}
                          onClick={() => selectWindowTarget(w)}
                          className={`w-full text-start px-2.5 py-2 rounded-lg transition cursor-pointer ${
                            selected
                              ? "bg-[#1A1A1E] text-[#F4F3F0]"
                              : "text-[#9E9EA6] hover:text-[#F4F3F0] hover:bg-white/[0.03]"
                          }`}
                        >
                          <div className="text-xs font-medium truncate flex items-center gap-1.5">
                            {selected && (
                              <span className="w-1.5 h-1.5 rounded-full bg-[#D95D39] shrink-0" />
                            )}
                            <span className="truncate">{w.title}</span>
                          </div>
                          <div className="text-[10px] text-[#5C5C62] font-mono-num mt-0.5">
                            {w.process_name} · {w.rect.width}×{w.rect.height}
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="space-y-2">
                  <span className="text-[11px] uppercase tracking-[0.08em] text-[#6E6E75] font-medium">
                    {t("displaysAndRegions")}
                  </span>
                  <div className="space-y-0.5">
                    {monitors.map((m) => {
                      const selected =
                        cfg.isolation.visual_target?.kind === "monitor" &&
                        cfg.isolation.visual_target.id === m.id;
                      return (
                        <button
                          key={m.id}
                          onClick={() => selectMonitorTarget(m)}
                          className={`w-full text-start px-2.5 py-1.5 rounded-lg text-xs font-mono-num flex items-center justify-between cursor-pointer ${
                            selected
                              ? "bg-[#1A1A1E] text-[#F4F3F0]"
                              : "text-[#8B8B90] hover:text-[#F4F3F0] hover:bg-white/[0.03]"
                          }`}
                        >
                          <span>{m.name.replace("\\\\.\\", "")}</span>
                          <span className="text-[10px] text-[#5C5C62]">
                            {m.rect.width}×{m.rect.height}
                          </span>
                        </button>
                      );
                    })}
                    <button
                      onClick={() => applyRegionPreset("subtitles")}
                      className="w-full text-start px-2.5 py-1.5 rounded-lg text-xs text-[#8B8B90] hover:text-[#F4F3F0] hover:bg-white/[0.03] cursor-pointer"
                    >
                      Bottom Subtitle Strip
                    </button>
                    <button
                      onClick={() => applyRegionPreset("center")}
                      className="w-full text-start px-2.5 py-1.5 rounded-lg text-xs text-[#8B8B90] hover:text-[#F4F3F0] hover:bg-white/[0.03] cursor-pointer"
                    >
                      Center Focus Box
                    </button>
                  </div>
                </div>
              </div>
              )}

              <div className="overflow-y-auto px-4 md:px-8 py-6 select-text">
                {photoLens ? (
                  <div className="max-w-3xl mx-auto space-y-5">
                    {/* Top mini bar: Translated / Original toggle + Re-translate + Clear */}
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        <div className="inline-flex items-center bg-[#141417] border border-white/[0.08] rounded-lg p-0.5 text-[11px]">
                          <button
                            onClick={() => setPhotoLensShowOriginal(false)}
                            className={`px-2.5 py-1 rounded-md font-medium transition cursor-pointer ${
                              !photoLensShowOriginal
                                ? "bg-[#D95D39] text-white"
                                : "text-[#8B8B90] hover:text-[#F4F3F0]"
                            }`}
                          >
                            {t("showTranslated")}
                          </button>
                          <button
                            onClick={() => setPhotoLensShowOriginal(true)}
                            className={`px-2.5 py-1 rounded-md font-medium transition cursor-pointer ${
                              photoLensShowOriginal
                                ? "bg-[#222228] text-[#F4F3F0]"
                                : "text-[#8B8B90] hover:text-[#F4F3F0]"
                            }`}
                          >
                            {t("showOriginal")}
                          </button>
                        </div>
                        {photoLens.blocks.length > 0 && (
                          <button
                            onClick={() => {
                              setPhotoLensShowOriginal(false);
                              void translatePhotoLensBlocks(
                                photoLens.imageDataUrl,
                                photoLens.blocks,
                                cfg.source_language || "auto",
                                cfg.target_language || "en"
                              );
                            }}
                            disabled={photoLensLoading}
                            className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-[#141417] hover:bg-[#1E1E24] disabled:opacity-50 border border-white/[0.08] text-[11px] font-medium text-[#E4E3DF] transition cursor-pointer active:scale-[0.98]"
                            title={t("retranslate")}
                          >
                            <ArrowClockwise
                              size={13}
                              className={photoLensLoading ? "animate-spin" : ""}
                            />
                            <span>{t("retranslate")}</span>
                          </button>
                        )}
                        {photoLensLoading && (
                          <span className="text-[11px] text-[#D95D39] animate-pulse">
                            {t("translatingPhoto")}
                          </span>
                        )}
                      </div>
                      <button
                        onClick={() => {
                          photoLensReqRef.current += 1;
                          photoLensLangPairRef.current = "";
                          setPhotoLens(null);
                          setPhotoLensLoading(false);
                        }}
                        className="text-xs text-[#8B8B90] hover:text-[#F4F3F0] px-2 py-1 rounded-md hover:bg-white/[0.04] transition cursor-pointer"
                      >
                        {t("clear")}
                      </button>
                    </div>

                    {/* AR-style Photo Overlay */}
                    <div className="relative w-full rounded-xl overflow-hidden bg-black border border-white/[0.08]">
                      <img
                        src={photoLens.imageDataUrl}
                        alt="Captured photo"
                        className="w-full h-auto block"
                      />
                      {!photoLensShowOriginal &&
                        photoLens.blocks.map((b, idx) => (
                          <div
                            key={idx}
                            style={{
                              position: "absolute",
                              left: `${b.nx * 100}%`,
                              top: `${b.ny * 100}%`,
                              minWidth: `${b.nw * 100}%`,
                              maxWidth: "96%",
                              minHeight: `${b.nh * 100}%`,
                            }}
                            className="bg-[#0A0A0B]/90 text-[#F4F3F0] px-1.5 py-0.5 rounded text-[11px] leading-tight border border-[#D95D39]/40 shadow-sm"
                          >
                            {b.translated || b.text}
                          </div>
                        ))}
                    </div>

                    {/* Copyable blocks list or empty state */}
                    {photoLens.blocks.length === 0 ? (
                      <div className="rounded-xl bg-[#141417] border border-white/[0.06] px-4 py-5 text-center text-xs text-[#8B8B90]">
                        {t("noTextDetected")}
                      </div>
                    ) : (
                      <div className="rounded-xl bg-[#141417] border border-white/[0.06] divide-y divide-white/[0.06]">
                        {photoLens.blocks.map((b, idx) => {
                          const blockId = `photo-block-${idx}`;
                          const displayTranslated = b.translated || b.text;
                          return (
                            <div
                              key={blockId}
                              className="px-4 py-3 flex items-start justify-between gap-3"
                            >
                              <div className="min-w-0 space-y-1">
                                <p className="text-xs text-[#8B8B90] leading-relaxed break-words">
                                  {b.text}
                                </p>
                                <p className="text-sm text-[#F4F3F0] font-medium leading-snug break-words flex items-baseline gap-1.5">
                                  <span className="text-[#D95D39] text-xs shrink-0">
                                    {arrowGlyph}
                                  </span>
                                  <span>{displayTranslated}</span>
                                </p>
                              </div>
                              <button
                                onClick={() => copyText(blockId, displayTranslated)}
                                className="shrink-0 p-1.5 rounded-md bg-[#18181C] hover:bg-[#222228] text-[#9E9EA6] hover:text-[#F4F3F0] transition cursor-pointer"
                                title={t("copy")}
                              >
                                {copiedId === blockId ? <Check size={13} /> : <Copy size={13} />}
                              </button>
                            </div>
                          );
                        })}
                      </div>
                    )}

                    {visionFeed.length > 0 && (
                      <div className="pt-4 border-t border-white/[0.06] divide-y divide-white/[0.06]">
                        {visionFeed.map((item) => {
                          const l = item.result.latency;
                          return (
                            <article key={item.id} className="py-5 first:pt-0 space-y-2 group">
                              <div className="flex items-center justify-between text-[11px] text-[#6E6E75]">
                                <span>{item.result.source_label ?? "Screen"} · {item.result.blocks.length} lines</span>
                                <div className="flex items-center gap-3 font-mono-num">
                                  <span>
                                    {l.capture_ms}ms cap · {l.inference_ms}ms ocr · {l.translate_ms}ms tr
                                  </span>
                                  <button
                                    onClick={() =>
                                      copyText(
                                        item.id,
                                        item.result.translated_full_text || item.result.full_text
                                      )
                                    }
                                    className="hover:text-[#F4F3F0] cursor-pointer"
                                  >
                                    {copiedId === item.id ? <Check size={13} /> : <Copy size={13} />}
                                  </button>
                                </div>
                              </div>
                              <p className="text-[13px] text-[#8B8B90] whitespace-pre-wrap leading-relaxed">
                                {item.result.full_text}
                              </p>
                              {item.result.translated_full_text && (
                                <p className="text-[15px] text-[#F4F3F0] font-medium whitespace-pre-wrap leading-relaxed">
                                  {item.result.translated_full_text}
                                </p>
                              )}
                            </article>
                          );
                        })}
                      </div>
                    )}
                  </div>
                ) : visionFeed.length === 0 ? (
                  isAndroid ? (
                    <div className="h-full flex flex-col items-center justify-center text-center px-4">
                      <div className="w-full max-w-sm rounded-2xl bg-[#141417] border border-white/[0.08] p-6 flex flex-col items-center gap-3">
                        <div className="w-11 h-11 rounded-xl bg-[#D95D39]/15 text-[#D95D39] flex items-center justify-center">
                          <Aperture size={22} />
                        </div>
                        <p className="text-sm font-medium text-[#F4F3F0]">
                          {t("mobileLensTitle")}
                        </p>
                        <p className="text-xs text-[#8B8B90] leading-relaxed">
                          {t("mobileLensHint")}
                        </p>
                        <div className="mt-2 w-full flex flex-wrap items-center justify-center gap-2">
                          <button
                            onClick={handleCaptureCamera}
                            className="flex items-center gap-1.5 px-4 py-2 rounded-lg bg-[#D95D39] hover:bg-[#E56A46] text-white text-xs font-medium transition cursor-pointer active:scale-[0.98]"
                          >
                            <Camera size={14} weight="fill" />
                            {t("cameraLens")}
                          </button>
                          <button
                            onClick={handlePickGallery}
                            className="flex items-center gap-1.5 px-3.5 py-2 rounded-lg bg-[#18181C] hover:bg-[#222228] text-[#E4E3DF] text-xs font-medium transition cursor-pointer active:scale-[0.98]"
                          >
                            <ImageIcon size={14} />
                            {t("galleryPhoto")}
                          </button>
                          <button
                            onClick={handleCaptureOnce}
                            className="px-3.5 py-2 rounded-lg bg-[#18181C] hover:bg-[#222228] text-[#E4E3DF] text-xs font-medium transition cursor-pointer active:scale-[0.98]"
                          >
                            {t("snipOnce")}
                          </button>
                        </div>
                      </div>
                    </div>
                  ) : (
                    <div className="h-full flex flex-col items-center justify-center text-center">
                      <p className="text-sm font-medium text-[#F4F3F0]">{t("lensHeroTitle")}</p>
                      <p className="mt-1.5 text-xs text-[#6E6E75] max-w-xs leading-relaxed">
                        {t("lensHeroDesc")}
                      </p>
                    </div>
                  )
                ) : (
                  <div className="max-w-3xl divide-y divide-white/[0.06]">
                    {visionFeed.map((item) => {
                      const l = item.result.latency;
                      return (
                        <article key={item.id} className="py-5 first:pt-0 space-y-2 group">
                          <div className="flex items-center justify-between text-[11px] text-[#6E6E75]">
                            <span>{item.result.source_label ?? "Screen"} · {item.result.blocks.length} lines</span>
                            <div className="flex items-center gap-3 font-mono-num">
                              <span>
                                {l.capture_ms}ms cap · {l.inference_ms}ms ocr · {l.translate_ms}ms tr
                              </span>
                              <button
                                onClick={() =>
                                  copyText(
                                    item.id,
                                    item.result.translated_full_text || item.result.full_text
                                  )
                                }
                                className="hover:text-[#F4F3F0] cursor-pointer"
                              >
                                {copiedId === item.id ? <Check size={13} /> : <Copy size={13} />}
                              </button>
                            </div>
                          </div>
                          <p className="text-[13px] text-[#8B8B90] whitespace-pre-wrap leading-relaxed">
                            {item.result.full_text}
                          </p>
                          {item.result.translated_full_text && (
                            <p className="text-[15px] text-[#F4F3F0] font-medium whitespace-pre-wrap leading-relaxed">
                              {item.result.translated_full_text}
                            </p>
                          )}
                        </article>
                      );
                    })}
                  </div>
                )}
              </div>
            </div>
          </div>
        )}

        {/* ============================= 4. PREFERENCES ============================= */}
        {view === "preferences" && (
          <div className="flex-1 flex flex-col min-h-0">
            <header className="h-12 md:h-14 shrink-0 px-3 md:px-8 border-b border-white/[0.06] flex items-center gap-4 md:gap-6 overflow-x-auto whitespace-nowrap">
              {(
                [
                  { id: "speech", label: t("transcriptTab") },
                  { id: "translate", label: t("translateTab") },
                  { id: "vision", label: t("visionTab") },
                  { id: "models", label: t("modelsTab") },
                  { id: "overlay", label: t("overlayTab") },
                ] as const
              ).map(({ id, label }) => (
                <button
                  key={id}
                  onClick={() => setPrefSection(id)}
                  className={`h-full text-xs md:text-[13px] font-medium border-b-2 transition cursor-pointer ${
                    prefSection === id
                      ? "border-[#D95D39] text-[#F4F3F0]"
                      : "border-transparent text-[#6E6E75] hover:text-[#B4B4BA]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </header>

            <div className="flex-1 overflow-y-auto px-4 md:px-8 py-6 md:py-8">
              <div className="max-w-2xl divide-y divide-white/[0.06]">
                {prefSection === "speech" && (
                  <>
                    <div className="pb-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[#F4F3F0]">{t("uiLanguage")}</div>
                        <div className="text-xs text-[#6E6E75] mt-0.5">{t("uiLanguageDesc")}</div>
                      </div>
                      <SelectMenu
                        ariaLabel={t("uiLanguage")}
                        searchable
                        searchPlaceholder="Search languages…"
                        align="end"
                        containerClassName="w-full sm:w-auto"
                        triggerClassName="w-full sm:w-auto min-w-[180px]"
                        menuClassName="w-full sm:w-64"
                        value={cfg.ui_language || "en"}
                        onChange={(v) => updateConfig({ ...cfg, ui_language: v })}
                        options={UI_LANGUAGES.map((l) => ({ value: l.code, label: l.label }))}
                      />
                    </div>

                    <div className="py-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[#F4F3F0]">{t("transcriptModel")}</div>
                        <div className="text-xs text-[#6E6E75] mt-0.5">
                          {isAndroid
                            ? "Native Android Speech (0 MB · built-in) or cloud/custom transcription endpoint"
                            : t("transcriptModelDesc")}
                        </div>
                      </div>
                      <SelectMenu
                        ariaLabel={t("transcriptModel")}
                        align="end"
                        containerClassName="w-full sm:w-auto"
                        triggerClassName="w-full sm:w-auto min-w-[220px]"
                        menuClassName="w-full sm:w-72"
                        value={cfg.stt.backend}
                        onChange={(v) =>
                          updateConfig({
                            ...cfg,
                            stt: { ...cfg.stt, backend: v as SttBackendKind },
                          })
                        }
                        options={[
                          ...(isAndroid
                            ? [
                                {
                                  value: "android_native_speech",
                                  label: "Native Android Speech (0 MB · Built-in)",
                                },
                              ]
                            : [
                                { value: "local_qwen3_asr", label: "Local · Qwen3-ASR" },
                                { value: "local_whisper", label: "Local · Whisper" },
                              ]),
                          { value: "open_ai", label: "OpenAI" },
                          { value: "groq", label: "Groq" },
                          { value: "gemini", label: "Google Gemini" },
                          { value: "custom_open_ai_compat", label: "Custom Endpoint" },
                        ]}
                      />
                    </div>

                    {!isAndroid &&
                      (cfg.stt.backend === "local_qwen3_asr" ||
                        cfg.stt.backend === "local_whisper") && (
                      <div className="py-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                        <div className="min-w-0">
                          <div className="text-sm font-medium text-[#F4F3F0]">{t("localModel")}</div>
                          <div className="text-xs text-[#6E6E75] mt-0.5">
                            {t("manageModelsHint")}
                          </div>
                        </div>
                        <SelectMenu
                          ariaLabel={t("localModel")}
                          align="end"
                          containerClassName="w-full sm:w-auto"
                          triggerClassName="w-full sm:w-auto min-w-[180px]"
                          menuClassName="w-full sm:w-56"
                          value={cfg.stt.local_model_id}
                          onChange={(v) =>
                            updateConfig({
                              ...cfg,
                              stt: { ...cfg.stt, local_model_id: v },
                            })
                          }
                          options={[
                            { value: "qwen3-asr-0.6b", label: "qwen3-asr-0.6b" },
                            { value: "qwen3-asr-1.7b", label: "qwen3-asr-1.7b" },
                          ]}
                        />
                      </div>
                    )}

                    {cfg.stt.backend === "open_ai" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <div>
                          <label className="text-xs text-[#8B8B90]">API Key</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}

                    {cfg.stt.backend === "groq" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <div>
                          <label className="text-xs text-[#8B8B90]">Groq API Key</label>
                          <input
                            type="password"
                            value={cfg.stt.groq.api_key}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                stt: {
                                  ...cfg.stt,
                                  groq: { ...cfg.stt.groq, api_key: e.target.value },
                                },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
                          <input
                            value={cfg.stt.groq.model}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                stt: {
                                  ...cfg.stt,
                                  groq: { ...cfg.stt.groq, model: e.target.value },
                                },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}

                    {cfg.stt.backend === "gemini" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <div>
                          <label className="text-xs text-[#8B8B90]">Gemini API Key</label>
                          <input
                            type="password"
                            value={cfg.stt.gemini_api_key}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                stt: { ...cfg.stt, gemini_api_key: e.target.value },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
                          <input
                            value={cfg.stt.gemini_model}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                stt: { ...cfg.stt, gemini_model: e.target.value },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}

                    {cfg.stt.backend === "custom_open_ai_compat" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-3 gap-3">
                        <div>
                          <label className="text-xs text-[#8B8B90]">Base URL</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">API Key</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}
                  </>
                )}

                {prefSection === "translate" && (
                  <>
                    <div className="pb-6 flex items-center justify-between gap-6">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[#F4F3F0]">
                          {t("autoTranslation")}
                        </div>
                        <div className="text-xs text-[#6E6E75] mt-0.5">
                          Automatically translate every spoken utterance and screen capture
                        </div>
                      </div>
                      <input
                        type="checkbox"
                        checked={cfg.translate.enabled}
                        onChange={(e) =>
                          updateConfig({
                            ...cfg,
                            translate: { ...cfg.translate, enabled: e.target.checked },
                          })
                        }
                        className="accent-[#D95D39] shrink-0"
                      />
                    </div>

                    <div className="py-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[#F4F3F0]">
                          {t("translationEngine")}
                        </div>
                        <div className="text-xs text-[#6E6E75] mt-0.5">
                          Batched multi-line translation with local LRU cache
                        </div>
                      </div>
                      <SelectMenu
                        ariaLabel={t("translationEngine")}
                        align="end"
                        containerClassName="w-full sm:w-auto"
                        triggerClassName="w-full sm:w-auto min-w-[240px]"
                        menuClassName="w-full sm:w-80"
                        value={cfg.translate.backend}
                        onChange={(v) =>
                          updateConfig({
                            ...cfg,
                            translate: {
                              ...cfg.translate,
                              backend: v as TranslateBackendKind,
                            },
                          })
                        }
                        options={[
                          ...(isAndroid
                            ? [
                                {
                                  value: "android_ml_kit",
                                  label: "Offline Android ML Kit (59 Languages · Free)",
                                },
                              ]
                            : []),
                          { value: "local_llama_server", label: "Local · llama-server (HY-MT1.5 / Qwen3)" },
                          { value: "deep_seek", label: "DeepSeek (Fast & Low Cost)" },
                          { value: "custom_open_ai_compat", label: "Custom (Ollama / LM Studio)" },
                          { value: "open_ai", label: "OpenAI" },
                          { value: "gemini", label: "Google Gemini" },
                          { value: "deep_l", label: "DeepL" },
                        ]}
                      />
                    </div>

                    {cfg.translate.backend === "local_llama_server" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <div>
                          <label className="text-xs text-[#8B8B90]">Local GGUF Model</label>
                          <SelectMenu
                            ariaLabel="Local GGUF Model"
                            align="start"
                            containerClassName="mt-1.5 w-full"
                            triggerClassName="w-full"
                            menuClassName="w-full"
                            value={cfg.translate.local_model_id}
                            onChange={(v) =>
                              updateConfig({
                                ...cfg,
                                translate: { ...cfg.translate, local_model_id: v },
                              })
                            }
                            options={[
                              { value: "qwen3-0.6b-q4_k_m", label: "Qwen3 0.6B (Lightest · 380 MB)" },
                              { value: "gemma-3-1b-q4_k_m", label: "Gemma 3 1B (Fast · 806 MB)" },
                              { value: "hy-mt1.5-1.8b-q4_k_m", label: "HY-MT1.5 1.8B (Dedicated · 1.1 GB)" },
                              { value: "hy-mt1.5-1.8b-q8_0", label: "HY-MT1.5 1.8B Q8_0 (High Precision · 1.95 GB)" },
                              { value: "qwen3-1.7b-q4_k_m", label: "Qwen3 1.7B (General · 1.2 GB)" },
                              { value: "qwen3-4b-q4_k_m", label: "Qwen3 4B (Max Nuance · 2.6 GB)" },
                            ]}
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Local Server URL</label>
                          {/* BabelLens starts and manages this engine itself and picks a free port,
                              so a typed URL was silently ignored. Show it read-only instead; use
                              "Custom OpenAI-compatible" to point at your own server. */}
                          <input
                            readOnly
                            value={
                              localServer?.running
                                ? localServer.base_url
                                : cfg.translate.local_server_url
                            }
                            title="Managed by BabelLens. To use your own server, pick a Custom OpenAI-compatible engine."
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs font-mono-num text-[#8B8B90] focus:outline-none cursor-default"
                          />
                          <div className="mt-1 text-[11px] text-[#6E6E75]">
                            Managed automatically. Use a Custom engine for your own server.
                          </div>
                        </div>
                      </div>
                    )}

                    {cfg.translate.backend === "custom_open_ai_compat" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-3 gap-3">
                        <div>
                          <label className="text-xs text-[#8B8B90]">Base URL</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">API Key</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}

                    {cfg.translate.backend === "deep_seek" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <div>
                          <label className="text-xs text-[#8B8B90]">DeepSeek API Key</label>
                          <input
                            type="password"
                            value={cfg.translate.deepseek.api_key}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                translate: {
                                  ...cfg.translate,
                                  deepseek: { ...cfg.translate.deepseek, api_key: e.target.value },
                                },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
                          <input
                            value={cfg.translate.deepseek.model}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                translate: {
                                  ...cfg.translate,
                                  deepseek: { ...cfg.translate.deepseek, model: e.target.value },
                                },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}

                    {cfg.translate.backend === "open_ai" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <div>
                          <label className="text-xs text-[#8B8B90]">OpenAI API Key</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <p className="sm:col-span-2 text-[11px] text-[#6E6E75]">
                          Requires an OpenAI API key from platform.openai.com/api-keys
                        </p>
                      </div>
                    )}

                    {cfg.translate.backend === "gemini" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <div>
                          <label className="text-xs text-[#8B8B90]">Gemini API Key</label>
                          <input
                            type="password"
                            value={cfg.translate.gemini_api_key}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                translate: { ...cfg.translate, gemini_api_key: e.target.value },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
                          <input
                            value={cfg.translate.gemini_model}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                translate: { ...cfg.translate, gemini_model: e.target.value },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}

                    {cfg.translate.backend === "deep_l" && (
                      <div className="py-6 flex items-end gap-4">
                        <div className="flex-1">
                          <label className="text-xs text-[#8B8B90]">DeepL Auth Key</label>
                          <input
                            type="password"
                            value={cfg.translate.deepl_api_key}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                translate: { ...cfg.translate, deepl_api_key: e.target.value },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <label className="flex items-center gap-2 text-xs text-[#8B8B90] pb-2 cursor-pointer">
                          <input
                            type="checkbox"
                            checked={cfg.translate.deepl_free_tier}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                translate: { ...cfg.translate, deepl_free_tier: e.target.checked },
                              })
                            }
                            className="accent-[#D95D39]"
                          />
                          Free Tier
                        </label>
                      </div>
                    )}

                    <div className="py-6 space-y-4">
                      <label className="flex items-center justify-between gap-4 cursor-pointer">
                        <div className="min-w-0">
                          <div className="text-sm font-medium text-[#F4F3F0]">
                            {t("autoSpeakTts")}
                          </div>
                          <div className="text-xs text-[#6E6E75] mt-0.5">
                            Read translated speech aloud automatically using built-in OS voices (0 MB)
                          </div>
                        </div>
                        <input
                          type="checkbox"
                          checked={cfg.tts.enabled}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              tts: { ...cfg.tts, enabled: e.target.checked },
                            })
                          }
                          className="accent-[#D95D39] shrink-0"
                        />
                      </label>
                      {cfg.tts.enabled && (
                        <div className="flex items-center justify-between gap-4">
                          <span className="text-xs text-[#8B8B90]">
                            Speech Rate ({cfg.tts.rate.toFixed(1)}×)
                          </span>
                          <input
                            type="range"
                            min={70}
                            max={150}
                            value={Math.round(cfg.tts.rate * 100)}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                tts: { ...cfg.tts, rate: Number(e.target.value) / 100 },
                              })
                            }
                            className="w-40 accent-[#D95D39]"
                          />
                        </div>
                      )}
                    </div>

                    <div className="py-6 flex flex-wrap items-center gap-4">
                      <button
                        onClick={handleTestTranslator}
                        disabled={testing}
                        className="px-3.5 py-1.5 rounded-lg bg-[#D95D39] hover:bg-[#E56A46] disabled:opacity-50 text-white text-xs font-medium cursor-pointer shrink-0"
                      >
                        {testing ? t("testing") : t("testConnection")}
                      </button>
                      {testResult && (
                        <span className="text-xs font-mono-num text-[#9E9EA6] break-words min-w-0">
                          {testResult}
                        </span>
                      )}
                    </div>
                  </>
                )}

                {prefSection === "vision" && (
                  <>
                    <div className="pb-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[#F4F3F0]">{t("visionEngine")}</div>
                        <div className="text-xs text-[#6E6E75] mt-0.5">
                          {isAndroid
                            ? "On-device Android ML Kit OCR (0 MB) or Vision LLM for stylized fonts"
                            : "Built-in Windows OCR (~30ms), local PaddleOCR v5, or Vision LLM"}
                        </div>
                      </div>
                      <SelectMenu
                        ariaLabel={t("visionEngine")}
                        align="end"
                        containerClassName="w-full sm:w-auto"
                        triggerClassName="w-full sm:w-auto min-w-[240px]"
                        menuClassName="w-full sm:w-80"
                        value={cfg.vision.backend}
                        onChange={(v) =>
                          updateConfig({
                            ...cfg,
                            vision: { ...cfg.vision, backend: v as VisionBackendKind },
                          })
                        }
                        options={[
                          {
                            value: "native_ocr",
                            label: isAndroid
                              ? "Native Android OCR (ML Kit · 0 MB)"
                              : "Native Windows OCR (~30ms, 0 MB)",
                          },
                          {
                            value: "local_paddle_ocr",
                            label: "Local PaddleOCR v5 (ONNX · All Languages)",
                          },
                          {
                            value: "vision_llm_open_ai_compat",
                            label: "Vision LLM (Local / Custom)",
                          },
                          {
                            value: "vision_llm_gemini",
                            label: "Google Gemini Vision",
                          },
                        ]}
                      />
                    </div>

                    <div className={`py-6 grid gap-4 ${isAndroid ? "grid-cols-1" : "grid-cols-2"}`}>
                      <div>
                        <label className="text-xs text-[#8B8B90]">Poll Interval (ms)</label>
                        <input
                          type="number"
                          value={cfg.vision.live_interval_ms}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              vision: { ...cfg.vision, live_interval_ms: Number(e.target.value) },
                            })
                          }
                          className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs font-mono-num focus:outline-none"
                        />
                      </div>
                      {!isAndroid && (
                        <div>
                          <label className="text-xs text-[#8B8B90]">Windows OCR Language</label>
                          <SelectMenu
                            ariaLabel="Windows OCR Language"
                            searchable
                            searchPlaceholder="Search OCR languages…"
                            align="start"
                            containerClassName="mt-1.5 w-full"
                            triggerClassName="w-full"
                            menuClassName="w-full"
                            value={cfg.vision.ocr_language ?? "auto"}
                            onChange={(v) =>
                              updateConfig({
                                ...cfg,
                                vision: {
                                  ...cfg.vision,
                                  ocr_language: v === "auto" ? null : v,
                                },
                              })
                            }
                            options={[
                              { value: "auto", label: "System Default" },
                              ...ocrLangs.map((lang) => ({ value: lang, label: lang })),
                            ]}
                          />
                        </div>
                      )}
                    </div>

                    {!isAndroid && (
                      <div className="py-6 flex items-center justify-between gap-6">
                        <div className="min-w-0">
                          <div className="text-sm font-medium text-[#F4F3F0]">
                            {t("syncAudioTarget")}
                          </div>
                          <div className="text-xs text-[#6E6E75] mt-0.5">
                            {t("syncAudioTargetDesc")}
                          </div>
                        </div>
                        <input
                          type="checkbox"
                          aria-label={t("syncAudioTarget")}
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
                          className="accent-[#D95D39] shrink-0"
                        />
                      </div>
                    )}

                    {cfg.vision.backend === "vision_llm_open_ai_compat" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-3 gap-3">
                        <div>
                          <label className="text-xs text-[#8B8B90]">VLM Base URL</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">API Key</label>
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
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}

                    {cfg.vision.backend === "vision_llm_gemini" && (
                      <div className="py-6 grid grid-cols-1 sm:grid-cols-2 gap-4">
                        <div>
                          <label className="text-xs text-[#8B8B90]">Gemini API Key</label>
                          <input
                            type="password"
                            value={cfg.vision.gemini_api_key}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                vision: { ...cfg.vision, gemini_api_key: e.target.value },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                        <div>
                          <label className="text-xs text-[#8B8B90]">Model</label>
                          <input
                            value={cfg.vision.gemini_model}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                vision: { ...cfg.vision, gemini_model: e.target.value },
                              })
                            }
                            className="mt-1.5 w-full bg-[#141417] rounded-lg px-3 py-2 text-xs focus:outline-none"
                          />
                        </div>
                      </div>
                    )}
                  </>
                )}

                {prefSection === "models" && (
                  <>
                    {isAndroid ? (
                      <>
                        <div className="pb-6 space-y-4">
                          <div>
                            <h3 className="text-sm font-medium text-[#F4F3F0]">
                              {t("androidEnginesTitle")}
                            </h3>
                            <p className="text-xs text-[#6E6E75] mt-1 leading-relaxed">
                              {t("androidEnginesDesc")}
                            </p>
                          </div>

                          <div className="rounded-xl bg-[#141417] border border-white/[0.06] divide-y divide-white/[0.06]">
                            {[
                              {
                                name: "Native Android Speech",
                                detail: "0 MB · 100+ languages",
                                role: "Speech-to-Text",
                              },
                              {
                                name: "Google ML Kit Multi-Script OCR",
                                detail: "0 MB · Offline",
                                role: "Camera, Photo & Screen Vision",
                              },
                              {
                                name: "Google ML Kit On-Device Translation",
                                detail: "59 languages · Offline",
                                role: "Text & Speech Translation",
                              },
                            ].map((engine) => (
                              <div
                                key={engine.name}
                                className="px-4 py-3.5 flex items-center justify-between gap-3"
                              >
                                <div className="min-w-0 space-y-0.5">
                                  <div className="text-[13px] font-medium text-[#F4F3F0]">
                                    {engine.name}
                                  </div>
                                  <div className="text-xs text-[#8B8B90] flex flex-wrap items-center gap-x-2">
                                    <span>{engine.role}</span>
                                    <span className="text-[#5C5C62]">·</span>
                                    <span className="font-mono-num text-[#6E6E75]">
                                      {engine.detail}
                                    </span>
                                  </div>
                                </div>
                                <span className="shrink-0 inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full bg-emerald-500/10 text-emerald-400 text-[11px] font-medium">
                                  <span className="w-1.5 h-1.5 rounded-full bg-emerald-400" />
                                  Ready
                                </span>
                              </div>
                            ))}
                          </div>
                        </div>

                        {models.some((m) => m.installed) && (
                          <div className="py-6 space-y-4">
                            <div>
                              <h3 className="text-[11px] font-semibold uppercase tracking-[0.08em] text-[#D95D39]">
                                {t("unusedDesktopModels")}
                              </h3>
                              <p className="text-xs text-[#6E6E75] mt-0.5 leading-relaxed">
                                Desktop ONNX/GGUF files are not used on Android. Remove them to
                                reclaim phone storage.
                              </p>
                            </div>

                            <div className="divide-y divide-white/[0.05]">
                              {models
                                .filter((m) => m.installed)
                                .map((m) => {
                                  const sizeMb =
                                    m.installed_bytes > 0
                                      ? Math.max(1, Math.round(m.installed_bytes / (1024 * 1024)))
                                      : m.entry.approx_size_mb;
                                  return (
                                    <div
                                      key={m.entry.id}
                                      className="py-3.5 first:pt-1 last:pb-0 flex items-center justify-between gap-3"
                                    >
                                      <div className="min-w-0 space-y-0.5">
                                        <div className="flex flex-wrap items-center gap-x-2">
                                          <span className="text-[13px] font-medium text-[#F4F3F0]">
                                            {m.entry.name}
                                          </span>
                                          <span className="text-[11px] font-mono-num text-[#8B8B90]">
                                            {sizeMb} MB
                                          </span>
                                        </div>
                                        <div className="text-[11px] font-mono-num text-[#6E6E75] truncate">
                                          {m.entry.id}
                                        </div>
                                      </div>
                                      <button
                                        onClick={() => handleDeleteModel(m.entry.id)}
                                        className="shrink-0 px-3 py-1.5 rounded-lg bg-[#2A1412] hover:bg-[#3A1C19] border border-[#5B211C] text-xs font-medium text-[#FCA5A5] flex items-center gap-1.5 cursor-pointer transition"
                                      >
                                        <Trash size={13} /> {t("remove")}
                                      </button>
                                    </div>
                                  );
                                })}
                            </div>
                          </div>
                        )}
                      </>
                    ) : (
                      <>
                        {hwRec && (
                          <div className="pb-7 space-y-3">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="text-sm font-medium text-[#F4F3F0]">
                                {t("recommendedForDevice")}
                              </span>
                              <span className="text-[11px] font-medium text-[#D95D39]">
                                {hwRec.tier_label}
                              </span>
                            </div>
                            <p className="text-xs text-[#8B8B90] leading-relaxed">
                              {hwRec.reason}
                            </p>

                            <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] font-mono-num text-[#6E6E75]">
                              <span>{(hwRec.specs.total_ram_mb / 1024).toFixed(1)} GB RAM</span>
                              <span>{hwRec.specs.cpu_cores} cores</span>
                              {hwRec.specs.gpu_name && (
                                <span>
                                  {hwRec.specs.gpu_name} ({(hwRec.specs.gpu_vram_mb / 1024).toFixed(0)} GB)
                                </span>
                              )}
                              <span>~{(hwRec.estimated_ram_mb / 1024).toFixed(1)} GB BabelLens</span>
                              <span className="text-[#9E9EA6]">
                                ~{(hwRec.remaining_headroom_mb / 1024).toFixed(1)} GB headroom kept for
                                other apps
                              </span>
                            </div>

                            <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                              {hwRec.recommended_model_ids.map((id) => {
                                const done = models.some((m) => m.entry.id === id && m.installed);
                                return (
                                  <span
                                    key={id}
                                    className={`px-2 py-0.5 rounded text-[11px] font-mono-num ${
                                      done
                                        ? "bg-[#18181C] text-[#E4E3DF]"
                                        : "bg-[#121215] text-[#6E6E75]"
                                    }`}
                                  >
                                    {done ? "✓ " : ""}
                                    {id}
                                  </span>
                                );
                              })}
                            </div>

                            <div className="flex flex-wrap items-center gap-2 pt-1">
                              <button
                                onClick={() =>
                                  handleInstallOfflineStack(
                                    hwRec.recommended_model_ids,
                                    hwRec.tier_label
                                  )
                                }
                                disabled={installingStack}
                                className="px-3.5 py-1.5 rounded-lg bg-[#D95D39] hover:bg-[#E56A46] disabled:opacity-50 text-white text-xs font-medium flex items-center gap-1.5 cursor-pointer transition"
                              >
                                <DownloadSimple size={14} />
                                {installingStack
                                  ? "Preparing Offline Stack…"
                                  : hwRec.missing_model_ids.length > 0
                                    ? `Download & Activate Recommended (${hwRec.missing_model_ids.length} left)`
                                    : "Activate Recommended Stack"}
                              </button>

                              {hwRec.tier !== "light" && (
                                <button
                                  onClick={() =>
                                    handleInstallOfflineStack(
                                      hwRec.lightest_model_ids,
                                      "Lightest Offline"
                                    )
                                  }
                                  disabled={installingStack}
                                  className="px-3 py-1.5 rounded-lg bg-[#1A1A1E] hover:bg-[#24242A] disabled:opacity-50 text-[#B4B4BA] text-xs font-medium cursor-pointer transition"
                                >
                                  Use Lightest (~1.9 GB RAM)
                                </button>
                              )}
                            </div>
                          </div>
                        )}

                        {(
                          [
                            {
                              title: "Speech-to-Text & Voice Activity",
                              subtitle: "On-device audio transcription and speech segmentation",
                              kinds: ["stt_qwen3_asr", "stt_whisper", "vad"],
                            },
                            {
                              title: "Screen Vision / OCR",
                              subtitle: "Offline text detection and recognition without OS packs",
                              kinds: ["ocr_paddle"],
                            },
                            {
                              title: "Offline Translation (GGUF)",
                              subtitle: "Local multilingual translation models sized for your RAM headroom",
                              kinds: ["translate_gguf"],
                            },
                          ] as const
                        ).map((group) => {
                          const groupModels = models
                            .filter((m) => (group.kinds as readonly string[]).includes(m.entry.kind))
                            .sort((a, b) => {
                              const aRec = hwRec?.recommended_model_ids.includes(a.entry.id) ? 1 : 0;
                              const bRec = hwRec?.recommended_model_ids.includes(b.entry.id) ? 1 : 0;
                              return bRec - aRec;
                            });
                          if (groupModels.length === 0) return null;
                          return (
                            <div key={group.title} className="py-6 space-y-4">
                              <div>
                                <h3 className="text-[11px] font-semibold uppercase tracking-[0.08em] text-[#9E9EA6]">
                                  {group.title}
                                </h3>
                                <p className="text-xs text-[#6E6E75] mt-0.5">{group.subtitle}</p>
                              </div>

                              <div className="divide-y divide-white/[0.05]">
                                {groupModels.map((m) => {
                                  const prog = dlProgress[m.entry.id];
                                  const isRec =
                                    hwRec?.recommended_model_ids.includes(m.entry.id) ?? false;
                                  const pct =
                                    prog && prog.total_bytes
                                      ? Math.round((prog.downloaded_bytes / prog.total_bytes) * 100)
                                      : null;
                                  return (
                                    <div
                                      key={m.entry.id}
                                      className="py-3.5 first:pt-1 last:pb-0 flex flex-col sm:flex-row sm:items-center justify-between gap-3"
                                    >
                                      <div className="min-w-0 flex-1 space-y-1">
                                        <div className="flex flex-wrap items-center gap-x-2.5 gap-y-0.5">
                                          <span className="text-[13px] font-medium text-[#F4F3F0]">
                                            {m.entry.name}
                                          </span>
                                          {isRec && (
                                            <span className="text-[10px] font-medium text-[#D95D39]">
                                              {t("recommended")}
                                            </span>
                                          )}
                                          <span className="text-[11px] font-mono-num text-[#6E6E75]">
                                            {m.entry.approx_size_mb} MB
                                          </span>
                                        </div>
                                        <p className="text-xs text-[#6E6E75] leading-relaxed">
                                          {m.entry.description}
                                        </p>
                                        {prog && (
                                          <div className="pt-1">
                                            <div className="h-[2px] w-full max-w-[200px] bg-white/10 overflow-hidden">
                                              <div
                                                className="h-full bg-[#D95D39] transition-all"
                                                style={{ width: `${pct ?? 20}%` }}
                                              />
                                            </div>
                                          </div>
                                        )}
                                      </div>

                                      <div className="shrink-0">
                                        {m.installed ? (
                                          <button
                                            onClick={() => handleDeleteModel(m.entry.id)}
                                            className="px-3 py-1.5 rounded-lg bg-[#141417] hover:bg-[#1E1E24] text-xs text-[#8B8B90] hover:text-[#FCA5A5] flex items-center gap-1.5 cursor-pointer"
                                          >
                                            <Trash size={13} /> {t("remove")}
                                          </button>
                                        ) : (
                                          <button
                                            onClick={() => handleDownloadModel(m.entry.id)}
                                            disabled={Boolean(prog) || installingStack}
                                            className="px-3 py-1.5 rounded-lg bg-[#1A1A1E] hover:bg-[#24242A] disabled:opacity-50 text-[#F4F3F0] text-xs font-medium flex items-center gap-1.5 cursor-pointer"
                                          >
                                            <DownloadSimple size={13} /> {t("download")}
                                          </button>
                                        )}
                                      </div>
                                    </div>
                                  );
                                })}
                              </div>
                            </div>
                          );
                        })}

                        <div className="py-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                          <div className="min-w-0 flex-1 space-y-1.5">
                            <div className="text-sm font-medium text-[#F4F3F0]">
                              Built-in Offline Translation Engine
                            </div>
                            <div className="text-xs text-[#6E6E75]">
                              {localServer?.running
                                ? "Auto-managed · Ready"
                                : localServer?.bundled_bin
                                  ? "Standby (auto-starts on first translate)"
                                  : "One-click setup (~25 MB engine + offline model)"}
                              {localServer?.detected_external
                                ? ` · Detected ${localServer.detected_external}`
                                : ""}
                            </div>
                            {dlProgress["llama-server-runtime"] && (
                              <div className="pt-1 space-y-1">
                                <div className="text-[11px] font-mono-num text-[#9E9EA6]">
                                  Downloading offline engine…{" "}
                                  {dlProgress["llama-server-runtime"].total_bytes
                                    ? `${Math.round(
                                        (dlProgress["llama-server-runtime"].downloaded_bytes /
                                          dlProgress["llama-server-runtime"].total_bytes) *
                                          100
                                      )}%`
                                    : ""}
                                </div>
                                <div className="h-[2px] w-full max-w-[220px] bg-white/10 overflow-hidden">
                                  <div
                                    className="h-full bg-[#D95D39] transition-all"
                                    style={{
                                      width: `${
                                        dlProgress["llama-server-runtime"].total_bytes
                                          ? Math.round(
                                              (dlProgress["llama-server-runtime"].downloaded_bytes /
                                                dlProgress["llama-server-runtime"].total_bytes) *
                                                100
                                            )
                                          : 25
                                      }%`,
                                    }}
                                  />
                                </div>
                              </div>
                            )}
                          </div>
                          <div className="shrink-0 flex items-center gap-2">
                            {localServer?.running ? (
                              <button
                                onClick={handleStopLocalServer}
                                className="px-3 py-1.5 rounded-lg bg-[#222228] text-[#F4F3F0] text-xs font-medium flex items-center gap-1.5 cursor-pointer"
                              >
                                <Stop size={12} weight="fill" /> {t("stop")}
                              </button>
                            ) : (
                              <button
                                onClick={handleStartLocalServer}
                                disabled={startingEngine || installingStack}
                                className="px-3.5 py-1.5 rounded-lg bg-[#D95D39] hover:bg-[#E56A46] disabled:opacity-50 text-white text-xs font-medium flex items-center gap-1.5 cursor-pointer"
                              >
                                <Play size={12} weight="fill" />{" "}
                                {startingEngine
                                  ? t("settingUp")
                                  : localServer?.bundled_bin
                                    ? t("start")
                                    : t("oneClickSetup")}
                              </button>
                            )}
                          </div>
                        </div>
                      </>
                    )}
                  </>
                )}

                {prefSection === "overlay" && (
                  <>
                    {!isAndroid && (
                      <div className="pb-6 space-y-4">
                        <div>
                          <div className="text-[11px] font-semibold uppercase tracking-[0.08em] text-[#9E9EA6]">
                            Windows Stealth & Window Controls
                          </div>
                          <div className="text-xs text-[#6E6E75] mt-0.5">
                            Control visibility in OBS, Zoom, Google Meet, VooV, Teams, and Discord
                          </div>
                        </div>

                        <label className="flex items-center justify-between gap-4 text-xs text-[#E4E3DF] cursor-pointer">
                          <div>
                            <div className="font-medium text-[#F4F3F0]">
                              Hide from Screen Recording & Share
                            </div>
                            <div className="text-[11px] text-[#6E6E75]">
                              Invisible to OBS, Zoom, Google Meet, VooV, Discord & screenshots
                              (WDA_EXCLUDEFROMCAPTURE)
                            </div>
                          </div>
                          <input
                            type="checkbox"
                            checked={cfg.window.hide_from_capture}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                window: { ...cfg.window, hide_from_capture: e.target.checked },
                              })
                            }
                            className="accent-[#D95D39]"
                          />
                        </label>

                        <label className="flex items-center justify-between gap-4 text-xs text-[#E4E3DF] cursor-pointer">
                          <div>
                            <div className="font-medium text-[#F4F3F0]">Always on Top</div>
                            <div className="text-[11px] text-[#6E6E75]">
                              Keep BabelLens floating above games, meetings, and browsers
                            </div>
                          </div>
                          <input
                            type="checkbox"
                            checked={cfg.window.always_on_top}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                window: { ...cfg.window, always_on_top: e.target.checked },
                              })
                            }
                            className="accent-[#D95D39]"
                          />
                        </label>

                        <div className="flex items-center justify-between gap-6 pt-1">
                          <div>
                            <div className="text-xs font-medium text-[#F4F3F0]">
                              See-Through Window Opacity
                            </div>
                            <div className="text-[11px] font-mono-num text-[#6E6E75] mt-0.5">
                              {Math.round(cfg.window.opacity * 100)}%
                            </div>
                          </div>
                          <input
                            type="range"
                            min={30}
                            max={100}
                            value={Math.round(cfg.window.opacity * 100)}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                window: { ...cfg.window, opacity: Number(e.target.value) / 100 },
                              })
                            }
                            className="w-44 accent-[#D95D39]"
                          />
                        </div>

                        <label className="flex items-center justify-between gap-4 text-xs text-[#E4E3DF] cursor-pointer">
                          <div>
                            <div className="font-medium text-[#F4F3F0]">Close to System Tray</div>
                            <div className="text-[11px] text-[#6E6E75]">
                              Keep global hotkeys active quietly in the Windows taskbar tray
                            </div>
                          </div>
                          <input
                            type="checkbox"
                            checked={cfg.window.close_to_tray}
                            onChange={(e) =>
                              updateConfig({
                                ...cfg,
                                window: { ...cfg.window, close_to_tray: e.target.checked },
                              })
                            }
                            className="accent-[#D95D39]"
                          />
                        </label>
                      </div>
                    )}

                    <div
                      className={`${isAndroid ? "pb-6" : "py-6"} flex flex-col sm:flex-row sm:items-center justify-between gap-4`}
                    >
                      <div className="min-w-0">
                        <div className="text-sm font-medium text-[#F4F3F0]">{t("displayMode")}</div>
                        <div className="text-xs text-[#6E6E75] mt-0.5">
                          In-place screen boxes, bottom subtitle bar, or both
                        </div>
                      </div>
                      <SelectMenu
                        ariaLabel={t("displayMode")}
                        align="end"
                        containerClassName="w-full sm:w-auto"
                        triggerClassName="w-full sm:w-auto min-w-[180px]"
                        menuClassName="w-full sm:w-56"
                        value={cfg.overlay.mode}
                        onChange={(v) =>
                          updateConfig({
                            ...cfg,
                            overlay: {
                              ...cfg.overlay,
                              mode: v as AppConfig["overlay"]["mode"],
                            },
                          })
                        }
                        options={[
                          { value: "both", label: "Boxes + Subtitles" },
                          { value: "in_place_boxes", label: "In-Place Boxes" },
                          { value: "subtitle_bar", label: "Subtitle Bar" },
                        ]}
                      />
                    </div>

                    <div className="py-6 flex items-center justify-between gap-6">
                      <div>
                        <div className="text-sm font-medium text-[#F4F3F0]">
                          {t("overlayFontSize")}
                        </div>
                        <div className="text-xs font-mono-num text-[#6E6E75] mt-0.5">
                          {cfg.overlay.font_size_px}px
                        </div>
                      </div>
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
                        className="w-44 accent-[#D95D39]"
                      />
                    </div>

                    <div className="py-6 space-y-3">
                      <label className="flex items-center justify-between text-xs text-[#E4E3DF] cursor-pointer">
                        <span>Click-through overlay (pass clicks to target app)</span>
                        <input
                          type="checkbox"
                          checked={cfg.overlay.click_through}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              overlay: { ...cfg.overlay, click_through: e.target.checked },
                            })
                          }
                          className="accent-[#D95D39]"
                        />
                      </label>
                      <label className="flex items-center justify-between text-xs text-[#E4E3DF] cursor-pointer">
                        <span>Exclude overlay from capture (WDA_EXCLUDEFROMCAPTURE)</span>
                        <input
                          type="checkbox"
                          checked={cfg.overlay.exclude_from_capture}
                          onChange={(e) =>
                            updateConfig({
                              ...cfg,
                              overlay: { ...cfg.overlay, exclude_from_capture: e.target.checked },
                            })
                          }
                          className="accent-[#D95D39]"
                        />
                      </label>
                    </div>

                    <div className="py-6 space-y-2.5 text-xs">
                      <div className="flex items-center justify-between">
                        <span className="text-[#8B8B90]">Snip Isolated Target</span>
                        <kbd className="font-mono-num text-[#E4E3DF]">
                          {cfg.hotkeys.snip_translate}
                        </kbd>
                      </div>
                      <div className="flex items-center justify-between">
                        <span className="text-[#8B8B90]">Toggle Overlay</span>
                        <kbd className="font-mono-num text-[#E4E3DF]">
                          {cfg.hotkeys.toggle_overlay}
                        </kbd>
                      </div>
                    </div>
                  </>
                )}
              </div>
            </div>
          </div>
        )}
      </main>

      {/* Mobile Bottom Tab Bar */}
      <nav className="md:hidden shrink-0 bg-[#0F0F11] border-t border-white/[0.06] px-2 pt-1.5 pb-[max(env(safe-area-inset-bottom),14px)] grid grid-cols-4 gap-1">
        {(
          [
            { id: "listen", label: t("listen"), icon: Headphones },
            { id: "conversation", label: t("chat"), icon: ChatsCircle },
            { id: "lens", label: t("lens"), icon: Aperture },
            { id: "preferences", label: t("prefs"), icon: SlidersHorizontal },
          ] as const
        ).map(({ id, label, icon: Icon }) => {
          const active = view === id;
          return (
            <button
              key={id}
              onClick={() => setView(id)}
              className={`flex flex-col items-center justify-center gap-0.5 py-1.5 rounded-lg text-[11px] transition cursor-pointer ${
                active ? "text-[#F4F3F0] font-medium" : "text-[#6E6E75]"
              }`}
            >
              <Icon
                size={18}
                weight={active ? "fill" : "regular"}
                className={active ? "text-[#D95D39]" : "text-[#6E6E75]"}
              />
              <span>{label}</span>
            </button>
          );
        })}
      </nav>
    </div>
  );
}
