import { useMemo, useState } from "react";
import type { ToastMessage } from "../App";
import { errorMessage, invoke } from "../lib/bridge";
import { filterHistory, formatClock, groupHistoryByDay } from "../lib/format";
import { deviceLabel, effectiveHistoryRetention } from "../lib/platform";
import type { AppSettings, Bootstrap, HistoryEntry, HistoryStateResponse, SettingsSection } from "../lib/types";

interface HistoryProps {
  boot: Bootstrap;
  onBootChange: (patch: Partial<Bootstrap>) => void;
  onOpenDictation: () => void;
  onOpenSettings: (section: SettingsSection) => void;
  onToast: (toast: ToastMessage) => void;
}

export default function History({ boot, onBootChange, onOpenDictation, onOpenSettings, onToast }: HistoryProps) {
  const [search, setSearch] = useState("");
  const [expandedIds, setExpandedIds] = useState<Set<string>>(() => new Set());
  const [confirmClear, setConfirmClear] = useState(false);
  const [busy, setBusy] = useState(false);

  const settings = boot.settings;
  const retention = effectiveHistoryRetention(settings);
  const dev = deviceLabel(boot.app);

  const filtered = useMemo(() => filterHistory(boot.history, search), [boot.history, search]);
  const groups = useMemo(() => groupHistoryByDay(filtered), [filtered]);

  const toggleExpand = (id: string) => {
    setExpandedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const enableHistory = async () => {
    setBusy(true);
    try {
      const saved = await invoke<AppSettings>("update_app_settings", {
        patch: { saveHistory: true, historyRetention: "sevenDays" },
      });
      const state = await invoke<HistoryStateResponse>("get_history_state");
      onBootChange({ settings: saved, history: state.entries });
      onToast({ headline: "7-day local history turned on", detail: `Stored only on ${dev}. Audio is never saved.`, tone: "success" });
    } catch (err) {
      onToast({ headline: "Could not enable history", detail: errorMessage(err), tone: "error" });
    } finally {
      setBusy(false);
    }
  };

  const copyEntry = async (entry: HistoryEntry) => {
    try {
      await invoke("copy_text", { text: entry.text });
      onToast({ headline: "Copied to clipboard", tone: "success" });
    } catch (err) {
      onToast({ headline: "Copy failed", detail: errorMessage(err), tone: "error" });
    }
  };

  const deleteEntry = async (entry: HistoryEntry) => {
    setBusy(true);
    try {
      const res = await invoke<HistoryStateResponse>("delete_history_entry_cmd", { id: entry.id });
      setExpandedIds((prev) => {
        const next = new Set(prev);
        next.delete(entry.id);
        return next;
      });
      onBootChange({ history: res.entries });
    } catch (err) {
      onToast({ headline: "Could not delete entry", detail: errorMessage(err), tone: "error" });
    } finally {
      setBusy(false);
    }
  };

  const clearAll = async () => {
    setBusy(true);
    try {
      await invoke("clear_history");
      setExpandedIds(new Set());
      setConfirmClear(false);
      onBootChange({ history: [] });
      onToast({ headline: "History cleared", tone: "info" });
    } catch (err) {
      onToast({ headline: "Could not clear history", detail: errorMessage(err), tone: "error" });
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="page history-page" aria-labelledby="history-page-heading">
      <header className="history-page-head">
        <h1 id="history-page-heading" className="display-heading">History</h1>
        <p className="lede">
          Completed dictations kept locally on {dev}. Transcript text and source app only — audio is never saved.
        </p>
        <div className="history-status-line">
          <span className={`status-tag ${settings.saveHistory ? "ok" : "neutral"}`}>
            {settings.saveHistory
              ? retention === "sevenDays"
                ? "Kept 7 days"
                : "Kept until deleted"
              : "History off"}
          </span>
          {settings.saveHistory && <span className="subtle">{boot.history.length} saved</span>}
        </div>
      </header>

      {!settings.saveHistory && (
        <section className="setting-block history-card">
          <h2>Dictation history is off</h2>
          <p className="muted">
            Turn it on to keep a searchable local record of completed dictations. New opt-ins keep history for seven days by
            default; you can choose Keep all, delete individual entries, or clear everything.
          </p>
          <p className="field-hint">
            Only transcript text and the source app name are stored. Audio is never saved, cancelled sessions are never stored,
            and nothing is written before you opt in.
          </p>
          <div className="button-row">
            <button className="button primary" onClick={() => void enableHistory()} disabled={busy}>
              Turn on 7-day history
            </button>
            <button className="button" onClick={() => onOpenSettings("privacy")}>
              Open Privacy settings
            </button>
          </div>
        </section>
      )}

      {settings.saveHistory && boot.history.length === 0 && (
        <section className="setting-block history-card">
          <h2>No saved dictations yet</h2>
          <p className="muted">
            Completed dictations appear here automatically — including hands-free recordings, clipboard fallbacks and approved
            Review inserts or copies. Cancelled sessions and typed renderer tests are never saved.
          </p>
          <div className="button-row">
            <button className="button primary" onClick={onOpenDictation}>
              Go to Dictation
            </button>
          </div>
        </section>
      )}

      {settings.saveHistory && boot.history.length > 0 && (
        <>
          <div className="history-search-row">
            <label className="sr-only" htmlFor="history-search">Search transcripts or source apps</label>
            <input
              id="history-search"
              type="search"
              className="input"
              placeholder="Search transcripts or source apps"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
            {search && (
              <button className="button small quiet" onClick={() => setSearch("")}>
                Clear
              </button>
            )}
          </div>

          {groups.length === 0 ? (
            <section className="setting-block history-card">
              <h2>No matching dictations</h2>
              <p className="muted">Nothing in saved transcripts or source app names matches “{search}”.</p>
              <button className="button small" onClick={() => setSearch("")}>
                Clear search
              </button>
            </section>
          ) : (
            <div className="history-groups">
              {groups.map((group) => (
                <section key={group.key} className="history-day-group" aria-label={group.title}>
                  <h2 className="history-day-title">{group.title}</h2>
                  <ul className="history-entry-list">
                    {group.entries.map((entry) => {
                      const expanded = expandedIds.has(entry.id);
                      const source = entry.appName?.trim() || "Unknown source";
                      return (
                        <li key={entry.id} className="history-entry-row">
                          <div className="history-entry-copy">
                            <p className={`history-entry-text ${expanded ? "is-expanded" : ""}`} dir="auto">{entry.text}</p>
                            <span className="history-meta">
                              {source} · {formatClock(entry.createdAtUnix)}
                            </span>
                          </div>
                          <div className="history-entry-actions">
                            <button className="button small quiet" onClick={() => toggleExpand(entry.id)}>
                              {expanded ? "Collapse" : "Read"}
                            </button>
                            <button className="button small" onClick={() => void copyEntry(entry)}>
                              Copy
                            </button>
                            <button
                              className="button small danger-quiet"
                              onClick={() => void deleteEntry(entry)}
                              disabled={busy}
                              aria-label={`Delete transcript from ${source}`}
                            >
                              Delete
                            </button>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                </section>
              ))}
            </div>
          )}

          <div className="history-clear-row">
            <span className="field-hint">
              {retention === "sevenDays"
                ? "Saved transcripts are deleted automatically after seven days."
                : "Saved transcripts stay until you delete them or turn history off."}
            </span>
            {!confirmClear ? (
              <button className="button small danger-quiet" onClick={() => setConfirmClear(true)} disabled={busy}>
                Clear all history…
              </button>
            ) : (
              <div className="button-row" role="alertdialog" aria-label="Confirm clearing history">
                <span className="field-hint">Delete all saved transcripts permanently?</span>
                <button className="button small danger" onClick={() => void clearAll()} disabled={busy}>
                  Clear All
                </button>
                <button className="button small quiet" onClick={() => setConfirmClear(false)} disabled={busy}>
                  Cancel
                </button>
              </div>
            )}
          </div>
        </>
      )}
    </main>
  );
}
