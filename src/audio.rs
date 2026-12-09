use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use reqwest::Client;
use rodio::{Decoder, OutputStreamBuilder, Sink};
use tokio::{
    io::{AsyncWriteExt, BufWriter},
    sync::mpsc,
    task::JoinHandle,
};

use crate::audio_cache;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
const FADE_TICK_INTERVAL: Duration = Duration::from_millis(15);
const SWITCH_FADE_IN_DURATION: Duration = Duration::from_millis(235);
const PAUSE_FADE_DURATION: Duration = Duration::from_millis(90);
const READ_BUFFER_SIZE: usize = 64 * 1024;
const WRITE_BUFFER_SIZE: usize = 64 * 1024;
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

struct TempPartGuard {
    path: PathBuf,
    armed: bool,
}

impl TempPartGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempPartGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

struct ActivePlayback {
    sink: Sink,
}

/// Commands sent from the UI/controller to the audio engine thread.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum AudioCommand {
    PlayUrl { track_id: String, url: String },
    PreloadUrl { track_id: String, url: String },
    PlayFile { track_id: String, path: PathBuf },
    Pause,
    Resume,
    SetVolume(f32),
    Seek(Duration),
    Stop,
}

/// Events emitted by the audio engine thread back to the caller.
#[derive(Debug, Clone)]
pub enum AudioEvent {
    TrackStarted(String),
    Progress { position: Duration, is_paused: bool },
    TrackFinished,
    LoadError { track_id: String, error: String },
    Error(String),
}

#[derive(Debug, Clone, Copy)]
enum FadeOutAction {
    Pause,
}

#[derive(Debug, Clone, Copy)]
enum FadeMode {
    None,
    FadeOut {
        from_vol: f32,
        started_at: Instant,
        duration: Duration,
        action: FadeOutAction,
    },
    FadeIn {
        started_at: Instant,
        duration: Duration,
    },
}

/// Spawns the audio engine on a dedicated OS thread (`rodio::OutputStream` is `!Send`)
/// and returns the command sender, event receiver, and thread handle.
pub fn spawn_audio_engine() -> (
    mpsc::Sender<AudioCommand>,
    mpsc::Receiver<AudioEvent>,
    thread::JoinHandle<()>,
) {
    let (cmd_tx, cmd_rx) = mpsc::channel(32);
    let (event_tx, event_rx) = mpsc::channel(64);
    let handle = spawn_with_channels(cmd_rx, event_tx);
    (cmd_tx, event_rx, handle)
}

/// Spawns the audio engine thread using caller-provided `tokio::sync::mpsc` channels.
pub fn spawn_with_channels(
    cmd_rx: mpsc::Receiver<AudioCommand>,
    event_tx: mpsc::Sender<AudioEvent>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        if let Err(err) = run_audio_loop(cmd_rx, event_tx.clone()) {
            let _ = event_tx.try_send(AudioEvent::Error(err.to_string()));
        }
    })
}

fn run_audio_loop(
    mut cmd_rx: mpsc::Receiver<AudioCommand>,
    event_tx: mpsc::Sender<AudioEvent>,
) -> Result<()> {
    // OutputStream is !Send and must stay on this dedicated thread.
    let stream =
        OutputStreamBuilder::open_default_stream().context("failed to open default audio output device")?;

    let http_client = Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(15))
        .pool_max_idle_per_host(2)
        .build()
        .context("failed to build HTTP client for audio streaming")?;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("failed to create audio thread tokio runtime")?;

    rt.block_on(async move {
        let (dl_tx, mut dl_rx) = mpsc::channel::<(u64, String, Result<(PathBuf, u64)>)>(4);
        let (preload_tx, mut preload_rx) = mpsc::channel::<(u64, String, Result<(PathBuf, u64)>)>(4);
        let mut active_playback: Option<ActivePlayback> = None;
        let mut current_req_id: u64 = 0;
        let mut preload_req_id: u64 = 0;
        let mut active_download: Option<(String, JoinHandle<()>)> = None;
        let mut active_preload: Option<(u64, String, JoinHandle<()>)> = None;
        let mut waiting_on_preload: Option<String> = None;
        let mut has_active_track = false;
        let mut target_volume: f32 = 1.0;
        let mut fade = FadeMode::None;
        let mut last_emitted_progress: Option<(Duration, bool)> = None;

        let mut progress_tick = tokio::time::interval(PROGRESS_INTERVAL);
        progress_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut fade_tick = tokio::time::interval(FADE_TICK_INTERVAL);
        fade_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };

                    match cmd {
                        AudioCommand::PlayUrl { track_id, url } => {
                            current_req_id = current_req_id.wrapping_add(1);
                            has_active_track = false;
                            fade = FadeMode::None;
                            last_emitted_progress = None;
                            waiting_on_preload = None;
                            let req_id = current_req_id;
                            if let Some((_, handle)) = active_download.take() {
                                handle.abort();
                            }
                            while let Ok((_, _, res)) = dl_rx.try_recv() {
                                drop(res);
                            }

                            // Drop the previous track's Sink/Decoder/file completely before downloading the next one.
                            drop_sink(&mut active_playback);

                            if active_preload.as_ref().is_some_and(|(_, tid, _)| tid == &track_id) {
                                waiting_on_preload = Some(track_id);
                            } else {
                                if let Some((_, _, handle)) = active_preload.take() {
                                    handle.abort();
                                }
                                while let Ok((_, _, res)) = preload_rx.try_recv() {
                                    drop(res);
                                }

                                let client = http_client.clone();
                                let tx = dl_tx.clone();
                                let tid = track_id.clone();
                                let handle = tokio::spawn(async move {
                                    let res = download_audio_to_cache(&client, &tid, &url, req_id).await;
                                    let _ = tx.send((req_id, tid, res)).await;
                                });
                                active_download = Some((track_id, handle));
                            }
                        }
                        AudioCommand::PreloadUrl { track_id, url } => {
                            if active_download.as_ref().is_some_and(|(tid, _)| tid == &track_id)
                                || active_preload.as_ref().is_some_and(|(_, tid, _)| tid == &track_id)
                            {
                                continue;
                            }
                            if let Some((_, _, handle)) = active_preload.take() {
                                handle.abort();
                            }
                            while let Ok((_, _, res)) = preload_rx.try_recv() {
                                drop(res);
                            }

                            preload_req_id = preload_req_id.wrapping_add(1);
                            let pre_id = preload_req_id;
                            let client = http_client.clone();
                            let tx = preload_tx.clone();
                            let tid = track_id.clone();
                            let handle = tokio::spawn(async move {
                                let res = download_audio_to_cache(&client, &tid, &url, pre_id.saturating_add(1_000_000)).await;
                                let _ = tx.send((pre_id, tid, res)).await;
                            });
                            active_preload = Some((pre_id, track_id, handle));
                        }
                        AudioCommand::PlayFile { track_id, path } => {
                            current_req_id = current_req_id.wrapping_add(1);
                            has_active_track = false;
                            fade = FadeMode::None;
                            last_emitted_progress = None;
                            waiting_on_preload = None;
                            if let Some((_, handle)) = active_download.take() {
                                handle.abort();
                            }
                            while let Ok((_, _, res)) = dl_rx.try_recv() {
                                drop(res);
                            }
                            if active_preload.as_ref().is_some_and(|(_, tid, _)| tid == &track_id) {
                                if let Some((_, _, handle)) = active_preload.take() {
                                    handle.abort();
                                }
                                while let Ok((_, _, res)) = preload_rx.try_recv() {
                                    drop(res);
                                }
                            }

                            drop_sink(&mut active_playback);

                            let byte_len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                            if byte_len == 0 {
                                let _ = event_tx.try_send(AudioEvent::LoadError {
                                    track_id,
                                    error: format!(
                                        "cached audio file is missing or empty: {}",
                                        path.display()
                                    ),
                                });
                            } else {
                                start_ready_track(
                                    stream.mixer(),
                                    &mut active_playback,
                                    track_id,
                                    &path,
                                    byte_len,
                                    &mut has_active_track,
                                    &mut fade,
                                    &event_tx,
                                );
                            }
                        }
                        AudioCommand::Pause => {
                            if let Some(active) = active_playback.as_ref().map(|p| &p.sink) {
                                if !active.empty() && !active.is_paused() {
                                    fade = FadeMode::FadeOut {
                                        from_vol: active.volume().max(0.0),
                                        started_at: Instant::now(),
                                        duration: PAUSE_FADE_DURATION,
                                        action: FadeOutAction::Pause,
                                    };
                                } else {
                                    active.pause();
                                }
                            }
                        }
                        AudioCommand::Resume => {
                            if let Some(active) = active_playback.as_ref().map(|p| &p.sink) {
                                if !active.empty() {
                                    active.set_volume(0.0);
                                    active.play();
                                    fade = FadeMode::FadeIn {
                                        started_at: Instant::now(),
                                        duration: PAUSE_FADE_DURATION,
                                    };
                                }
                            }
                        }
                        AudioCommand::SetVolume(volume) => {
                            target_volume = volume.max(0.0);
                            if matches!(fade, FadeMode::None) {
                                if let Some(active) = active_playback.as_ref().map(|p| &p.sink) {
                                    active.set_volume(target_volume);
                                }
                            }
                        }
                        AudioCommand::Seek(position) => {
                            if let Some(active) = active_playback.as_ref().map(|p| &p.sink) {
                                if let Err(err) = active.try_seek(position) {
                                    let _ = event_tx.try_send(AudioEvent::Error(format!(
                                        "seek failed: {err}"
                                    )));
                                }
                            }
                        }
                        AudioCommand::Stop => {
                            current_req_id = current_req_id.wrapping_add(1);
                            has_active_track = false;
                            fade = FadeMode::None;
                            last_emitted_progress = None;
                            waiting_on_preload = None;
                            if let Some((_, handle)) = active_download.take() {
                                handle.abort();
                            }
                            while let Ok((_, _, res)) = dl_rx.try_recv() {
                                drop(res);
                            }
                            if let Some((_, _, handle)) = active_preload.take() {
                                handle.abort();
                            }
                            while let Ok((_, _, res)) = preload_rx.try_recv() {
                                drop(res);
                            }
                            drop_sink(&mut active_playback);
                        }
                    }
                }

                Some((req_id, track_id, download_result)) = dl_rx.recv() => {
                    if req_id != current_req_id {
                        drop(download_result);
                        continue;
                    }
                    active_download = None;
                    waiting_on_preload = None;

                    match download_result {
                        Ok((cached_path, byte_len)) => {
                            last_emitted_progress = None;
                            start_ready_track(
                                stream.mixer(),
                                &mut active_playback,
                                track_id,
                                &cached_path,
                                byte_len,
                                &mut has_active_track,
                                &mut fade,
                                &event_tx,
                            );
                        }
                        Err(err) => {
                            let _ = event_tx.try_send(AudioEvent::LoadError {
                                track_id,
                                error: format!("failed to download audio stream: {err}"),
                            });
                        }
                    }
                }

                Some((pre_id, track_id, preload_result)) = preload_rx.recv() => {
                    if !active_preload.as_ref().is_some_and(|(id, _, _)| *id == pre_id) {
                        drop(preload_result);
                        continue;
                    }
                    active_preload = None;

                    if waiting_on_preload.as_deref() == Some(track_id.as_str()) {
                        waiting_on_preload = None;
                        match preload_result {
                            Ok((cached_path, byte_len)) => {
                                last_emitted_progress = None;
                                start_ready_track(
                                    stream.mixer(),
                                    &mut active_playback,
                                    track_id,
                                    &cached_path,
                                    byte_len,
                                    &mut has_active_track,
                                    &mut fade,
                                    &event_tx,
                                );
                            }
                            Err(err) => {
                                let _ = event_tx.try_send(AudioEvent::LoadError {
                                    track_id,
                                    error: format!("failed to download audio stream: {err}"),
                                });
                            }
                        }
                    } else {
                        drop(preload_result);
                    }
                }

                _ = fade_tick.tick(), if !matches!(fade, FadeMode::None) => {
                    match fade {
                        FadeMode::None => {}
                        FadeMode::FadeOut {
                            from_vol,
                            started_at,
                            duration,
                            action,
                        } => {
                            let progress =
                                (started_at.elapsed().as_secs_f32() / duration.as_secs_f32())
                                    .clamp(0.0, 1.0);
                            if let Some(active) = active_playback.as_ref().map(|p| &p.sink) {
                                active.set_volume(from_vol * (1.0 - progress));
                            }
                            if progress >= 1.0 {
                                match action {
                                    FadeOutAction::Pause => {
                                        if let Some(active) = active_playback.as_ref().map(|p| &p.sink) {
                                            active.pause();
                                        }
                                        fade = FadeMode::None;
                                    }
                                }
                            }
                        }
                        FadeMode::FadeIn {
                            started_at,
                            duration,
                        } => {
                            let progress =
                                (started_at.elapsed().as_secs_f32() / duration.as_secs_f32())
                                    .clamp(0.0, 1.0);
                            if let Some(active) = active_playback.as_ref().map(|p| &p.sink) {
                                active.set_volume(target_volume * progress);
                            }
                            if progress >= 1.0 {
                                if let Some(active) = active_playback.as_ref().map(|p| &p.sink) {
                                    active.set_volume(target_volume);
                                }
                                fade = FadeMode::None;
                            }
                        }
                    }
                }

                _ = progress_tick.tick() => {
                    if has_active_track && active_playback.as_ref().is_none_or(|p| p.sink.empty()) {
                        has_active_track = false;
                        last_emitted_progress = None;
                        drop_sink(&mut active_playback);
                        let _ = event_tx.try_send(AudioEvent::TrackFinished);
                    } else if has_active_track {
                        let effectively_paused = matches!(
                            fade,
                            FadeMode::FadeOut {
                                action: FadeOutAction::Pause,
                                ..
                            }
                        ) || active_playback.as_ref().is_none_or(|p| p.sink.is_paused());
                        let position = active_playback.as_ref().map_or(Duration::ZERO, |p| p.sink.get_pos());
                        let state = (position, effectively_paused);
                        if last_emitted_progress != Some(state) {
                            last_emitted_progress = Some(state);
                            let _ = event_tx.try_send(AudioEvent::Progress {
                                position,
                                is_paused: effectively_paused,
                            });
                        }
                    }
                }
            }
        }

        if let Some((_, handle)) = active_download.take() {
            handle.abort();
        }
        while let Ok((_, _, res)) = dl_rx.try_recv() {
            drop(res);
        }
        if let Some((_, _, handle)) = active_preload.take() {
            handle.abort();
        }
        while let Ok((_, _, res)) = preload_rx.try_recv() {
            drop(res);
        }
        drop_sink(&mut active_playback);
    });

    Ok(())
}

fn drop_sink(active_playback: &mut Option<ActivePlayback>) {
    if let Some(old) = active_playback.take() {
        old.sink.stop();
        drop(old);
    }
}

#[allow(clippy::too_many_arguments)]
fn start_ready_track(
    mixer: &rodio::mixer::Mixer,
    active_playback: &mut Option<ActivePlayback>,
    track_id: String,
    audio_path: &Path,
    byte_len: u64,
    has_active_track: &mut bool,
    fade: &mut FadeMode,
    event_tx: &mpsc::Sender<AudioEvent>,
) {
    drop_sink(active_playback);

    let file = match File::open(audio_path) {
        Ok(file) => file,
        Err(err) => {
            let _ = event_tx.try_send(AudioEvent::LoadError {
                track_id,
                error: format!("failed to open buffered audio stream: {err}"),
            });
            return;
        }
    };

    let reader = BufReader::with_capacity(READ_BUFFER_SIZE, file);
    match Decoder::builder()
        .with_data(reader)
        .with_byte_len(byte_len)
        .with_seekable(true)
        .build()
    {
        Ok(decoder) => {
            let new_sink = Sink::connect_new(mixer);
            new_sink.set_volume(0.0);
            new_sink.append(decoder);
            new_sink.play();
            *active_playback = Some(ActivePlayback { sink: new_sink });
            *has_active_track = true;
            *fade = FadeMode::FadeIn {
                started_at: Instant::now(),
                duration: SWITCH_FADE_IN_DURATION,
            };
            let _ = event_tx.try_send(AudioEvent::TrackStarted(track_id));
        }
        Err(err) => {
            let _ = event_tx.try_send(AudioEvent::LoadError {
                track_id,
                error: format!("failed to decode audio stream: {err}"),
            });
        }
    }
}

async fn download_audio_to_cache(
    client: &Client,
    track_id: &str,
    url: &str,
    req_id: u64,
) -> Result<(PathBuf, u64)> {
    let part_path = audio_cache::temp_part_path(track_id, req_id)?;
    if let Some(parent) = part_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let mut part_guard = TempPartGuard::new(part_path);
    let file = tokio::fs::File::create(part_guard.path())
        .await
        .context("failed to create temporary audio buffer file")?;
    let mut writer = BufWriter::with_capacity(WRITE_BUFFER_SIZE, file);

    let written = if url.contains(".googlevideo.com/videoplayback") {
        if let Some(total_len) = extract_query_u64(url, "clen") {
            download_googlevideo_ranged_to_writer(client, url, total_len as usize, &mut writer)
                .await?
        } else {
            download_single_to_writer(client, url, &mut writer).await?
        }
    } else {
        download_single_to_writer(client, url, &mut writer).await?
    };

    writer.flush().await.context("failed to flush audio buffer file")?;
    drop(writer);

    let final_path = audio_cache::finalize_part_to_cache(part_guard.path(), track_id).await?;
    part_guard.disarm();
    Ok((final_path, written))
}

fn extract_query_u64(url: &str, key: &str) -> Option<u64> {
    let (_, query) = url.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return v.parse::<u64>().ok();
            }
        }
    }
    None
}

async fn download_googlevideo_ranged_to_writer(
    client: &Client,
    url: &str,
    total_len: usize,
    writer: &mut BufWriter<tokio::fs::File>,
) -> Result<u64> {
    const SINGLE_REQUEST_MAX_BYTES: usize = 16 * 1024 * 1024;
    const CHUNK_SIZE: usize = 2 * 1024 * 1024;
    const MAX_CHUNK_RETRIES: usize = 2;

    let mut offset = 0usize;
    let sep = if url.contains('?') { '&' } else { '?' };

    while offset < total_len {
        let step = if offset == 0 && total_len <= SINGLE_REQUEST_MAX_BYTES {
            total_len
        } else {
            CHUNK_SIZE
        };
        let end = (offset + step - 1).min(total_len - 1);
        let mut attempt = 0usize;

        loop {
            let req_start = offset;
            let chunk_url = format!("{url}{sep}range={req_start}-{end}");
            let attempt_res = async {
                let mut res = client
                    .get(&chunk_url)
                    .header("Origin", "https://www.youtube.com")
                    .header("Referer", "https://www.youtube.com/")
                    .send()
                    .await
                    .context("HTTP request for audio chunk failed")?
                    .error_for_status()
                    .context("audio chunk server returned error status")?;

                let mut chunk_written = 0usize;
                while let Some(part) = res
                    .chunk()
                    .await
                    .context("failed to read audio chunk bytes")?
                {
                    writer
                        .write_all(&part)
                        .await
                        .context("failed to write audio chunk to buffer file")?;
                    offset += part.len();
                    chunk_written += part.len();
                }
                if chunk_written == 0 {
                    anyhow::bail!("received empty audio chunk for range {req_start}-{end}");
                }
                Ok::<(), anyhow::Error>(())
            }
            .await;

            match attempt_res {
                Ok(()) => break,
                Err(err) if attempt < MAX_CHUNK_RETRIES => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(200 * attempt as u64)).await;
                    let _ = err;
                }
                Err(err) => return Err(err),
            }
        }
    }

    Ok(offset as u64)
}

async fn download_single_to_writer(
    client: &Client,
    url: &str,
    writer: &mut BufWriter<tokio::fs::File>,
) -> Result<u64> {
    let mut response = client
        .get(url)
        .send()
        .await
        .context("HTTP request for audio stream failed")?
        .error_for_status()
        .context("audio stream server returned error status")?;

    let mut written = 0u64;
    while let Some(chunk) = response
        .chunk()
        .await
        .context("failed to read audio stream chunk")?
    {
        writer
            .write_all(&chunk)
            .await
            .context("failed to write audio stream chunk to buffer file")?;
        written += chunk.len() as u64;
    }

    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn minimal_silent_wav(duration_ms: u32) -> Vec<u8> {
        let sample_rate: u32 = 44_100;
        let channels: u16 = 1;
        let bits_per_sample: u16 = 16;
        let num_samples = sample_rate * duration_ms / 1000;
        let data_size = num_samples * u32::from(channels) * u32::from(bits_per_sample / 8);
        let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
        let block_align = channels * (bits_per_sample / 8);

        let mut buf = Vec::with_capacity(44 + data_size as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_size).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&bits_per_sample.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_size.to_le_bytes());
        buf.resize(44 + data_size as usize, 0);
        buf
    }

    #[tokio::test]
    async fn audio_engine_emits_progress_events() {
        let wav = minimal_silent_wav(500);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = socket.read(&mut req_buf).await;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    wav.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(&wav).await;
            }
        });

        let (cmd_tx, mut event_rx, handle) = spawn_audio_engine();
        cmd_tx
            .send(AudioCommand::PlayUrl {
                track_id: String::from("test_wav"),
                url: format!("http://{addr}/test.wav"),
            })
            .await
            .unwrap();
        cmd_tx.send(AudioCommand::SetVolume(0.0)).await.unwrap();

        let mut started_track = None;
        let mut playback_advanced = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_secs(1), event_rx.recv()).await {
                Ok(Some(AudioEvent::TrackStarted(id))) => {
                    started_track = Some(id);
                }
                Ok(Some(AudioEvent::Progress { position, .. })) => {
                    if position > Duration::ZERO {
                        playback_advanced = true;
                        break;
                    }
                }
                Ok(Some(AudioEvent::TrackFinished)) => {
                    playback_advanced = true;
                    break;
                }
                Ok(Some(AudioEvent::LoadError { track_id, error })) => {
                    panic!("unexpected load error for {track_id}: {error}")
                }
                Ok(Some(AudioEvent::Error(err))) => panic!("unexpected audio error: {err}"),
                Ok(None) => break,
                Err(_) => continue,
            }
        }

        assert_eq!(started_track.as_deref(), Some("test_wav"));
        assert!(
            playback_advanced,
            "expected AudioEvent::Progress with position > 0"
        );
        let _ = cmd_tx.send(AudioCommand::Stop).await;
        drop(cmd_tx);
        let _ = handle.join();
        if let Ok(path) = audio_cache::cached_audio_path("test_wav") {
            let _ = std::fs::remove_file(path);
        }
    }
}
