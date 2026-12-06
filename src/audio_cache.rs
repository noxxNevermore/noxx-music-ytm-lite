use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{bail, Context, Result};
use tokio::fs;

const MAX_AUDIO_CACHE_BYTES: u64 = 512 * 1024 * 1024;

/// Returns the disk directory used to cache downloaded audio streams for offline playback.
pub fn audio_cache_dir() -> PathBuf {
    dirs::cache_dir()
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ytm-lite")
        .join("audio")
}

fn sanitize_id(track_id: &str) -> Result<String> {
    let trimmed = track_id.trim();
    if trimmed.is_empty() {
        bail!("audio cache track_id cannot be empty");
    }
    Ok(trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect())
}

pub fn cached_audio_path(track_id: &str) -> Result<PathBuf> {
    cached_audio_path_in(&audio_cache_dir(), track_id)
}

fn cached_audio_path_in(dir: &Path, track_id: &str) -> Result<PathBuf> {
    let safe_id = sanitize_id(track_id)?;
    Ok(dir.join(format!("{safe_id}.aud")))
}

pub fn temp_part_path(track_id: &str, req_id: u64) -> Result<PathBuf> {
    let safe_id = sanitize_id(track_id)?;
    Ok(audio_cache_dir().join(format!("{safe_id}.{}.{req_id}.part", std::process::id())))
}

/// Returns the cached audio file path if it exists on disk and is non-empty.
pub async fn get_cached_audio_path(track_id: &str) -> Option<PathBuf> {
    let path = cached_audio_path(track_id).ok()?;
    let meta = fs::metadata(&path).await.ok()?;
    (meta.is_file() && meta.len() > 0).then_some(path)
}

/// Atomically moves a completed `.part` file into the persistent audio cache and prunes old entries.
pub async fn finalize_part_to_cache(part_path: &Path, track_id: &str) -> Result<PathBuf> {
    finalize_part_to_cache_in(&audio_cache_dir(), part_path, track_id, MAX_AUDIO_CACHE_BYTES).await
}

async fn finalize_part_to_cache_in(
    dir: &Path,
    part_path: &Path,
    track_id: &str,
    max_bytes: u64,
) -> Result<PathBuf> {
    let dest = cached_audio_path_in(dir, track_id)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).await?;
    }

    if fs::rename(part_path, &dest).await.is_err() {
        let _ = fs::remove_file(&dest).await;
        fs::rename(part_path, &dest)
            .await
            .with_context(|| format!("failed to finalize cached audio '{}'", dest.display()))?;
    }

    let dir_owned = dir.to_path_buf();
    let keep = dest.clone();
    tokio::spawn(async move {
        let _ = prune_cache_in(&dir_owned, Some(&keep), max_bytes).await;
    });

    Ok(dest)
}

async fn prune_cache_in(dir: &Path, keep_path: Option<&Path>, max_bytes: u64) -> Result<()> {
    let mut entries = fs::read_dir(dir).await?;
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("aud") {
            continue;
        }
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        total_bytes = total_bytes.saturating_add(len);
        files.push((path, len, modified));
    }

    if total_bytes <= max_bytes {
        return Ok(());
    }

    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, len, _) in files {
        if total_bytes <= max_bytes {
            break;
        }
        if keep_path.is_some_and(|keep| keep == path) {
            continue;
        }
        if fs::remove_file(&path).await.is_ok() {
            total_bytes = total_bytes.saturating_sub(len);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn write_with_age(path: &Path, len: usize, age_secs: u64) {
        std::fs::write(path, vec![1_u8; len]).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        let mtime = SystemTime::now() - Duration::from_secs(age_secs);
        file.set_modified(mtime).unwrap();
    }

    #[tokio::test]
    async fn finalizes_part_file_and_prunes_oldest_above_limit() {
        let dir = std::env::temp_dir().join(format!("ytm_lite_audio_cache_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir).await;
        fs::create_dir_all(&dir).await.unwrap();

        let old_path = cached_audio_path_in(&dir, "old_track").unwrap();
        write_with_age(&old_path, 60, 100);

        let mid_path = cached_audio_path_in(&dir, "mid_track").unwrap();
        write_with_age(&mid_path, 60, 50);

        let part_path = dir.join("new_track.part");
        fs::write(&part_path, vec![3_u8; 60]).await.unwrap();
        let final_path = finalize_part_to_cache_in(&dir, &part_path, "new_track", 130)
            .await
            .unwrap();
        assert!(final_path.is_file());

        prune_cache_in(&dir, Some(&final_path), 130).await.unwrap();
        assert!(!old_path.exists());
        assert!(mid_path.exists());
        assert!(final_path.exists());

        let _ = fs::remove_dir_all(&dir).await;
    }
}
