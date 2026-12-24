import { useCallback, useEffect, useRef, useState } from "react";
import { errorMessage, invoke, isTauriRuntime, listen } from "./lib/bridge";
import { applyTheme, watchSystemTheme } from "./lib/theme";
import type { Bootstrap, DownloadView, SessionView, SettingsSection, ViewName } from "./lib/types";
import { BrandMark } from "./components/Artwork";
import Home from "./components/Home";
import Overlay from "./components/Overlay";
import Review from "./components/Review";
import Settings from "./components/Settings";
import Setup from "./components/Setup";

export interface ToastMessage {
  headline: string;
  detail?: string;
  tone?: "info" | "warn" | "error" | "success";
}

export function needsReview(session: SessionView, settings: Bootstrap["settings"]): boolean {
  if (session.stage !== "review" || session.committed) return false;
  if (session.source === "typed") return true;
  const renderNeeds = session.render ? session.render.status !== "rendered" : false;
  const rewriteInvolved = settings.rewriteEnabled || session.rewriteState !== "idle" || Boolean(session.rewrite);
  return renderNeeds || rewriteInvolved;
}

function AppChrome({
  localOnly,
  showPreviewDots,
  onHome,
}: {
  localOnly: boolean;
  showPreviewDots: boolean;
  onHome: () => void;
}) {
  return (
    <header className="app-chrome" data-tauri-drag-region>
      {showPreviewDots && (
        <span className="chrome-dots" aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
      )}
      <button className="brand-button" onClick={onHome} aria-label="Afterquill home">
        <BrandMark size={20} />
        <span className="brand-word" data-tauri-drag-region>
          Afterquill
        </span>
      </button>
      <span className="chrome-spacer" data-tauri-drag-region />
      <span
        className="local-badge"
        data-tauri-drag-region
        title={
          localOnly
            ? "Speech, script rendering and optional rewrites run on this Mac."
            : "Browser preview with synthetic fixtures only. No microphone, inference, clipboard or downloads run here."
        }
      >
        <span className="local-dot" aria-hidden="true" />
        {localOnly ? "On-device" : "On-device · preview fixtures"}
      </span>
    </header>
  );
}

const SIDE_ITEMS: Array<{ id: "dictation" | "languages" | "models" | "settings"; label: string }> = [
  { id: "dictation", label: "Dictation" },
  { id: "languages", label: "Languages" },
  { id: "models", label: "Local models" },
  { id: "settings", label: "Settings" },
];

function Sidebar({
  view,
  section,
  onNavigate,
  onOpenSettings,
  onOpenSetup,
  version,
}: {
  view: ViewName;
  section: SettingsSection;
  onNavigate: (view: ViewName) => void;
  onOpenSettings: (section: SettingsSection) => void;
  onOpenSetup: () => void;
  version: string;
}) {
  const activeId = view === "home"
    ? "dictation"
    : view === "settings" && (section === "languages" || section === "models")
      ? section
      : view === "settings"
        ? "settings"
        : null;

  const select = (id: (typeof SIDE_ITEMS)[number]["id"]) => {
    if (id === "dictation") {
      onNavigate("home");
      return;
    }
    if (id === "languages") {
      onOpenSettings("languages");
      return;
    }
    if (id === "models") {
      onOpenSettings("models");
      return;
    }
    onOpenSettings(section === "languages" || section === "models" ? "dictation" : section);
  };

  return (
    <aside className="side" aria-label="Sections">
      <nav className="side-nav" aria-label="Primary">
        {SIDE_ITEMS.map((item) => {
          const active = activeId === item.id;
          return (
            <button
              key={item.id}
              type="button"
              className={`side-item ${active ? "is-active" : ""}`}
              aria-current={active ? "page" : undefined}
              onClick={() => select(item.id)}
            >
              {item.label}
            </button>
          );
        })}
      </nav>
      <div className="side-foot">
        <button type="button" className="side-item side-setup" onClick={onOpenSetup}>
          Setup
        </button>
        <span className="side-version">v{version} · local</span>
      </div>
    </aside>
  );
}

function MainApp() {
  const [boot, setBoot] = useState<Bootstrap | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);
  const [view, setView] = useState<ViewName>("home");
  const [settingsSection, setSettingsSection] = useState<SettingsSection>("dictation");
  const [toast, setToast] = useState<ToastMessage | null>(null);
  const [busy, setBusy] = useState(false);
  const bootRef = useRef<Bootstrap | null>(null);
  const viewInitialised = useRef(false);
  const toastTimer = useRef<number | null>(null);
  const tauri = isTauriRuntime();

  bootRef.current = boot;

  const showToast = useCallback((message: ToastMessage) => {
    setToast(message);
    if (toastTimer.current) window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(
      () => setToast(null),
      message.tone === "error" || message.tone === "warn" ? 9000 : 6500,
    );
  }, []);

  const mergeBoot = useCallback((patch: Partial<Bootstrap>) => {
    setBoot((prev) => (prev ? { ...prev, ...patch } : prev));
  }, []);

  const refreshBootstrap = useCallback(async () => {
    const next = await invoke<Bootstrap>("bootstrap");
    bootRef.current = next;
    setBoot(next);
    if (next.settings) applyTheme(next.settings.theme);
    return next;
  }, []);

  const refreshModels = useCallback(async () => {
    try {
      const models = await invoke<Bootstrap["models"]>("list_models");
      setBoot((prev) => (prev ? { ...prev, models } : prev));
    } catch {
      // non-fatal; next bootstrap refreshes
    }
  }, []);

  // Boot: theme is applied before first paint in index.html; confirm with persisted backend value.
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const initial = await invoke<Bootstrap>("bootstrap");
        if (cancelled) return;
        bootRef.current = initial;
        setBoot(initial);
        applyTheme(initial.settings.theme);
        if (!viewInitialised.current) {
          viewInitialised.current = true;
          if (!initial.settings.onboardingComplete) setView("setup");
        }
      } catch (err) {
        if (!cancelled) setBootError(errorMessage(err));
      }
    })();
    const unwatchTheme = watchSystemTheme(() => {
      const current = bootRef.current;
      if (current) applyTheme(current.settings.theme);
    });
    return () => {
      cancelled = true;
      unwatchTheme();
    };
  }, []);

  // Live backend events + permission polling.
  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    (async () => {
      try {
        const unSession = await listen<SessionView>("hewn://session", (session) => {
          if (disposed) return;
          setBoot((prev) => (prev ? { ...prev, session } : prev));
          const current = bootRef.current;
          if (current && needsReview(session, current.settings)) {
            setView("review");
          }
        });
        if (disposed) unSession();
        else unlisteners.push(unSession);

        const unDownload = await listen<DownloadView>("hewn://download", (download) => {
          if (disposed) return;
          setBoot((prev) => (prev ? { ...prev, download } : prev));
          if (download.phase === "installed" || download.phase === "failed" || download.phase === "cancelled") {
            void refreshModels();
            if (download.phase === "installed") {
              showToast({ headline: "Local model installed and verified", detail: download.message ?? undefined, tone: "success" });
            } else if (download.phase === "failed") {
              showToast({ headline: "Download failed", detail: download.message ?? undefined, tone: "error" });
            }
          }
        });
        if (disposed) unDownload();
        else unlisteners.push(unDownload);
      } catch {
        // Preview adapter never fails to register listeners; Tauri runtime logs no remote data.
      }
    })();
    return () => {
      disposed = true;
      unlisteners.forEach((un) => un());
    };
  }, [refreshModels, showToast]);

  useEffect(() => {
    let stopped = false;
    const poll = async () => {
      try {
        const permissions = await invoke<Bootstrap["permissions"]>("refresh_permissions");
        if (stopped) return;
        const prev = bootRef.current?.permissions;
        if (prev && JSON.stringify(prev) !== JSON.stringify(permissions)) {
          setBoot((b) => (b ? { ...b, permissions } : b));
        }
      } catch {
        // ignore transient errors while app is closing
      }
    };
    const id = window.setInterval(poll, 1600);
    return () => {
      stopped = true;
      window.clearInterval(id);
    };
  }, []);

  const handleNavigate = useCallback((next: ViewName) => {
    setView(next);
    window.scrollTo({ top: 0 });
  }, []);

  const openSettings = useCallback((section: SettingsSection) => {
    setSettingsSection(section);
    setView("settings");
    window.scrollTo({ top: 0 });
  }, []);

  const startDictation = useCallback(async () => {
    if (busy) return;
    setBusy(true);
    try {
      const session = await invoke<SessionView>("start_dictation");
      setBoot((prev) => (prev ? { ...prev, session } : prev));
      if (session.stage === "error" && session.error) {
        if (session.error.nextAction === "openModels" || session.error.code === "missingSpeechModel") {
          showToast({ headline: "Speech model needed", detail: session.error.message, tone: "warn" });
        } else if (session.error.code.startsWith("microphone")) {
          showToast({ headline: "Microphone permission needed", detail: session.error.message, tone: "warn" });
        } else {
          showToast({ headline: "Could not start dictation", detail: session.error.message, tone: "error" });
        }
      }
    } catch (err) {
      showToast({ headline: "Could not start dictation", detail: errorMessage(err), tone: "error" });
    } finally {
      setBusy(false);
    }
  }, [busy, showToast]);

  const stopDictation = useCallback(async () => {
    try {
      await invoke("stop_dictation");
    } catch (err) {
      showToast({ headline: "Could not stop recording", detail: errorMessage(err), tone: "error" });
    }
  }, [showToast]);

  const startTypedReview = useCallback(
    async (text: string) => {
      try {
        const session = await invoke<SessionView>("start_typed_review", { text });
        setBoot((prev) => (prev ? { ...prev, session } : prev));
        setView("review");
        window.scrollTo({ top: 0 });
      } catch (err) {
        showToast({ headline: "Nothing to review", detail: errorMessage(err), tone: "warn" });
      }
    },
    [showToast],
  );

  const openPreviewRewrite = useCallback(async () => {
    try {
      const text = "Please send the release notes to Alex tomorrow at 10:30 and remind Priya about PR_42.";
      const session = await invoke<SessionView>("start_typed_review", { text });
      const withRewrite = await invoke<SessionView>("start_rewrite", { sessionId: session.id });
      setBoot((prev) => (prev ? { ...prev, session: withRewrite } : prev));
      setView("review");
    } catch (err) {
      showToast({ headline: "Preview fixture unavailable", detail: errorMessage(err), tone: "error" });
    }
  }, [showToast]);

  if (bootError) {
    return (
      <div className="boot-shell">
        <div className="fatal-screen">
          <BrandMark size={44} />
          <h1>Afterquill could not read its local settings</h1>
          <p>{bootError}</p>
          <p className="muted">No data was sent anywhere. Fix or remove the local settings file and reopen Afterquill.</p>
        </div>
      </div>
    );
  }

  if (!boot) {
    return (
      <div className="boot-shell">
        <div className="loading-screen" role="status" aria-live="polite">
          <BrandMark size={44} />
          <p>Opening Afterquill…</p>
        </div>
      </div>
    );
  }

  const theme = boot.settings.theme;
  const focusView = view === "setup" || view === "review";
  const macNative = tauri && boot.app.os === "macos";

  return (
    <div
      className={`app-shell ${tauri ? "is-native" : "has-preview-ribbon"} ${focusView ? "is-focus-view" : ""} ${macNative ? "is-macos-native" : ""}`}
    >
      {!tauri && (
        <div className="preview-ribbon" role="note">
          <strong>Browser preview</strong> · synthetic fixtures only · no microphone, model inference, clipboard, or downloads run here
        </div>
      )}

      {view === "setup" && (
        <div className="app-window app-window-focus">
          <Setup
            boot={boot}
            onBootChange={mergeBoot}
            onRefresh={refreshBootstrap}
            onFinish={() => {
              setBoot((prev) => (prev ? { ...prev, settings: { ...prev.settings, onboardingComplete: true } } : prev));
              setView("home");
            }}
            onHome={() => setView("home")}
            onToast={showToast}
          />
        </div>
      )}

      {view === "review" && (
        <div className="app-window app-window-focus">
          <Review
            boot={boot}
            session={boot.session ?? null}
            onSession={(session) => mergeBoot({ session })}
            onClose={() => setView("home")}
            onOpenModels={() => openSettings("models")}
            onToast={showToast}
          />
        </div>
      )}

      {!focusView && (
        <div className="app-window">
          <AppChrome
            localOnly={tauri}
            showPreviewDots={!tauri}
            onHome={() => handleNavigate("home")}
          />
          <div className="app-body">
            <Sidebar
              view={view}
              section={settingsSection}
              onNavigate={handleNavigate}
              onOpenSettings={openSettings}
              onOpenSetup={() => setView("setup")}
              version={boot.app.version}
            />
            <div className="app-main">
              {view === "home" && (
                <Home
                  boot={boot}
                  busy={busy}
                  onStartDictation={startDictation}
                  onStopDictation={stopDictation}
                  onTypedReview={startTypedReview}
                  onOpenSettings={openSettings}
                  onOpenReview={() => setView("review")}
                  onPreviewRewrite={openPreviewRewrite}
                  onBootChange={mergeBoot}
                  onRefresh={refreshBootstrap}
                  onRefreshModels={refreshModels}
                  onToast={showToast}
                />
              )}
              {view === "settings" && (
                <Settings
                  boot={boot}
                  section={settingsSection}
                  onSection={(next) => {
                    setSettingsSection(next);
                    window.scrollTo({ top: 0 });
                  }}
                  onBootChange={mergeBoot}
                  onRefreshModels={refreshModels}
                  onRefreshBootstrap={refreshBootstrap}
                  onToast={showToast}
                />
              )}
            </div>
          </div>
        </div>
      )}

      {toast && (
        <div className={`toast toast-${toast.tone ?? "info"}`} role="status" aria-live="polite">
          <div className="toast-body">
            <strong>{toast.headline}</strong>
            {toast.detail && <p>{toast.detail}</p>}
          </div>
          <button className="toast-close" onClick={() => setToast(null)} aria-label="Dismiss notification">
            ✕
          </button>
        </div>
      )}
      <span className="sr-only" aria-live="polite">
        Theme: {theme}
      </span>
    </div>
  );
}

export default function App() {
  const params = new URLSearchParams(window.location.search);
  if (params.get("window") === "overlay") {
    return <Overlay />;
  }
  return <MainApp />;
}
