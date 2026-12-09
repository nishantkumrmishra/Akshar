import { useMemo, useState } from "react";
import CustomSelect from "./CustomSelect";
import { CheckIcon, CopyIcon, TrashIcon } from "./WinIcons";
import { HistoryEntry } from "../types";

interface HistoryViewProps {
  entries: HistoryEntry[];
  onClearAll: () => void;
  onDeleteEntry: (id: string) => void;
  onReuseEntry: (entry: HistoryEntry) => void;
}

type HistoryFilter = "all" | "Transliterate" | "Translate";

function formatRelativeTime(ts: number): string {
  const diffSec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (diffSec < 60) return "Just now";
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return `${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs}h ago`;
  const days = Math.floor(hrs / 24);
  return `${days}d ago`;
}

export default function HistoryView({
  entries,
  onClearAll,
  onDeleteEntry,
  onReuseEntry,
}: HistoryViewProps) {
  const [filter, setFilter] = useState<HistoryFilter>("all");
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const visible = useMemo(() => {
    if (filter === "all") return entries;
    return entries.filter((e) => e.actionLabel === filter);
  }, [entries, filter]);

  const handleCopy = async (entry: HistoryEntry) => {
    try {
      await navigator.clipboard.writeText(entry.outputText);
      setCopiedId(entry.id);
      setTimeout(() => {
        setCopiedId((cur) => (cur === entry.id ? null : cur));
      }, 1200);
    } catch {
      // ignore clipboard errors
    }
  };

  return (
    <section className="shell-view">
      <header className="view-header">
        <div>
          <h2 className="view-title">Conversion History</h2>
          <p className="view-subtitle">
            Recent local transliterations and translations stored on your PC.
          </p>
        </div>

        <div className="history-header-controls">
          <CustomSelect
            id="history-filter"
            ariaLabel="Filter history"
            value={filter}
            options={[
              { value: "all", label: "All Actions" },
              { value: "Transliterate", label: "Transliterate" },
              { value: "Translate", label: "Translate" },
            ]}
            onChange={setFilter}
            className="history-filter-select"
          />
          <button
            type="button"
            className="fluent-btn"
            disabled={entries.length === 0}
            onClick={onClearAll}
          >
            Clear All
          </button>
        </div>
      </header>

      {visible.length === 0 ? (
        <div className="fluent-card history-empty">
          <strong>
            {entries.length === 0
              ? "No conversions yet"
              : "No matching history entries"}
          </strong>
          <span>
            {entries.length === 0
              ? "Convert text in the Converter view and recent results will appear here."
              : "Try switching the action filter to All Actions."}
          </span>
        </div>
      ) : (
        <div className="history-list">
          {visible.map((entry) => (
            <article key={entry.id} className="fluent-card history-item">
              <div className="history-item-copy">
                <p className="history-source">{entry.sourceText}</p>
                <p className="history-output">{entry.outputText}</p>
              </div>

              <div className="history-item-meta">
                <span className="pill-badge pill-accent">
                  {entry.actionLabel}
                </span>
                <span className="mono-sm history-time">
                  {formatRelativeTime(entry.createdAt)}
                </span>
                <button
                  type="button"
                  className="fluent-btn compact-icon-btn"
                  title="Copy converted output"
                  aria-label="Copy converted output"
                  onClick={() => void handleCopy(entry)}
                >
                  {copiedId === entry.id ? (
                    <CheckIcon className="win-icon-sm" />
                  ) : (
                    <CopyIcon className="win-icon-sm" />
                  )}
                </button>
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={() => onReuseEntry(entry)}
                >
                  Open
                </button>
                <button
                  type="button"
                  className="fluent-btn compact-icon-btn danger-btn"
                  title="Remove entry"
                  aria-label="Remove entry"
                  onClick={() => onDeleteEntry(entry.id)}
                >
                  <TrashIcon className="win-icon-sm" />
                </button>
              </div>
            </article>
          ))}
        </div>
      )}
    </section>
  );
}
