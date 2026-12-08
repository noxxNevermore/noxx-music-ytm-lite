use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::fs;

use crate::ytm;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub discord_rpc_enabled: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            discord_rpc_enabled: true,
        }
    }
}

fn config_file_path() -> PathBuf {
    ytm::storage_dir().join("config.json")
}

/// Loads persisted application settings from disk, falling back to defaults.
pub fn load_config() -> AppConfig {
    load_config_from(&config_file_path())
}

fn load_config_from(path: &Path) -> AppConfig {
    let Ok(bytes) = std::fs::read(path) else {
        return AppConfig::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Persists application settings asynchronously without blocking the UI thread.
pub fn save_config_async(config: &AppConfig) {
    #[cfg(not(test))]
    {
        let snapshot = config.clone();
        let path = config_file_path();
        tokio::spawn(async move {
            let _ = save_config_to(&path, &snapshot).await;
        });
    }
    #[cfg(test)]
    {
        let _ = config;
    }
}

async fn save_config_to(path: &Path, config: &AppConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).await?;
    }
    let Ok(payload) = serde_json::to_vec_pretty(config) else {
        return Ok(());
    };
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &payload).await?;
    if fs::rename(&tmp, path).await.is_err() {
        fs::write(path, &payload).await?;
        let _ = fs::remove_file(&tmp).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_enables_discord_rpc() {
        let cfg = AppConfig::default();
        assert!(cfg.discord_rpc_enabled);
    }

    #[tokio::test]
    async fn saves_and_loads_config_json() {
        let dir = std::env::temp_dir().join(format!(
            "ytm_lite_config_test_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = dir.join("config.json");
        let _ = fs::remove_dir_all(&dir).await;

        assert!(load_config_from(&path).discord_rpc_enabled);

        let cfg = AppConfig {
            discord_rpc_enabled: false,
        };
        save_config_to(&path, &cfg).await.unwrap();

        let loaded = load_config_from(&path);
        assert_eq!(loaded, cfg);

        let _ = fs::remove_dir_all(&dir).await;
    }
}
