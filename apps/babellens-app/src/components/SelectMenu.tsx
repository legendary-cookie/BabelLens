import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { CaretDown, Check, MagnifyingGlass } from "@phosphor-icons/react";

export interface SelectOption {
  value: string;
  label: string;
  group?: string;
  disabled?: boolean;
}

interface SelectMenuProps {
  value: string;
  onChange: (value: string) => void;
  options: SelectOption[];
  ariaLabel?: string;
  searchable?: boolean;
  searchPlaceholder?: string;
  noMatchLabel?: string;
  align?: "start" | "end";
  containerClassName?: string;
  triggerClassName?: string;
  menuClassName?: string;
  placeholder?: string;
}

interface MenuCoords {
  left: number;
  width: number;
  top?: number;
  bottom?: number;
  maxListHeight: number;
  dir: "ltr" | "rtl";
}

/**
 * Custom obsidian popover select menu matching LanguagePicker styling,
 * portaled into document.body with viewport clamping and auto-flip so
 * scroll containers and edge-aligned triggers never clip.
 */
export function SelectMenu({
  value,
  onChange,
  options,
  ariaLabel,
  searchable = false,
  searchPlaceholder = "Search…",
  noMatchLabel = "No match",
  align = "start",
  containerClassName,
  triggerClassName,
  menuClassName,
  placeholder,
}: SelectMenuProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [coords, setCoords] = useState<MenuCoords | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const selected = useMemo(
    () => options.find((opt) => opt.value === value),
    [options, value]
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!searchable || !q) return options;
    return options.filter(
      (opt) =>
        opt.label.toLowerCase().includes(q) ||
        opt.value.toLowerCase().includes(q) ||
        (opt.group ? opt.group.toLowerCase().includes(q) : false)
    );
  }, [options, query, searchable]);

  const updatePosition = useCallback(() => {
    const trigger = triggerRef.current;
    if (!trigger) return;
    const rect = trigger.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const margin = 8;
    const gap = 6;

    // Infer a sensible preferred width from menuClassName Tailwind width hints or trigger width.
    let preferredWidth = rect.width;
    if (menuClassName?.includes("w-80") && vw >= 640) preferredWidth = 320;
    else if (menuClassName?.includes("w-72") && (vw >= 640 || !menuClassName.includes("w-full"))) preferredWidth = 288;
    else if (menuClassName?.includes("w-64") && (vw >= 640 || !menuClassName.includes("w-full"))) preferredWidth = 256;
    else if (menuClassName?.includes("w-56") && (vw >= 640 || !menuClassName.includes("w-full"))) preferredWidth = 224;
    else preferredWidth = Math.max(rect.width, 224);

    const width = Math.min(vw - margin * 2, Math.max(rect.width, preferredWidth));
    const dir = getComputedStyle(trigger).direction === "rtl" ? "rtl" : "ltr";
    const alignRight = dir === "rtl" ? align === "start" : align === "end";
    const rawLeft = alignRight ? rect.right - width : rect.left;
    const left = Math.max(margin, Math.min(vw - width - margin, rawLeft));

    const spaceBelow = vh - rect.bottom - gap - margin;
    const spaceAbove = rect.top - gap - margin;
    const openUpward = spaceBelow < 220 && spaceAbove > spaceBelow;
    const availableHeight = Math.max(120, openUpward ? spaceAbove : spaceBelow);
    const searchChrome = searchable ? 42 : 0;
    const maxListHeight = Math.min(256, Math.max(96, availableHeight - searchChrome - 10));

    setCoords(
      openUpward
        ? { left, width, bottom: vh - rect.top + gap, maxListHeight, dir }
        : { left, width, top: rect.bottom + gap, maxListHeight, dir }
    );
  }, [align, menuClassName, searchable]);

  useLayoutEffect(() => {
    if (!open) {
      setCoords(null);
      return;
    }
    updatePosition();
  }, [open, updatePosition, filtered.length]);

  useEffect(() => {
    if (open && searchable) {
      const id = window.setTimeout(() => inputRef.current?.focus(), 10);
      return () => window.clearTimeout(id);
    }
    if (!open) {
      setQuery("");
    }
  }, [open, searchable]);

  useEffect(() => {
    if (!open) return;
    const onDocClick = (e: MouseEvent) => {
      const target = e.target as Node;
      if (triggerRef.current?.contains(target) || menuRef.current?.contains(target)) {
        return;
      }
      setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpen(false);
        triggerRef.current?.focus();
      }
    };
    const onViewportChange = (e: Event) => {
      if (menuRef.current && e.target instanceof Node && menuRef.current.contains(e.target)) {
        return;
      }
      updatePosition();
    };
    document.addEventListener("mousedown", onDocClick);
    document.addEventListener("keydown", onKey);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("scroll", onViewportChange, true);
    return () => {
      document.removeEventListener("mousedown", onDocClick);
      document.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("scroll", onViewportChange, true);
    };
  }, [open, updatePosition]);

  const displayLabel = selected?.label ?? placeholder ?? value;

  return (
    <div className={`relative ${containerClassName ?? "inline-block"}`}>
      <button
        ref={triggerRef}
        type="button"
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className={`flex items-center justify-between gap-2 bg-[#141417] hover:bg-[#1A1A1F] border border-white/[0.06] rounded-lg px-3 py-2 text-xs text-[#F4F3F0] transition cursor-pointer focus:outline-none focus-visible:border-white/20 min-w-0 ${
          triggerClassName ?? ""
        }`}
      >
        <span className="truncate">{displayLabel}</span>
        <CaretDown
          size={12}
          className={`text-[#6E6E75] shrink-0 transition-transform duration-150 ${
            open ? "rotate-180" : ""
          }`}
        />
      </button>

      {open &&
        coords &&
        createPortal(
          <div
            ref={menuRef}
            dir={coords.dir}
            style={{
              position: "fixed",
              left: `${coords.left}px`,
              width: `${coords.width}px`,
              ...(coords.top !== undefined ? { top: `${coords.top}px` } : {}),
              ...(coords.bottom !== undefined ? { bottom: `${coords.bottom}px` } : {}),
            }}
            className="rounded-xl bg-[#141417] border border-white/10 shadow-2xl z-[100] overflow-hidden"
          >
            {searchable && (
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
            )}
            <div
              role="listbox"
              aria-label={ariaLabel}
              style={{ maxHeight: `${coords.maxListHeight}px` }}
              className="overflow-y-auto p-1"
            >
              {filtered.length === 0 ? (
                <div className="px-3 py-4 text-xs text-[#6E6E75] text-center">{noMatchLabel}</div>
              ) : (
                filtered.map((opt, idx) => {
                  const prevGroup = idx > 0 ? filtered[idx - 1].group : undefined;
                  const showGroupHeader = Boolean(opt.group && opt.group !== prevGroup);
                  const isSelected = opt.value === value;
                  return (
                    <Fragment key={opt.value}>
                      {showGroupHeader && (
                        <div
                          role="presentation"
                          className={`${
                            idx > 0 ? "mt-1 pt-2 border-t border-white/[0.06]" : "pt-1.5"
                          } text-[10px] font-medium uppercase tracking-[0.08em] text-[#6E6E75] px-2.5 pb-1 text-start`}
                        >
                          {opt.group}
                        </div>
                      )}
                      <button
                        type="button"
                        role="option"
                        aria-selected={isSelected}
                        disabled={opt.disabled}
                        onClick={() => {
                          if (opt.disabled) return;
                          onChange(opt.value);
                          setOpen(false);
                        }}
                        className={`w-full flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg text-xs text-start transition ${
                          opt.disabled
                            ? "opacity-45 cursor-not-allowed text-[#6E6E75]"
                            : isSelected
                            ? "bg-[#1F1F24] text-[#F4F3F0] font-medium cursor-pointer"
                            : "text-[#B4B4BA] hover:bg-white/[0.05] hover:text-[#F4F3F0] cursor-pointer"
                        }`}
                      >
                        <span className="truncate">{opt.label}</span>
                        {isSelected && <Check size={12} className="text-[#D95D39] shrink-0" />}
                      </button>
                    </Fragment>
                  );
                })
              )}
            </div>
          </div>,
          document.body
        )}
    </div>
  );
}
