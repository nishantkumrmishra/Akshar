use futures_util::StreamExt;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const MANIFEST_JSON: &str = include_str!("../models.json");
pub const MODEL_DOWNLOAD_PROGRESS_EVENT: &str = "model-download-progress";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFileSpec {
    pub path: String,
    pub url: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelManifestEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub edition: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub min_ram_gb: f64,
    #[serde(default)]
    pub ram_usage_label: String,
    #[serde(default)]
    pub summary: String,
    pub task: String,
    pub languages: Vec<String>,
    pub size_bytes: u64,
    pub size_label: String,
    pub license: String,
    pub repo: String,
    pub revision: String,
    pub files: Vec<ModelFileSpec>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    #[serde(flatten)]
    pub entry: ModelManifestEntry,
    pub installed: bool,
    pub downloading: bool,
    pub stubbed: bool,
    pub fit: String,
    pub fit_reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressEvent {
    pub model_id: String,
    pub state: String,
    pub bytes_downloaded: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub current_file: String,
    pub file_index: usize,
    pub file_count: usize,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct DownloadManager {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl DownloadManager {
    fn register(&self, model_id: &str) -> Result<Arc<AtomicBool>, String> {
        let mut guard = self
            .active
            .lock()
            .map_err(|_| "Download manager state lock poisoned.".to_string())?;
        if guard.contains_key(model_id) {
            return Err("A download for this model is already in progress.".to_string());
        }
        let flag = Arc::new(AtomicBool::new(false));
        guard.insert(model_id.to_string(), Arc::clone(&flag));
        Ok(flag)
    }

    fn unregister(&self, model_id: &str) {
        if let Ok(mut guard) = self.active.lock() {
            guard.remove(model_id);
        }
    }

    pub fn is_downloading(&self, model_id: &str) -> bool {
        self.active
            .lock()
            .map(|guard| guard.contains_key(model_id))
            .unwrap_or(false)
    }

    pub fn cancel(&self, model_id: &str) -> Result<bool, String> {
        let guard = self
            .active
            .lock()
            .map_err(|_| "Download manager state lock poisoned.".to_string())?;
        if let Some(flag) = guard.get(model_id) {
            flag.store(true, Ordering::SeqCst);
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

struct ActiveDownloadGuard<'a> {
    manager: &'a DownloadManager,
    model_id: String,
}

impl Drop for ActiveDownloadGuard<'_> {
    fn drop(&mut self) {
        self.manager.unregister(&self.model_id);
    }
}

pub fn load_manifest() -> Result<Vec<ModelManifestEntry>, String> {
    serde_json::from_str(MANIFEST_JSON)
        .map_err(|e| format!("Failed to parse models.json manifest: {e}"))
}

pub fn models_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data directory: {e}"))?;
    Ok(base.join("models"))
}

pub fn safe_join_relative(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel_path = Path::new(rel);
    let mut joined = base.to_path_buf();
    let mut pushed = false;
    for comp in rel_path.components() {
        match comp {
            Component::Normal(part) => {
                joined.push(part);
                pushed = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Unsafe file path in manifest: {rel}"));
            }
        }
    }
    if !pushed {
        return Err("Empty file path in manifest.".to_string());
    }
    Ok(joined)
}

fn part_path_for(dest: &Path) -> PathBuf {
    let mut name = dest
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".part");
    dest.with_file_name(name)
}

pub fn is_model_installed_in_dir(model_dir: &Path, entry: &ModelManifestEntry) -> bool {
    if !model_dir.is_dir() || entry.files.is_empty() {
        return false;
    }
    for spec in &entry.files {
        let Ok(dest) = safe_join_relative(model_dir, &spec.path) else {
            return false;
        };
        if part_path_for(&dest).exists() {
            return false;
        }
        let Ok(meta) = fs::metadata(&dest) else {
            return false;
        };
        if !meta.is_file() || meta.len() != spec.size_bytes {
            return false;
        }
    }
    true
}

pub fn list_models(app: &AppHandle, manager: &DownloadManager) -> Result<Vec<ModelStatus>, String> {
    let entries = load_manifest()?;
    let base_dir = models_dir(app)?;
    let specs = crate::specs::detect_system_specs();

    Ok(entries
        .into_iter()
        .map(|entry| {
            let model_dir = base_dir.join(&entry.id);
            let downloading = manager.is_downloading(&entry.id);
            let installed = !downloading && is_model_installed_in_dir(&model_dir, &entry);
            let fit_eval = crate::specs::evaluate_model_fit(
                &entry.id,
                &entry.category,
                &entry.tier,
                entry.min_ram_gb,
                &entry.ram_usage_label,
                &specs,
            );
            ModelStatus {
                entry,
                installed,
                downloading,
                stubbed: false,
                fit: fit_eval.fit.to_string(),
                fit_reason: fit_eval.reason,
            }
        })
        .collect())
}

fn calc_percent(bytes: u64, total: u64) -> f64 {
    if total > 0 {
        ((bytes as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        100.0
    }
}

fn parse_content_range_start(header_val: &str) -> Option<u64> {
    let trimmed = header_val.trim();
    let rest = trimmed.strip_prefix("bytes ")?;
    let (range_part, _total) = rest.split_once('/')?;
    let (start_str, _end_str) = range_part.split_once('-')?;
    start_str.trim().parse::<u64>().ok()
}

fn format_sha256_hex(digest: &[u8]) -> String {
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn file_sha256(path: &Path) -> Result<String, std::io::Error> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format_sha256_hex(&hasher.finalize()))
}

fn classify_io_error(context: &str, err: &std::io::Error) -> String {
    if err.kind() == ErrorKind::StorageFull || matches!(err.raw_os_error(), Some(112) | Some(39)) {
        return format!("Disk full while {context}. Free up disk space and retry.");
    }
    if err.kind() == ErrorKind::PermissionDenied {
        return format!("Permission denied while {context}: {err}");
    }
    format!("File system error while {context}: {err}")
}

fn classify_reqwest_error(context: &str, err: &reqwest::Error) -> String {
    if err.is_connect() {
        return format!("No internet connection or unable to reach Hugging Face while {context}.");
    }
    if err.is_timeout() {
        return format!("Download timed out while {context}. Check your connection and retry.");
    }
    if err.is_body() || err.is_decode() {
        return format!("Connection interrupted while {context}. Please retry to resume.");
    }
    format!("Network error while {context}: {err}")
}

fn finalize_part_file(
    part_path: &Path,
    dest_path: &Path,
    expected_size: u64,
    actual_size: u64,
    expected_sha256: &str,
    actual_sha256: &str,
    label: &str,
) -> Result<(), String> {
    if actual_size < expected_size {
        // Keep partial file so the next attempt resumes with HTTP Range.
        return Err(format!(
            "Incomplete download for {label}: received {actual_size} of {expected_size} bytes. Retry to resume."
        ));
    }
    if actual_size > expected_size {
        let _ = fs::remove_file(part_path);
        return Err(format!(
            "Corrupted download for {label}: expected {expected_size} bytes, got {actual_size} bytes. The oversized file was removed."
        ));
    }
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        let _ = fs::remove_file(part_path);
        return Err(format!(
            "SHA-256 verification failed for {label}. The incomplete file was removed."
        ));
    }
    if dest_path.exists() {
        let _ = fs::remove_file(dest_path);
    }
    fs::rename(part_path, dest_path).map_err(|e| {
        let _ = fs::remove_file(part_path);
        classify_io_error(&format!("saving {label}"), &e)
    })
}

fn emit_progress(app: &AppHandle, payload: DownloadProgressEvent) {
    let _ = app.emit(MODEL_DOWNLOAD_PROGRESS_EVENT, payload);
}

pub(crate) fn validate_manifest_entry_urls(entry: &ModelManifestEntry) -> Result<(), String> {
    let manifest = load_manifest()?;
    let allowed_urls: HashSet<String> = manifest
        .into_iter()
        .flat_map(|m| m.files.into_iter().map(|f| f.url))
        .collect();

    for spec in &entry.files {
        let parsed = reqwest::Url::parse(&spec.url)
            .map_err(|e| format!("Invalid model download URL '{}': {e}", spec.url))?;
        if parsed.scheme() != "https" {
            return Err(format!(
                "Blocked non-HTTPS model download URL: {}",
                spec.url
            ));
        }
        if !allowed_urls.contains(&spec.url) {
            return Err(format!(
                "Blocked unlisted model download URL (not in models.json): {}",
                spec.url
            ));
        }
    }
    Ok(())
}

fn build_download_client(strict_https: bool) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent("Akshar/0.1");

    if strict_https {
        builder = builder
            .https_only(true)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("Too many redirects while downloading model.")
                } else if attempt.url().scheme() != "https" {
                    attempt.error("Blocked non-HTTPS redirect during model download.")
                } else {
                    attempt.follow()
                }
            }));
    }

    builder
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))
}

#[cfg(test)]
async fn download_entry_to_dir<F>(
    entry: &ModelManifestEntry,
    model_dir: &Path,
    cancel_flag: &AtomicBool,
    on_progress: F,
) -> Result<(), String>
where
    F: FnMut(DownloadProgressEvent),
{
    download_entry_to_dir_with_policy(entry, model_dir, cancel_flag, false, on_progress).await
}

async fn download_entry_to_dir_with_policy<F>(
    entry: &ModelManifestEntry,
    model_dir: &Path,
    cancel_flag: &AtomicBool,
    strict_https: bool,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(DownloadProgressEvent),
{
    if strict_https {
        validate_manifest_entry_urls(entry)?;
    }

    fs::create_dir_all(model_dir).map_err(|e| classify_io_error("creating model directory", &e))?;

    let total_bytes: u64 = entry.files.iter().map(|f| f.size_bytes).sum();
    let file_count = entry.files.len();

    let client = build_download_client(strict_https)?;

    let mut completed_prefix_bytes: u64 = 0;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    for (idx, spec) in entry.files.iter().enumerate() {
        let file_index = idx + 1;
        if cancel_flag.load(Ordering::SeqCst) {
            let _ = fs::remove_dir_all(model_dir);
            on_progress(DownloadProgressEvent {
                model_id: entry.id.clone(),
                state: "cancelled".to_string(),
                bytes_downloaded: completed_prefix_bytes,
                total_bytes,
                percent: 0.0,
                current_file: spec.path.clone(),
                file_index,
                file_count,
                error: None,
            });
            return Err("Download cancelled.".to_string());
        }

        let dest_path = safe_join_relative(model_dir, &spec.path)?;
        let part_path = part_path_for(&dest_path);

        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                classify_io_error(&format!("preparing folder for {}", spec.path), &e)
            })?;
        }

        if !part_path.exists() {
            if let Ok(meta) = fs::metadata(&dest_path) {
                if meta.is_file() && meta.len() == spec.size_bytes {
                    if let Ok(existing_sha) = file_sha256(&dest_path) {
                        if existing_sha.eq_ignore_ascii_case(&spec.sha256) {
                            completed_prefix_bytes += spec.size_bytes;
                            on_progress(DownloadProgressEvent {
                                model_id: entry.id.clone(),
                                state: "downloading".to_string(),
                                bytes_downloaded: completed_prefix_bytes,
                                total_bytes,
                                percent: calc_percent(completed_prefix_bytes, total_bytes),
                                current_file: spec.path.clone(),
                                file_index,
                                file_count,
                                error: None,
                            });
                            continue;
                        }
                    }
                }
            }
        }

        let mut resume_from: u64 = 0;
        if part_path.exists() {
            match fs::metadata(&part_path) {
                Ok(meta) if meta.is_file() => {
                    let len = meta.len();
                    if len == spec.size_bytes {
                        if let Ok(existing_sha) = file_sha256(&part_path) {
                            if existing_sha.eq_ignore_ascii_case(&spec.sha256) {
                                finalize_part_file(
                                    &part_path,
                                    &dest_path,
                                    spec.size_bytes,
                                    len,
                                    &spec.sha256,
                                    &existing_sha,
                                    &spec.path,
                                )?;
                                completed_prefix_bytes += spec.size_bytes;
                                on_progress(DownloadProgressEvent {
                                    model_id: entry.id.clone(),
                                    state: "downloading".to_string(),
                                    bytes_downloaded: completed_prefix_bytes,
                                    total_bytes,
                                    percent: calc_percent(completed_prefix_bytes, total_bytes),
                                    current_file: spec.path.clone(),
                                    file_index,
                                    file_count,
                                    error: None,
                                });
                                continue;
                            }
                        }
                        let _ = fs::remove_file(&part_path);
                    } else if len > spec.size_bytes {
                        let _ = fs::remove_file(&part_path);
                    } else {
                        resume_from = len;
                    }
                }
                Ok(_) => {
                    let _ = fs::remove_dir_all(&part_path);
                }
                Err(_) => {}
            }
        }

        let send_get = |range_start: u64| {
            let mut req = client.get(&spec.url);
            if range_start > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={range_start}-"));
            }
            req.send()
        };

        let mut response = match send_get(resume_from).await {
            Ok(resp) => resp,
            Err(e) => {
                let current_total = completed_prefix_bytes + resume_from;
                let msg = classify_reqwest_error(&format!("downloading {}", spec.path), &e);
                on_progress(DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "error".to_string(),
                    bytes_downloaded: current_total,
                    total_bytes,
                    percent: calc_percent(current_total, total_bytes),
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: Some(msg.clone()),
                });
                return Err(msg);
            }
        };

        if response.status() == StatusCode::RANGE_NOT_SATISFIABLE && resume_from > 0 {
            let _ = fs::remove_file(&part_path);
            resume_from = 0;
            response = match send_get(0).await {
                Ok(resp) => resp,
                Err(e) => {
                    let msg = classify_reqwest_error(&format!("downloading {}", spec.path), &e);
                    on_progress(DownloadProgressEvent {
                        model_id: entry.id.clone(),
                        state: "error".to_string(),
                        bytes_downloaded: completed_prefix_bytes,
                        total_bytes,
                        percent: calc_percent(completed_prefix_bytes, total_bytes),
                        current_file: spec.path.clone(),
                        file_index,
                        file_count,
                        error: Some(msg.clone()),
                    });
                    return Err(msg);
                }
            };
        }

        let status = response.status();
        if !status.is_success() {
            let msg = format!(
                "Download failed for {}: server returned HTTP {}.",
                spec.path,
                status.as_u16()
            );
            let current_total = completed_prefix_bytes + resume_from;
            on_progress(DownloadProgressEvent {
                model_id: entry.id.clone(),
                state: "error".to_string(),
                bytes_downloaded: current_total,
                total_bytes,
                percent: calc_percent(current_total, total_bytes),
                current_file: spec.path.clone(),
                file_index,
                file_count,
                error: Some(msg.clone()),
            });
            return Err(msg);
        }

        let mut append_mode = false;
        let mut file_bytes: u64 = 0;
        if status == StatusCode::PARTIAL_CONTENT && resume_from > 0 {
            if let Some(cr) = response
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
            {
                match parse_content_range_start(cr) {
                    Some(start) if start == resume_from => {
                        append_mode = true;
                        file_bytes = resume_from;
                    }
                    Some(0) => {
                        append_mode = false;
                        file_bytes = 0;
                    }
                    _ => {
                        let _ = fs::remove_file(&part_path);
                        let msg = format!(
                            "Invalid Content-Range header while resuming {}: {}",
                            spec.path, cr
                        );
                        on_progress(DownloadProgressEvent {
                            model_id: entry.id.clone(),
                            state: "error".to_string(),
                            bytes_downloaded: completed_prefix_bytes,
                            total_bytes,
                            percent: calc_percent(completed_prefix_bytes, total_bytes),
                            current_file: spec.path.clone(),
                            file_index,
                            file_count,
                            error: Some(msg.clone()),
                        });
                        return Err(msg);
                    }
                }
            } else {
                append_mode = true;
                file_bytes = resume_from;
            }
        }

        let resumed_from_existing = append_mode && file_bytes > 0;
        let part_file = if append_mode {
            OpenOptions::new()
                .write(true)
                .append(true)
                .open(&part_path)
                .map_err(|e| classify_io_error(&format!("resuming {}", spec.path), &e))?
        } else {
            File::create(&part_path)
                .map_err(|e| classify_io_error(&format!("creating {}", spec.path), &e))?
        };
        let mut writer = BufWriter::with_capacity(64 * 1024, part_file);
        let mut hasher = (!resumed_from_existing).then(Sha256::new);

        let initial_total = completed_prefix_bytes + file_bytes;
        on_progress(DownloadProgressEvent {
            model_id: entry.id.clone(),
            state: "downloading".to_string(),
            bytes_downloaded: initial_total,
            total_bytes,
            percent: calc_percent(initial_total, total_bytes),
            current_file: spec.path.clone(),
            file_index,
            file_count,
            error: None,
        });

        let mut stream = response.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            if cancel_flag.load(Ordering::SeqCst) {
                drop(writer);
                let _ = fs::remove_file(&part_path);
                let _ = fs::remove_dir_all(model_dir);
                on_progress(DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "cancelled".to_string(),
                    bytes_downloaded: completed_prefix_bytes,
                    total_bytes,
                    percent: 0.0,
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: None,
                });
                return Err("Download cancelled.".to_string());
            }

            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    let _ = writer.flush();
                    drop(writer);
                    // Preserve partial .part file so retry resumes with HTTP Range.
                    let saved_len = fs::metadata(&part_path)
                        .map(|m| m.len())
                        .unwrap_or(file_bytes);
                    let current_total = completed_prefix_bytes + saved_len;
                    let msg = classify_reqwest_error(&format!("streaming {}", spec.path), &e);
                    on_progress(DownloadProgressEvent {
                        model_id: entry.id.clone(),
                        state: "error".to_string(),
                        bytes_downloaded: current_total,
                        total_bytes,
                        percent: calc_percent(current_total, total_bytes),
                        current_file: spec.path.clone(),
                        file_index,
                        file_count,
                        error: Some(msg.clone()),
                    });
                    return Err(msg);
                }
            };

            if let Err(e) = writer.write_all(&chunk) {
                let _ = writer.flush();
                drop(writer);
                let saved_len = fs::metadata(&part_path)
                    .map(|m| m.len())
                    .unwrap_or(file_bytes);
                let current_total = completed_prefix_bytes + saved_len;
                let msg = classify_io_error(&format!("writing {}", spec.path), &e);
                on_progress(DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "error".to_string(),
                    bytes_downloaded: current_total,
                    total_bytes,
                    percent: calc_percent(current_total, total_bytes),
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: Some(msg.clone()),
                });
                return Err(msg);
            }

            if let Some(h) = hasher.as_mut() {
                h.update(&chunk);
            }
            file_bytes += chunk.len() as u64;

            if last_emit.elapsed() >= Duration::from_millis(80) {
                let current_total = completed_prefix_bytes + file_bytes;
                on_progress(DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "downloading".to_string(),
                    bytes_downloaded: current_total,
                    total_bytes,
                    percent: calc_percent(current_total, total_bytes),
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: None,
                });
                last_emit = Instant::now();
            }
        }

        if let Err(e) = writer.flush() {
            drop(writer);
            let saved_len = fs::metadata(&part_path)
                .map(|m| m.len())
                .unwrap_or(file_bytes);
            let current_total = completed_prefix_bytes + saved_len;
            let msg = classify_io_error(&format!("flushing {}", spec.path), &e);
            on_progress(DownloadProgressEvent {
                model_id: entry.id.clone(),
                state: "error".to_string(),
                bytes_downloaded: current_total,
                total_bytes,
                percent: calc_percent(current_total, total_bytes),
                current_file: spec.path.clone(),
                file_index,
                file_count,
                error: Some(msg.clone()),
            });
            return Err(msg);
        }
        drop(writer);

        if cancel_flag.load(Ordering::SeqCst) {
            let _ = fs::remove_file(&part_path);
            let _ = fs::remove_dir_all(model_dir);
            on_progress(DownloadProgressEvent {
                model_id: entry.id.clone(),
                state: "cancelled".to_string(),
                bytes_downloaded: completed_prefix_bytes,
                total_bytes,
                percent: 0.0,
                current_file: spec.path.clone(),
                file_index,
                file_count,
                error: None,
            });
            return Err("Download cancelled.".to_string());
        }

        let disk_size = fs::metadata(&part_path)
            .map(|m| m.len())
            .unwrap_or(file_bytes);

        let actual_sha = if disk_size == spec.size_bytes {
            if let Some(h) = hasher {
                format_sha256_hex(&h.finalize())
            } else {
                match file_sha256(&part_path) {
                    Ok(sha) => sha,
                    Err(e) => {
                        let msg = classify_io_error(&format!("verifying {}", spec.path), &e);
                        let current_total = completed_prefix_bytes + disk_size;
                        on_progress(DownloadProgressEvent {
                            model_id: entry.id.clone(),
                            state: "error".to_string(),
                            bytes_downloaded: current_total,
                            total_bytes,
                            percent: calc_percent(current_total, total_bytes),
                            current_file: spec.path.clone(),
                            file_index,
                            file_count,
                            error: Some(msg.clone()),
                        });
                        return Err(msg);
                    }
                }
            }
        } else {
            String::new()
        };

        if let Err(msg) = finalize_part_file(
            &part_path,
            &dest_path,
            spec.size_bytes,
            disk_size,
            &spec.sha256,
            &actual_sha,
            &spec.path,
        ) {
            let remaining = if part_path.exists() { disk_size } else { 0 };
            let current_total = completed_prefix_bytes + remaining;
            on_progress(DownloadProgressEvent {
                model_id: entry.id.clone(),
                state: "error".to_string(),
                bytes_downloaded: current_total,
                total_bytes,
                percent: calc_percent(current_total, total_bytes),
                current_file: spec.path.clone(),
                file_index,
                file_count,
                error: Some(msg.clone()),
            });
            return Err(msg);
        }

        completed_prefix_bytes += disk_size;
        on_progress(DownloadProgressEvent {
            model_id: entry.id.clone(),
            state: "downloading".to_string(),
            bytes_downloaded: completed_prefix_bytes,
            total_bytes,
            percent: calc_percent(completed_prefix_bytes, total_bytes),
            current_file: spec.path.clone(),
            file_index,
            file_count,
            error: None,
        });
    }

    on_progress(DownloadProgressEvent {
        model_id: entry.id.clone(),
        state: "completed".to_string(),
        bytes_downloaded: total_bytes,
        total_bytes,
        percent: 100.0,
        current_file: String::new(),
        file_index: file_count,
        file_count,
        error: None,
    });

    Ok(())
}

pub async fn download_model(
    app: AppHandle,
    manager: &DownloadManager,
    model_id: String,
) -> Result<(), String> {
    let entries = load_manifest()?;
    let entry = entries
        .into_iter()
        .find(|m| m.id == model_id)
        .ok_or_else(|| format!("Unknown offline model: {model_id}"))?;

    let cancel_flag = manager.register(&model_id)?;
    let _active_guard = ActiveDownloadGuard {
        manager,
        model_id: model_id.clone(),
    };

    validate_manifest_entry_urls(&entry)?;

    let base_dir = models_dir(&app)?;
    let model_dir = base_dir.join(&entry.id);

    download_entry_to_dir_with_policy(&entry, &model_dir, &cancel_flag, true, |payload| {
        emit_progress(&app, payload);
    })
    .await
}

pub fn delete_model(
    app: &AppHandle,
    manager: &DownloadManager,
    model_id: &str,
) -> Result<(), String> {
    if manager.is_downloading(model_id) {
        return Err("Download is in progress. Cancel it before deleting.".to_string());
    }

    let base_dir = models_dir(app)?;
    let model_dir = base_dir.join(model_id);
    if model_dir.exists() {
        fs::remove_dir_all(&model_dir)
            .map_err(|e| classify_io_error("deleting model files", &e))?;
    }

    if let Ok(mut cfg) = crate::settings::load_settings(app) {
        let mut changed = false;
        if cfg.selected_offline_model.as_deref() == Some(model_id) {
            cfg.selected_offline_model = None;
            changed = true;
        }
        if cfg.selected_text_model.as_deref() == Some(model_id) {
            cfg.selected_text_model = None;
            changed = true;
        }
        if cfg.selected_voice_model.as_deref() == Some(model_id) {
            cfg.selected_voice_model = None;
            changed = true;
        }
        if cfg.selected_en_hi_model.as_deref() == Some(model_id) {
            cfg.selected_en_hi_model = None;
            changed = true;
        }
        if cfg.selected_hi_en_model.as_deref() == Some(model_id) {
            cfg.selected_hi_en_model = None;
            changed = true;
        }
        if changed {
            let _ = crate::settings::save_settings(app, &cfg);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader as StdBufReader};
    use std::net::TcpListener;
    use std::sync::Mutex as StdMutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("akshar_{name}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn manifest_entries_have_valid_pinned_urls_sizes_and_sha256() {
        let entries = load_manifest().expect("models.json should parse");
        assert_eq!(entries.len(), 9);
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "indic-transliterate-onnx",
                "moonshine-base-onnx",
                "whisper-tiny-onnx",
                "whisper-base-onnx",
                "whisper-small-onnx",
                "opus-mt-en-hi-onnx",
                "opus-mt-hi-en-onnx",
                "indictrans2-en-hi-onnx",
                "indictrans2-hi-en-onnx"
            ]
        );

        for entry in entries {
            assert!(
                !entry.category.is_empty(),
                "category missing for {}",
                entry.id
            );
            assert!(!entry.tier.is_empty(), "tier missing for {}", entry.id);
            assert_eq!(entry.revision.len(), 40, "commit sha should be 40 chars");
            assert!(!entry.files.is_empty());
            let sum: u64 = entry.files.iter().map(|f| f.size_bytes).sum();
            assert_eq!(
                sum, entry.size_bytes,
                "sum of file sizes should equal model sizeBytes for {}",
                entry.id
            );
            for file in entry.files {
                assert!(
                    file.url.starts_with("https://"),
                    "Model URL must use HTTPS: {}",
                    file.url
                );
                assert!(
                    file.url.contains(&format!("/resolve/{}/", entry.revision)),
                    "URL must pin commit sha: {}",
                    file.url
                );
                assert!(!file.url.contains("/resolve/main/"));
                assert_eq!(file.sha256.len(), 64);
                assert!(file.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            }
        }
    }

    #[test]
    fn finalize_part_file_renames_on_match_and_deletes_part_on_mismatch() {
        let dir = unique_temp_dir("finalize");
        let payload = b"hello onnx weights";
        let expected_sha = format_sha256_hex(&Sha256::digest(payload));

        let dest = dir.join("model.bin");
        let part = part_path_for(&dest);
        fs::write(&part, payload).unwrap();

        finalize_part_file(
            &part,
            &dest,
            payload.len() as u64,
            payload.len() as u64,
            &expected_sha,
            &expected_sha,
            "model.bin",
        )
        .expect("matching hash should rename");

        assert!(dest.exists());
        assert!(!part.exists());

        // Incomplete size must keep .part intact for HTTP Range resume
        let partial_dest = dir.join("partial.bin");
        let partial_part = part_path_for(&partial_dest);
        fs::write(&partial_part, b"hello").unwrap();
        let partial_err = finalize_part_file(
            &partial_part,
            &partial_dest,
            payload.len() as u64,
            5,
            &expected_sha,
            "",
            "partial.bin",
        )
        .unwrap_err();
        assert!(partial_err.contains("Retry to resume"));
        assert!(partial_part.exists());
        assert!(!partial_dest.exists());

        let bad_dest = dir.join("bad.bin");
        let bad_part = part_path_for(&bad_dest);
        fs::write(&bad_part, payload).unwrap();

        let err = finalize_part_file(
            &bad_part,
            &bad_dest,
            payload.len() as u64,
            payload.len() as u64,
            &"0".repeat(64),
            &expected_sha,
            "bad.bin",
        )
        .unwrap_err();
        assert!(err.contains("SHA-256 verification failed"));
        assert!(!bad_part.exists());
        assert!(!bad_dest.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn installed_check_requires_all_exact_files_and_no_part_files() {
        let entries = load_manifest().unwrap();
        let entry = &entries[0];
        let dir = unique_temp_dir("installed_check");

        assert!(!is_model_installed_in_dir(&dir, entry));

        for file in &entry.files {
            let dest = safe_join_relative(&dir, &file.path).unwrap();
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&dest, vec![0u8; file.size_bytes as usize]).unwrap();
        }
        assert!(is_model_installed_in_dir(&dir, entry));

        let first_dest = safe_join_relative(&dir, &entry.files[0].path).unwrap();
        let part = part_path_for(&first_dest);
        fs::write(&part, b"partial").unwrap();
        assert!(!is_model_installed_in_dir(&dir, entry));
        fs::remove_file(&part).unwrap();

        fs::write(&first_dest, b"short").unwrap();
        assert!(!is_model_installed_in_dir(&dir, entry));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_content_range_extracts_start_offset() {
        assert_eq!(parse_content_range_start("bytes 0-99/200"), Some(0));
        assert_eq!(parse_content_range_start("bytes 1024-2047/*"), Some(1024));
        assert_eq!(parse_content_range_start("items 0-10/20"), None);
    }

    #[test]
    fn download_resumes_interrupted_file_with_http_range_and_verifies_sha256() {
        let dir = unique_temp_dir("range_resume");
        let payload: Vec<u8> = (0..16384u32).map(|i| (i % 251) as u8).collect();
        let expected_sha = format_sha256_hex(&Sha256::digest(&payload));
        let split_at = 4096usize;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_ranges: Arc<StdMutex<Vec<Option<String>>>> = Arc::new(StdMutex::new(Vec::new()));
        let seen_ranges_srv = Arc::clone(&seen_ranges);
        let payload_srv = payload.clone();

        let server = std::thread::spawn(move || {
            // Request 1: advertise full Content-Length, send only split_at bytes, then close abruptly
            let (mut stream1, _) = listener.accept().unwrap();
            let mut req1_range = None;
            {
                let mut reader = StdBufReader::new(&mut stream1);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("Range") {
                            req1_range = Some(v.trim().to_string());
                        }
                    }
                    line.clear();
                }
            }
            seen_ranges_srv.lock().unwrap().push(req1_range);
            let hdr1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload_srv.len()
            );
            stream1.write_all(hdr1.as_bytes()).unwrap();
            stream1.write_all(&payload_srv[..split_at]).unwrap();
            stream1.flush().unwrap();
            drop(stream1);

            // Request 2: expect Range: bytes=4096-, return 206 Partial Content with remainder
            let (mut stream2, _) = listener.accept().unwrap();
            let mut req2_range = None;
            {
                let mut reader = StdBufReader::new(&mut stream2);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("Range") {
                            req2_range = Some(v.trim().to_string());
                        }
                    }
                    line.clear();
                }
            }
            seen_ranges_srv.lock().unwrap().push(req2_range.clone());
            let start: usize = req2_range
                .as_deref()
                .and_then(|r| r.strip_prefix("bytes="))
                .and_then(|r| r.strip_suffix('-'))
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let rest = &payload_srv[start..];
            let hdr2 = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                start,
                payload_srv.len() - 1,
                payload_srv.len(),
                rest.len()
            );
            stream2.write_all(hdr2.as_bytes()).unwrap();
            stream2.write_all(rest).unwrap();
            stream2.flush().unwrap();
            drop(stream2);
        });

        let entry = ModelManifestEntry {
            id: "test-range-model".to_string(),
            name: "Test Range".to_string(),
            category: "translate".to_string(),
            direction: "hi-en".to_string(),
            edition: "Test".to_string(),
            tier: "low".to_string(),
            min_ram_gb: 2.0,
            ram_usage_label: "~200 MB RAM".to_string(),
            summary: "Test range resume".to_string(),
            task: "translate".to_string(),
            languages: vec!["hi-IN".to_string(), "en-IN".to_string()],
            size_bytes: payload.len() as u64,
            size_label: "16 KB".to_string(),
            license: "MIT".to_string(),
            repo: "test/repo".to_string(),
            revision: "0".repeat(40),
            files: vec![ModelFileSpec {
                path: "weights.bin".to_string(),
                url: format!("http://{addr}/weights.bin"),
                size_bytes: payload.len() as u64,
                sha256: expected_sha.clone(),
            }],
        };

        let cancel = AtomicBool::new(false);
        let err =
            tauri::async_runtime::block_on(download_entry_to_dir(&entry, &dir, &cancel, |_| {}))
                .unwrap_err();
        assert!(!err.is_empty());

        let dest = dir.join("weights.bin");
        let part = part_path_for(&dest);
        assert!(!dest.exists());
        assert!(part.exists(), ".part file must be kept after interruption");
        assert_eq!(fs::metadata(&part).unwrap().len(), split_at as u64);

        let mut resumed_events = Vec::new();
        tauri::async_runtime::block_on(download_entry_to_dir(&entry, &dir, &cancel, |ev| {
            resumed_events.push(ev)
        }))
        .expect("resumed download should complete and verify sha256");

        server.join().unwrap();

        let ranges = seen_ranges.lock().unwrap();
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[0], None);
        assert_eq!(ranges[1].as_deref(), Some("bytes=4096-"));

        assert!(dest.exists());
        assert!(!part.exists());
        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert!(resumed_events
            .iter()
            .any(|e| e.state == "downloading" && e.bytes_downloaded >= split_at as u64));
        assert_eq!(resumed_events.last().unwrap().state, "completed");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_falls_back_cleanly_when_server_ignores_range_with_200() {
        let dir = unique_temp_dir("range_200_fallback");
        let payload = b"complete replacement payload after 200 ok".to_vec();
        let expected_sha = format_sha256_hex(&Sha256::digest(&payload));

        let dest = dir.join("weights.bin");
        let part = part_path_for(&dest);
        fs::write(&part, b"stale prefix").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload_srv = payload.clone();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = StdBufReader::new(&mut stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                line.clear();
            }
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload_srv.len()
            );
            stream.write_all(hdr.as_bytes()).unwrap();
            stream.write_all(&payload_srv).unwrap();
            stream.flush().unwrap();
        });

        let entry = ModelManifestEntry {
            id: "test-fallback-model".to_string(),
            name: "Test Fallback".to_string(),
            category: "translate".to_string(),
            direction: "hi-en".to_string(),
            edition: "Test".to_string(),
            tier: "low".to_string(),
            min_ram_gb: 2.0,
            ram_usage_label: "~200 MB RAM".to_string(),
            summary: "Test fallback".to_string(),
            task: "translate".to_string(),
            languages: vec!["hi-IN".to_string(), "en-IN".to_string()],
            size_bytes: payload.len() as u64,
            size_label: "41 B".to_string(),
            license: "MIT".to_string(),
            repo: "test/repo".to_string(),
            revision: "0".repeat(40),
            files: vec![ModelFileSpec {
                path: "weights.bin".to_string(),
                url: format!("http://{addr}/weights.bin"),
                size_bytes: payload.len() as u64,
                sha256: expected_sha,
            }],
        };

        let cancel = AtomicBool::new(false);
        tauri::async_runtime::block_on(download_entry_to_dir(&entry, &dir, &cancel, |_| {}))
            .expect("200 OK fallback should overwrite .part and succeed");
        server.join().unwrap();

        assert_eq!(fs::read(&dest).unwrap(), payload);
        assert!(!part.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strict_download_policy_blocks_unlisted_and_non_https_urls_and_redirects() {
        let mut entries = load_manifest().unwrap();
        validate_manifest_entry_urls(&entries[0]).expect("manifest URLs must pass allowlist");

        let mut bad_scheme = entries.remove(0);
        bad_scheme.files[0].url = bad_scheme.files[0].url.replacen("https://", "http://", 1);
        let err_http = validate_manifest_entry_urls(&bad_scheme).unwrap_err();
        assert!(err_http.contains("non-HTTPS"));

        bad_scheme.files[0].url = "https://example.com/evil.onnx".to_string();
        let err_unlisted = validate_manifest_entry_urls(&bad_scheme).unwrap_err();
        assert!(err_unlisted.contains("not in models.json"));

        // Verify strict client rejects plain HTTP endpoints immediately
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client = build_download_client(true).unwrap();
        let res = tauri::async_runtime::block_on(client.get(format!("http://{addr}/test")).send());
        assert!(res.is_err());
    }
}
