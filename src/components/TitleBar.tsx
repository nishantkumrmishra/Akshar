import { useEffect, useMemo, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  CloseIcon,
  MaximizeIcon,
  MinimizeIcon,
  RestoreIcon,
  SearchIcon,
} from "./WinIcons";
import {
  ConversionTask,
  HistoryEntry,
  MainNavView,
  ModelStatus,
  TASKS,
} from "../types";

export interface SearchJumpTarget {
  id: string;
  category: "Mode" | "Model" | "History" | "Setting";
  title: string;
  subtitle: string;
  onSelect: () => void;
}

interface TitleBarProps {
  models: ModelStatus[];
  history: HistoryEntry[];
  onSelectTask: (task: ConversionTask) => void;
  onNavigate: (view: MainNavView) => void;
  onLoadHistoryEntry: (entry: HistoryEntry) => void;
}

export default function TitleBar({
  models,
  history,
  onSelectTask,
  onNavigate,
  onLoadHistoryEntry,
}: TitleBarProps) {
  const [isMaximized, setIsMaximized] = useState(false);
  const [query, setQuery] = useState("");
  const [searchOpen, setSearchOpen] = useState(false);
  const searchBoxRef = useRef<HTMLDivElement>(null);
  const isTauri = "__TAURI_INTERNALS__" in window;

  useEffect(() => {
    if (!isTauri) return;
    const win = getCurrentWindow();
    win.isMaximized().then(setIsMaximized).catch(() => {});
  }, [isTauri]);

  useEffect(() => {
    if (!searchOpen) return;
    const onDown = (e: MouseEvent) => {
      if (
        searchBoxRef.current &&
        !searchBoxRef.current.contains(e.target as Node)
      ) {
        setSearchOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [searchOpen]);

  const handleMinimize = () => {
    if (!isTauri) return;
    void getCurrentWindow().minimize();
  };

  const handleToggleMaximize = async () => {
    if (!isTauri) return;
    const win = getCurrentWindow();
    await win.toggleMaximize();
    setIsMaximized(await win.isMaximized());
  };

  const handleClose = () => {
    if (!isTauri) return;
    void getCurrentWindow().close();
  };

  const results = useMemo<SearchJumpTarget[]>(() => {
    const q = query.trim().toLowerCase();
    if (!q) return [];

    const items: SearchJumpTarget[] = [];

    for (const task of TASKS) {
      const hay =
        `${task.label} ${task.shortLabel} ${task.actionLabel} ${task.example}`.toLowerCase();
      if (hay.includes(q)) {
        items.push({
          id: `task:${task.id}`,
          category: "Mode",
          title: task.shortLabel,
          subtitle: task.dictateOnly
            ? `Dictate · ${task.example}`
            : `${task.actionLabel} · ${task.example}`,
          onSelect: () => {
            onSelectTask(task.id);
            onNavigate(task.dictateOnly ? "dictation" : "converter");
          },
        });
      }
    }

    for (const model of models) {
      const hay =
        `${model.name} ${model.task} ${model.languages.join(" ")} ${model.license}`.toLowerCase();
      if (hay.includes(q)) {
        items.push({
          id: `model:${model.id}`,
          category: "Model",
          title: model.name,
          subtitle: `${model.installed ? "Installed" : "Not installed"} · ${model.sizeLabel}`,
          onSelect: () => onNavigate("models"),
        });
      }
    }

    for (const entry of history) {
      const hay =
        `${entry.sourceText} ${entry.outputText} ${entry.taskShortLabel}`.toLowerCase();
      if (hay.includes(q)) {
        items.push({
          id: `hist:${entry.id}`,
          category: "History",
          title: entry.sourceText,
          subtitle: `${entry.taskShortLabel} → ${entry.outputText}`,
          onSelect: () => {
            onLoadHistoryEntry(entry);
            onNavigate("converter");
          },
        });
      }
    }

    const settingShortcuts: {
      id: string;
      keywords: string;
      title: string;
      subtitle: string;
      view: MainNavView;
    }[] = [
      {
        id: "set:theme",
        keywords: "theme dark light system corners appearance window on top",
        title: "Appearance & Window Geometry",
        subtitle: "Theme, Windows 11 corners, always-on-top",
        view: "settings",
      },
      {
        id: "set:hotkey",
        keywords: "hotkey shortcut ctrl+alt+h corrections rules auto convert",
        title: "Hotkeys & Personal Corrections",
        subtitle: "Global capture shortcut and word replacement rules",
        view: "settings",
      },
      {
        id: "set:voice",
        keywords:
          "voice dictation microphone speech punctuation continuous moonshine",
        title: "Voice Dictation",
        subtitle: "Offline voice status and shortcut settings",
        view: "dictation",
      },
    ];

    for (const sc of settingShortcuts) {
      if (sc.keywords.includes(q) || sc.title.toLowerCase().includes(q)) {
        items.push({
          id: sc.id,
          category: "Setting",
          title: sc.title,
          subtitle: sc.subtitle,
          onSelect: () => onNavigate(sc.view),
        });
      }
    }

    return items.slice(0, 8);
  }, [query, models, history, onSelectTask, onNavigate, onLoadHistoryEntry]);

  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-left" data-tauri-drag-region>
        <h1 className="app-title" data-tauri-drag-region>
          Akshar
        </h1>
      </div>

      <div className="titlebar-search-wrap" ref={searchBoxRef}>
        <SearchIcon className="titlebar-search-icon" aria-hidden="true" />
        <label htmlFor="app-top-search" className="sr-only">
          Search modes, models, or history
        </label>
        <input
          id="app-top-search"
          type="search"
          className="titlebar-search-input"
          placeholder="Search modes, models, or history..."
          value={query}
          onFocus={() => setSearchOpen(true)}
          onChange={(e) => {
            setQuery(e.target.value);
            setSearchOpen(true);
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              setSearchOpen(false);
              setQuery("");
            } else if (e.key === "Enter" && results.length > 0) {
              e.preventDefault();
              results[0].onSelect();
              setSearchOpen(false);
              setQuery("");
            }
          }}
        />
        {searchOpen && query.trim().length > 0 && (
          <div className="titlebar-search-popover" role="listbox">
            {results.length === 0 ? (
              <div className="titlebar-search-empty">
                No matching modes, models, or history entries.
              </div>
            ) : (
              results.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  role="option"
                  className="titlebar-search-item"
                  onClick={() => {
                    item.onSelect();
                    setSearchOpen(false);
                    setQuery("");
                  }}
                >
                  <span className="search-item-badge">{item.category}</span>
                  <span className="search-item-copy">
                    <strong>{item.title}</strong>
                    <span>{item.subtitle}</span>
                  </span>
                </button>
              ))
            )}
          </div>
        )}
      </div>

      <div className="titlebar-right">
        <div
          className="caption-controls"
          role="group"
          aria-label="Window controls"
        >
          <button
            type="button"
            className="caption-btn"
            onClick={handleMinimize}
            title="Minimize"
            aria-label="Minimize window"
          >
            <MinimizeIcon className="caption-icon" />
          </button>
          <button
            type="button"
            className="caption-btn"
            onClick={() => void handleToggleMaximize()}
            title={isMaximized ? "Restore" : "Maximize"}
            aria-label={isMaximized ? "Restore window" : "Maximize window"}
          >
            {isMaximized ? (
              <RestoreIcon className="caption-icon" />
            ) : (
              <MaximizeIcon className="caption-icon" />
            )}
          </button>
          <button
            type="button"
            className="caption-btn caption-close"
            onClick={handleClose}
            title="Close"
            aria-label="Close window"
          >
            <CloseIcon className="caption-icon" />
          </button>
        </div>
      </div>
    </header>
  );
}
