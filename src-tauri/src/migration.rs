use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

// Legacy application identifier used strictly for one-time startup folder migration.
const LEGACY_APP_ID: &str = concat!("com.", "lipi", "switch", ".app");

pub fn run_startup_migration(app: &AppHandle) {
    if let Ok(new_dir) = app.path().app_data_dir() {
        let old_dir = new_dir
            .parent()
            .map(|p| p.join(LEGACY_APP_ID))
            .or_else(|| std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(LEGACY_APP_ID)));
        if let Some(old) = old_dir {
            let _ = migrate_app_data_dir(&old, &new_dir);
        }
    }
}

pub(crate) fn migrate_app_data_dir(old_dir: &Path, new_dir: &Path) -> std::io::Result<()> {
    if old_dir == new_dir || !old_dir.is_dir() {
        return Ok(());
    }

    let old_settings = old_dir.join("settings.json");
    let new_settings = new_dir.join("settings.json");
    if old_settings.is_file() && !new_settings.exists() {
        fs::create_dir_all(new_dir)?;
        copy_file_atomic(&old_settings, &new_settings)?;
    }

    let old_models = old_dir.join("models");
    let new_models = new_dir.join("models");
    if old_models.is_dir() {
        copy_dir_missing_files(&old_models, &new_models)?;
    }

    Ok(())
}

fn copy_dir_missing_files(src_dir: &Path, dst_dir: &Path) -> std::io::Result<()> {
    if !src_dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dst_dir)?;

    for entry in fs::read_dir(src_dir)? {
        let entry = entry?;
        let file_name = entry.file_name();
        if file_name.to_string_lossy().ends_with(".part") {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst_dir.join(&file_name);
        let ftype = entry.file_type()?;

        if ftype.is_dir() {
            copy_dir_missing_files(&src_path, &dst_path)?;
        } else if ftype.is_file() {
            let src_len = entry.metadata()?.len();
            let already_same = dst_path
                .metadata()
                .map(|m| m.is_file() && m.len() == src_len)
                .unwrap_or(false);
            if !already_same {
                copy_file_atomic(&src_path, &dst_path)?;
            }
        }
    }

    Ok(())
}

fn copy_file_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut part_name = dst
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    part_name.push(".part");
    let part_path = dst.with_file_name(part_name);

    fs::copy(src, &part_path)?;
    if dst.exists() {
        let _ = fs::remove_file(dst);
    }
    fs::rename(&part_path, dst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_root(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("akshar_mig_{tag}_{nanos}"));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn migrate_dirs_copies_settings_and_models_and_leaves_old_intact() {
        let root = unique_temp_root("dirs");
        let old_dir = root.join(LEGACY_APP_ID);
        let new_dir = root.join("com.akshar.desktop");

        fs::create_dir_all(old_dir.join("models/indic-transliterate-onnx/onnx_model")).unwrap();
        fs::write(old_dir.join("settings.json"), r#"{"theme":"dark"}"#).unwrap();
        fs::write(
            old_dir.join("models/indic-transliterate-onnx/onnx_model/config.json"),
            r#"{"vocab":1}"#,
        )
        .unwrap();
        fs::write(
            old_dir.join("models/indic-transliterate-onnx/incomplete.onnx.part"),
            "temp",
        )
        .unwrap();

        migrate_app_data_dir(&old_dir, &new_dir).unwrap();

        assert_eq!(
            fs::read_to_string(new_dir.join("settings.json")).unwrap(),
            r#"{"theme":"dark"}"#
        );
        assert_eq!(
            fs::read_to_string(
                new_dir.join("models/indic-transliterate-onnx/onnx_model/config.json")
            )
            .unwrap(),
            r#"{"vocab":1}"#
        );
        assert!(!new_dir
            .join("models/indic-transliterate-onnx/incomplete.onnx.part")
            .exists());
        // Old directory must remain intact
        assert!(old_dir.join("settings.json").is_file());
        assert!(old_dir
            .join("models/indic-transliterate-onnx/onnx_model/config.json")
            .is_file());

        // Second run preserves modified new settings.json
        fs::write(new_dir.join("settings.json"), r#"{"theme":"light"}"#).unwrap();
        migrate_app_data_dir(&old_dir, &new_dir).unwrap();
        assert_eq!(
            fs::read_to_string(new_dir.join("settings.json")).unwrap(),
            r#"{"theme":"light"}"#
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_dirs_is_silent_noop_when_old_dir_missing() {
        let root = unique_temp_root("noop");
        let old_dir = root.join(LEGACY_APP_ID);
        let new_dir = root.join("com.akshar.desktop");

        migrate_app_data_dir(&old_dir, &new_dir).unwrap();
        assert!(!new_dir.exists());

        let _ = fs::remove_dir_all(&root);
    }
}
