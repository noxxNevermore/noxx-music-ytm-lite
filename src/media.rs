use std::{ffi::c_void, time::Duration};

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};
use tokio::sync::mpsc;

use crate::ytm::Track;

/// Thin wrapper around `souvlaki::MediaControls` for OS media overlay and hardware keys.
pub struct SystemMediaControls {
    controls: MediaControls,
}

impl SystemMediaControls {
    /// Initializes OS media controls (using `hwnd` on Windows when available)
    /// and forwards OS media events into `event_tx`.
    pub fn new(
        hwnd: Option<usize>,
        event_tx: mpsc::Sender<MediaControlEvent>,
    ) -> Option<Self> {
        let config = PlatformConfig {
            display_name: "noxx music",
            dbus_name: "ytm-lite",
            hwnd: hwnd.map(|addr| addr as *mut c_void),
        };

        let mut controls = MediaControls::new(config).ok()?;
        controls
            .attach(move |event| {
                let _ = event_tx.try_send(event);
            })
            .ok()?;

        Some(Self { controls })
    }

    pub fn set_track(&mut self, track: &Track) {
        let cover_url = (!track.thumbnail_url.is_empty()).then_some(track.thumbnail_url.as_str());
        let duration = (track.duration_sec > 0).then(|| Duration::from_secs(track.duration_sec));
        let _ = self.controls.set_metadata(MediaMetadata {
            title: Some(&track.title),
            artist: Some(&track.artist),
            album: None,
            cover_url,
            duration,
        });
    }

    pub fn set_playback(&mut self, is_paused: bool, position: Duration) {
        let progress = Some(MediaPosition(position));
        let playback = if is_paused {
            MediaPlayback::Paused { progress }
        } else {
            MediaPlayback::Playing { progress }
        };
        let _ = self.controls.set_playback(playback);
    }

    pub fn set_stopped(&mut self) {
        let _ = self.controls.set_playback(MediaPlayback::Stopped);
    }
}
