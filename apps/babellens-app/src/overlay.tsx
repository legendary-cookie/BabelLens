import React, { useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import type { AppConfig, OcrTextBlock, PipelineEvent } from "./types";
import "./index.css";

function OverlayApp() {
  const [blocks, setBlocks] = useState<OcrTextBlock[]>([]);
  const [subtitle, setSubtitle] = useState<string | null>(null);
  const [cfg, setCfg] = useState<AppConfig | null>(null);

  useEffect(() => {
    invoke<AppConfig>("get_config").then(setCfg).catch(() => {});

    const unlisten = listen<PipelineEvent>("pipeline-event", (event) => {
      const payload = event.payload;
      if (payload.type === "overlay_update") {
        setBlocks(payload.blocks ?? []);
        if (payload.subtitle !== null) {
          setSubtitle(payload.subtitle);
        }
      }
    });

    return () => {
      unlisten.then((fn) => fn());
    };
  }, []);

  const mode = cfg?.overlay.mode ?? "both";
  const fontSize = cfg?.overlay.font_size_px ?? 18;
  const opacity = cfg?.overlay.opacity ?? 0.88;

  const showBoxes = mode === "in_place_boxes" || mode === "both";
  const showSubtitle = mode === "subtitle_bar" || mode === "both";

  return (
    <div className="relative w-screen h-screen overflow-hidden pointer-events-none">
      {showBoxes &&
        blocks.map((b, idx) => {
          const text = b.translated_text || b.text;
          if (!text.trim()) return null;
          return (
            <div
              key={idx}
              style={{
                left: `${b.bounds.x * 100}%`,
                top: `${b.bounds.y * 100}%`,
                minWidth: `${b.bounds.width * 100}%`,
                minHeight: `${b.bounds.height * 100}%`,
                fontSize: `${Math.max(12, fontSize - 3)}px`,
                backgroundColor: `rgba(9, 9, 11, ${opacity})`,
              }}
              className="absolute px-2 py-0.5 rounded-md border border-indigo-400/40 text-zinc-50 font-medium leading-snug shadow-lg backdrop-blur-sm"
            >
              {text}
            </div>
          );
        })}

      {showSubtitle && subtitle && (
        <div className="absolute bottom-5 left-1/2 -translate-x-1/2 max-w-[88%]">
          <div
            style={{
              fontSize: `${fontSize}px`,
              backgroundColor: `rgba(9, 9, 11, ${opacity})`,
            }}
            className="px-5 py-2.5 rounded-xl border border-zinc-700/80 text-white font-medium text-center shadow-2xl backdrop-blur-md whitespace-pre-wrap"
          >
            {subtitle}
          </div>
        </div>
      )}
    </div>
  );
}

ReactDOM.createRoot(document.getElementById("overlay-root")!).render(
  <React.StrictMode>
    <OverlayApp />
  </React.StrictMode>
);
