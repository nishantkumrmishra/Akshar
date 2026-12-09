import { useCallback, useEffect, useId, useRef, useState } from "react";
import type React from "react";
import { CheckIcon, ChevronDownIcon } from "./WinIcons";

export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
  hint?: string;
}

interface CustomSelectProps<T extends string = string> {
  id?: string;
  ariaLabel?: string;
  value: T;
  options: SelectOption<T>[];
  onChange: (value: T) => void;
  className?: string;
  menuAlign?: "left" | "right";
  menuPlacement?: "down" | "up";
  preventFocusSteal?: boolean;
  disabled?: boolean;
  closeSignal?: number;
  onOpenChange?: (open: boolean) => void;
}

export default function CustomSelect<T extends string = string>({
  id,
  ariaLabel,
  value,
  options,
  onChange,
  className = "",
  menuAlign = "left",
  menuPlacement = "down",
  preventFocusSteal = false,
  disabled = false,
  closeSignal,
  onOpenChange,
}: CustomSelectProps<T>) {
  const [open, setOpen] = useState(false);
  const [highlightedIdx, setHighlightedIdx] = useState<number>(() =>
    Math.max(
      0,
      options.findIndex((o) => o.value === value),
    ),
  );
  const rootRef = useRef<HTMLDivElement>(null);
  const openRef = useRef(false);
  const prevCloseSignalRef = useRef(closeSignal);
  const onOpenChangeRef = useRef(onOpenChange);
  onOpenChangeRef.current = onOpenChange;
  const listId = useId();

  const selectedOption =
    options.find((o) => o.value === value) ?? options[0] ?? null;

  const setOpenState = useCallback(
    (next: boolean) => {
      if (disabled && next) return;
      if (openRef.current === next) return;
      openRef.current = next;
      setOpen(next);
      onOpenChangeRef.current?.(next);
    },
    [disabled],
  );

  useEffect(() => {
    if (disabled && openRef.current) {
      setOpenState(false);
    }
  }, [disabled, setOpenState]);

  useEffect(() => {
    if (
      closeSignal !== undefined &&
      closeSignal !== prevCloseSignalRef.current
    ) {
      prevCloseSignalRef.current = closeSignal;
      setOpenState(false);
    }
  }, [closeSignal, setOpenState]);

  useEffect(() => {
    if (!open) return;
    const idx = options.findIndex((o) => o.value === value);
    setHighlightedIdx(idx >= 0 ? idx : 0);

    const handlePointerDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpenState(false);
      }
    };
    const handleBlur = () => setOpenState(false);
    document.addEventListener("mousedown", handlePointerDown);
    window.addEventListener("blur", handleBlur);
    return () => {
      document.removeEventListener("mousedown", handlePointerDown);
      window.removeEventListener("blur", handleBlur);
    };
  }, [open, options, value, setOpenState]);

  const handleSelect = (optValue: T) => {
    onChange(optValue);
    setOpenState(false);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    if (!open) {
      if (
        e.key === "ArrowDown" ||
        e.key === "ArrowUp" ||
        e.key === "Enter" ||
        e.key === " "
      ) {
        e.preventDefault();
        setOpenState(true);
      }
      return;
    }

    if (e.key === "Escape" || e.key === "Tab") {
      e.preventDefault();
      setOpenState(false);
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setHighlightedIdx((prev) => (prev + 1) % Math.max(1, options.length));
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      setHighlightedIdx((prev) =>
        (prev - 1 + Math.max(1, options.length)) % Math.max(1, options.length),
      );
      return;
    }
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      const target = options[highlightedIdx];
      if (target) {
        handleSelect(target.value);
      }
    }
  };

  const handleMouseDown = (e: React.MouseEvent) => {
    if (preventFocusSteal) {
      e.preventDefault();
    }
  };

  return (
    <div
      ref={rootRef}
      className={`custom-select ${open ? "is-open" : ""} ${disabled ? "is-disabled" : ""} ${className}`.trim()}
    >
      <button
        id={id}
        type="button"
        role="combobox"
        aria-label={ariaLabel}
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-controls={listId}
        disabled={disabled}
        className="custom-select-trigger"
        onMouseDown={handleMouseDown}
        onClick={() => setOpenState(!openRef.current)}
        onKeyDown={handleKeyDown}
      >
        <span className="custom-select-value">
          {selectedOption ? selectedOption.label : ""}
        </span>
        <ChevronDownIcon className="win-icon-sm custom-select-chevron" />
      </button>

      {open && (
        <div
          id={listId}
          role="listbox"
          aria-label={ariaLabel}
          className={`custom-select-menu ${menuAlign === "right" ? "is-align-right" : ""} ${menuPlacement === "up" ? "is-menu-up" : ""}`.trim()}
        >
          {options.map((opt, idx) => {
            const selected = opt.value === value;
            const highlighted = idx === highlightedIdx;
            return (
              <button
                key={opt.value}
                type="button"
                role="option"
                aria-selected={selected}
                className={`custom-select-option ${selected ? "is-selected" : ""} ${
                  highlighted ? "is-highlighted" : ""
                }`.trim()}
                onMouseDown={handleMouseDown}
                onMouseEnter={() => setHighlightedIdx(idx)}
                onClick={() => handleSelect(opt.value)}
              >
                <span className="custom-select-option-label" title={opt.label}>
                  {opt.label}
                </span>
                {(opt.hint || selected) && (
                  <span className="custom-select-option-right">
                    {opt.hint && (
                      <span className="custom-select-option-hint">
                        {opt.hint}
                      </span>
                    )}
                    {selected && (
                      <CheckIcon className="win-icon-sm custom-select-check" />
                    )}
                  </span>
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
