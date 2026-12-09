use keyring::{Entry, Error as KeyringError};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

// Legacy application and keyring service identifier used strictly for one-time startup migration.
const LEGACY_APP_ID: &str = concat!("com.", "lipi", "switch", ".app");
const MIGRATED_PROVIDERS: &[&str] = &["sarvam"];

pub fn run_startup_migration(app: &AppHandle) {
    if let Ok(new_dir) = app.path().app_data_dir() {
        let old_dir = new_dir
            .parent()
            .map(|p| p.join(LEGACY_APP_ID))
            .or_else(|| {
                std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(LEGACY_APP_ID))
            });
        if let Some(old) = old_dir {
            let _ = migrate_app_data_dir(&old, &new_dir);
        }
    }

    let store = WindowsKeyringStore;
    for provider_id in MIGRATED_PROVIDERS {
        let account = format!("provider:{provider_id}");
        let _ = migrate_credential_entry(&store, LEGACY_APP_ID, crate::secrets::SERVICE_NAME, &account);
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

trait SecretStoreOps {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, String>;
    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, service: &str, account: &str) -> Result<(), String>;
}

struct WindowsKeyringStore;

impl SecretStoreOps for WindowsKeyringStore {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        let entry = Entry::new(service, account).map_err(|e| e.to_string())?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(KeyringError::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
        let entry = Entry::new(service, account).map_err(|e| e.to_string())?;
        entry.set_password(secret).map_err(|e| e.to_string())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        let entry = Entry::new(service, account).map_err(|e| e.to_string())?;
        match entry.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

fn migrate_credential_entry<S: SecretStoreOps>(
    store: &S,
    old_service: &str,
    new_service: &str,
    account: &str,
) -> Result<(), String> {
    let Some(old_secret) = store.read(old_service, account)? else {
        return Ok(());
    };
    if old_secret.trim().is_empty() {
        return Ok(());
    }

    if let Some(existing_new) = store.read(new_service, account)? {
        if existing_new == old_secret {
            let _ = store.delete(old_service, account);
        }
        return Ok(());
    }

    store.write(new_service, account, &old_secret)?;

    let confirmed = store.read(new_service, account)?;
    if confirmed.as_deref() == Some(old_secret.as_str()) {
        store.delete(old_service, account)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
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

    struct MockStore {
        data: RefCell<HashMap<(String, String), String>>,
        fail_confirm_read: bool,
    }

    impl MockStore {
        fn new() -> Self {
            Self {
                data: RefCell::new(HashMap::new()),
                fail_confirm_read: false,
            }
        }
    }

    impl SecretStoreOps for MockStore {
        fn read(&self, service: &str, account: &str) -> Result<Option<String>, String> {
            if self.fail_confirm_read && service == "com.akshar.desktop" {
                return Ok(None);
            }
            Ok(self
                .data
                .borrow()
                .get(&(service.to_string(), account.to_string()))
                .cloned())
        }

        fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
            self.data
                .borrow_mut()
                .insert((service.to_string(), account.to_string()), secret.to_string());
            Ok(())
        }

        fn delete(&self, service: &str, account: &str) -> Result<(), String> {
            self.data
                .borrow_mut()
                .remove(&(service.to_string(), account.to_string()));
            Ok(())
        }
    }

    #[test]
    fn credential_migration_copies_confirms_then_deletes_and_is_idempotent() {
        let store = MockStore::new();
        store
            .write(LEGACY_APP_ID, "provider:sarvam", "test-secret-value")
            .unwrap();

        migrate_credential_entry(&store, LEGACY_APP_ID, "com.akshar.desktop", "provider:sarvam")
            .unwrap();

        assert_eq!(
            store.read("com.akshar.desktop", "provider:sarvam").unwrap().as_deref(),
            Some("test-secret-value")
        );
        assert_eq!(
            store.read(LEGACY_APP_ID, "provider:sarvam").unwrap(),
            None
        );

        // Re-running when nothing left to migrate is silent and preserves new key
        migrate_credential_entry(&store, LEGACY_APP_ID, "com.akshar.desktop", "provider:sarvam")
            .unwrap();
        assert_eq!(
            store.read("com.akshar.desktop", "provider:sarvam").unwrap().as_deref(),
            Some("test-secret-value")
        );
    }

    #[test]
    fn credential_migration_keeps_old_entry_if_new_confirmation_fails() {
        let mut store = MockStore::new();
        store.fail_confirm_read = true;
        store
            .write(LEGACY_APP_ID, "provider:sarvam", "test-secret-value")
            .unwrap();

        migrate_credential_entry(&store, LEGACY_APP_ID, "com.akshar.desktop", "provider:sarvam")
            .unwrap();

        assert_eq!(
            store.read(LEGACY_APP_ID, "provider:sarvam").unwrap().as_deref(),
            Some("test-secret-value")
        );
    }
}
