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
  const opacity = cfg?.overlay.opacity ?? 0.9;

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
                backgroundColor: `rgba(10, 10, 11, ${opacity})`,
              }}
              className="absolute px-2.5 py-1 rounded-md border-l-2 border-[#D95D39] text-[#F4F3F0] font-medium leading-snug backdrop-blur-md"
            >
              {text}
            </div>
          );
        })}

      {showSubtitle && subtitle && (
        <div className="absolute bottom-6 left-1/2 -translate-x-1/2 max-w-[84%]">
          <div
            style={{
              fontSize: `${fontSize}px`,
              backgroundColor: `rgba(10, 10, 11, ${opacity})`,
            }}
            className="px-6 py-3 rounded-xl border border-white/10 text-[#F4F3F0] font-medium tracking-tight text-center backdrop-blur-xl whitespace-pre-wrap"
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
