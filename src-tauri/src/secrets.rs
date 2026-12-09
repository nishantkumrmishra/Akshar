use keyring::{Entry, Error as KeyringError};

pub(crate) const SERVICE_NAME: &str = "com.akshar.desktop";

fn entry_for(provider_id: &str) -> Result<Entry, String> {
    let account = format!("provider:{provider_id}");
    Entry::new(SERVICE_NAME, &account).map_err(|e| format!("Credential store init failed: {e}"))
}

pub fn save_api_key(provider_id: &str, api_key: &str) -> Result<(), String> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return Err("API key cannot be empty.".to_string());
    }
    let entry = entry_for(provider_id)?;
    entry
        .set_password(trimmed)
        .map_err(|e| format!("Failed to save key to Windows Credential Manager: {e}"))
}

pub(crate) fn get_api_key(provider_id: &str) -> Result<Option<String>, String> {
    let entry = entry_for(provider_id)?;
    match entry.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(KeyringError::NoEntry) => Ok(None),
        Err(e) => Err(format!("Failed to read Windows Credential Manager: {e}")),
    }
}

pub fn has_api_key(provider_id: &str) -> Result<bool, String> {
    Ok(get_api_key(provider_id)?.is_some())
}

pub fn delete_api_key(provider_id: &str) -> Result<(), String> {
    let entry = entry_for(provider_id)?;
    match entry.delete_credential() {
        Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
        Err(e) => Err(format!(
            "Failed to delete key from Windows Credential Manager: {e}"
        )),
    }
}
