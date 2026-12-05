import React, { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown } from "lucide-react";

export interface GlassSelectOption {
  value: string;
  label: string;
  disabled?: boolean;
  description?: string;
}

export interface GlassSelectProps {
  id?: string;
  "data-automation-id"?: string;
  "aria-label"?: string;
  value: string;
  options: ReadonlyArray<GlassSelectOption>;
  onChange: (value: string) => void;
  disabled?: boolean;
  placeholder?: string;
  className?: string;
  size?: "sm" | "md";
  title?: string;
}

interface MenuCoords {
  top: number;
  left: number;
  width: number;
  maxHeight: number;
  placement: "bottom" | "top";
}

const MENU_GAP_PX = 6;
const VIEWPORT_PADDING_PX = 10;
const PREFERRED_MENU_MAX_HEIGHT = 264;
const ESTIMATED_OPTION_HEIGHT = 34;

export const GlassSelect: React.FC<GlassSelectProps> = ({
  id,
  "data-automation-id": dataAutomationId,
  "aria-label": ariaLabel,
  value,
  options,
  onChange,
  disabled = false,
  placeholder = "",
  className,
  size = "md",
  title,
}) => {
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState<number>(-1);
  const [coords, setCoords] = useState<MenuCoords | null>(null);

  const generatedId = useId();
  const listboxId = `${id ?? generatedId}-listbox`;

  const triggerWrapRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);

  const selectedOption = useMemo(
    () => options.find((opt) => opt.value === value) ?? null,
    [options, value]
  );

  const selectedLabel = selectedOption?.label ?? (value || placeholder);

  const findEnabledIndex = useCallback(
    (startIndex: number, step: 1 | -1): number => {
      if (options.length === 0) return -1;
      for (let i = 0; i < options.length; i += 1) {
        const idx = (startIndex + i * step + options.length) % options.length;
        if (!options[idx]?.disabled) return idx;
      }
      return -1;
    },
    [options]
  );

  const syncMenuCoords = useCallback(() => {
    const el = triggerWrapRef.current;
    if (!el || typeof window === "undefined") return;
    const rect = el.getBoundingClientRect();
    const vw = window.innerWidth || 1280;
    const vh = window.innerHeight || 800;

    const estimatedHeight = Math.min(
      PREFERRED_MENU_MAX_HEIGHT,
      Math.max(48, options.length * ESTIMATED_OPTION_HEIGHT + 12)
    );
    const spaceBelow = Math.max(0, vh - rect.bottom - VIEWPORT_PADDING_PX - MENU_GAP_PX);
    const spaceAbove = Math.max(0, rect.top - VIEWPORT_PADDING_PX - MENU_GAP_PX);
    const shouldFlipUp = spaceBelow < Math.min(estimatedHeight, 160) && spaceAbove > spaceBelow;

    const availableHeight = shouldFlipUp ? spaceAbove : spaceBelow;
    const maxHeight = Math.max(96, Math.min(PREFERRED_MENU_MAX_HEIGHT, availableHeight));
    const width = Math.max(rect.width, 148);
    const clampedLeft = Math.max(
      VIEWPORT_PADDING_PX,
      Math.min(rect.left, vw - width - VIEWPORT_PADDING_PX)
    );

    const top = shouldFlipUp
      ? Math.max(VIEWPORT_PADDING_PX, rect.top - MENU_GAP_PX)
      : Math.min(vh - VIEWPORT_PADDING_PX - 44, rect.bottom + MENU_GAP_PX);

    setCoords({
      top,
      left: clampedLeft,
      width,
      maxHeight,
      placement: shouldFlipUp ? "top" : "bottom",
    });
  }, [options.length]);

  useLayoutEffect(() => {
    if (!open) return;
    syncMenuCoords();
  }, [open, syncMenuCoords]);

  useEffect(() => {
    if (!open) return;
    const currentIdx = options.findIndex((opt) => opt.value === value && !opt.disabled);
    setActiveIndex(currentIdx >= 0 ? currentIdx : findEnabledIndex(0, 1));
  }, [open, options, value, findEnabledIndex]);

  useEffect(() => {
    if (!open) return;
    const handleOutsidePointerDown = (event: PointerEvent) => {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (triggerWrapRef.current?.contains(target)) return;
      if (menuRef.current?.contains(target)) return;
      setOpen(false);
    };
    const handleKeyEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        setOpen(false);
        inputRef.current?.focus();
      }
    };
    const handleReposition = () => syncMenuCoords();

    document.addEventListener("pointerdown", handleOutsidePointerDown, true);
    window.addEventListener("keydown", handleKeyEscape, true);
    window.addEventListener("resize", handleReposition, { passive: true });
    window.addEventListener("scroll", handleReposition, true);
    return () => {
      document.removeEventListener("pointerdown", handleOutsidePointerDown, true);
      window.removeEventListener("keydown", handleKeyEscape, true);
      window.removeEventListener("resize", handleReposition);
      window.removeEventListener("scroll", handleReposition, true);
    };
  }, [open, syncMenuCoords]);

  useEffect(() => {
    if (disabled && open) {
      setOpen(false);
    }
  }, [disabled, open]);

  const commitOption = useCallback(
    (option: GlassSelectOption | undefined) => {
      if (!option || option.disabled) return;
      if (option.value !== value) {
        onChange(option.value);
      }
      setOpen(false);
      inputRef.current?.focus();
    },
    [onChange, value]
  );

  const handleInputChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    if (disabled) return;
    const next = event.target.value;
    const matchByValue = options.find((opt) => !opt.disabled && opt.value === next);
    if (matchByValue) {
      onChange(matchByValue.value);
      return;
    }
    const matchByLabel = options.find((opt) => !opt.disabled && opt.label === next);
    if (matchByLabel) {
      onChange(matchByLabel.value);
    }
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (disabled) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      if (!open) {
        setOpen(true);
      } else {
        setActiveIndex((prev) => findEnabledIndex(prev < 0 ? 0 : prev + 1, 1));
      }
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) {
        setOpen(true);
      } else {
        setActiveIndex((prev) =>
          findEnabledIndex(prev < 0 ? options.length - 1 : prev - 1, -1)
        );
      }
      return;
    }
    if (event.key === "Home" && open) {
      event.preventDefault();
      setActiveIndex(findEnabledIndex(0, 1));
      return;
    }
    if (event.key === "End" && open) {
      event.preventDefault();
      setActiveIndex(findEnabledIndex(options.length - 1, -1));
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      if (!open) {
        setOpen(true);
      } else if (activeIndex >= 0 && options[activeIndex]) {
        commitOption(options[activeIndex]);
      } else {
        setOpen(false);
      }
      return;
    }
    if (event.key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
      return;
    }
    if (event.key === "Tab" && open) {
      setOpen(false);
    }
  };

  const wrapperClasses = [
    "nx-glass-select",
    size === "sm" ? "is-sm" : "is-md",
    open ? "is-open" : "",
    disabled ? "is-disabled" : "",
    className ?? "",
  ]
    .filter(Boolean)
    .join(" ");

  const heightPx = size === "sm" ? 28 : 32;

  return (
    <div
      ref={triggerWrapRef}
      className={wrapperClasses}
      style={{
        position: "relative",
        display: "inline-flex",
        alignItems: "center",
        minWidth: 0,
        height: `${heightPx}px`,
        padding: 0,
        borderRadius: "8px",
        border: open
          ? "1px solid var(--nx-accent)"
          : "1px solid var(--nx-border-strong)",
        background: "var(--nx-surface-elevated)",
        color: "var(--nx-fg-primary)",
        opacity: disabled ? 0.55 : 1,
        transition: "border-color 140ms ease, background-color 140ms ease, box-shadow 140ms ease",
        boxShadow: open
          ? "0 0 0 2px color-mix(in srgb, var(--nx-accent) 22%, transparent)"
          : "none",
      }}
    >
      <input
        ref={inputRef}
        id={id}
        type="text"
        readOnly
        role="combobox"
        data-automation-id={dataAutomationId}
        aria-label={ariaLabel}
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-controls={open ? listboxId : undefined}
        aria-activedescendant={
          open && activeIndex >= 0 ? `${listboxId}-opt-${activeIndex}` : undefined
        }
        disabled={disabled}
        value={selectedLabel}
        placeholder={placeholder}
        title={title ?? selectedLabel}
        className="nx-glass-select-trigger"
        onChange={handleInputChange}
        onClick={() => {
          if (!disabled) setOpen((prev) => !prev);
        }}
        onKeyDown={handleKeyDown}
        style={{
          width: "100%",
          height: "100%",
          minWidth: 0,
          margin: 0,
          padding: size === "sm" ? "0 26px 0 8px" : "0 28px 0 10px",
          border: "none",
          borderRadius: "inherit",
          background: "transparent",
          color: "inherit",
          font: "inherit",
          fontSize: size === "sm" ? "11.5px" : "12px",
          fontWeight: 500,
          lineHeight: 1.2,
          cursor: disabled ? "not-allowed" : "pointer",
          outline: "none",
          overflow: "hidden",
          textOverflow: "ellipsis",
          whiteSpace: "nowrap",
        }}
      />

      <span
        className={`nx-glass-select-chevron ${open ? "is-open" : ""}`}
        aria-hidden="true"
        style={{
          position: "absolute",
          right: size === "sm" ? "7px" : "8px",
          top: "50%",
          transform: open ? "translateY(-50%) rotate(180deg)" : "translateY(-50%)",
          display: "inline-flex",
          alignItems: "center",
          justifyContent: "center",
          color: open ? "var(--nx-fg-primary)" : "var(--nx-fg-secondary)",
          pointerEvents: "none",
          transition: "transform 150ms ease, color 150ms ease",
        }}
      >
        <ChevronDown size={size === "sm" ? 12 : 13} strokeWidth={2} aria-hidden="true" />
      </span>

      {open &&
        coords &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={menuRef}
            id={listboxId}
            role="listbox"
            aria-label={ariaLabel}
            className={`nx-glass-select-menu is-${coords.placement}`}
            style={{
              position: "fixed",
              top: `${coords.top}px`,
              left: `${coords.left}px`,
              width: `${coords.width}px`,
              maxHeight: `${coords.maxHeight}px`,
              transform: coords.placement === "top" ? "translateY(-100%)" : undefined,
              zIndex: 9999,
              overflowY: "auto",
              padding: "5px",
              borderRadius: "12px",
              border: "1px solid var(--nx-glass-border-strong, var(--nx-border-strong))",
              background: "var(--nx-glass-tint-3, var(--nx-modal-bg))",
              backdropFilter: "var(--nx-glass-blur-md, blur(18px))",
              WebkitBackdropFilter: "var(--nx-glass-blur-md, blur(18px))",
              boxShadow: "var(--nx-glass-shadow-float, var(--nx-shadow-popover))",
              display: "flex",
              flexDirection: "column",
              gap: "2px",
            }}
          >
            {options.map((opt, idx) => {
              const isSelected = opt.value === value;
              const isActive = idx === activeIndex;
              return (
                <button
                  key={opt.value}
                  id={`${listboxId}-opt-${idx}`}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  disabled={opt.disabled}
                  className={`nx-glass-select-option ${isSelected ? "is-selected" : ""} ${
                    isActive ? "is-active" : ""
                  } ${opt.disabled ? "is-disabled" : ""}`}
                  onMouseDown={(event) => {
                    event.preventDefault();
                  }}
                  onMouseEnter={() => {
                    if (!opt.disabled) setActiveIndex(idx);
                  }}
                  onClick={() => commitOption(opt)}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: "8px",
                    width: "100%",
                    minHeight: "30px",
                    padding: "6px 8px",
                    border: "none",
                    borderRadius: "8px",
                    background: isSelected
                      ? "var(--nx-accent-soft, rgba(59, 130, 246, 0.16))"
                      : isActive
                        ? "var(--nx-surface-hover)"
                        : "transparent",
                    color: isSelected ? "var(--nx-fg-primary)" : "var(--nx-fg-secondary)",
                    fontSize: "12px",
                    fontWeight: isSelected ? 600 : 500,
                    textAlign: "left",
                    cursor: opt.disabled ? "not-allowed" : "pointer",
                    opacity: opt.disabled ? 0.45 : 1,
                    transition: "background-color 110ms ease, color 110ms ease",
                  }}
                >
                  <span
                    className="nx-glass-select-option-label"
                    style={{
                      minWidth: 0,
                      flex: 1,
                      overflow: "hidden",
                      textOverflow: "ellipsis",
                      whiteSpace: "nowrap",
                    }}
                  >
                    {opt.label}
                  </span>
                  {isSelected && (
                    <Check
                      size={13}
                      strokeWidth={2.2}
                      className="nx-glass-select-check"
                      aria-hidden="true"
                      style={{ color: "var(--nx-accent)", flexShrink: 0 }}
                    />
                  )}
                </button>
              );
            })}
          </div>,
          document.body
        )}
    </div>
  );
};
