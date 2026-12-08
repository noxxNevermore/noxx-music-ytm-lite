use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use discord_rich_presence::{
    activity::{Activity, ActivityType, Assets, Timestamps},
    DiscordIpc, DiscordIpcClient,
};

const DISCORD_CLIENT_ID: &str = "1579917911328301108";
const DEFAULT_LARGE_IMAGE_KEY: &str = "app_logo";
const RECONNECT_INTERVAL: Duration = Duration::from_secs(7);
const MAX_DISCORD_FIELD_CHARS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscordRpcEvent {
    TrackStarted {
        title: String,
        artist: String,
        album: Option<String>,
        duration_secs: u64,
        elapsed_secs: u64,
        cover_url: Option<String>,
    },
    TrackSeeked {
        elapsed_secs: u64,
        duration_secs: u64,
    },
    PlaybackPaused,
    PlaybackResumed {
        elapsed_secs: u64,
        duration_secs: u64,
    },
    PlaybackStopped,
    ToggleEnabled(bool),
    AppClosing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveTrack {
    title: String,
    artist: String,
    album: Option<String>,
    cover_url: Option<String>,
    duration_secs: u64,
    started_at_unix: i64,
    is_paused: bool,
}

/// Handle owning the single background Discord RPC worker thread.
pub struct DiscordRpc {
    tx: SyncSender<DiscordRpcEvent>,
    thread: Option<JoinHandle<()>>,
}

impl DiscordRpc {
    /// Spawns the background Discord RPC thread with a single reused `DiscordIpcClient`.
    pub fn spawn(initial_enabled: bool) -> Self {
        let (tx, rx) = mpsc::sync_channel(64);
        let thread = thread::Builder::new()
            .name(String::from("discord-rpc"))
            .spawn(move || run_worker(rx, initial_enabled))
            .ok();

        Self { tx, thread }
    }

    /// Sends a non-blocking playback or settings event to the Discord RPC worker.
    pub fn send(&self, event: DiscordRpcEvent) {
        let _ = self.tx.try_send(event);
    }

    /// Signals the worker to clear presence, close the IPC socket, and exit.
    pub fn shutdown(&mut self) {
        let _ = self.tx.send(DiscordRpcEvent::AppClosing);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DiscordRpc {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn has_valid_client_id(client_id: &str) -> bool {
    !client_id.is_empty() && client_id.bytes().all(|b| b.is_ascii_digit())
}

fn normalize_field(value: &str, max_chars: usize) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let char_count = trimmed.chars().count();
    if char_count <= max_chars {
        return Some(trimmed.to_owned());
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    Some(out)
}

fn select_large_image(cover_url: Option<&str>) -> &str {
    match cover_url.map(str::trim) {
        Some(url) if url.starts_with("https://") || url.starts_with("http://") => url,
        _ => DEFAULT_LARGE_IMAGE_KEY,
    }
}

fn compute_start_timestamp(now_unix: i64, elapsed_secs: u64) -> i64 {
    now_unix.saturating_sub(elapsed_secs as i64)
}

struct PreparedActivity {
    details: String,
    state: Option<String>,
    album: Option<String>,
    large_image: String,
    start_unix: i64,
    end_unix: Option<i64>,
}

impl PreparedActivity {
    fn from_track(track: &ActiveTrack) -> Self {
        let details = normalize_field(&track.title, MAX_DISCORD_FIELD_CHARS)
            .unwrap_or_else(|| String::from("noxx music"));
        let state = normalize_field(&track.artist, MAX_DISCORD_FIELD_CHARS);
        let album = track
            .album
            .as_deref()
            .and_then(|a| normalize_field(a, MAX_DISCORD_FIELD_CHARS));
        let large_image = select_large_image(track.cover_url.as_deref()).to_owned();
        let end_unix = (track.duration_secs > 0)
            .then(|| track.started_at_unix.saturating_add(track.duration_secs as i64));

        Self {
            details,
            state,
            album,
            large_image,
            start_unix: track.started_at_unix,
            end_unix,
        }
    }

    fn as_activity(&self) -> Activity<'_> {
        let mut timestamps = Timestamps::new().start(self.start_unix);
        if let Some(end) = self.end_unix {
            timestamps = timestamps.end(end);
        }

        let mut assets = Assets::new().large_image(self.large_image.as_str());
        if let Some(album) = self.album.as_deref() {
            assets = assets.large_text(album);
        }

        let mut activity = Activity::new()
            .activity_type(ActivityType::Listening)
            .details(self.details.as_str())
            .timestamps(timestamps)
            .assets(assets);

        if let Some(state) = self.state.as_deref() {
            activity = activity.state(state);
        }

        activity
    }
}

struct WorkerState {
    enabled: bool,
    connected: bool,
    active_track: Option<ActiveTrack>,
    next_reconnect_at: Instant,
}

impl WorkerState {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            connected: false,
            active_track: None,
            next_reconnect_at: Instant::now(),
        }
    }

    /// Applies an incoming event and returns `true` if the worker should exit.
    fn apply_event(&mut self, event: DiscordRpcEvent, now_unix: i64) -> bool {
        match event {
            DiscordRpcEvent::TrackStarted {
                title,
                artist,
                album,
                duration_secs,
                elapsed_secs,
                cover_url,
            } => {
                self.active_track = Some(ActiveTrack {
                    title,
                    artist,
                    album,
                    cover_url,
                    duration_secs,
                    started_at_unix: compute_start_timestamp(now_unix, elapsed_secs),
                    is_paused: false,
                });
                false
            }
            DiscordRpcEvent::TrackSeeked {
                elapsed_secs,
                duration_secs,
            } => {
                if let Some(track) = self.active_track.as_mut() {
                    track.duration_secs = duration_secs;
                    track.started_at_unix = compute_start_timestamp(now_unix, elapsed_secs);
                }
                false
            }
            DiscordRpcEvent::PlaybackPaused => {
                if let Some(track) = self.active_track.as_mut() {
                    track.is_paused = true;
                }
                false
            }
            DiscordRpcEvent::PlaybackResumed {
                elapsed_secs,
                duration_secs,
            } => {
                if let Some(track) = self.active_track.as_mut() {
                    track.is_paused = false;
                    track.duration_secs = duration_secs;
                    track.started_at_unix = compute_start_timestamp(now_unix, elapsed_secs);
                }
                false
            }
            DiscordRpcEvent::PlaybackStopped => {
                self.active_track = None;
                false
            }
            DiscordRpcEvent::ToggleEnabled(enabled) => {
                self.enabled = enabled;
                if enabled {
                    self.next_reconnect_at = Instant::now();
                }
                false
            }
            DiscordRpcEvent::AppClosing => true,
        }
    }

    fn should_publish(&self) -> bool {
        self.enabled && self.active_track.as_ref().is_some_and(|t| !t.is_paused)
    }
}

fn sync_presence(client: &mut DiscordIpcClient, state: &mut WorkerState, client_id_valid: bool) {
    if !state.enabled {
        if state.connected {
            let _ = client.clear_activity();
            let _ = client.close();
            state.connected = false;
        }
        return;
    }

    if !client_id_valid {
        return;
    }

    let now = Instant::now();
    if !state.connected && state.should_publish() && now >= state.next_reconnect_at {
        if client.connect().is_ok() {
            state.connected = true;
        } else {
            state.next_reconnect_at = now + RECONNECT_INTERVAL;
            return;
        }
    }

    if !state.connected {
        return;
    }

    let result = match &state.active_track {
        Some(track) if !track.is_paused => {
            let prepared = PreparedActivity::from_track(track);
            client.set_activity(prepared.as_activity())
        }
        _ => client.clear_activity(),
    };

    if result.is_err() {
        let _ = client.close();
        state.connected = false;
        state.next_reconnect_at = Instant::now() + RECONNECT_INTERVAL;
    }
}

fn run_worker(rx: Receiver<DiscordRpcEvent>, initial_enabled: bool) {
    let client_id_valid = has_valid_client_id(DISCORD_CLIENT_ID);
    let mut client = DiscordIpcClient::new(DISCORD_CLIENT_ID);
    let mut state = WorkerState::new(initial_enabled);

    loop {
        if state.enabled && !state.connected && client_id_valid && state.should_publish() {
            let now = Instant::now();
            if now >= state.next_reconnect_at {
                sync_presence(&mut client, &mut state, client_id_valid);
            }
        }

        let next_event = if state.enabled && !state.connected && client_id_valid && state.should_publish() {
            let wait = state
                .next_reconnect_at
                .saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(evt) => Some(evt),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(evt) => Some(evt),
                Err(_) => break,
            }
        };

        let Some(first) = next_event else {
            continue;
        };

        let now_unix = unix_now_secs();
        let mut closing = state.apply_event(first, now_unix);
        if !closing {
            while let Ok(queued) = rx.try_recv() {
                if state.apply_event(queued, now_unix) {
                    closing = true;
                    break;
                }
            }
        }

        if closing {
            if state.connected {
                let _ = client.clear_activity();
                let _ = client.close();
            }
            break;
        }

        sync_presence(&mut client, &mut state, client_id_valid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_listening_activity_with_timestamps_and_assets() {
        let track = ActiveTrack {
            title: String::from("Starlight"),
            artist: String::from("Muse"),
            album: Some(String::from("Black Holes and Revelations")),
            cover_url: Some(String::from("https://lh3.googleusercontent.com/cover=w600")),
            duration_secs: 240,
            started_at_unix: 1_700_000_000,
            is_paused: false,
        };

        let prepared = PreparedActivity::from_track(&track);
        let json = serde_json::to_value(prepared.as_activity()).expect("serialize activity");

        assert_eq!(json["type"], 2);
        assert_eq!(json["details"], "Starlight");
        assert_eq!(json["state"], "Muse");
        assert_eq!(json["timestamps"]["start"], 1_700_000_000);
        assert_eq!(json["timestamps"]["end"], 1_700_000_240);
        assert_eq!(
            json["assets"]["large_image"],
            "https://lh3.googleusercontent.com/cover=w600"
        );
        assert_eq!(json["assets"]["large_text"], "Black Holes and Revelations");
    }

    #[test]
    fn falls_back_to_app_logo_and_omits_empty_album() {
        let track = ActiveTrack {
            title: String::from("Untitled"),
            artist: String::from("Artist"),
            album: None,
            cover_url: Some(String::new()),
            duration_secs: 120,
            started_at_unix: 1_700_000_000,
            is_paused: false,
        };

        let prepared = PreparedActivity::from_track(&track);
        let json = serde_json::to_value(prepared.as_activity()).expect("serialize activity");

        assert_eq!(json["type"], 2);
        assert_eq!(json["assets"]["large_image"], "app_logo");
        assert!(json["assets"].get("large_text").is_none());
    }

    #[test]
    fn worker_state_tracks_seek_pause_resume_stop_and_toggle() {
        let mut state = WorkerState::new(true);

        assert!(!state.apply_event(
            DiscordRpcEvent::TrackStarted {
                title: String::from("Song"),
                artist: String::from("Artist"),
                album: Some(String::from("Album")),
                duration_secs: 200,
                elapsed_secs: 10,
                cover_url: None,
            },
            1_000,
        ));
        assert!(state.should_publish());
        assert_eq!(state.active_track.as_ref().unwrap().started_at_unix, 990);

        assert!(!state.apply_event(
            DiscordRpcEvent::TrackSeeked {
                elapsed_secs: 50,
                duration_secs: 200,
            },
            1_020,
        ));
        assert_eq!(state.active_track.as_ref().unwrap().started_at_unix, 970);

        assert!(!state.apply_event(DiscordRpcEvent::PlaybackPaused, 1_030));
        assert!(!state.should_publish());

        assert!(!state.apply_event(
            DiscordRpcEvent::PlaybackResumed {
                elapsed_secs: 50,
                duration_secs: 200,
            },
            1_060,
        ));
        assert!(state.should_publish());
        assert_eq!(state.active_track.as_ref().unwrap().started_at_unix, 1_010);

        assert!(!state.apply_event(DiscordRpcEvent::ToggleEnabled(false), 1_065));
        assert!(!state.should_publish());

        assert!(!state.apply_event(DiscordRpcEvent::ToggleEnabled(true), 1_070));
        assert!(state.should_publish());

        assert!(!state.apply_event(DiscordRpcEvent::PlaybackStopped, 1_075));
        assert!(!state.should_publish());
        assert!(state.active_track.is_none());

        assert!(state.apply_event(DiscordRpcEvent::AppClosing, 1_080));
    }
}
