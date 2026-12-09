use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use anyhow::{anyhow, Context, Result};
use rustypipe::{
    client::{ClientType, OauthDeviceCode, RustyPipe},
    error::{AuthError, Error as RustyPipeError, ExtractionError, UnavailabilityReason},
    model::{AudioCodec, AudioFormat, AudioStream, TrackItem},
    param::StreamFilter,
};
use serde::{Deserialize, Serialize};

static CLIENT: OnceLock<RustyPipe> = OnceLock::new();

/// Metadata for a YouTube Music track.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    pub duration_sec: u64,
    pub thumbnail_url: String,
}

impl From<TrackItem> for Track {
    fn from(item: TrackItem) -> Self {
        let artist = if item.artists.is_empty() {
            String::from("Unknown Artist")
        } else {
            item.artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };

        let album = item
            .album
            .map(|a| a.name)
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());

        let thumbnail_url = item
            .cover
            .into_iter()
            .max_by_key(|t| t.width.saturating_mul(t.height))
            .map(|t| upgrade_thumbnail_url(&t.url))
            .unwrap_or_default();

        Self {
            id: item.id,
            title: item.name,
            artist,
            album,
            duration_sec: u64::from(item.duration.unwrap_or(0)),
            thumbnail_url,
        }
    }
}

/// Returns the persistent storage directory for RustyPipe cache and OAuth tokens.
pub fn storage_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));

    base.join("ytm-lite")
}

fn botguard_binary_name() -> &'static str {
    if cfg!(windows) {
        "rustypipe-botguard.exe"
    } else {
        "rustypipe-botguard"
    }
}

/// Resolves the `rustypipe-botguard` helper binary, preferring a portable copy next to
/// the running executable and falling back to `storage_dir`.
fn resolve_botguard_bin(storage_dir: &Path, exe_path: Option<&Path>) -> Option<PathBuf> {
    let bg_name = botguard_binary_name();
    if let Some(exe_dir) = exe_path.and_then(Path::parent) {
        let local_bg = exe_dir.join(bg_name);
        if local_bg.is_file() {
            return Some(local_bg);
        }
    }
    let stored_bg = storage_dir.join(bg_name);
    stored_bg.is_file().then_some(stored_bg)
}

/// Returns a shared `RustyPipe` client configured with persistent cache/OAuth storage.
pub fn client() -> Result<&'static RustyPipe> {
    if let Some(rp) = CLIENT.get() {
        return Ok(rp);
    }

    let dir = storage_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create storage directory {}", dir.display()))?;

    let mut builder = RustyPipe::builder().storage_dir(&dir);

    let exe_path = std::env::current_exe().ok();
    if let Some(bg_path) = resolve_botguard_bin(&dir, exe_path.as_deref()) {
        builder = builder.botguard_bin(bg_path.into_os_string());
    }

    let rp = builder
        .build()
        .context("failed to initialize RustyPipe client")?;

    let _ = CLIENT.set(rp);
    Ok(CLIENT.get().expect("RustyPipe client initialized"))
}

/// Checks whether a valid OAuth session is stored and refreshes it if needed.
pub async fn is_logged_in() -> Result<bool> {
    let rp = client()?;
    match rp.user_auth_check_login().await {
        Ok(()) => Ok(true),
        Err(RustyPipeError::Auth(AuthError::NoLogin | AuthError::Refresh(_))) => Ok(false),
        Err(err) => Err(err).context("failed to check YouTube account login status"),
    }
}

/// Requests a Google/YouTube OAuth device code (`verification_url` + `user_code`).
pub async fn start_device_login() -> Result<OauthDeviceCode> {
    let rp = client()?;
    rp.user_auth_get_code()
        .await
        .context("failed to request YouTube OAuth device code")
}

/// Polls until the user finishes authorizing the device code and stores the OAuth token.
pub async fn finish_device_login(code: &OauthDeviceCode) -> Result<()> {
    let rp = client()?;
    rp.user_auth_wait_for_login(code)
        .await
        .context("failed to complete YouTube OAuth login")
}

/// Logs out and removes both cached OAuth token and browser cookies.
pub async fn logout() -> Result<()> {
    let rp = client()?;
    match rp.user_auth_logout().await {
        Ok(()) | Err(RustyPipeError::Auth(AuthError::NoLogin)) => {}
        Err(err) => return Err(err).context("failed to log out from YouTube OAuth session"),
    }
    match rp.user_auth_remove_cookie().await {
        Ok(()) | Err(RustyPipeError::Auth(AuthError::NoLogin)) => Ok(()),
        Err(err) => Err(err).context("failed to remove YouTube auth cookie"),
    }
}

/// Imports YouTube cookies from a Netscape `cookies.txt` file (or raw `Cookie` header file)
/// for browser-based clients (`Desktop`, `DesktopMusic`, `Mobile`).
pub async fn set_cookies_from_file(path: &Path) -> Result<()> {
    let rp = client()?;
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read cookies file {}", path.display()))?;
    let trimmed = content.trim();

    if trimmed.contains('\t') || trimmed.starts_with("# Netscape") || trimmed.starts_with("# HTTP") {
        rp.user_auth_set_cookie_txt(trimmed)
            .await
            .context("failed to import Netscape cookies.txt")?;
    } else {
        rp.user_auth_set_cookie(trimmed)
            .await
            .context("failed to import YouTube Cookie header")?;
    }

    Ok(())
}

/// Searches YouTube Music for both official tracks and videos/remixes/covers,
/// deduplicated by `video_id` with official tracks ordered first.
pub async fn search_tracks(query: &str) -> Result<Vec<Track>> {
    let rp = client()?;
    let query_tracks = rp.query();
    let query_videos = rp.query();
    let (tracks_res, videos_res) = tokio::join!(
        query_tracks.music_search_tracks(query),
        query_videos.music_search_videos(query),
    );

    let (tracks, videos) = match (tracks_res, videos_res) {
        (Ok(tracks), Ok(videos)) => (
            tracks.items.items.into_iter().map(Track::from).collect(),
            videos.items.items.into_iter().map(Track::from).collect(),
        ),
        (Ok(tracks), Err(_)) => (
            tracks.items.items.into_iter().map(Track::from).collect(),
            Vec::new(),
        ),
        (Err(_), Ok(videos)) => (
            Vec::new(),
            videos.items.items.into_iter().map(Track::from).collect(),
        ),
        (Err(tracks_err), Err(_videos_err)) => {
            return Err(tracks_err)
                .with_context(|| format!("failed to search YouTube Music for '{query}'"));
        }
    };

    Ok(merge_unique_tracks(tracks, videos))
}

fn merge_unique_tracks(official_tracks: Vec<Track>, videos: Vec<Track>) -> Vec<Track> {
    let mut seen = HashSet::with_capacity(official_tracks.len() + videos.len());
    let mut merged = Vec::with_capacity(official_tracks.len() + videos.len());

    for track in official_tracks.into_iter().chain(videos) {
        if !track.id.is_empty() && seen.insert(track.id.clone()) {
            merged.push(track);
        }
    }

    merged
}

/// Resolves the best-quality audio stream URL (M4A/AAC or Opus) for `video_id`.
///
/// Prioritizes M4A/AAC (`AudioCodec::Mp4a`) because `rodio` + `symphonia` 0.5
/// decode ISO-MP4/AAC natively, and falls back to Opus if no M4A/AAC stream is present.
pub async fn get_audio_stream_url(video_id: &str) -> Result<String> {
    let rp = client()?;
    let player = resolve_player(rp, video_id)
        .await
        .with_context(|| format!("failed to fetch player info for video '{video_id}'"))?;

    let stream = select_best_audio_stream(&player.audio_streams)
        .or_else(|| player.select_audio_stream(&StreamFilter::new()))
        .ok_or_else(|| anyhow!("no playable audio stream found for video '{video_id}'"))?;

    Ok(stream.url.clone())
}

async fn resolve_player(
    rp: &RustyPipe,
    video_id: &str,
) -> std::result::Result<rustypipe::model::VideoPlayer, RustyPipeError> {
    let mut last_err = None;
    for ct in [
        ClientType::DesktopMusic,
        ClientType::Mobile,
        ClientType::Desktop,
        ClientType::Tv,
    ] {
        match rp
            .query()
            .authenticated()
            .player_from_client(video_id, ct)
            .await
        {
            Ok(player) if select_best_audio_stream(&player.audio_streams).is_some() => {
                return Ok(player);
            }
            Ok(_) => {}
            Err(RustyPipeError::Auth(AuthError::NoLogin)) => {
                last_err.get_or_insert(RustyPipeError::Auth(AuthError::NoLogin));
            }
            Err(err) => last_err = Some(err),
        }
    }

    // Prefer DesktopMusic unauthenticated (with BotGuard PO token) and retry once on transient errors
    // before falling back to Desktop/Tv/Ios.
    for attempt in 0..2 {
        match rp
            .query()
            .player_from_client(video_id, ClientType::DesktopMusic)
            .await
        {
            Ok(player) if select_best_audio_stream(&player.audio_streams).is_some() => {
                return Ok(player);
            }
            Ok(_) => break,
            Err(err) => {
                let retryable = matches!(
                    err,
                    RustyPipeError::Http(_) | RustyPipeError::Extraction(ExtractionError::Botguard(_))
                );
                last_err = Some(err);
                if !retryable || attempt == 1 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        }
    }

    for ct in [ClientType::Desktop, ClientType::Tv, ClientType::Ios] {
        match rp.query().player_from_client(video_id, ct).await {
            Ok(player) if select_best_audio_stream(&player.audio_streams).is_some() => {
                return Ok(player);
            }
            Ok(_) => {}
            Err(err) => last_err = Some(err),
        }
    }

    Err(last_err.unwrap_or(RustyPipeError::Auth(AuthError::NoLogin)))
}

/// Returns `true` if an error from `get_audio_stream_url` indicates YouTube requires login.
#[allow(dead_code)]
pub fn error_requires_login(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<RustyPipeError>(),
            Some(RustyPipeError::Extraction(ExtractionError::Unavailable {
                reason: UnavailabilityReason::IpBan | UnavailabilityReason::AgeRestricted,
                ..
            })) | Some(RustyPipeError::Auth(AuthError::NoLogin))
        )
    })
}

fn select_best_audio_stream(streams: &[AudioStream]) -> Option<&AudioStream> {
    let best_m4a = streams
        .iter()
        .filter(|s| {
            s.drm_systems.is_empty()
                && (s.codec == AudioCodec::Mp4a || s.format == AudioFormat::M4a)
        })
        .max_by_key(|s| s.bitrate);

    if best_m4a.is_some() {
        return best_m4a;
    }

    streams
        .iter()
        .filter(|s| s.drm_systems.is_empty() && s.codec != AudioCodec::Opus)
        .max_by_key(|s| s.bitrate)
}

pub fn upgrade_thumbnail_url(url: &str) -> String {
    if let Some((base, params)) = url.rsplit_once('=') {
        if params.starts_with('w') && params.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
            return format!("{base}=w600-h600-l90-rj");
        }
    }
    url.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_googleusercontent_thumbnail_to_600px() {
        let low = "https://lh3.googleusercontent.com/abc123=w120-h120-l90-rj";
        assert_eq!(
            upgrade_thumbnail_url(low),
            "https://lh3.googleusercontent.com/abc123=w600-h600-l90-rj"
        );

        let ytimg = "https://i.ytimg.com/vi/khnokW3Mw24/hqdefault.jpg";
        assert_eq!(upgrade_thumbnail_url(ytimg), ytimg);
    }

    #[test]
    fn merges_tracks_and_videos_preserving_order_without_duplicates() {
        let track = |id: &str, title: &str| Track {
            id: id.to_owned(),
            title: title.to_owned(),
            artist: String::from("Artist"),
            album: None,
            duration_sec: 180,
            thumbnail_url: String::new(),
        };

        let merged = merge_unique_tracks(
            vec![track("a", "Official A"), track("b", "Official B")],
            vec![
                track("b", "Duplicate B"),
                track("c", "Remix C"),
                track("a", "Duplicate A"),
            ],
        );

        let ids: Vec<&str> = merged.iter().map(|t| t.id.as_str()).collect();
        let titles: Vec<&str> = merged.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c"]);
        assert_eq!(titles, vec!["Official A", "Official B", "Remix C"]);
    }

    #[test]
    fn resolve_botguard_bin_prefers_exe_dir_over_storage_dir() {
        let base = std::env::temp_dir().join(format!("ytm_lite_bg_test_{}", std::process::id()));
        let exe_dir = base.join("portable");
        let storage_dir = base.join("storage");
        let _ = std::fs::create_dir_all(&exe_dir);
        let _ = std::fs::create_dir_all(&storage_dir);

        let bg_name = botguard_binary_name();
        let exe_file = exe_dir.join("ytm-lite.exe");
        let storage_bg = storage_dir.join(bg_name);
        std::fs::write(&storage_bg, b"stored").unwrap();

        assert_eq!(
            resolve_botguard_bin(&storage_dir, Some(&exe_file)).as_deref(),
            Some(storage_bg.as_path())
        );

        let local_bg = exe_dir.join(bg_name);
        std::fs::write(&local_bg, b"local").unwrap();
        assert_eq!(
            resolve_botguard_bin(&storage_dir, Some(&exe_file)).as_deref(),
            Some(local_bg.as_path())
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
