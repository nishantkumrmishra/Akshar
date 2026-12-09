use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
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

pub fn list_models(
    app: &AppHandle,
    manager: &DownloadManager,
) -> Result<Vec<ModelStatus>, String> {
    let entries = load_manifest()?;
    let base_dir = models_dir(app)?;

    Ok(entries
        .into_iter()
        .map(|entry| {
            let model_dir = base_dir.join(&entry.id);
            let downloading = manager.is_downloading(&entry.id);
            let installed = !downloading && is_model_installed_in_dir(&model_dir, &entry);
            let stubbed = entry.id != crate::provider::offline_indic::INDIC_TRANSLITERATE_ID;
            ModelStatus {
                entry,
                installed,
                downloading,
                stubbed,
            }
        })
        .collect())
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
    if err.kind() == ErrorKind::StorageFull
        || matches!(err.raw_os_error(), Some(112) | Some(39))
    {
        return format!("Disk full while {context}. Free up disk space and retry.");
    }
    if err.kind() == ErrorKind::PermissionDenied {
        return format!("Permission denied while {context}: {err}");
    }
    format!("File system error while {context}: {err}")
}

fn classify_reqwest_error(context: &str, err: &reqwest::Error) -> String {
    if err.is_connect() {
        return format!(
            "No internet connection or unable to reach Hugging Face while {context}."
        );
    }
    if err.is_timeout() {
        return format!("Download timed out while {context}. Check your connection and retry.");
    }
    if err.is_body() || err.is_decode() {
        return format!("Connection interrupted while {context}. Please retry.");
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
    if actual_size != expected_size {
        let _ = fs::remove_file(part_path);
        return Err(format!(
            "Incomplete download for {label}: expected {expected_size} bytes, got {actual_size} bytes."
        ));
    }
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        let _ = fs::remove_file(part_path);
        return Err(format!(
            "SHA-256 verification failed for {label}. The incomplete file was removed."
        ));
    }
    fs::rename(part_path, dest_path).map_err(|e| {
        let _ = fs::remove_file(part_path);
        classify_io_error(&format!("saving {label}"), &e)
    })
}

fn emit_progress(app: &AppHandle, payload: DownloadProgressEvent) {
    let _ = app.emit(MODEL_DOWNLOAD_PROGRESS_EVENT, payload);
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

    let base_dir = models_dir(&app)?;
    let model_dir = base_dir.join(&entry.id);
    fs::create_dir_all(&model_dir)
        .map_err(|e| classify_io_error("creating model directory", &e))?;

    let total_bytes: u64 = entry.files.iter().map(|f| f.size_bytes).sum();
    let file_count = entry.files.len();

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent("Akshar/0.1")
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    let mut completed_prefix_bytes: u64 = 0;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    for (idx, spec) in entry.files.iter().enumerate() {
        let file_index = idx + 1;
        if cancel_flag.load(Ordering::SeqCst) {
            let _ = fs::remove_dir_all(&model_dir);
            emit_progress(
                &app,
                DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "cancelled".to_string(),
                    bytes_downloaded: completed_prefix_bytes,
                    total_bytes,
                    percent: 0.0,
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: None,
                },
            );
            return Err("Download cancelled.".to_string());
        }

        let dest_path = safe_join_relative(&model_dir, &spec.path)?;
        let part_path = part_path_for(&dest_path);

        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| classify_io_error(&format!("preparing folder for {}", spec.path), &e))?;
        }

        if !part_path.exists() {
            if let Ok(meta) = fs::metadata(&dest_path) {
                if meta.is_file() && meta.len() == spec.size_bytes {
                    if let Ok(existing_sha) = file_sha256(&dest_path) {
                        if existing_sha.eq_ignore_ascii_case(&spec.sha256) {
                            completed_prefix_bytes += spec.size_bytes;
                            let pct = if total_bytes > 0 {
                                (completed_prefix_bytes as f64 / total_bytes as f64) * 100.0
                            } else {
                                100.0
                            };
                            emit_progress(
                                &app,
                                DownloadProgressEvent {
                                    model_id: entry.id.clone(),
                                    state: "downloading".to_string(),
                                    bytes_downloaded: completed_prefix_bytes,
                                    total_bytes,
                                    percent: pct.min(100.0),
                                    current_file: spec.path.clone(),
                                    file_index,
                                    file_count,
                                    error: None,
                                },
                            );
                            continue;
                        }
                    }
                }
            }
        }

        let response = client.get(&spec.url).send().await.map_err(|e| {
            let msg = classify_reqwest_error(&format!("downloading {}", spec.path), &e);
            emit_progress(
                &app,
                DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "error".to_string(),
                    bytes_downloaded: completed_prefix_bytes,
                    total_bytes,
                    percent: if total_bytes > 0 {
                        (completed_prefix_bytes as f64 / total_bytes as f64) * 100.0
                    } else {
                        0.0
                    },
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: Some(msg.clone()),
                },
            );
            msg
        })?;

        if !response.status().is_success() {
            let status = response.status();
            let msg = format!(
                "Download failed for {}: server returned HTTP {}.",
                spec.path,
                status.as_u16()
            );
            emit_progress(
                &app,
                DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "error".to_string(),
                    bytes_downloaded: completed_prefix_bytes,
                    total_bytes,
                    percent: if total_bytes > 0 {
                        (completed_prefix_bytes as f64 / total_bytes as f64) * 100.0
                    } else {
                        0.0
                    },
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: Some(msg.clone()),
                },
            );
            return Err(msg);
        }

        let part_file = File::create(&part_path)
            .map_err(|e| classify_io_error(&format!("creating {}", spec.path), &e))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, part_file);
        let mut hasher = Sha256::new();
        let mut file_bytes: u64 = 0;

        emit_progress(
            &app,
            DownloadProgressEvent {
                model_id: entry.id.clone(),
                state: "downloading".to_string(),
                bytes_downloaded: completed_prefix_bytes,
                total_bytes,
                percent: if total_bytes > 0 {
                    (completed_prefix_bytes as f64 / total_bytes as f64) * 100.0
                } else {
                    0.0
                },
                current_file: spec.path.clone(),
                file_index,
                file_count,
                error: None,
            },
        );

        let mut stream = response.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            if cancel_flag.load(Ordering::SeqCst) {
                drop(writer);
                let _ = fs::remove_file(&part_path);
                let _ = fs::remove_dir_all(&model_dir);
                emit_progress(
                    &app,
                    DownloadProgressEvent {
                        model_id: entry.id.clone(),
                        state: "cancelled".to_string(),
                        bytes_downloaded: completed_prefix_bytes,
                        total_bytes,
                        percent: 0.0,
                        current_file: spec.path.clone(),
                        file_index,
                        file_count,
                        error: None,
                    },
                );
                return Err("Download cancelled.".to_string());
            }

            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    drop(writer);
                    let _ = fs::remove_file(&part_path);
                    let msg = classify_reqwest_error(&format!("streaming {}", spec.path), &e);
                    emit_progress(
                        &app,
                        DownloadProgressEvent {
                            model_id: entry.id.clone(),
                            state: "error".to_string(),
                            bytes_downloaded: completed_prefix_bytes,
                            total_bytes,
                            percent: if total_bytes > 0 {
                                (completed_prefix_bytes as f64 / total_bytes as f64) * 100.0
                            } else {
                                0.0
                            },
                            current_file: spec.path.clone(),
                            file_index,
                            file_count,
                            error: Some(msg.clone()),
                        },
                    );
                    return Err(msg);
                }
            };

            if let Err(e) = writer.write_all(&chunk) {
                drop(writer);
                let _ = fs::remove_file(&part_path);
                let msg = classify_io_error(&format!("writing {}", spec.path), &e);
                emit_progress(
                    &app,
                    DownloadProgressEvent {
                        model_id: entry.id.clone(),
                        state: "error".to_string(),
                        bytes_downloaded: completed_prefix_bytes,
                        total_bytes,
                        percent: if total_bytes > 0 {
                            (completed_prefix_bytes as f64 / total_bytes as f64) * 100.0
                        } else {
                            0.0
                        },
                        current_file: spec.path.clone(),
                        file_index,
                        file_count,
                        error: Some(msg.clone()),
                    },
                );
                return Err(msg);
            }

            hasher.update(&chunk);
            file_bytes += chunk.len() as u64;

            if last_emit.elapsed() >= Duration::from_millis(80) {
                let current_total = completed_prefix_bytes + file_bytes;
                let pct = if total_bytes > 0 {
                    (current_total as f64 / total_bytes as f64) * 100.0
                } else {
                    0.0
                };
                emit_progress(
                    &app,
                    DownloadProgressEvent {
                        model_id: entry.id.clone(),
                        state: "downloading".to_string(),
                        bytes_downloaded: current_total,
                        total_bytes,
                        percent: pct.min(100.0),
                        current_file: spec.path.clone(),
                        file_index,
                        file_count,
                        error: None,
                    },
                );
                last_emit = Instant::now();
            }
        }

        if let Err(e) = writer.flush() {
            drop(writer);
            let _ = fs::remove_file(&part_path);
            let msg = classify_io_error(&format!("flushing {}", spec.path), &e);
            emit_progress(
                &app,
                DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "error".to_string(),
                    bytes_downloaded: completed_prefix_bytes,
                    total_bytes,
                    percent: 0.0,
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: Some(msg.clone()),
                },
            );
            return Err(msg);
        }
        drop(writer);

        if cancel_flag.load(Ordering::SeqCst) {
            let _ = fs::remove_file(&part_path);
            let _ = fs::remove_dir_all(&model_dir);
            emit_progress(
                &app,
                DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "cancelled".to_string(),
                    bytes_downloaded: completed_prefix_bytes,
                    total_bytes,
                    percent: 0.0,
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: None,
                },
            );
            return Err("Download cancelled.".to_string());
        }

        let actual_sha = format_sha256_hex(&hasher.finalize());
        if let Err(msg) = finalize_part_file(
            &part_path,
            &dest_path,
            spec.size_bytes,
            file_bytes,
            &spec.sha256,
            &actual_sha,
            &spec.path,
        ) {
            emit_progress(
                &app,
                DownloadProgressEvent {
                    model_id: entry.id.clone(),
                    state: "error".to_string(),
                    bytes_downloaded: completed_prefix_bytes,
                    total_bytes,
                    percent: if total_bytes > 0 {
                        (completed_prefix_bytes as f64 / total_bytes as f64) * 100.0
                    } else {
                        0.0
                    },
                    current_file: spec.path.clone(),
                    file_index,
                    file_count,
                    error: Some(msg.clone()),
                },
            );
            return Err(msg);
        }

        completed_prefix_bytes += file_bytes;
        let pct = if total_bytes > 0 {
            (completed_prefix_bytes as f64 / total_bytes as f64) * 100.0
        } else {
            100.0
        };
        emit_progress(
            &app,
            DownloadProgressEvent {
                model_id: entry.id.clone(),
                state: "downloading".to_string(),
                bytes_downloaded: completed_prefix_bytes,
                total_bytes,
                percent: pct.min(100.0),
                current_file: spec.path.clone(),
                file_index,
                file_count,
                error: None,
            },
        );
    }

    emit_progress(
        &app,
        DownloadProgressEvent {
            model_id: entry.id,
            state: "completed".to_string(),
            bytes_downloaded: total_bytes,
            total_bytes,
            percent: 100.0,
            current_file: String::new(),
            file_index: file_count,
            file_count,
            error: None,
        },
    );

    Ok(())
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
        if cfg.selected_offline_model.as_deref() == Some(model_id) {
            cfg.selected_offline_model = None;
            let _ = crate::settings::save_settings(app, &cfg);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(entries.len(), 3);

        for entry in entries {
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
}
