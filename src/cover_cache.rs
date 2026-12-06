use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use anyhow::{bail, Context, Result};
use bytes::Bytes;
use reqwest::Client;
use tokio::{fs, sync::Semaphore};

const MAX_CONCURRENT_DOWNLOADS: usize = 4;
const THUMB_MAGIC: &[u8; 4] = b"T64\x01";

static DOWNLOAD_SEMAPHORE: Semaphore = Semaphore::const_new(MAX_CONCURRENT_DOWNLOADS);
static HTTP_CLIENT: OnceLock<Client> = OnceLock::new();

fn http_client() -> &'static Client {
    HTTP_CLIENT.get_or_init(|| {
        Client::builder()
            .user_agent("ytm-lite/0.1.0")
            .timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(2)
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

/// Returns the disk directory used to cache cover art: `dirs::cache_dir()/ytm-lite/covers`.
pub fn cache_dir() -> PathBuf {
    dirs::cache_dir()
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ytm-lite")
        .join("covers")
}

/// Ensures the cover cache directory exists on disk at application startup.
pub fn init_cache_dir() -> Result<PathBuf> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create cover cache directory '{}'", dir.display()))?;
    Ok(dir)
}

fn sanitize_track_id(track_id: &str) -> Result<String> {
    let trimmed = track_id.trim();
    if trimmed.is_empty() {
        bail!("cover track_id cannot be empty");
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

fn cover_file_path(dir: &Path, track_id: &str) -> Result<PathBuf> {
    let safe_id = sanitize_track_id(track_id)?;
    Ok(dir.join(format!("{safe_id}.img")))
}

fn thumbnail_file_path(dir: &Path, track_id: &str, size: u32) -> Result<PathBuf> {
    let safe_id = sanitize_track_id(track_id)?;
    Ok(dir.join(format!("{safe_id}.t{size}")))
}

/// Loads a pre-resized RGBA thumbnail (`size x size x 4` bytes) from disk if present and valid.
pub async fn load_cached_thumbnail(track_id: &str, size: u32) -> Option<Vec<u8>> {
    load_cached_thumbnail_in(&cache_dir(), track_id, size).await
}

async fn load_cached_thumbnail_in(dir: &Path, track_id: &str, size: u32) -> Option<Vec<u8>> {
    let path = thumbnail_file_path(dir, track_id, size).ok()?;
    let expected_len = (size as usize).checked_mul(size as usize)?.checked_mul(4)?;
    let mut bytes = fs::read(&path).await.ok()?;
    if bytes.len() != expected_len + THUMB_MAGIC.len() || &bytes[expected_len..] != THUMB_MAGIC {
        return None;
    }
    bytes.truncate(expected_len);
    Some(bytes)
}

/// Persists a pre-resized RGBA thumbnail (`size x size x 4` bytes) to disk for instant reload.
pub async fn save_cached_thumbnail(track_id: &str, size: u32, rgba: &[u8]) -> Result<()> {
    save_cached_thumbnail_in(&cache_dir(), track_id, size, rgba).await
}

async fn save_cached_thumbnail_in(
    dir: &Path,
    track_id: &str,
    size: u32,
    rgba: &[u8],
) -> Result<()> {
    let expected_len = (size as usize)
        .checked_mul(size as usize)
        .and_then(|n| n.checked_mul(4))
        .context("thumbnail size overflow")?;
    if rgba.len() != expected_len {
        bail!("thumbnail RGBA buffer length mismatch");
    }

    let path = thumbnail_file_path(dir, track_id, size)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).await?;
    }

    let mut payload = Vec::with_capacity(expected_len + THUMB_MAGIC.len());
    payload.extend_from_slice(rgba);
    payload.extend_from_slice(THUMB_MAGIC);

    let tmp_path = path.with_extension(format!("t{size}.tmp"));
    fs::write(&tmp_path, &payload).await?;
    if fs::rename(&tmp_path, &path).await.is_err() {
        fs::write(&path, &payload).await?;
        let _ = fs::remove_file(&tmp_path).await;
    }

    Ok(())
}

/// Returns cover bytes for `track_id` from `{cache_dir}/{track_id}.img` if present,
/// or downloads them from `url` (at most 4 concurrent downloads) and persists them to disk.
pub async fn get_or_download_cover_bytes(track_id: &str, url: &str) -> Result<Bytes> {
    get_or_download_cover_bytes_in(&cache_dir(), track_id, url).await
}

async fn get_or_download_cover_bytes_in(dir: &Path, track_id: &str, url: &str) -> Result<Bytes> {
    let path = cover_file_path(dir, track_id)?;

    if let Ok(bytes) = fs::read(&path).await {
        if !bytes.is_empty() {
            return Ok(Bytes::from(bytes));
        }
    }

    let url = url.trim();
    if url.is_empty() {
        bail!("cover url is empty for '{track_id}'");
    }

    let _permit = DOWNLOAD_SEMAPHORE
        .acquire()
        .await
        .context("cover download semaphore closed")?;

    // Re-check disk after acquiring the semaphore in case a concurrent request wrote it.
    if let Ok(bytes) = fs::read(&path).await {
        if !bytes.is_empty() {
            return Ok(Bytes::from(bytes));
        }
    }

    let resp = http_client()
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed to download cover for '{track_id}'"))?
        .error_for_status()
        .with_context(|| format!("cover server returned error for '{track_id}'"))?;

    let bytes = resp
        .bytes()
        .await
        .with_context(|| format!("failed to read cover body for '{track_id}'"))?;

    if bytes.is_empty() {
        bail!("downloaded empty cover image for '{track_id}'");
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).await?;
    }

    let tmp_path = path.with_extension("img.tmp");
    fs::write(&tmp_path, &bytes).await?;
    if fs::rename(&tmp_path, &path).await.is_err() {
        fs::write(&path, &bytes).await?;
        let _ = fs::remove_file(&tmp_path).await;
    }

    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_existing_cover_from_disk_without_network() {
        let dir = std::env::temp_dir().join(format!("ytm_lite_cover_test_{}", std::process::id()));
        fs::create_dir_all(&dir).await.unwrap();

        let expected = vec![1_u8, 2, 3, 4, 5, 6];
        let file = cover_file_path(&dir, "test_track_1").unwrap();
        fs::write(&file, &expected).await.unwrap();

        // Empty/invalid URL verifies that disk cache is returned without hitting the network.
        let loaded = get_or_download_cover_bytes_in(&dir, "test_track_1", "http://127.0.0.1:0/bad")
            .await
            .unwrap();
        assert_eq!(loaded.as_ref(), expected.as_slice());

        let _ = fs::remove_dir_all(&dir).await;
    }

    #[test]
    fn sanitizes_cover_filename() {
        let dir = Path::new("covers");
        let path = cover_file_path(dir, "abc/def:123").unwrap();
        assert_eq!(path, Path::new("covers").join("abc_def_123.img"));
    }

    #[tokio::test]
    async fn saves_and_loads_cached_thumbnail_and_rejects_corrupt_file() {
        let dir = std::env::temp_dir().join(format!("ytm_lite_thumb_test_{}", std::process::id()));
        fs::create_dir_all(&dir).await.unwrap();

        let rgba = vec![42_u8; 64 * 64 * 4];
        save_cached_thumbnail_in(&dir, "track_thumb", 64, &rgba)
            .await
            .unwrap();

        let loaded = load_cached_thumbnail_in(&dir, "track_thumb", 64)
            .await
            .expect("thumbnail should load from disk");
        assert_eq!(loaded, rgba);

        let path = thumbnail_file_path(&dir, "track_thumb", 64).unwrap();
        fs::write(&path, b"corrupt").await.unwrap();
        assert!(load_cached_thumbnail_in(&dir, "track_thumb", 64)
            .await
            .is_none());

        let _ = fs::remove_dir_all(&dir).await;
    }
}
