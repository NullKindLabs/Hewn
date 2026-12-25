//! Afterquill command-line spike harness: fixtures, renderer, rewrite review, signed catalog tools,
//! local model management and real local-worker transcription/rewrite runs. No telemetry.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use hewn_core::diff::{assemble_rewrite, validate_rewrite};
use hewn_core::lang::{ScriptPreference, SpokenLanguage};
use hewn_core::packs::{generate_signing_keypair_hex, sha256_hex, sign_catalog, Catalog, ModelKind};
use hewn_core::prefs::{GlobalPreferences, ResolvedPreferences};
use hewn_core::render::{acceptance_fixtures, render_fixture, render_transcript, RenderInput, RenderStatus};
use hewn_core::rewrite::{build_rewrite_prompt, REWRITE_DEADLINE_MS};
use hewn_runtime::catalog::{embedded_catalog, CATALOG_KEY_ID};
use hewn_runtime::download::{fetch_catalog_model, DownloadService};
use hewn_runtime::models::{
    import_model, list_installed, load_installed, remove_model, rollback_model, verify_model,
};
use hewn_runtime::paths::HewnPaths;
use hewn_runtime::speech_helper::{
    transcribe_speech, WarmSpeechManager, HELPER_IDLE_TIMEOUT, HELPER_PREPARE_TIMEOUT,
};
use hewn_runtime::store::{atomic_write, now_unix};
use hewn_runtime::workers::{
    discover_llama, discover_worker, rewrite_with_llama, worker_status, SpeechTask,
    TranscriptionOutput, WHISPER_BIN,
};

struct Parsed {
    positional: Vec<String>,
    flags: HashMap<String, Vec<String>>,
}

impl Parsed {
    fn parse(args: &[String]) -> Self {
        const BOOL_FLAGS: [&str; 5] = ["json", "help", "force", "helper", "prepare"];
        let mut positional = Vec::new();
        let mut flags: HashMap<String, Vec<String>> = HashMap::new();
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            if let Some(key) = arg.strip_prefix("--") {
                let is_bool = BOOL_FLAGS.contains(&key);
                if !is_bool && i + 1 < args.len() && !args[i + 1].starts_with("--") {
                    flags.entry(key.to_string()).or_default().push(args[i + 1].clone());
                    i += 2;
                } else {
                    flags.entry(key.to_string()).or_default().push("true".into());
                    i += 1;
                }
            } else {
                positional.push(arg.clone());
                i += 1;
            }
        }
        Self { positional, flags }
    }

    fn flag(&self, name: &str) -> Option<&str> {
        self.flags.get(name).and_then(|v| v.last()).map(|s| s.as_str())
    }

    fn has(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    fn data_paths(&self) -> HewnPaths {
        match self.flag("data-dir") {
            Some(dir) => HewnPaths::new(PathBuf::from(dir)),
            None => HewnPaths::default_paths(),
        }
    }
}

fn print_help() {
    println!(
        "Afterquill {} — local-first dictation spike CLI\n\n\
Usage: hewn <command> [args] [--data-dir DIR] [--json]\n\n\
Commands:\n\
  fixtures                         Run the canonical renderer acceptance fixtures\n\
  render --text TEXT [--lang auto|en|es|fr|hi|kn|bn|ta|te|ml|mr|gu|pa|ur|ne|de|it|pt|ja|ko|zh|ar|ru] [--hi native|romanized] [--kn native|romanized] [--protect a,b]\n\
  review --rendered TEXT --rewrite TEXT [--hi ...] [--kn ...] [--accept 0,1]\n\
  catalog keygen --key-id ID --out FILE   Generate an Ed25519 signing key (outside the app)\n\
  catalog sign --key FILE --catalog FILE  Sign catalog.json in place\n\
  catalog verify                   Verify the catalog embedded in this build\n\
  models list                      Show catalog, installed models and worker availability\n\
  models install <model-id>        Explicitly download and verify a curated model\n\
  models import <file> --kind speech|rewrite [--name NAME]\n\
  models verify [model-id]         Verify installed blob hashes\n\
  models rollback <model-id>       Restore the previous working version\n\
  models remove <model-id>         Remove model and unreferenced blobs\n\
  transcribe --wav FILE [--model ID] [--lang ...] [--timeout-ms N] [--helper] [--helper-bin FILE] [--prepare]\n\
  benchmark --wav FILE [--wav FILE ...] [--runs N] [--mode both|cli|helper] [--helper-bin FILE] [--lang ...]\n\
  rewrite --text TEXT --model ID [--lang ...] [--hi ...] [--kn ...] [--accept 0,1]\n",
        hewn_core::APP_VERSION
    );
}

/// Development/benchmark helper discovery. The packaged app only resolves the helper inside its
/// own bundled worker directory. This explicit CLI override is never used by the app.
fn discover_helper(p: &Parsed, whisper_cli: &std::path::Path) -> Option<PathBuf> {
    if let Some(value) = p.flag("helper-bin") {
        let path = PathBuf::from(value);
        return if path.is_file() { Some(path) } else { None };
    }
    if let Some(value) = std::env::var_os("HEWN_WHISPER_HELPER") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    whisper_cli
        .parent()
        .map(|dir| dir.join(hewn_runtime::speech_helper::HELPER_BIN))
        .filter(|path| path.is_file())
}

fn parse_script(value: Option<&str>, default: ScriptPreference) -> ScriptPreference {
    match value {
        Some(v) => match ScriptPreference::from_str(v) {
            Some(p) => p,
            None => {
                eprintln!("invalid script value {v:?}; expected native or romanized");
                std::process::exit(2);
            }
        },
        None => default,
    }
}

fn resolve_from_flags(p: &Parsed) -> ResolvedPreferences {
    let lang = p
        .flag("lang")
        .and_then(SpokenLanguage::from_code)
        .unwrap_or(SpokenLanguage::Auto);
    let hi = parse_script(p.flag("hi"), ScriptPreference::Native);
    let kn = parse_script(p.flag("kn"), ScriptPreference::Native);
    ResolvedPreferences::global(&GlobalPreferences::new(lang, hi, kn))
}

fn split_terms(p: &Parsed, flag: &str) -> Vec<String> {
    p.flag(flag)
        .map(|s| {
            s.split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn json_pretty<T: serde::Serialize>(value: &T) {
    match serde_json::to_string_pretty(value) {
        Ok(s) => println!("{s}"),
        Err(e) => eprintln!("cannot serialize JSON: {e}"),
    }
}

fn cmd_fixtures(p: &Parsed) -> i32 {
    let mut failed = 0;
    let cases = acceptance_fixtures();
    let mut rows = Vec::new();
    for case in &cases {
        let result = render_fixture(case);
        let pass = result.rendered == case.expected
            && result.status == RenderStatus::Rendered
            && result.errors.is_empty()
            && result.warnings.is_empty();
        if !pass {
            failed += 1;
        }
        if p.has("json") {
            rows.push(serde_json::json!({
                "id": case.id,
                "input": case.input,
                "expected": case.expected,
                "actual": result.rendered,
                "status": result.status,
                "pass": pass,
            }));
        } else {
            println!(
                "{} {}  {} -> {}",
                if pass { "PASS" } else { "FAIL" },
                case.id,
                case.input,
                result.rendered
            );
        }
    }
    if p.has("json") {
        json_pretty(&rows);
    } else {
        println!(
            "\n{} of {} acceptance fixtures passed (deterministic renderer; no model, no network).",
            cases.len() - failed,
            cases.len()
        );
    }
    if failed == 0 { 0 } else { 1 }
}

fn cmd_render(p: &Parsed) -> i32 {
    let Some(text) = p.flag("text") else {
        eprintln!("render requires --text");
        return 2;
    };
    let lang = p
        .flag("lang")
        .and_then(SpokenLanguage::from_code)
        .unwrap_or(SpokenLanguage::Auto);
    let mut input = RenderInput::new(text, resolve_from_flags(p));
    input.known_names = vec![];
    input.glossary_terms = split_terms(p, "protect");
    let mut recognition = hewn_core::render::RecognitionMetadata::default();
    recognition.engine_hint = Some(lang);
    input.metadata = recognition;
    let result = render_transcript(&input);
    if p.has("json") {
        json_pretty(&result);
    } else {
        println!("{}", result.rendered);
        println!("status: {:?}", result.status);
        for w in &result.warnings {
            println!("warning: {}", w.message);
        }
        for e in &result.errors {
            println!("error: {}", e.message);
        }
    }
    0
}

fn cmd_review(p: &Parsed) -> i32 {
    let (Some(rendered), Some(rewrite)) = (p.flag("rendered"), p.flag("rewrite")) else {
        eprintln!("review requires --rendered and --rewrite");
        return 2;
    };
    let prefs = resolve_from_flags(p);
    let terms = split_terms(p, "protect");
    let review = validate_rewrite(rendered, rewrite, &prefs, &terms);
    let accepted: Vec<usize> = p
        .flag("accept")
        .map(|s| {
            s.split(',')
                .filter_map(|x| x.trim().parse::<usize>().ok())
                .collect()
        })
        .unwrap_or_default();
    let assembled = assemble_rewrite(&review, &accepted);
    if p.has("json") {
        json_pretty(&serde_json::json!({ "review": review, "accepted": accepted, "assembled": assembled }));
    } else {
        for h in &review.hunks {
            println!(
                "hunk {}: {:?} -> {:?}{}",
                h.id,
                h.rendered_text,
                h.rewrite_text,
                if h.sensitive { "  [SENSITIVE]" } else { "" }
            );
            for f in &h.flags {
                println!("   flag: {}", f.detail);
            }
        }
        for c in &review.protected_changes {
            println!("protected: {}", c.detail());
        }
        for v in &review.script_violations {
            println!("script: {}", v.message);
        }
        println!("assembled: {assembled}");
        println!("explicit commit required: {}", review.requires_explicit_commit);
    }
    0
}

fn cmd_catalog(p: &Parsed) -> i32 {
    match p.positional.get(1).map(|s| s.as_str()) {
        Some("keygen") => {
            let Some(out) = p.flag("out") else {
                eprintln!("catalog keygen requires --out FILE");
                return 2;
            };
            let key_id = p.flag("key-id").unwrap_or(CATALOG_KEY_ID);
            let (secret, public) = generate_signing_keypair_hex();
            let body = serde_json::json!({
                "keyId": key_id,
                "publicKeyHex": public,
                "secretKeyHex": secret,
                "warning": "Development catalog signing key. Never ship this file or reuse it for production releases."
            });
            let path = PathBuf::from(out);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = atomic_write(&path, serde_json::to_string_pretty(&body).unwrap().as_bytes()) {
                eprintln!("cannot write key file: {e}");
                return 1;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
            println!("key id: {key_id}");
            println!("public key (embed in crates/hewn-runtime/src/catalog.rs):\n{public}");
            println!("secret key written to {} (mode 0600; keep out of the app bundle)", path.display());
            0
        }
        Some("sign") => {
            let (Some(key_file), Some(catalog_file)) = (p.flag("key"), p.flag("catalog")) else {
                eprintln!("catalog sign requires --key FILE --catalog FILE");
                return 2;
            };
            let key_raw = match std::fs::read_to_string(key_file) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("cannot read key file: {e}");
                    return 1;
                }
            };
            let key_value: serde_json::Value = match serde_json::from_str(&key_raw) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("key file is invalid: {e}");
                    return 1;
                }
            };
            let (Some(key_id), Some(secret)) = (
                key_value.get("keyId").and_then(|v| v.as_str()),
                key_value.get("secretKeyHex").and_then(|v| v.as_str()),
            ) else {
                eprintln!("key file must contain keyId and secretKeyHex");
                return 1;
            };
            let raw_catalog = match std::fs::read_to_string(catalog_file) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("cannot read catalog: {e}");
                    return 1;
                }
            };
            let value: serde_json::Value = match serde_json::from_str(&raw_catalog) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("catalog file is invalid JSON: {e}");
                    return 1;
                }
            };
            // Accept either a bare Catalog payload or an existing envelope (re-sign its payload).
            let payload_value = value.get("payload").cloned().unwrap_or(value);
            let catalog: Catalog = match serde_json::from_value(payload_value) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("catalog does not match schema: {e}");
                    return 1;
                }
            };
            match sign_catalog(&catalog, key_id, secret) {
                Ok(envelope) => {
                    let raw = serde_json::to_string_pretty(&envelope).unwrap();
                    if let Err(e) = atomic_write(std::path::Path::new(catalog_file), raw.as_bytes()) {
                        eprintln!("cannot write signed catalog: {e}");
                        return 1;
                    }
                    let payload_bytes = serde_json::to_vec(&envelope.payload).unwrap();
                    println!("signed catalog with key {key_id}; payload sha256 {}", sha256_hex(&payload_bytes));
                    0
                }
                Err(e) => {
                    eprintln!("signing failed: {e}");
                    1
                }
            }
        }
        Some("verify") => match embedded_catalog() {
            Ok(v) => {
                if p.has("json") {
                    json_pretty(&v);
                } else {
                    println!("catalog signature verified (key {}, sequence {})", v.key_id, v.catalog.sequence);
                    for m in &v.catalog.models {
                        println!("  {:?} {:22} {:>6.1} MB  {}  [{}]", m.kind, m.id, m.download_size_bytes as f64 / 1_000_000.0, m.license.name, m.provenance.publisher);
                    }
                }
                0
            }
            Err(e) => {
                eprintln!("catalog verification failed: {e}");
                1
            }
        },
        _ => {
            eprintln!("usage: hewn catalog <keygen|sign|verify> ...");
            2
        }
    }
}

fn cmd_models(p: &Parsed) -> i32 {
    let paths = p.data_paths();
    let _ = paths.ensure();
    match p.positional.get(1).map(|s| s.as_str()) {
        Some("list") | None => {
            let verified = match embedded_catalog() {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("embedded catalog failed verification: {e}");
                    return 1;
                }
            };
            let installed = list_installed(&paths);
            if p.has("json") {
                json_pretty(&serde_json::json!({
                    "catalog": verified,
                    "installed": installed,
                    "workers": worker_status(),
                    "dataRoot": paths.root_display(),
                }));
            } else {
                println!("Data folder: {}", paths.root_display());
                let workers = worker_status();
                println!(
                    "Workers: whisper-cli {} | llama-cli {}",
                    workers.whisper_cli_path.as_deref().unwrap_or("not found"),
                    workers.llama_cli_path.as_deref().unwrap_or("not found")
                );
                println!("\nCatalog (signature verified, key {}, sequence {}):", verified.key_id, verified.catalog.sequence);
                for m in &verified.catalog.models {
                    let is_installed = installed.iter().any(|i| i.id == m.id);
                    println!(
                        "  {:24} {:8} {:>7.1} MB  {:<13} languages={}  license={}",
                        m.id,
                        format!("{:?}", m.kind).to_lowercase(),
                        m.download_size_bytes as f64 / 1_000_000.0,
                        if is_installed { "INSTALLED" } else { "not installed" },
                        m.languages.join(","),
                        m.license.name
                    );
                    println!("      license: {} ({})", m.license.name, m.license.url);
                    println!("      source:  {}  {}", m.provenance.publisher, m.provenance.source_url);
                }
                println!("\nInstalled models:");
                if installed.is_empty() {
                    println!("  (none)");
                }
                for i in &installed {
                    println!(
                        "  {} ({:?}, {}, {} bytes, {})",
                        i.id,
                        i.kind,
                        i.source.label(),
                        i.total_size_bytes(),
                        i.license_name
                    );
                }
            }
            0
        }
        Some("install") => {
            let Some(model_id) = p.positional.get(2) else {
                eprintln!("models install requires a model id");
                return 2;
            };
            let verified = match embedded_catalog() {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("embedded catalog failed verification: {e}");
                    return 1;
                }
            };
            let Some(entry) = verified.catalog.models.iter().find(|m| &m.id == model_id) else {
                eprintln!("model {model_id:?} is not in the verified catalog");
                return 2;
            };
            if let Ok(existing) = load_installed(&paths, &entry.id) {
                if verify_model(&paths, &existing.id).is_ok() {
                    println!("{} is already installed and verified.", entry.id);
                    return 0;
                }
            }
            println!("Model:     {} — {}", entry.display_name, entry.id);
            println!("Source:    {}", entry.files.iter().map(|f| f.url.as_str()).collect::<Vec<_>>().join(", "));
            println!("Size:      {:.1} MB download, {:.1} MB required storage", entry.download_size_bytes as f64 / 1_000_000.0, entry.required_storage_bytes as f64 / 1_000_000.0);
            println!("License:   {} ({})", entry.license.name, entry.license.url);
            println!("Installing into {}", paths.root_display());
            println!("The download service sends only this static asset request (no session data).\n");
            let service = DownloadService::approved();
            let cancel = AtomicBool::new(false);
            let mut last_line = String::new();
            let mut progress = |ev: hewn_runtime::download::DownloadProgress| {
                let line = format!(
                    "  {:?} {:.1}/{:.1} MB  {}",
                    ev.state,
                    ev.overall_done as f64 / 1_000_000.0,
                    ev.overall_total as f64 / 1_000_000.0,
                    ev.file_name
                );
                if line != last_line {
                    eprintln!("{line}");
                    last_line = line;
                }
            };
            let started = Instant::now();
            match fetch_catalog_model(&paths, entry, verified.catalog.sequence, &service, "cli-download", &mut progress, &cancel) {
                Ok(installed) => match verify_model(&paths, &installed.id) {
                    Ok(checked) => {
                        println!(
                            "Installed and verified {} ({} bytes) in {:.1}s.",
                            checked.id,
                            checked.total_size_bytes(),
                            started.elapsed().as_secs_f64()
                        );
                        0
                    }
                    Err(e) => {
                        eprintln!("installed model failed verification: {e}");
                        1
                    }
                },
                Err(e) => {
                    eprintln!("download failed: {e}");
                    1
                }
            }
        }
        Some("import") => {
            let Some(source) = p.positional.get(2) else {
                eprintln!("models import requires a file path");
                return 2;
            };
            let kind = match p.flag("kind") {
                Some("speech") => ModelKind::Speech,
                Some("rewrite") => ModelKind::Rewrite,
                _ => {
                    eprintln!("models import requires --kind speech|rewrite");
                    return 2;
                }
            };
            match import_model(&paths, std::path::Path::new(source), kind, p.flag("name")) {
                Ok(model) => {
                    println!("Imported {} as {} (user-supplied; kept separate from curated models).", source, model.id);
                    0
                }
                Err(e) => {
                    eprintln!("import rejected: {e}");
                    1
                }
            }
        }
        Some("verify") => {
            let targets: Vec<String> = match p.positional.get(2) {
                Some(id) => vec![id.clone()],
                None => list_installed(&paths).into_iter().map(|m| m.id).collect(),
            };
            if targets.is_empty() {
                println!("No installed models to verify.");
                return 0;
            }
            let mut failed = 0;
            for id in targets {
                match verify_model(&paths, &id) {
                    Ok(m) => println!(
                        "OK   {} ({:.1} MB, {} file(s) verified)",
                        m.id,
                        m.total_size_bytes() as f64 / 1_000_000.0,
                        m.files.len()
                    ),
                    Err(e) => {
                        failed += 1;
                        println!("FAIL {id}: {e}");
                    }
                }
            }
            if failed == 0 { 0 } else { 1 }
        }
        Some("rollback") => {
            let Some(id) = p.positional.get(2) else {
                eprintln!("models rollback requires a model id");
                return 2;
            };
            match rollback_model(&paths, id) {
                Ok(m) => {
                    println!("Restored previous version of {} (installed_at {}).", m.id, m.installed_at_unix);
                    0
                }
                Err(e) => {
                    eprintln!("rollback failed: {e}");
                    1
                }
            }
        }
        Some("remove") => {
            let Some(id) = p.positional.get(2) else {
                eprintln!("models remove requires a model id");
                return 2;
            };
            match remove_model(&paths, id) {
                Ok(()) => {
                    println!("Removed {id} and unreferenced blobs. Models can be downloaded again only by explicit action.");
                    0
                }
                Err(e) => {
                    eprintln!("remove failed: {e}");
                    1
                }
            }
        }
        Some(other) => {
            eprintln!("unknown models subcommand {other:?}");
            2
        }
    }
}

fn pick_installed(paths: &HewnPaths, id: Option<&str>, kind: ModelKind) -> Result<hewn_runtime::models::InstalledModel, String> {
    if let Some(id) = id {
        return load_installed(paths, id).map_err(|e| e.to_string());
    }
    list_installed(paths)
        .into_iter()
        .find(|m| m.kind == kind)
        .ok_or_else(|| format!("no {kind:?} model is installed; download one from the catalog first"))
}

fn cmd_transcribe(p: &Parsed) -> i32 {
    let paths = p.data_paths();
    let Some(wav) = p.flag("wav") else {
        eprintln!("transcribe requires --wav FILE");
        return 2;
    };
    let lang = p.flag("lang").and_then(SpokenLanguage::from_code).unwrap_or(SpokenLanguage::Auto);
    let model = match pick_installed(&paths, p.flag("model"), ModelKind::Speech) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let model_path = match model.primary_path(&paths) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("model files are not usable: {e}");
            return 1;
        }
    };
    let Some(whisper) = discover_worker(WHISPER_BIN) else {
        eprintln!("whisper-cli worker was not found; install whisper.cpp or bundle the worker");
        return 1;
    };
    let timeout_ms = p.flag("timeout-ms").and_then(|v| v.parse::<u64>().ok()).unwrap_or(120_000);
    let cancel = AtomicBool::new(false);
    let helper_enabled = p.has("helper");
    let helper_bin = if helper_enabled {
        match discover_helper(p, &whisper) {
            Some(path) => Some(path),
            None => {
                eprintln!("speech helper was not found; pass --helper-bin FILE or set HEWN_WHISPER_HELPER");
                return 1;
            }
        }
    } else {
        None
    };
    let manager = if helper_enabled {
        Some(WarmSpeechManager::new(HELPER_IDLE_TIMEOUT))
    } else {
        None
    };
    if let (Some(manager), Some(helper_bin)) = (manager.as_ref(), helper_bin.as_deref()) {
        if p.has("prepare") {
            match manager.prepare(
                helper_bin,
                &model.id,
                &model_path,
                HELPER_PREPARE_TIMEOUT,
                &cancel,
            ) {
                Ok(report) => eprintln!(
                    "helper prepared: warm={} queueMs={} launchMs={} modelLoadMs={}",
                    report.warm, report.queue_ms, report.launch_ms, report.model_load_ms
                ),
                Err(e) => eprintln!("helper preparation failed: {e}"),
            }
        }
    }
    let started = Instant::now();
    let result = transcribe_speech(
        &whisper,
        helper_bin.as_deref(),
        manager.as_ref(),
        &model.id,
        &model_path,
        std::path::Path::new(wav),
        lang,
        SpeechTask::Transcribe,
        Duration::from_millis(timeout_ms),
        &cancel,
    );
    if let Some(manager) = manager {
        manager.shutdown();
    }
    match result {
        Ok(out) => {
            if p.has("json") {
                json_pretty(&serde_json::json!({
                    "model": model.id,
                    "language": lang.code(),
                    "worker": whisper.display().to_string(),
                    "text": out.text,
                    "detectedLanguage": out.detected_language,
                    "workerElapsedMs": out.elapsed_ms,
                    "totalElapsedMs": started.elapsed().as_millis() as u64,
                    "timings": out.timings,
                }));
            } else {
                println!("{}", out.text);
            }
            0
        }
        Err(e) => {
            eprintln!("transcription failed: {e}");
            1
        }
    }
}

fn print_benchmark_line(
    clip_index: u64,
    run: u64,
    requested_mode: &str,
    total_ms: u64,
    output: &TranscriptionOutput,
    output_matches_cli: Option<bool>,
) {
    let timing = &output.timings;
    use std::io::Write as _;
    println!(
        "{}",
        serde_json::to_string(&serde_json::json!({
            "schemaVersion": 1,
            "clipIndex": clip_index,
            "run": run,
            "requestedMode": requested_mode,
            "worker": timing.worker,
            "coldStart": timing.cold_start,
            "fallbackFromHelper": timing.fallback_from_helper,
            "totalMs": total_ms,
            "workerMs": timing.worker_ms,
            "queueMs": timing.queue_ms,
            "launchMs": timing.launch_ms,
            "modelLoadMs": timing.model_load_ms,
            "inferenceMs": timing.inference_ms,
            "encodeMs": timing.encode_ms,
            "decodeMs": timing.decode_ms,
            "textChars": output.text.chars().count(),
            "detectedLanguage": output.detected_language,
            "outputMatchesCli": output_matches_cli,
        }))
        .unwrap()
    );
    let _ = std::io::stdout().flush();
}

/// Paired CLI-vs-helper benchmark in one process so the warm helper is actually reused.
/// Emits only numeric timings and parity booleans per line; never transcript text or paths.
fn cmd_benchmark(p: &Parsed) -> i32 {
    let paths = p.data_paths();
    let wavs: Vec<String> = p.flags.get("wav").cloned().unwrap_or_default();
    if wavs.is_empty() {
        eprintln!("benchmark requires at least one --wav FILE");
        return 2;
    }
    let runs = p
        .flag("runs")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(30)
        .max(1);
    let mode = p.flag("mode").unwrap_or("both");
    if !matches!(mode, "both" | "cli" | "helper") {
        eprintln!("benchmark --mode must be both, cli or helper");
        return 2;
    }
    let lang = p.flag("lang").and_then(SpokenLanguage::from_code).unwrap_or(SpokenLanguage::Auto);
    let model = match pick_installed(&paths, p.flag("model"), ModelKind::Speech) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let model_path = match model.primary_path(&paths) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("model files are not usable: {e}");
            return 1;
        }
    };
    let Some(whisper) = discover_worker(WHISPER_BIN) else {
        eprintln!("whisper-cli worker was not found; install whisper.cpp or bundle the worker");
        return 1;
    };
    let helper_bin = if mode != "cli" {
        match discover_helper(p, &whisper) {
            Some(path) => Some(path),
            None => {
                eprintln!("speech helper was not found; pass --helper-bin FILE or set HEWN_WHISPER_HELPER");
                return 1;
            }
        }
    } else {
        None
    };
    let manager = if mode != "cli" {
        Some(WarmSpeechManager::new(HELPER_IDLE_TIMEOUT))
    } else {
        None
    };
    let timeout_ms = p.flag("timeout-ms").and_then(|v| v.parse::<u64>().ok()).unwrap_or(120_000);
    let cancel = AtomicBool::new(false);
    for (clip_index, wav) in wavs.iter().enumerate() {
        let wav_path = std::path::Path::new(wav);
        if !wav_path.is_file() {
            eprintln!("benchmark clip {clip_index} is not a readable WAV file");
            return 1;
        }
        let run_cli = mode == "both" || mode == "cli";
        let run_helper = mode == "both" || mode == "helper";
        let mut cli_texts: Vec<Option<String>> = Vec::with_capacity(runs as usize);
        for run in 0..runs {
            if run_cli {
                let started = Instant::now();
                let result = transcribe_speech(
                    &whisper,
                    None,
                    None,
                    &model.id,
                    &model_path,
                    wav_path,
                    lang,
                    SpeechTask::Transcribe,
                    Duration::from_millis(timeout_ms),
                    &cancel,
                );
                match result {
                    Ok(output) => {
                        let total = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                        cli_texts.push(Some(output.text.clone()));
                        print_benchmark_line(clip_index as u64, run as u64, "cli", total, &output, None);
                    }
                    Err(e) => {
                        eprintln!("benchmark cli run failed: {e}");
                        return 1;
                    }
                }
            }
            if run_helper {
                let (Some(manager), Some(helper_bin)) = (manager.as_ref(), helper_bin.as_deref()) else {
                    return 1;
                };
                let started = Instant::now();
                let result = transcribe_speech(
                    &whisper,
                    Some(helper_bin),
                    Some(manager),
                    &model.id,
                    &model_path,
                    wav_path,
                    lang,
                    SpeechTask::Transcribe,
                    Duration::from_millis(timeout_ms),
                    &cancel,
                );
                match result {
                    Ok(output) => {
                        let total = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                        let parity = if run_cli {
                            cli_texts
                                .get(run as usize)
                                .and_then(|text| text.as_ref())
                                .map(|cli_text| cli_text == &output.text)
                        } else {
                            None
                        };
                        print_benchmark_line(clip_index as u64, run as u64, "helper", total, &output, parity);
                    }
                    Err(e) => {
                        eprintln!("benchmark helper run failed: {e}");
                        return 1;
                    }
                }
            }
        }
    }
    let idle_hold_ms = p
        .flag("idle-hold-ms")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    if idle_hold_ms > 0 {
        // Keeps the warm helper alive briefly so external RSS sampling can record idle memory.
        std::thread::sleep(Duration::from_millis(idle_hold_ms));
    }
    if let Some(manager) = manager {
        manager.shutdown();
    }
    0
}

fn cmd_rewrite(p: &Parsed) -> i32 {
    let paths = p.data_paths();
    let Some(text) = p.flag("text") else {
        eprintln!("rewrite requires --text");
        return 2;
    };
    let prefs = resolve_from_flags(p);
    let terms = split_terms(p, "protect");
    let render = render_transcript(&RenderInput {
        text: text.to_string(),
        preferences: prefs.clone(),
        metadata: Default::default(),
        known_names: vec![],
        glossary_terms: terms.clone(),
        pack_versions: Default::default(),
    });
    if render.status == RenderStatus::Failed {
        eprintln!("rendering failed; rewrite is not attempted: {:?}", render.errors);
        return 1;
    }
    let model = match pick_installed(&paths, p.flag("model"), ModelKind::Rewrite) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let model_path = match model.primary_path(&paths) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("model files are not usable: {e}");
            return 1;
        }
    };
    let Some(llama) = discover_llama() else {
        eprintln!("llama-completion worker was not found; install llama.cpp or bundle the worker");
        return 1;
    };
    let template = match model.prompt_template() {
        Some(t) => t,
        None => {
            eprintln!("installed rewrite model has no supported prompt template metadata");
            return 1;
        }
    };
    let prompt = match build_rewrite_prompt(&render.rendered, &prefs, &terms) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("rewrite prompt rejected: {e}");
            return 1;
        }
    };
    let timeout_ms = p.flag("timeout-ms").and_then(|v| v.parse::<u64>().ok()).unwrap_or(REWRITE_DEADLINE_MS);
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    match rewrite_with_llama(&llama, &model_path, &prompt, template, &paths.tmp_dir(), Duration::from_millis(timeout_ms), &cancel) {
        Ok(raw) => {
            let review = validate_rewrite(&render.rendered, &raw, &prefs, &terms);
            let elapsed = started.elapsed().as_millis() as u64;
            if p.has("json") {
                json_pretty(&serde_json::json!({
                    "model": model.id,
                    "template": template.as_str(),
                    "rendered": render,
                    "rewrite": raw,
                    "review": review,
                    "elapsedMs": elapsed,
                }));
            } else {
                println!("rendered: {}", render.rendered);
                println!("rewrite:  {raw}");
                for c in &review.protected_changes {
                    println!("protected: {}", c.detail());
                }
                for v in &review.script_violations {
                    println!("script: {}", v.message);
                }
                println!("hunks: {} (sensitive {}), elapsed {elapsed} ms; explicit commit required", review.stats.hunks_total, review.stats.sensitive_hunks);
            }
            0
        }
        Err(e) => {
            eprintln!("local rewrite failed (rendered draft is still available): {e}");
            1
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = Parsed::parse(&args);
    if parsed.has("help") || parsed.positional.is_empty() {
        print_help();
        std::process::exit(if parsed.positional.is_empty() && !parsed.has("help") { 2 } else { 0 });
    }
    let code = match parsed.positional[0].as_str() {
        "fixtures" => cmd_fixtures(&parsed),
        "render" => cmd_render(&parsed),
        "review" => cmd_review(&parsed),
        "catalog" => cmd_catalog(&parsed),
        "models" => cmd_models(&parsed),
        "transcribe" => cmd_transcribe(&parsed),
        "benchmark" => cmd_benchmark(&parsed),
        "rewrite" => cmd_rewrite(&parsed),
        "version" | "--version" => {
            println!("hewn {}", hewn_core::APP_VERSION);
            0
        }
        other => {
            eprintln!("unknown command {other:?}\n");
            print_help();
            2
        }
    };
    let _ = now_unix;
    std::process::exit(code);
}
