use std::path::{Path, PathBuf};

use tokio::fs;

use crate::ytm::{self, Track};

pub const MAX_HISTORY_ITEMS: usize = 60;

fn history_file_path() -> PathBuf {
    ytm::storage_dir().join("history.json")
}

/// Loads saved listening history from disk, truncated to `MAX_HISTORY_ITEMS`.
pub fn load_history() -> Vec<Track> {
    load_history_from(&history_file_path())
}

fn load_history_from(path: &Path) -> Vec<Track> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let mut items: Vec<Track> = serde_json::from_slice(&bytes).unwrap_or_default();
    items.truncate(MAX_HISTORY_ITEMS);
    items
}

/// Inserts `track` at the front of `history`, deduplicating by `track.id` and capping at `MAX_HISTORY_ITEMS`.
pub fn record_track(history: &mut Vec<Track>, track: Track) {
    if track.id.is_empty() {
        return;
    }
    history.retain(|t| t.id != track.id);
    history.insert(0, track);
    history.truncate(MAX_HISTORY_ITEMS);
}

/// Persists `history` asynchronously in the background without blocking the UI thread.
pub fn save_history_async(history: &[Track]) {
    let snapshot = history.to_vec();
    let path = history_file_path();
    tokio::spawn(async move {
        let _ = save_history_to(&path, &snapshot).await;
    });
}

async fn save_history_to(path: &Path, history: &[Track]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).await?;
    }
    let Ok(payload) = serde_json::to_vec(history) else {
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

    fn track(id: &str) -> Track {
        Track {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: String::from("Artist"),
            album: None,
            duration_sec: 180,
            thumbnail_url: String::new(),
        }
    }

    #[test]
    fn record_track_deduplicates_moves_to_front_and_caps_length() {
        let mut history = Vec::new();
        for i in 0..(MAX_HISTORY_ITEMS + 10) {
            record_track(&mut history, track(&format!("t{i}")));
        }
        assert_eq!(history.len(), MAX_HISTORY_ITEMS);
        assert_eq!(history[0].id, format!("t{}", MAX_HISTORY_ITEMS + 9));

        record_track(&mut history, track("t50"));
        assert_eq!(history.len(), MAX_HISTORY_ITEMS);
        assert_eq!(history[0].id, "t50");
        assert_eq!(history.iter().filter(|t| t.id == "t50").count(), 1);
    }

    #[tokio::test]
    async fn saves_and_loads_history_json() {
        let dir = std::env::temp_dir().join(format!("ytm_lite_history_test_{}", std::process::id()));
        let path = dir.join("history.json");
        let items = vec![track("a"), track("b")];

        save_history_to(&path, &items).await.unwrap();
        let loaded = load_history_from(&path);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].id, "a");
        assert_eq!(loaded[1].id, "b");

        let _ = fs::remove_dir_all(&dir).await;
    }
}
