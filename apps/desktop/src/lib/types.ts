// TypeScript mirror of the Rust command/view structs (camelCase JSON).

export type SpokenLanguage =
  | "auto"
  | "en" | "es" | "fr" | "hi" | "kn"
  | "bn" | "ta" | "te" | "ml" | "mr" | "gu" | "pa" | "ur" | "ne"
  | "de" | "it" | "pt" | "ja" | "ko" | "zh" | "ar" | "ru";
export type ScriptPreference = "native" | "romanized";
export type OutputMode = "plain" | "translateToEnglish" | "hinglish";
export type SpeechTask = "transcribe" | "translateToEnglish";
export type ThemePreference = "system" | "light" | "dark";
export type AccentPreference = "graphite" | "petrol" | "purple";
export type HistoryRetention = "sevenDays" | "keepAll";
export type ModelKind = "speech" | "rewrite" | "translate";

export interface GlobalPreferences {
  schemaVersion: number;
  spokenLanguage: SpokenLanguage;
  hiScript: ScriptPreference;
  knScript: ScriptPreference;
  outputMode?: OutputMode | null;
}

export interface PreferenceOverride {
  spokenLanguage?: SpokenLanguage | null;
  hiScript?: ScriptPreference | null;
  knScript?: ScriptPreference | null;
  outputMode?: OutputMode | null;
}

export interface AppOverride extends PreferenceOverride {
  appId: string;
  appName?: string | null;
}

export interface AppSettings {
  schemaVersion: number;
  theme: ThemePreference;
  accent: AccentPreference;
  onboardingComplete: boolean;
  rewriteEnabled: boolean;
  saveHistory: boolean;
  historyRetention?: HistoryRetention | null;
  shortcut: string;
  warmSpeechHelper: boolean;
  latencyDiagnostics: boolean;
}

export interface ResolvedPreferences {
  schemaVersion: number;
  spokenLanguage: SpokenLanguage;
  hiScript: ScriptPreference;
  knScript: ScriptPreference;
  outputMode?: OutputMode | null;
  resolvedFromApp?: string | null;
  spokenLanguageOverridden: boolean;
  hiScriptOverridden: boolean;
  knScriptOverridden: boolean;
  outputModeOverridden?: boolean;
}

export interface RenderMapping {
  sourceStart: number;
  sourceEnd: number;
  outputStart: number;
  outputEnd: number;
  kind: "preserved" | "protected" | "lexicon" | "transliterated";
  sourceText: string;
  outputText: string;
}

export interface RenderMessage {
  code: string;
  message: string;
  sourceRange?: number[] | null;
}

export interface RenderResult {
  original: string;
  rendered: string;
  status: "rendered" | "needsReview" | "failed";
  mappings: RenderMapping[];
  warnings: RenderMessage[];
  errors: RenderMessage[];
  preferences: ResolvedPreferences;
  packVersions: { hi?: string | null; kn?: string | null };
  lexiconVersions: { hi: string; kn: string };
  automaticInsertAllowed: boolean;
  fallbackAvailable: boolean;
}

export interface ProtectedChange {
  category: string;
  kind: "changed" | "added" | "dropped";
  renderedValue?: string | null;
  rewriteValue?: string | null;
  renderedRange?: number[] | null;
  rewriteRange?: number[] | null;
}

export interface ScriptViolation {
  script: string;
  message: string;
  renderedRange?: number[] | null;
  rewriteRange: number[];
}

export interface HunkFlag {
  kind: "changed" | "added" | "dropped" | "scriptViolation";
  category?: string | null;
  detail: string;
}

export interface DiffHunk {
  id: number;
  renderedStart: number;
  renderedEnd: number;
  rewriteStart: number;
  rewriteEnd: number;
  renderedText: string;
  rewriteText: string;
  flags: HunkFlag[];
  sensitive: boolean;
}

export interface RewriteStats {
  hunksTotal: number;
  sensitiveHunks: number;
  protectedChanges: number;
  scriptViolations: number;
  renderedValues: number;
  rewriteValues: number;
}

export interface RewriteReview {
  rendered: string;
  rewrite: string;
  hunks: DiffHunk[];
  protectedChanges: ProtectedChange[];
  scriptViolations: ScriptViolation[];
  requiresExplicitCommit: boolean;
  stats: RewriteStats;
}

export type SessionStage =
  | "recording"
  | "transcribing"
  | "rendering"
  | "inserting"
  | "review"
  | "ready"
  | "error"
  | "cancelled";
export type SessionSource = "microphone" | "typed";
export type RewriteState = "idle" | "running" | "done" | "failed" | "cancelled";

export type NextAction =
  | "openSetup"
  | "openModels"
  | "openMicSettings"
  | "openAccessibility"
  | "retryDictation"
  | "none";

export interface SessionErrorInfo {
  code: string;
  message: string;
  nextAction: NextAction;
  retryable: boolean;
}

export interface InsertionReceipt {
  mode: "directPaste" | "clipboardCopy" | "manualOnly";
  outcome?: "pasted" | "unconfirmed" | "copied" | "manualOnly" | string;
  pasted: boolean;
  copiedToClipboard: boolean;
  clipboardRestored?: boolean | null;
  manualPasteRequired: boolean;
  reason?: string | null;
  headline: string;
  detail: string;
}

export interface SessionTimings {
  captureMs?: number | null;
  asrMs?: number | null;
  renderMs?: number | null;
  rewriteMs?: number | null;
}

export interface SessionView {
  id: string;
  generation: number;
  stage: SessionStage;
  source: SessionSource;
  appId?: string | null;
  appName?: string | null;
  targetCaptured: boolean;
  preferences?: ResolvedPreferences | null;
  originalAsr?: string | null;
  render?: RenderResult | null;
  rewrite?: RewriteReview | null;
  rewriteJobId?: string | null;
  rewriteState: RewriteState;
  rewriteError?: string | null;
  error?: SessionErrorInfo | null;
  insertion?: InsertionReceipt | null;
  timings: SessionTimings;
  committed: boolean;
  createdAtUnix: number;
  triggerMode?: "hold" | "handsFree" | "toggle" | null;
  detectedLanguage?: string | null;
  detectionUnknown?: boolean;
  task?: SpeechTask | null;
  /** What was said, when originalAsr is a translation made from that text. */
  sourceText?: string | null;
}

export interface PermissionStatus {
  microphone: string;
  microphoneAuthorized: boolean;
  accessibilityTrusted: boolean;
  directPasteSupported: boolean;
  sessionType?: string;
  clipboardTool?: string;
  sandboxBackend?: string;
  focusVerification?: string;
  inputMonitoringRequired?: boolean;
}

export interface ShortcutInfo {
  accelerator: string;
  display: string;
  holdToTalk: boolean;
  cancelKey: string;
  registered: boolean;
}

export interface LicenseInfo {
  name: string;
  url: string;
  notice: string;
}

export interface ProvenanceInfo {
  publisher: string;
  upstream: string;
  sourceUrl: string;
}

export interface ModelFile {
  name: string;
  url: string;
  sizeBytes: number;
  sha256: string;
  installName: string;
}

export interface ModelEntry {
  id: string;
  kind: ModelKind;
  displayName: string;
  description: string;
  modelVersion: string;
  license: LicenseInfo;
  provenance: ProvenanceInfo;
  runtime: string;
  promptTemplate?: string | null;
  isDefault: boolean;
  experimental: boolean;
  statusNote?: string | null;
  languages: string[];
  files: ModelFile[];
  downloadSizeBytes: number;
  requiredStorageBytes: number;
  recommendedRamBytes: number;
  contextTokens?: number | null;
  platforms: string[];
  architectures: string[];
  allowedHosts: string[];
  minAppVersion: string;
}

export interface LanguagePack {
  id: string;
  bcp47: string;
  displayName: string;
  nativeScript: string;
  nativeLabel: string;
  optionalScript?: string | null;
  optionalLabel?: string | null;
  defaultOutputScript: string;
  status: "preview" | "experimental";
  statusReason: string;
  rendererPack?: string | null;
  asrModelIds: string[];
  rewriteModelIds: string[];
}

export interface Catalog {
  schemaVersion: number;
  sequence: number;
  issuedAt: string;
  languagePacks: LanguagePack[];
  models: ModelEntry[];
}

export interface VerifiedCatalog {
  keyId: string;
  payloadSha256: string;
  catalog: Catalog;
}

export interface InstalledFile {
  installName: string;
  blobSha256: string;
  sizeBytes: number;
  sourceName: string;
}

export interface InstalledModel {
  id: string;
  kind: ModelKind;
  displayName: string;
  modelVersion: string;
  source: "curated" | "imported";
  runtime: string;
  promptTemplate?: string | null;
  installedAtUnix: number;
  verifiedAtUnix?: number | null;
  manifestSequence?: number | null;
  files: InstalledFile[];
  licenseName: string;
  contextTokens?: number | null;
  downloadSizeBytes: number;
  sourceUrl?: string | null;
}

export interface WorkerStatus {
  whisperCliPath?: string | null;
  llamaCliPath?: string | null;
  whisperAvailable: boolean;
  llamaAvailable: boolean;
}

export interface ModelsView {
  catalog?: VerifiedCatalog | null;
  catalogError?: string | null;
  installed: InstalledModel[];
  previousModelIds: string[];
  workers: WorkerStatus;
  dataRoot: string;
  appVersion: string;
}

export interface DownloadView {
  jobId: string;
  modelId: string;
  phase: "starting" | "downloading" | "verifying" | "installed" | "failed" | "cancelled";
  fileName: string;
  fileIndex: number;
  fileCount: number;
  bytesDone: number;
  bytesTotal: number;
  overallDone: number;
  overallTotal: number;
  message?: string | null;
}

export interface GlossaryEntry {
  term: string;
  note?: string | null;
}

export interface Glossary {
  schemaVersion: number;
  entries: GlossaryEntry[];
}

export interface HistoryEntry {
  id: string;
  createdAtUnix: number;
  appName?: string | null;
  text: string;
}

export interface HistoryStateResponse {
  revision: number;
  entries: HistoryEntry[];
}

export interface AppearanceEvent {
  theme: ThemePreference;
  accent: AccentPreference;
}

export interface AudioLevel {
  level: number;
  delayedLevel?: number;
  elapsedMs: number;
  recording: boolean;
}

export interface AppInfo {
  name: string;
  version: string;
  os: string;
  arch: string;
  bundleId: string;
  dataRoot: string;
}

export interface Bootstrap {
  app: AppInfo;
  preferences: GlobalPreferences;
  overrides: AppOverride[];
  settings: AppSettings;
  glossary: Glossary;
  permissions: PermissionStatus;
  models: ModelsView;
  shortcut: ShortcutInfo;
  history: HistoryEntry[];
  download?: DownloadView | null;
  session?: SessionView | null;
  events: { session: string; download: string; appearance?: string; history?: string };
}

export interface RenderOverrides {
  spokenLanguage?: SpokenLanguage | null;
  hiScript?: ScriptPreference | null;
  knScript?: ScriptPreference | null;
  appId?: string | null;
}

export type RenderChoice = "original" | "rendered" | "rewrite";
export type SettingsSection = "dictation" | "languages" | "models" | "appearance" | "privacy";
export type ViewName = "setup" | "home" | "history" | "review" | "settings";
