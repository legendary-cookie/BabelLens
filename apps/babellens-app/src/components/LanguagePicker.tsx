import { useEffect, useMemo, useRef, useState } from "react";
import { CaretDown, Check, MagnifyingGlass } from "@phosphor-icons/react";

export interface LanguageOption {
  code: string;
  label: string;
}

export const ALL_LANGUAGES: LanguageOption[] = [
  { code: "auto", label: "Auto Detect" },
  { code: "en", label: "English" },
  { code: "zh", label: "Chinese (Mandarin · 中文)" },
  { code: "yue", label: "Cantonese (粵語)" },
  { code: "ja", label: "Japanese (日本語)" },
  { code: "ko", label: "Korean (한국어)" },
  { code: "es", label: "Spanish (Español)" },
  { code: "fr", label: "French (Français)" },
  { code: "de", label: "German (Deutsch)" },
  { code: "it", label: "Italian (Italiano)" },
  { code: "pt", label: "Portuguese (Português)" },
  { code: "ru", label: "Russian (Русский)" },
  { code: "ar", label: "Arabic (العربية)" },
  { code: "hi", label: "Hindi (हिन्दी)" },
  { code: "bn", label: "Bengali (বাংলা)" },
  { code: "ur", label: "Urdu (اردو)" },
  { code: "id", label: "Indonesian (Bahasa Indonesia)" },
  { code: "ms", label: "Malay (Bahasa Melayu)" },
  { code: "vi", label: "Vietnamese (Tiếng Việt)" },
  { code: "th", label: "Thai (ไทย)" },
  { code: "tl", label: "Filipino / Tagalog" },
  { code: "tr", label: "Turkish (Türkçe)" },
  { code: "nl", label: "Dutch (Nederlands)" },
  { code: "pl", label: "Polish (Polski)" },
  { code: "uk", label: "Ukrainian (Українська)" },
  { code: "cs", label: "Czech (Čeština)" },
  { code: "sk", label: "Slovak (Slovenčina)" },
  { code: "hu", label: "Hungarian (Magyar)" },
  { code: "ro", label: "Romanian (Română)" },
  { code: "bg", label: "Bulgarian (Български)" },
  { code: "el", label: "Greek (Ελληνικά)" },
  { code: "sv", label: "Swedish (Svenska)" },
  { code: "no", label: "Norwegian (Norsk)" },
  { code: "da", label: "Danish (Dansk)" },
  { code: "fi", label: "Finnish (Suomi)" },
  { code: "he", label: "Hebrew (עברית)" },
  { code: "fa", label: "Persian (فارسی)" },
  { code: "sw", label: "Swahili (Kiswahili)" },
  { code: "ta", label: "Tamil (தமிழ்)" },
  { code: "te", label: "Telugu (తెలుగు)" },
  { code: "mr", label: "Marathi (मराठी)" },
  { code: "gu", label: "Gujarati (ગુજરાતી)" },
  { code: "kn", label: "Kannada (ಕನ್ನಡ)" },
  { code: "ml", label: "Malayalam (മലയാളം)" },
  { code: "pa", label: "Punjabi (ਪੰਜਾਬੀ)" },
  { code: "my", label: "Burmese (မြန်မာ)" },
  { code: "km", label: "Khmer (ខ្មែរ)" },
  { code: "lo", label: "Lao (ລາວ)" },
  { code: "ne", label: "Nepali (नेपाली)" },
  { code: "si", label: "Sinhala (සිංහල)" },
  { code: "sr", label: "Serbian (Српски)" },
  { code: "hr", label: "Croatian (Hrvatski)" },
  { code: "ca", label: "Catalan (Català)" },
  { code: "af", label: "Afrikaans" },
];

interface LanguagePickerProps {
  value: string;
  onChange: (code: string) => void;
  allowAuto?: boolean;
  labelPrefix?: string;
  searchPlaceholder?: string;
  noMatchLabel?: string;
  autoDetectLabel?: string;
}

export function LanguagePicker({
  value,
  onChange,
  allowAuto = false,
  labelPrefix,
  searchPlaceholder = "Search 53 languages…",
  noMatchLabel = "No match",
  autoDetectLabel,
}: LanguagePickerProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const containerRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const options = useMemo(() => {
    const base = allowAuto ? ALL_LANGUAGES : ALL_LANGUAGES.filter((l) => l.code !== "auto");
    if (!autoDetectLabel) return base;
    return base.map((l) => (l.code === "auto" ? { ...l, label: autoDetectLabel } : l));
  }, [allowAuto, autoDetectLabel]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return options;
    return options.filter(
      (l) => l.label.toLowerCase().includes(q) || l.code.toLowerCase().includes(q)
    );
  }, [options, query]);

  const selected = options.find((l) => l.code === value) ?? options[0];

  useEffect(() => {
    if (open) {
      setTimeout(() => inputRef.current?.focus(), 10);
    } else {
      setQuery("");
    }
  }, [open]);

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDocClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDocClick);
      document.removeEventListener("keydown", onKey);
    };
  }, []);

  return (
    <div ref={containerRef} className="relative inline-block">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className="flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg hover:bg-white/[0.05] text-[13px] transition cursor-pointer"
      >
        {labelPrefix && <span className="text-[#6E6E75]">{labelPrefix}</span>}
        <span className="font-medium text-[#F4F3F0] whitespace-nowrap">
          {selected.label.split(" (")[0]}
        </span>
        <CaretDown size={12} className="text-[#6E6E75]" />
      </button>

      {open && (
        <div className="absolute start-0 top-full mt-1.5 w-64 max-w-[calc(100vw-2rem)] rounded-xl bg-[#141417] border border-white/10 shadow-2xl z-50 overflow-hidden">
          <div className="p-2 border-b border-white/[0.06] flex items-center gap-2">
            <MagnifyingGlass size={13} className="text-[#6E6E75] shrink-0" />
            <input
              ref={inputRef}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={searchPlaceholder}
              className="w-full bg-transparent text-xs text-[#F4F3F0] placeholder:text-[#5C5C62] focus:outline-none"
            />
          </div>
          <div className="max-h-64 overflow-y-auto p-1">
            {filtered.length === 0 ? (
              <div className="px-3 py-4 text-xs text-[#6E6E75] text-center">{noMatchLabel}</div>
            ) : (
              filtered.map((lang) => {
                const isSelected = lang.code === value;
                return (
                  <button
                    key={lang.code}
                    type="button"
                    onClick={() => {
                      onChange(lang.code);
                      setOpen(false);
                    }}
                    className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-lg text-xs text-start transition cursor-pointer ${
                      isSelected
                        ? "bg-[#1F1F24] text-[#F4F3F0] font-medium"
                        : "text-[#B4B4BA] hover:bg-white/[0.05] hover:text-[#F4F3F0]"
                    }`}
                  >
                    <span className="truncate">{lang.label}</span>
                    {isSelected && <Check size={12} className="text-[#D95D39] shrink-0" />}
                  </button>
                );
              })
            )}
          </div>
        </div>
      )}
    </div>
  );
}
