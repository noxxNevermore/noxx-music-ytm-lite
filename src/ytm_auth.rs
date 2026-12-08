use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{anyhow, bail, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};

use crate::ytm::{upgrade_thumbnail_url, Track};

const YTM_ORIGIN: &str = "https://music.youtube.com";
const YTM_API_BASE: &str = "https://music.youtube.com/youtubei/v1/";
const CLIENT_NAME: &str = "WEB_REMIX";
const CLIENT_VERSION: &str = "1.20260101.01.00";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct AuthFile {
    cookie: String,
}

#[derive(Debug, Clone)]
pub struct YtmPlaylist {
    pub id: String,
    pub title: String,
    pub thumbnail_url: String,
    pub track_count: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct PlaylistTrack {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_sec: u64,
    pub thumbnail_url: String,
    pub set_video_id: String,
}

impl From<&PlaylistTrack> for Track {
    fn from(pt: &PlaylistTrack) -> Self {
        Self {
            id: pt.video_id.clone(),
            title: pt.title.clone(),
            artist: pt.artist.clone(),
            album: pt.album.clone(),
            duration_sec: pt.duration_sec,
            thumbnail_url: pt.thumbnail_url.clone(),
        }
    }
}

/// Authenticated YouTube Music InnerTube (`WEB_REMIX`) client.
#[derive(Debug, Clone)]
pub struct YtmAuthClient {
    cookie: String,
    http: Client,
}

impl YtmAuthClient {
    pub fn auth_file_path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ytm-lite")
            .join("auth.json")
    }

    /// Loads `cookie` from `data_local_dir()/ytm-lite/auth.json` if present.
    pub fn load_or_new() -> Self {
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(2)
            .build()
            .unwrap_or_else(|_| Client::new());

        let path = Self::auth_file_path();
        let cookie = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<AuthFile>(&raw).ok())
            .map(|auth| auth.cookie)
            .unwrap_or_default();

        Self { cookie, http }
    }

    pub fn is_authenticated(&self) -> bool {
        !self.cookie.trim().is_empty() && extract_sapisid(&self.cookie).is_some()
    }

    pub fn cookie(&self) -> &str {
        &self.cookie
    }

    /// Normalizes raw `Cookie` header or Netscape `cookies.txt` content, validates `SAPISID`,
    /// and saves it to `data_local_dir()/ytm-lite/auth.json`.
    pub fn set_cookie_and_save(&mut self, raw_input: &str) -> Result<()> {
        let normalized = normalize_cookie_input(raw_input);
        if extract_sapisid(&normalized).is_none() {
            bail!(
                "В строке Cookie не найден ключ SAPISID или __Secure-3PAPISID. Скопируйте заголовок Cookie авторизованной сессии с music.youtube.com."
            );
        }

        self.cookie = normalized;
        self.save()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::auth_file_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let payload = serde_json::to_string_pretty(&AuthFile {
            cookie: self.cookie.clone(),
        })?;
        std::fs::write(&path, payload)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(())
    }

    pub fn generate_sapisidhash(&self) -> Result<String> {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("system clock before UNIX_EPOCH")?
            .as_secs();
        sapisidhash_at(&self.cookie, timestamp)
    }

    async fn innertube_post(&self, endpoint: &str, mut body: Value) -> Result<Value> {
        if !self.is_authenticated() {
            bail!("YouTube Music cookie is missing or lacks SAPISID");
        }

        let auth_header = self.generate_sapisidhash()?;
        let url = format!("{YTM_API_BASE}{endpoint}?prettyPrint=false");

        let obj = body
            .as_object_mut()
            .ok_or_else(|| anyhow!("InnerTube request body must be a JSON object"))?;
        obj.insert(
            "context".to_owned(),
            json!({
                "client": {
                    "clientName": CLIENT_NAME,
                    "clientVersion": CLIENT_VERSION,
                    "hl": "ru",
                }
            }),
        );

        let resp = self
            .http
            .post(&url)
            .header("Cookie", &self.cookie)
            .header("Authorization", auth_header)
            .header("Accept-Language", "ru-RU,ru;q=0.9")
            .header("X-Origin", YTM_ORIGIN)
            .header("Origin", YTM_ORIGIN)
            .header("Referer", format!("{YTM_ORIGIN}/"))
            .header("User-Agent", USER_AGENT)
            .json(&body)
            .send()
            .await
            .with_context(|| format!("InnerTube POST to {endpoint} failed"))?;

        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .context("failed to read InnerTube response")?;

        if !status.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            let preview: String = text.chars().take(300).collect();
            bail!("InnerTube {endpoint} returned HTTP {status}: {preview}");
        }

        serde_json::from_slice(&bytes)
            .with_context(|| format!("failed to parse InnerTube {endpoint} JSON"))
    }

    /// Fetches the user's playlists from `FEmusic_liked_playlists`.
    pub async fn fetch_user_playlists(&self) -> Result<Vec<YtmPlaylist>> {
        let root = self
            .innertube_post("browse", json!({ "browseId": "FEmusic_liked_playlists" }))
            .await?;

        Ok(parse_playlists_from_browse(&root))
    }

    /// Finds the «Рекомендации для вас» / «Discover Mix» card on `FEmusic_home`
    /// (preferring the «Находки дня» carousel shelf) and loads its tracks.
    pub async fn fetch_discover_mix(&self) -> Result<Option<(YtmPlaylist, Vec<PlaylistTrack>)>> {
        let root = self
            .innertube_post("browse", json!({ "browseId": "FEmusic_home" }))
            .await?;

        let Some(mut playlist) = parse_discover_mix_from_browse(&root) else {
            return Ok(None);
        };
        drop(root);

        let tracks = self.fetch_playlist_tracks(&playlist.id).await?;
        playlist.track_count = Some(tracks.len() as u32);
        Ok(Some((playlist, tracks)))
    }

    /// Fetches all tracks in `playlist_id` (using `VL{playlist_id}` if needed).
    pub async fn fetch_playlist_tracks(&self, playlist_id: &str) -> Result<Vec<PlaylistTrack>> {
        let browse_id = if playlist_id.starts_with("VL") {
            playlist_id.to_owned()
        } else {
            format!("VL{playlist_id}")
        };

        let root = self
            .innertube_post("browse", json!({ "browseId": browse_id }))
            .await?;
        let mut tracks = parse_playlist_tracks_from_browse(&root);
        let mut next_token = find_continuation_token(&root);
        drop(root);

        for _ in 0..20 {
            let Some(token) = next_token else {
                break;
            };
            let root = self
                .innertube_post("browse", json!({ "continuation": token }))
                .await?;
            let page_tracks = parse_playlist_tracks_from_browse(&root);
            next_token = find_continuation_token(&root);
            drop(root);
            if page_tracks.is_empty() {
                break;
            }
            tracks.extend(page_tracks);
        }

        Ok(tracks)
    }

    /// Creates a new private playlist and returns its `playlistId`.
    pub async fn create_playlist(&self, title: &str) -> Result<String> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            bail!("Название плейлиста не может быть пустым");
        }

        let resp = self
            .innertube_post(
                "playlist/create",
                json!({
                    "title": trimmed,
                    "privacyStatus": "PRIVATE"
                }),
            )
            .await?;

        resp.get("playlistId")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("InnerTube playlist/create response missing playlistId"))
    }

    /// Adds `video_id` to `playlist_id`.
    pub async fn add_track_to_playlist(&self, playlist_id: &str, video_id: &str) -> Result<()> {
        let raw_id = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
        let resp = self
            .innertube_post(
                "browse/edit_playlist",
                json!({
                    "playlistId": raw_id,
                    "actions": [{
                        "action": "ACTION_ADD_VIDEO",
                        "addedVideoId": video_id
                    }]
                }),
            )
            .await?;

        check_edit_playlist_status(&resp)
    }

    /// Removes a specific entry (`video_id` + `set_video_id`) from `playlist_id`.
    pub async fn remove_track_from_playlist(
        &self,
        playlist_id: &str,
        video_id: &str,
        set_video_id: &str,
    ) -> Result<()> {
        if set_video_id.is_empty() {
            bail!("set_video_id is required to remove a track from a playlist");
        }

        let raw_id = playlist_id.strip_prefix("VL").unwrap_or(playlist_id);
        let resp = self
            .innertube_post(
                "browse/edit_playlist",
                json!({
                    "playlistId": raw_id,
                    "actions": [{
                        "action": "ACTION_REMOVE_VIDEO",
                        "removedVideoId": video_id,
                        "setVideoId": set_video_id
                    }]
                }),
            )
            .await?;

        check_edit_playlist_status(&resp)
    }
}

fn check_edit_playlist_status(resp: &Value) -> Result<()> {
    if let Some(err) = resp.get("error") {
        bail!("edit_playlist failed: {err}");
    }
    if let Some(status) = resp.get("status").and_then(Value::as_str) {
        if status != "STATUS_SUCCEEDED" {
            bail!("edit_playlist returned status: {status}");
        }
    }
    Ok(())
}

pub fn extract_sapisid(cookie: &str) -> Option<&str> {
    let mut secure_3papisid = None;
    for part in cookie.split(';') {
        let part = part.trim();
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if name == "SAPISID" {
            return Some(value);
        }
        if name == "__Secure-3PAPISID" {
            secure_3papisid = Some(value);
        }
    }
    secure_3papisid
}

pub fn sapisidhash_at(cookie: &str, timestamp: u64) -> Result<String> {
    let sapisid = extract_sapisid(cookie)
        .ok_or_else(|| anyhow!("SAPISID / __Secure-3PAPISID not found in Cookie"))?;
    let input = format!("{timestamp} {sapisid} {YTM_ORIGIN}");
    let mut hasher = Sha1::new();
    hasher.update(input.as_bytes());
    let sha1_hex = hex::encode(hasher.finalize());
    Ok(format!("SAPISIDHASH {timestamp}_{sha1_hex}"))
}

fn normalize_cookie_input(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("Cookie:")
        .or_else(|| trimmed.strip_prefix("cookie:"))
        .map(str::trim)
        .unwrap_or(trimmed);

    // Support Netscape cookies.txt paste as a convenience alongside raw Cookie header.
    if stripped.contains('\t') {
        let mut pairs = Vec::new();
        for line in stripped.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() >= 7 && cols[0].contains("youtube.com") {
                pairs.push(format!("{}={}", cols[5].trim(), cols[6].trim()));
            }
        }
        if !pairs.is_empty() {
            return pairs.join("; ");
        }
    }

    stripped.to_owned()
}

fn parse_playlists_from_browse(root: &Value) -> Vec<YtmPlaylist> {
    let mut renderers = Vec::new();
    collect_renderers(root, "musicTwoRowItemRenderer", &mut renderers);

    let mut playlists = Vec::new();
    for item in renderers {
        let Some(browse_id) = item
            .pointer("/navigationEndpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)
        else {
            continue;
        };

        // Filter out non-playlist shortcuts like "FEmusic_..." unless it's a real playlist ID
        if browse_id.starts_with("FEmusic_") {
            continue;
        }

        let id = browse_id.strip_prefix("VL").unwrap_or(browse_id).to_owned();
        if id.is_empty() {
            continue;
        }

        let title = join_runs(item.pointer("/title/runs"));
        if title.is_empty() {
            continue;
        }

        let thumbnail_url = extract_best_thumbnail(
            item.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails"),
        );

        let track_count = extract_track_count_from_item(item);

        playlists.push(YtmPlaylist {
            id,
            title,
            thumbnail_url,
            track_count,
        });
    }

    playlists
}

fn parse_playlist_tracks_from_browse(root: &Value) -> Vec<PlaylistTrack> {
    let mut renderers = Vec::new();
    collect_renderers(root, "musicResponsiveListItemRenderer", &mut renderers);

    renderers
        .into_iter()
        .filter_map(parse_responsive_list_item)
        .collect()
}

fn parse_responsive_list_item(item: &Value) -> Option<PlaylistTrack> {
    let video_id = item
        .pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            item.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .filter(|v| !v.is_empty())?;

    let set_video_id = item
        .pointer("/playlistItemData/playlistSetVideoId")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| extract_set_video_id_from_menu(item))
        .unwrap_or_default();

    let title = join_runs(
        item.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs"),
    );
    if title.is_empty() {
        return None;
    }

    let artist_runs = item
        .pointer("/flexColumns/1/musicResponsiveListItemFlexColumnRenderer/text/runs")
        .and_then(Value::as_array);
    let artist = extract_artist_from_runs(artist_runs);
    let album_runs = item
        .pointer("/flexColumns/2/musicResponsiveListItemFlexColumnRenderer/text/runs")
        .and_then(Value::as_array);
    let album = extract_album_from_runs(album_runs).or_else(|| extract_album_from_runs(artist_runs));

    let duration_text = join_runs(
        item.pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text/runs"),
    );
    let duration_sec = parse_duration_str(&duration_text)
        .or_else(|| find_duration_in_runs(artist_runs))
        .unwrap_or(0);

    let thumbnail_url = extract_best_thumbnail(
        item.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"),
    );

    Some(PlaylistTrack {
        video_id: video_id.to_owned(),
        title,
        artist,
        album,
        duration_sec,
        thumbnail_url,
        set_video_id,
    })
}

fn parse_discover_mix_from_browse(root: &Value) -> Option<YtmPlaylist> {
    let mut shelves = Vec::new();
    collect_renderers(root, "musicCarouselShelfRenderer", &mut shelves);

    let mut discover_shelf_items: Vec<&Value> = Vec::new();
    for shelf in shelves {
        let header_title = join_runs(
            shelf.pointer("/header/musicCarouselShelfBasicHeaderRenderer/title/runs"),
        );
        let lower_header = header_title.to_lowercase();
        if lower_header.contains("находки дня") || lower_header.contains("mixed for you") {
            collect_renderers(shelf, "musicTwoRowItemRenderer", &mut discover_shelf_items);
        }
    }

    let mut all_two_row_items = Vec::new();
    collect_renderers(root, "musicTwoRowItemRenderer", &mut all_two_row_items);

    discover_shelf_items
        .iter()
        .find_map(|item| match_discover_mix_item(item, false))
        .or_else(|| {
            all_two_row_items
                .iter()
                .find_map(|item| match_discover_mix_item(item, false))
        })
        .or_else(|| {
            discover_shelf_items
                .iter()
                .find_map(|item| match_discover_mix_item(item, true))
        })
        .or_else(|| {
            all_two_row_items
                .iter()
                .find_map(|item| match_discover_mix_item(item, true))
        })
}

fn match_discover_mix_item(item: &Value, allow_id_prefix_fallback: bool) -> Option<YtmPlaylist> {
    let raw_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)
        .or_else(|| {
            item.pointer("/navigationEndpoint/watchPlaylistEndpoint/playlistId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            item.pointer("/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchPlaylistEndpoint/playlistId")
                .and_then(Value::as_str)
        })?;

    let playlist_id = raw_id.strip_prefix("VL").unwrap_or(raw_id).trim();
    if playlist_id.is_empty() || playlist_id.starts_with("FEmusic_") {
        return None;
    }

    let card_title = join_runs(item.pointer("/title/runs"));
    let lower_title = card_title.to_lowercase();
    let matches_title = lower_title == "рекомендации для вас" || lower_title == "discover mix";
    let matches_prefix = allow_id_prefix_fallback && playlist_id.starts_with("RDTMAK5uy_");

    if !matches_title && !matches_prefix {
        return None;
    }

    let thumbnail_url = extract_best_thumbnail(
        item.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails"),
    );

    Some(YtmPlaylist {
        id: playlist_id.to_owned(),
        title: String::from("Рекомендации для вас"),
        thumbnail_url,
        track_count: None,
    })
}

fn extract_set_video_id_from_menu(item: &Value) -> Option<String> {
    let menu_items = item.pointer("/menu/menuRenderer/items")?.as_array()?;
    for entry in menu_items {
        let Some(actions) = entry
            .pointer("/menuServiceItemRenderer/serviceEndpoint/playlistEditEndpoint/actions")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for action in actions {
            if let Some(set_id) = action.get("setVideoId").and_then(Value::as_str) {
                if !set_id.is_empty() {
                    return Some(set_id.to_owned());
                }
            }
        }
    }
    None
}

fn find_continuation_token(root: &Value) -> Option<String> {
    let mut found = None;
    fn walk(val: &Value, out: &mut Option<String>) {
        if out.is_some() {
            return;
        }
        match val {
            Value::Object(map) => {
                if let Some(token) = map
                    .get("nextContinuationData")
                    .and_then(|d| d.get("continuation"))
                    .and_then(Value::as_str)
                {
                    *out = Some(token.to_owned());
                    return;
                }
                if let Some(token) = map
                    .get("continuationCommand")
                    .and_then(|d| d.get("token"))
                    .and_then(Value::as_str)
                {
                    *out = Some(token.to_owned());
                    return;
                }
                for v in map.values() {
                    walk(v, out);
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    walk(v, out);
                }
            }
            _ => {}
        }
    }
    walk(root, &mut found);
    found
}

fn collect_renderers<'a>(value: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match value {
        Value::Object(map) => {
            if let Some(renderer) = map.get(key) {
                out.push(renderer);
            }
            for child in map.values() {
                collect_renderers(child, key, out);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_renderers(child, key, out);
            }
        }
        _ => {}
    }
}

fn join_runs(runs: Option<&Value>) -> String {
    let Some(arr) = runs.and_then(Value::as_array) else {
        return String::new();
    };
    arr.iter()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .collect::<String>()
        .trim()
        .to_owned()
}

fn extract_artist_from_runs(runs: Option<&Vec<Value>>) -> String {
    let Some(arr) = runs else {
        return String::from("Unknown Artist");
    };
    let mut out = String::new();
    for run in arr {
        let Some(t) = run.get("text").and_then(Value::as_str) else {
            continue;
        };
        if t.trim() == "•" {
            break;
        }
        out.push_str(t);
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        String::from("Unknown Artist")
    } else {
        trimmed.to_owned()
    }
}

fn extract_album_from_runs(runs: Option<&Vec<Value>>) -> Option<String> {
    let arr = runs?;
    for run in arr {
        let is_album = run
            .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            .and_then(Value::as_str)
            == Some("MUSIC_PAGE_TYPE_ALBUM");
        if is_album {
            if let Some(text) = run.get("text").and_then(Value::as_str) {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
    }
    None
}

fn find_duration_in_runs(runs: Option<&Vec<Value>>) -> Option<u64> {
    let arr = runs?;
    for run in arr.iter().rev() {
        if let Some(t) = run.get("text").and_then(Value::as_str) {
            if let Some(secs) = parse_duration_str(t) {
                return Some(secs);
            }
        }
    }
    None
}

fn extract_best_thumbnail(thumbnails: Option<&Value>) -> String {
    let Some(arr) = thumbnails.and_then(Value::as_array) else {
        return String::new();
    };
    arr.iter()
        .filter_map(|t| {
            let url = t.get("url").and_then(Value::as_str)?;
            let w = t.get("width").and_then(Value::as_u64).unwrap_or(0);
            let h = t.get("height").and_then(Value::as_u64).unwrap_or(0);
            Some((w.saturating_mul(h), url))
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, url)| upgrade_thumbnail_url(url))
        .unwrap_or_default()
}

fn extract_track_count_from_item(item: &Value) -> Option<u32> {
    let run_lists = [
        item.pointer("/secondSubtitle/runs").and_then(Value::as_array),
        item.pointer("/subtitle/runs").and_then(Value::as_array),
    ];

    // Prefer runs that explicitly name tracks/songs/videos (handles creator names containing digits).
    for arr in run_lists.into_iter().flatten() {
        for run in arr.iter().rev() {
            let Some(text) = run.get("text").and_then(Value::as_str) else {
                continue;
            };
            if contains_track_count_keyword(text) {
                if let Some(count) = parse_track_count(text) {
                    return Some(count);
                }
            }
        }
    }

    // Fallback: inspect every run in both subtitle fields (last numeric run wins).
    for arr in run_lists.into_iter().flatten() {
        for run in arr.iter().rev() {
            let Some(text) = run.get("text").and_then(Value::as_str) else {
                continue;
            };
            if let Some(count) = parse_track_count(text) {
                return Some(count);
            }
        }
    }

    None
}

fn contains_track_count_keyword(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "track", "song", "video", "item", "трек", "пес", "видео", "аудио",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn parse_track_count(subtitle: &str) -> Option<u32> {
    let mut digits = String::new();
    let mut chars = subtitle.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            digits.push(c);
            while let Some(&next) = chars.peek() {
                if next.is_ascii_digit() {
                    digits.push(next);
                    chars.next();
                } else if matches!(next, ' ' | '\u{00a0}' | '\u{202f}' | ',') {
                    // Consume thousand separator only if another digit immediately follows.
                    let mut lookahead = chars.clone();
                    lookahead.next();
                    if lookahead.peek().is_some_and(char::is_ascii_digit) {
                        chars.next();
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            if let Ok(val) = digits.parse::<u32>() {
                return Some(val);
            }
            digits.clear();
        }
    }
    None
}

fn parse_duration_str(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    match parts.as_slice() {
        [m, s] => {
            let mins: u64 = m.parse().ok()?;
            let secs: u64 = s.parse().ok()?;
            Some(mins * 60 + secs)
        }
        [h, m, s] => {
            let hours: u64 = h.parse().ok()?;
            let mins: u64 = m.parse().ok()?;
            let secs: u64 = s.parse().ok()?;
            Some(hours * 3600 + mins * 60 + secs)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_sapisidhash_correctly() {
        let cookie = "SID=abc; SAPISID=test_sapisid_value; HSID=xyz";
        let header = sapisidhash_at(cookie, 1_700_000_000).unwrap();
        assert_eq!(
            header,
            "SAPISIDHASH 1700000000_03ec2c2bc483b1a755a1be799a9dde00f8482477"
        );
    }

    #[test]
    fn extracts_fallback_3papisid() {
        let cookie = "__Secure-3PAPISID=fallback_id; OTHER=1";
        assert_eq!(extract_sapisid(cookie), Some("fallback_id"));
    }

    #[test]
    fn parses_playlists_and_tracks_from_innertube_json() {
        let browse_playlists = json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "gridRenderer": {
                                            "items": [{
                                                "musicTwoRowItemRenderer": {
                                                    "title": { "runs": [{ "text": "Synthwave" }] },
                                                    "subtitle": { "runs": [{ "text": "Playlist • 18 songs" }] },
                                                    "navigationEndpoint": {
                                                        "browseEndpoint": { "browseId": "VLPL12345" }
                                                    },
                                                    "thumbnailRenderer": {
                                                        "musicThumbnailRenderer": {
                                                            "thumbnail": {
                                                                "thumbnails": [
                                                                    { "url": "https://lh3.googleusercontent.com/x=w120-h120-l90-rj", "width": 120, "height": 120 }
                                                                ]
                                                            }
                                                        }
                                                    }
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let playlists = parse_playlists_from_browse(&browse_playlists);
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].id, "PL12345");
        assert_eq!(playlists[0].title, "Synthwave");
        assert_eq!(playlists[0].track_count, Some(18));
        assert_eq!(
            playlists[0].thumbnail_url,
            "https://lh3.googleusercontent.com/x=w600-h600-l90-rj"
        );

        let browse_tracks = json!({
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "musicPlaylistShelfRenderer": {
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": {
                                                "videoId": "khnokW3Mw24",
                                                "playlistSetVideoId": "SET_ID_99"
                                            },
                                            "flexColumns": [
                                                {
                                                    "musicResponsiveListItemFlexColumnRenderer": {
                                                        "text": { "runs": [{ "text": "Instant Crush" }] }
                                                    }
                                                },
                                                {
                                                    "musicResponsiveListItemFlexColumnRenderer": {
                                                        "text": {
                                                            "runs": [
                                                                { "text": "Daft Punk" },
                                                                { "text": " • " },
                                                                { "text": "Random Access Memories" }
                                                            ]
                                                        }
                                                    }
                                                }
                                            ],
                                            "fixedColumns": [{
                                                "musicResponsiveListItemFixedColumnRenderer": {
                                                    "text": { "runs": [{ "text": "5:38" }] }
                                                }
                                            }],
                                            "thumbnail": {
                                                "musicThumbnailRenderer": {
                                                    "thumbnail": {
                                                        "thumbnails": [
                                                            { "url": "https://lh3.googleusercontent.com/y=w60-h60-l90-rj", "width": 60, "height": 60 }
                                                        ]
                                                    }
                                                }
                                            }
                                        }
                                    }]
                                }
                            }]
                        }
                    }
                }
            }
        });

        let tracks = parse_playlist_tracks_from_browse(&browse_tracks);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].video_id, "khnokW3Mw24");
        assert_eq!(tracks[0].set_video_id, "SET_ID_99");
        assert_eq!(tracks[0].title, "Instant Crush");
        assert_eq!(tracks[0].artist, "Daft Punk");
        assert_eq!(tracks[0].duration_sec, 338);
        assert_eq!(
            tracks[0].thumbnail_url,
            "https://lh3.googleusercontent.com/y=w600-h600-l90-rj"
        );
    }

    #[test]
    fn parses_track_counts_from_subtitle_and_second_subtitle_runs() {
        let browse = serde_json::json!({
            "items": [
                {
                    "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Mix One" }] },
                        "subtitle": {
                            "runs": [
                                { "text": "Плейлист" },
                                { "text": " • " },
                                { "text": "User2024" },
                                { "text": " • " },
                                { "text": "45 треков" }
                            ]
                        },
                        "navigationEndpoint": {
                            "browseEndpoint": { "browseId": "VLPL_RU" }
                        }
                    }
                },
                {
                    "musicTwoRowItemRenderer": {
                        "title": { "runs": [{ "text": "Big Archive" }] },
                        "subtitle": {
                            "runs": [{ "text": "Playlist" }, { "text": " • " }, { "text": "Owner" }]
                        },
                        "secondSubtitle": {
                            "runs": [{ "text": "1\u{a0}234 videos" }]
                        },
                        "navigationEndpoint": {
                            "browseEndpoint": { "browseId": "VLPL_BIG" }
                        }
                    }
                }
            ]
        });

        let playlists = parse_playlists_from_browse(&browse);
        assert_eq!(playlists.len(), 2);
        assert_eq!(playlists[0].id, "PL_RU");
        assert_eq!(playlists[0].track_count, Some(45));
        assert_eq!(playlists[1].id, "PL_BIG");
        assert_eq!(playlists[1].track_count, Some(1234));
    }

    #[test]
    fn parses_discover_mix_from_nahodki_dnya_shelf_and_upgrades_cover() {
        let home = json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "header": {
                                                    "musicCarouselShelfBasicHeaderRenderer": {
                                                        "title": { "runs": [{ "text": "Послушать снова" }] }
                                                    }
                                                },
                                                "contents": [
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": { "runs": [{ "text": "Мой супермикс" }] },
                                                            "navigationEndpoint": {
                                                                "browseEndpoint": { "browseId": "VLRDTMAK5uy_other" }
                                                            }
                                                        }
                                                    }
                                                ]
                                            }
                                        },
                                        {
                                            "musicCarouselShelfRenderer": {
                                                "header": {
                                                    "musicCarouselShelfBasicHeaderRenderer": {
                                                        "title": { "runs": [{ "text": "Находки дня" }] }
                                                    }
                                                },
                                                "contents": [
                                                    {
                                                        "musicTwoRowItemRenderer": {
                                                            "title": { "runs": [{ "text": "Рекомендации для вас" }] },
                                                            "navigationEndpoint": {
                                                                "browseEndpoint": { "browseId": "VLRDTMAK5uy_discover123" }
                                                            },
                                                            "thumbnailRenderer": {
                                                                "musicThumbnailRenderer": {
                                                                    "thumbnail": {
                                                                        "thumbnails": [
                                                                            { "url": "https://lh3.googleusercontent.com/mix=w226-h226-l90-rj", "width": 226, "height": 226 }
                                                                        ]
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let mix = parse_discover_mix_from_browse(&home).expect("discover mix should be parsed");
        assert_eq!(mix.id, "RDTMAK5uy_discover123");
        assert_eq!(mix.title, "Рекомендации для вас");
        assert_eq!(
            mix.thumbnail_url,
            "https://lh3.googleusercontent.com/mix=w600-h600-l90-rj"
        );
    }

    #[test]
    fn parses_discover_mix_by_rdtmak_prefix_fallback() {
        let home = json!({
            "contents": [{
                "musicTwoRowItemRenderer": {
                    "title": { "runs": [{ "text": "Discover Mix" }] },
                    "navigationEndpoint": {
                        "watchPlaylistEndpoint": { "playlistId": "RDTMAK5uy_en_mix" }
                    },
                    "thumbnailRenderer": {
                        "musicThumbnailRenderer": {
                            "thumbnail": {
                                "thumbnails": [
                                    { "url": "https://lh3.googleusercontent.com/en=w120-h120-l90-rj", "width": 120, "height": 120 }
                                ]
                            }
                        }
                    }
                }
            }]
        });

        let mix = parse_discover_mix_from_browse(&home).expect("discover mix fallback should work");
        assert_eq!(mix.id, "RDTMAK5uy_en_mix");
        assert_eq!(mix.title, "Рекомендации для вас");
        assert_eq!(
            mix.thumbnail_url,
            "https://lh3.googleusercontent.com/en=w600-h600-l90-rj"
        );
    }
}
