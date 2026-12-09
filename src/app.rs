use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use iced::{
    clipboard,
    event::{self, Event, Status},
    futures::SinkExt,
    keyboard::{
        self,
        key::{Code, Named, Physical},
        Key,
    },
    mouse, stream,
    widget::{
        image as image_widget,
        scrollable::{self, RelativeOffset},
        text_input,
    },
    window, Element, Point, Size, Subscription, Task, Theme,
};
use image::imageops::FilterType;
use souvlaki::{MediaControlEvent, MediaPosition, SeekDirection};
use tokio::sync::{mpsc, Semaphore};

use crate::{
    audio::{self, AudioCommand, AudioEvent},
    audio_cache,
    config::{self, AppConfig},
    cover_cache,
    discord_rpc::{DiscordRpc, DiscordRpcEvent},
    history,
    lyrics::{self, LyricsData},
    media::SystemMediaControls,
    tray::{SystemTray, TrayEvent},
    ui::{self, theme},
    ytm::{self, Track},
    ytm_auth::{PlaylistTrack, YtmAuthClient, YtmPlaylist},
};

const LIST_THUMBNAIL_SIZE: u32 = 64;
const MAX_THUMBNAILS_IN_RAM: usize = 80;
const INITIAL_COVER_PREFETCH: usize = 36;
pub(crate) const MAX_QUEUE_DISPLAY: usize = 100;
const SCROLL_BUFFER_ABOVE: usize = 10;
const SCROLL_BUFFER_BELOW: usize = 16;
const MAX_HQ_COVER_DIMENSION: u32 = 360;
const BG_FADE_DURATION_SECS: f32 = 0.40;
const LYRICS_ANIM_DURATION_SECS: f32 = 0.35;
const TAB_ANIM_DURATION_SECS: f32 = 0.24;
const MAX_CONSECUTIVE_TRACK_ERRORS: u32 = 5;

static DECODE_SEMAPHORE: Semaphore = Semaphore::const_new(2);
static LAST_CURSOR_POS: AtomicU64 = AtomicU64::new(0);
static SHUFFLE_ENTROPY_COUNTER: AtomicU64 = AtomicU64::new(1);

fn store_cursor_pos(pos: Point) {
    let packed = (u64::from(pos.x.to_bits()) << 32) | u64::from(pos.y.to_bits());
    LAST_CURSOR_POS.store(packed, Ordering::Relaxed);
}

fn load_cursor_pos() -> Point {
    let packed = LAST_CURSOR_POS.load(Ordering::Relaxed);
    let x = f32::from_bits((packed >> 32) as u32);
    let y = f32::from_bits(packed as u32);
    Point::new(x, y)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Search,
    Library,
    NowPlaying,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanelTab {
    Lyrics,
    Queue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollList {
    Search,
    History,
    Playlists,
    DiscoverMix,
    OpenedPlaylist,
    Queue,
}

#[derive(Debug, Clone)]
pub enum ResolvedStream {
    Url(String),
    LocalFile(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveInput {
    Search,
    Cookie,
    NewPlaylist,
}

pub struct AppState {
    pub search_query: String,
    pub search_results: Vec<Track>,
    pub history: Vec<Track>,
    pub is_searching: bool,
    pub active_menu_track: Option<Track>,
    pub active_menu_playlist_index: Option<usize>,
    pub menu_playlist_submenu: bool,
    pub menu_position: Point,
    pub window_size: Size,
    pub is_maximized: bool,
    pub is_hidden_to_tray: bool,
    window_id: Option<window::Id>,
    pub current_track: Option<Track>,
    pub pending_track: Option<Track>,
    pub priority_queue: VecDeque<Track>,
    pub context_queue: Vec<Track>,
    original_context_queue: Vec<Track>,
    pub context_index: Option<usize>,
    pub shuffle_enabled: bool,
    pub repeat_mode: RepeatMode,
    pub is_paused: bool,
    pub position: Duration,
    pub volume: f32,
    pub lyrics: Option<LyricsData>,
    pub screen: Screen,
    pub prev_screen: Option<Screen>,
    pub screen_anim_progress: f32,
    pub right_panel_tab: RightPanelTab,
    pub prev_right_tab: Option<RightPanelTab>,
    pub right_tab_anim_progress: f32,
    pub thumbnails: HashMap<String, image_widget::Handle>,
    thumbnail_order: VecDeque<String>,
    pub current_track_hq_cover: Option<image_widget::Handle>,
    pub prev_ambient_bg: Option<image_widget::Handle>,
    pub current_ambient_bg: Option<image_widget::Handle>,
    pub bg_fade: f32,
    pub ytm_auth: YtmAuthClient,
    pub cookie_input: String,
    pub show_auth_screen: bool,
    pub user_playlists: Vec<YtmPlaylist>,
    pub is_loading_playlists: bool,
    pub discover_mix: Option<YtmPlaylist>,
    pub discover_mix_tracks: Vec<PlaylistTrack>,
    pub is_loading_discover_mix: bool,
    pub is_discover_mix_open: bool,
    pub new_playlist_title: String,
    pub opened_playlist: Option<YtmPlaylist>,
    pub opened_playlist_tracks: Vec<PlaylistTrack>,
    pub is_loading_playlist_tracks: bool,
    pub(crate) status_message: Option<String>,
    active_input: ActiveInput,
    last_active_lyric_idx: Option<usize>,
    pub prev_active_lyric_idx: Option<usize>,
    pub lyrics_scroll_current: f32,
    pub lyrics_scroll_target: f32,
    pub active_line_progress: f32,
    last_smtc_sync_secs: u64,
    consecutive_load_errors: u32,
    pending_track_retries: u8,
    in_flight_preload_id: Option<String>,
    last_scroll_window: Option<(ScrollList, usize, usize)>,
    in_flight_covers: HashSet<String>,
    last_frame_at: Option<Instant>,
    pending_hq_cover: Option<(String, Option<image_widget::Handle>)>,
    pending_ambient_bg: Option<(String, Option<image_widget::Handle>)>,
    pending_lyrics: Option<(String, Option<LyricsData>)>,
    audio_cmd_tx: mpsc::Sender<AudioCommand>,
    audio_event_rx: Arc<Mutex<Option<mpsc::Receiver<AudioEvent>>>>,
    media_controls: Option<SystemMediaControls>,
    media_event_tx: mpsc::Sender<MediaControlEvent>,
    media_event_rx: Arc<Mutex<Option<mpsc::Receiver<MediaControlEvent>>>>,
    tray: Option<SystemTray>,
    tray_event_rx: Arc<Mutex<Option<mpsc::Receiver<TrayEvent>>>>,
    single_instance_rx: Arc<Mutex<Option<mpsc::Receiver<()>>>>,
    pub config: AppConfig,
    pub show_settings: bool,
    discord_rpc: DiscordRpc,
    _audio_thread: std::thread::JoinHandle<()>,
}

#[derive(Debug, Clone)]
pub enum Message {
    WindowOpened(window::Id),
    InitMediaControls(Option<usize>),
    SearchQueryChanged(String),
    CookieInputChanged(String),
    NewPlaylistTitleChanged(String),
    SelectAllActiveInput,
    CopyActiveInput,
    CutActiveInput,
    PasteActiveInput,
    ClipboardPasted(Option<String>),
    SubmitSearch,
    SearchCompleted(Result<Vec<Track>, String>),
    SelectTrack(usize),
    SelectHistoryTrack(usize),
    EnqueueTrackNext(Track),
    ToggleTrackMenu {
        track: Track,
        playlist_index: Option<usize>,
    },
    CloseTrackMenu,
    ToggleMenuPlaylistSubmenu,
    AddTrackToPlaylist {
        playlist_id: String,
        playlist_title: String,
        video_id: String,
        track_title: String,
    },
    TrackAddedToPlaylist {
        playlist_id: String,
        playlist_title: String,
        track_title: String,
        result: Result<(), String>,
    },
    OpenAuthScreen,
    CloseAuthScreen,
    SaveCookieAndSync,
    RefreshPlaylists,
    PlaylistsLoaded(Result<Vec<YtmPlaylist>, String>),
    RefreshDiscoverMix,
    DiscoverMixLoaded(Result<Option<(YtmPlaylist, Vec<PlaylistTrack>)>, String>),
    OpenDiscoverMix,
    SelectDiscoverMixTrack(usize),
    OpenPlaylist(usize),
    ClosePlaylist,
    PlaylistTracksLoaded {
        playlist_id: String,
        result: Result<Vec<PlaylistTrack>, String>,
    },
    SelectPlaylistTrack(usize),
    PlayAllPlaylist,
    RemoveFromPriorityQueue(usize),
    PlayPriorityTrack(usize),
    PlayContextTrack(usize),
    CreatePlaylist,
    PlaylistCreated(Result<String, String>),
    RemoveTrackFromPlaylist(usize),
    TrackRemovedFromPlaylist {
        playlist_id: String,
        result: Result<(), String>,
    },
    StreamResolved {
        track_id: String,
        result: Result<ResolvedStream, String>,
    },
    PreloadStreamResolved {
        track_id: String,
        result: Result<Option<String>, String>,
    },
    LyricsLoaded {
        track_id: String,
        lyrics: Option<LyricsData>,
    },
    CoverLoaded {
        track_id: String,
        handle: Option<image_widget::Handle>,
    },
    TrackVisualsLoaded {
        track_id: String,
        hq_cover: Option<image_widget::Handle>,
        thumbnail: Option<image_widget::Handle>,
        ambient_bg: Option<image_widget::Handle>,
    },
    TogglePause,
    NextTrack,
    PrevTrack,
    ToggleShuffle,
    CycleRepeatMode,
    SeekChanged(f32),
    SeekTo(Duration),
    VolumeChanged(f32),
    SwitchScreen(Screen),
    SwitchRightTab(RightPanelTab),
    ListScrolled {
        list: ScrollList,
        offset_y: f32,
        viewport_h: f32,
        content_h: f32,
    },
    WindowResized(Size),
    WindowMaximizedChanged(bool),
    DragWindow,
    MinimizeWindow,
    ToggleMaximizeWindow,
    CloseWindow,
    CloseRequested(window::Id),
    AnimationTick(Instant),
    Audio(AudioEvent),
    MediaControl(MediaControlEvent),
    Tray(TrayEvent),
    ShowExistingWindow,
    FocusWindowHandle(Option<usize>),
    ToggleSettings,
    CloseSettings,
    ToggleDiscordRpc(bool),
    Noop,
}

impl AppState {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn boot() -> (Self, Task<Message>) {
        Self::boot_with_wakeup(None)
    }

    pub fn boot_with_wakeup(
        single_instance_rx: Option<mpsc::Receiver<()>>,
    ) -> (Self, Task<Message>) {
        let _ = cover_cache::init_cache_dir();
        let (audio_cmd_tx, audio_event_rx, audio_thread) = audio::spawn_audio_engine();
        let (media_event_tx, media_event_rx) = mpsc::channel(32);
        let (tray_event_tx, tray_event_rx) = mpsc::channel(16);
        let tray = SystemTray::new(tray_event_tx);
        let config = config::load_config();
        let discord_rpc = DiscordRpc::spawn(config.discord_rpc_enabled);
        let history = history::load_history();

        let ytm_auth = YtmAuthClient::load_or_new();
        let is_authed = ytm_auth.is_authenticated();
        let initial_cookie = ytm_auth.cookie().to_owned();

        let mut state = Self {
            search_query: String::new(),
            search_results: Vec::new(),
            history,
            is_searching: false,
            active_menu_track: None,
            active_menu_playlist_index: None,
            menu_playlist_submenu: false,
            menu_position: Point::ORIGIN,
            window_size: Size::new(960.0, 640.0),
            is_maximized: false,
            is_hidden_to_tray: false,
            window_id: None,
            current_track: None,
            pending_track: None,
            priority_queue: VecDeque::new(),
            context_queue: Vec::new(),
            original_context_queue: Vec::new(),
            context_index: None,
            shuffle_enabled: false,
            repeat_mode: RepeatMode::Off,
            is_paused: true,
            position: Duration::ZERO,
            volume: 1.0,
            lyrics: None,
            screen: Screen::Search,
            prev_screen: None,
            screen_anim_progress: 1.0,
            right_panel_tab: RightPanelTab::Lyrics,
            prev_right_tab: None,
            right_tab_anim_progress: 1.0,
            thumbnails: HashMap::new(),
            thumbnail_order: VecDeque::new(),
            current_track_hq_cover: None,
            prev_ambient_bg: None,
            current_ambient_bg: None,
            bg_fade: 1.0,
            ytm_auth,
            cookie_input: initial_cookie,
            show_auth_screen: !is_authed,
            user_playlists: Vec::new(),
            is_loading_playlists: is_authed,
            discover_mix: None,
            discover_mix_tracks: Vec::new(),
            is_loading_discover_mix: is_authed,
            is_discover_mix_open: false,
            new_playlist_title: String::new(),
            opened_playlist: None,
            opened_playlist_tracks: Vec::new(),
            is_loading_playlist_tracks: false,
            status_message: None,
            active_input: ActiveInput::Search,
            last_active_lyric_idx: None,
            prev_active_lyric_idx: None,
            lyrics_scroll_current: 0.0,
            lyrics_scroll_target: 0.0,
            active_line_progress: 1.0,
            last_smtc_sync_secs: 0,
            consecutive_load_errors: 0,
            pending_track_retries: 0,
            in_flight_preload_id: None,
            last_scroll_window: None,
            in_flight_covers: HashSet::new(),
            last_frame_at: None,
            pending_hq_cover: None,
            pending_ambient_bg: None,
            pending_lyrics: None,
            audio_cmd_tx,
            audio_event_rx: Arc::new(Mutex::new(Some(audio_event_rx))),
            media_controls: None,
            media_event_tx,
            media_event_rx: Arc::new(Mutex::new(Some(media_event_rx))),
            tray,
            tray_event_rx: Arc::new(Mutex::new(Some(tray_event_rx))),
            single_instance_rx: Arc::new(Mutex::new(single_instance_rx)),
            config,
            show_settings: false,
            discord_rpc,
            _audio_thread: audio_thread,
        };

        let history_cover_task = state.prefetch_initial_covers_for_list(ScrollList::History);
        let sync_task = if is_authed {
            state.fetch_library_sync_task()
        } else {
            Task::none()
        };

        (state, Task::batch([sync_task, history_cover_task]))
    }

    pub fn title(&self) -> String {
        match &self.current_track {
            Some(track) => format!("noxx music — {} - {}", track.artist, track.title),
            None => String::from("noxx music"),
        }
    }

    pub fn theme(&self) -> Theme {
        Theme::Dark
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let audio_sub = channel_subscription(
            "audio-events",
            Arc::clone(&self.audio_event_rx),
            Message::Audio,
        );
        let media_sub = channel_subscription(
            "media-controls",
            Arc::clone(&self.media_event_rx),
            Message::MediaControl,
        );
        let tray_sub = channel_subscription(
            "tray-events",
            Arc::clone(&self.tray_event_rx),
            Message::Tray,
        );
        let single_instance_sub = channel_subscription(
            "single-instance",
            Arc::clone(&self.single_instance_rx),
            |()| Message::ShowExistingWindow,
        );
        let window_sub = window::open_events().map(Message::WindowOpened);
        let close_sub = window::close_requests().map(Message::CloseRequested);
        let input_sub = event::listen_with(|evt, status, _window| match (evt, status) {
            (
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key,
                    physical_key,
                    modifiers,
                    ..
                }),
                status,
            ) => {
                // Never intercept Ctrl/Command shortcuts globally; only assist TextInput when
                // a non-Latin layout (e.g. Russian) causes iced's TextInput to skip Ctrl+A/C/V/X.
                if modifiers.command() {
                    if status == Status::Captured
                        && !modifiers.alt()
                        && !matches!(
                            key.as_ref(),
                            Key::Character("a" | "c" | "v" | "x" | "A" | "C" | "V" | "X")
                        )
                    {
                        return match physical_key {
                            Physical::Code(Code::KeyA) => Some(Message::SelectAllActiveInput),
                            Physical::Code(Code::KeyC) => Some(Message::CopyActiveInput),
                            Physical::Code(Code::KeyX) => Some(Message::CutActiveInput),
                            Physical::Code(Code::KeyV) => Some(Message::PasteActiveInput),
                            _ => None,
                        };
                    }
                    return None;
                }

                if status == Status::Ignored
                    && !modifiers.alt()
                    && !modifiers.control()
                    && key == Key::Named(Named::Space)
                {
                    return Some(Message::TogglePause);
                }
                if status == Status::Ignored && key == Key::Named(Named::Escape) {
                    return Some(Message::CloseSettings);
                }

                None
            }
            (
                Event::Mouse(mouse::Event::CursorMoved { position }),
                _,
            ) => {
                store_cursor_pos(position);
                None
            }
            (
                Event::Window(window::Event::Resized(size)),
                _,
            ) => Some(Message::WindowResized(size)),
            _ => None,
        });

        let mut subs = vec![
            audio_sub,
            media_sub,
            tray_sub,
            single_instance_sub,
            window_sub,
            close_sub,
            input_sub,
        ];
        if self.is_animating() {
            subs.push(window::frames().map(Message::AnimationTick));
        }
        Subscription::batch(subs)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::WindowOpened(id) => {
                self.window_id = Some(id);
                let sync_max = window::get_maximized(id).map(Message::WindowMaximizedChanged);
                if self.media_controls.is_some() {
                    return sync_max;
                }
                let init_media = window::run_with_handle(id, |handle| {
                    let hwnd = extract_win32_hwnd(&handle);
                    Message::InitMediaControls(hwnd)
                });
                Task::batch([init_media, sync_max])
            }
            Message::InitMediaControls(hwnd) => {
                if self.media_controls.is_none() {
                    self.media_controls =
                        SystemMediaControls::new(hwnd, self.media_event_tx.clone());
                    if let (Some(controls), Some(track)) =
                        (self.media_controls.as_mut(), self.current_track.as_ref())
                    {
                        controls.set_track(track);
                        controls.set_playback(self.is_paused, self.position);
                    }
                }
                Task::none()
            }
            Message::SearchQueryChanged(query) => {
                self.active_input = ActiveInput::Search;
                self.search_query = query;
                Task::none()
            }
            Message::CookieInputChanged(val) => {
                self.active_input = ActiveInput::Cookie;
                self.cookie_input = val;
                Task::none()
            }
            Message::NewPlaylistTitleChanged(val) => {
                self.active_input = ActiveInput::NewPlaylist;
                self.new_playlist_title = val;
                Task::none()
            }
            Message::SelectAllActiveInput => text_input::select_all(self.active_input_id()),
            Message::CopyActiveInput => {
                let text = self.active_input_value().to_owned();
                if text.is_empty() {
                    Task::none()
                } else {
                    clipboard::write(text)
                }
            }
            Message::CutActiveInput => {
                let text = std::mem::take(self.active_input_value_mut());
                if text.is_empty() {
                    Task::none()
                } else {
                    clipboard::write(text)
                }
            }
            Message::PasteActiveInput => clipboard::read().map(Message::ClipboardPasted),
            Message::ClipboardPasted(maybe_text) => {
                if let Some(pasted) = maybe_text {
                    let sanitized: String = pasted.chars().filter(|c| !c.is_control()).collect();
                    let id = self.active_input_id();
                    self.active_input_value_mut().push_str(&sanitized);
                    return text_input::move_cursor_to_end(id);
                }
                Task::none()
            }
            Message::SubmitSearch => {
                let query = self.search_query.trim().to_owned();
                if query.is_empty() {
                    return Task::none();
                }

                self.set_screen(Screen::Search);
                self.is_searching = true;
                self.close_track_menu();
                self.status_message = Some(format!("Поиск «{query}»..."));
                Task::perform(
                    async move { ytm::search_tracks(&query).await.map_err(|e| e.to_string()) },
                    Message::SearchCompleted,
                )
            }
            Message::SearchCompleted(result) => {
                self.is_searching = false;
                match result {
                    Ok(tracks) => {
                        self.status_message = Some(format!("Найдено треков: {}", tracks.len()));
                        let cover_items: Vec<(String, String)> = tracks
                            .iter()
                            .map(|t| (t.id.clone(), t.thumbnail_url.clone()))
                            .collect();
                        self.search_results = tracks;
                        self.last_scroll_window = None;
                        self.schedule_cover_downloads(cover_items)
                    }
                    Err(err) => {
                        self.status_message = Some(format!("Ошибка поиска: {err}"));
                        Task::none()
                    }
                }
            }
            Message::SelectTrack(index) => {
                if index >= self.search_results.len() {
                    return Task::none();
                }
                self.close_track_menu();
                let tracks = self.search_results.clone();
                let Some(track) = self.set_context_queue(tracks, Some(index)) else {
                    return Task::none();
                };
                self.start_track(track)
            }
            Message::SelectHistoryTrack(index) => {
                if index >= self.history.len() {
                    return Task::none();
                }
                self.close_track_menu();
                let tracks = self.history.clone();
                let Some(track) = self.set_context_queue(tracks, Some(index)) else {
                    return Task::none();
                };
                self.start_track(track)
            }
            Message::EnqueueTrackNext(track) => {
                self.close_track_menu();
                let cover_task = self.schedule_cover_slice(std::iter::once((
                    track.id.clone(),
                    track.thumbnail_url.clone(),
                )));
                self.enqueue_priority(track);
                Task::batch([
                    cover_task,
                    self.refresh_queue_covers_if_visible(),
                    self.schedule_next_track_preload(),
                ])
            }
            Message::ToggleTrackMenu {
                track,
                playlist_index,
            } => {
                if self
                    .active_menu_track
                    .as_ref()
                    .is_some_and(|t| t.id == track.id)
                    && self.active_menu_playlist_index == playlist_index
                {
                    self.close_track_menu();
                } else {
                    self.active_menu_track = Some(track);
                    self.active_menu_playlist_index = playlist_index;
                    self.menu_playlist_submenu = false;
                    self.menu_position = load_cursor_pos();
                }
                Task::none()
            }
            Message::CloseTrackMenu => {
                self.close_track_menu();
                Task::none()
            }
            Message::ToggleMenuPlaylistSubmenu => {
                if !self.ytm_auth.is_authenticated() {
                    self.close_track_menu();
                    self.set_screen(Screen::Library);
                    self.show_auth_screen = true;
                    self.status_message =
                        Some(String::from("Авторизуйтесь по Cookie, чтобы добавлять треки в плейлисты"));
                    return Task::none();
                }
                self.menu_playlist_submenu = !self.menu_playlist_submenu;
                Task::none()
            }
            Message::AddTrackToPlaylist {
                playlist_id,
                playlist_title,
                video_id,
                track_title,
            } => {
                self.close_track_menu();
                self.status_message = Some(format!(
                    "Добавление «{track_title}» в «{playlist_title}»..."
                ));
                let client = self.ytm_auth.clone();
                Task::perform(
                    async move {
                        let result = client
                            .add_track_to_playlist(&playlist_id, &video_id)
                            .await
                            .map_err(|e| e.to_string());
                        (playlist_id, playlist_title, track_title, result)
                    },
                    |(playlist_id, playlist_title, track_title, result)| {
                        Message::TrackAddedToPlaylist {
                            playlist_id,
                            playlist_title,
                            track_title,
                            result,
                        }
                    },
                )
            }
            Message::TrackAddedToPlaylist {
                playlist_id,
                playlist_title,
                track_title,
                result,
            } => {
                match result {
                    Ok(()) => {
                        self.status_message = Some(format!(
                            "Трек «{track_title}» добавлен в плейлист «{playlist_title}»"
                        ));
                        if let Some(playlist) =
                            self.user_playlists.iter_mut().find(|p| p.id == playlist_id)
                        {
                            if let Some(count) = playlist.track_count.as_mut() {
                                *count += 1;
                            }
                        }
                        if let Some(playlist) = self.opened_playlist.as_mut() {
                            if playlist.id == playlist_id {
                                if let Some(count) = playlist.track_count.as_mut() {
                                    *count += 1;
                                }
                                return self.fetch_playlist_tracks_task(&playlist_id);
                            }
                        }
                        return self.fetch_playlists_task();
                    }
                    Err(err) => {
                        self.status_message =
                            Some(format!("Не удалось добавить в плейлист: {err}"));
                    }
                }
                Task::none()
            }
            Message::OpenAuthScreen => {
                self.show_auth_screen = true;
                self.active_input = ActiveInput::Cookie;
                Task::none()
            }
            Message::CloseAuthScreen => {
                if self.ytm_auth.is_authenticated() {
                    self.show_auth_screen = false;
                }
                Task::none()
            }
            Message::SaveCookieAndSync => {
                let raw = self.cookie_input.clone();
                match self.ytm_auth.set_cookie_and_save(&raw) {
                    Ok(()) => {
                        self.cookie_input = self.ytm_auth.cookie().to_owned();
                        self.show_auth_screen = false;
                        self.is_loading_playlists = true;
                        self.is_loading_discover_mix = true;
                        self.status_message = Some(String::from("Cookie сохранён, синхронизация..."));
                        self.fetch_library_sync_task()
                    }
                    Err(err) => {
                        self.status_message = Some(err.to_string());
                        Task::none()
                    }
                }
            }
            Message::RefreshPlaylists => {
                if !self.ytm_auth.is_authenticated() {
                    self.show_auth_screen = true;
                    return Task::none();
                }
                self.is_loading_playlists = true;
                self.is_loading_discover_mix = true;
                self.status_message = Some(String::from("Обновление библиотеки..."));
                self.fetch_library_sync_task()
            }
            Message::PlaylistsLoaded(result) => {
                self.is_loading_playlists = false;
                match result {
                    Ok(mut playlists) => {
                        for playlist in &mut playlists {
                            if playlist.track_count.is_none() {
                                if let Some(existing) =
                                    self.user_playlists.iter().find(|p| p.id == playlist.id)
                                {
                                    playlist.track_count = existing.track_count;
                                }
                            }
                        }
                        let cover_items: Vec<(String, String)> = playlists
                            .iter()
                            .map(|p| (p.id.clone(), p.thumbnail_url.clone()))
                            .collect();
                        self.status_message =
                            Some(format!("Синхронизировано плейлистов: {}", playlists.len()));
                        self.user_playlists = playlists;
                        self.last_scroll_window = None;
                        self.schedule_cover_downloads(cover_items)
                    }
                    Err(err) => {
                        self.status_message =
                            Some(format!("Ошибка загрузки плейлистов: {err}"));
                        Task::none()
                    }
                }
            }
            Message::RefreshDiscoverMix => {
                if !self.ytm_auth.is_authenticated() {
                    self.show_auth_screen = true;
                    return Task::none();
                }
                self.is_loading_discover_mix = true;
                self.status_message = Some(String::from("Обновление микса «Рекомендации для вас»..."));
                self.fetch_discover_mix_task()
            }
            Message::DiscoverMixLoaded(result) => {
                self.is_loading_discover_mix = false;
                match result {
                    Ok(Some((playlist, tracks))) => {
                        let mut cover_items = Vec::with_capacity(tracks.len() + 1);
                        cover_items.push((playlist.id.clone(), playlist.thumbnail_url.clone()));
                        for t in &tracks {
                            cover_items.push((t.video_id.clone(), t.thumbnail_url.clone()));
                        }
                        if self.is_discover_mix_open
                            || self.status_message.as_deref()
                                == Some("Обновление микса «Рекомендации для вас»...")
                        {
                            self.status_message = None;
                        }
                        self.discover_mix = Some(playlist);
                        self.discover_mix_tracks = tracks;
                        self.last_scroll_window = None;
                        self.schedule_cover_downloads(cover_items)
                    }
                    Ok(None) => {
                        self.discover_mix = None;
                        self.discover_mix_tracks.clear();
                        if self.is_discover_mix_open
                            || self.status_message.as_deref()
                                == Some("Обновление микса «Рекомендации для вас»...")
                        {
                            self.status_message = Some(String::from(
                                "Подборка «Рекомендации для вас» не найдена на главной YouTube Music",
                            ));
                        }
                        Task::none()
                    }
                    Err(err) => {
                        if self.is_discover_mix_open
                            || self.status_message.as_deref()
                                == Some("Обновление микса «Рекомендации для вас»...")
                        {
                            self.status_message =
                                Some(format!("Ошибка загрузки микса: {err}"));
                        }
                        Task::none()
                    }
                }
            }
            Message::OpenDiscoverMix => {
                self.close_track_menu();
                self.opened_playlist = None;
                self.opened_playlist_tracks.clear();
                self.is_loading_playlist_tracks = false;
                self.is_discover_mix_open = true;
                self.last_scroll_window = None;
                if self.discover_mix_tracks.is_empty()
                    && !self.is_loading_discover_mix
                    && self.ytm_auth.is_authenticated()
                {
                    self.is_loading_discover_mix = true;
                    return self.fetch_discover_mix_task();
                }
                self.prefetch_initial_covers_for_list(ScrollList::DiscoverMix)
            }
            Message::SelectDiscoverMixTrack(idx) => {
                if idx >= self.discover_mix_tracks.len() {
                    return Task::none();
                }
                self.close_track_menu();
                let tracks: Vec<Track> = self.discover_mix_tracks.iter().map(Track::from).collect();
                let Some(track) = self.set_context_queue(tracks, Some(idx)) else {
                    return Task::none();
                };
                self.start_track(track)
            }
            Message::OpenPlaylist(idx) => {
                let Some(playlist) = self.user_playlists.get(idx).cloned() else {
                    return Task::none();
                };
                let playlist_id = playlist.id.clone();
                self.close_track_menu();
                self.is_discover_mix_open = false;
                self.opened_playlist = Some(playlist);
                self.opened_playlist_tracks.clear();
                self.is_loading_playlist_tracks = true;
                self.last_scroll_window = None;
                self.fetch_playlist_tracks_task(&playlist_id)
            }
            Message::ClosePlaylist => {
                self.close_track_menu();
                self.is_discover_mix_open = false;
                self.opened_playlist = None;
                self.opened_playlist_tracks.clear();
                self.is_loading_playlist_tracks = false;
                self.last_scroll_window = None;
                self.prefetch_initial_covers_for_list(ScrollList::Playlists)
            }
            Message::PlaylistTracksLoaded {
                playlist_id,
                result,
            } => {
                if !self
                    .opened_playlist
                    .as_ref()
                    .is_some_and(|p| p.id == playlist_id)
                {
                    return Task::none();
                }
                self.is_loading_playlist_tracks = false;
                match result {
                    Ok(tracks) => {
                        let track_count = tracks.len() as u32;
                        let cover_items: Vec<(String, String)> = tracks
                            .iter()
                            .map(|t| (t.video_id.clone(), t.thumbnail_url.clone()))
                            .collect();
                        if let Some(playlist) = self.opened_playlist.as_mut() {
                            playlist.track_count = Some(track_count);
                        }
                        if let Some(playlist) =
                            self.user_playlists.iter_mut().find(|p| p.id == playlist_id)
                        {
                            playlist.track_count = Some(track_count);
                        }
                        self.opened_playlist_tracks = tracks;
                        self.status_message = None;
                        self.last_scroll_window = None;
                        self.schedule_cover_downloads(cover_items)
                    }
                    Err(err) => {
                        self.status_message = Some(format!("Ошибка загрузки треков: {err}"));
                        Task::none()
                    }
                }
            }
            Message::SelectPlaylistTrack(idx) => {
                if idx >= self.opened_playlist_tracks.len() {
                    return Task::none();
                }
                self.close_track_menu();
                let tracks: Vec<Track> =
                    self.opened_playlist_tracks.iter().map(Track::from).collect();
                let Some(track) = self.set_context_queue(tracks, Some(idx)) else {
                    return Task::none();
                };
                self.start_track(track)
            }
            Message::PlayAllPlaylist => {
                let tracks: Vec<Track> = if self.is_discover_mix_open {
                    self.discover_mix_tracks.iter().map(Track::from).collect()
                } else {
                    self.opened_playlist_tracks.iter().map(Track::from).collect()
                };
                if tracks.is_empty() {
                    return Task::none();
                }
                self.close_track_menu();
                let start_idx = (!self.shuffle_enabled).then_some(0);
                let Some(first) = self.set_context_queue(tracks, start_idx) else {
                    return Task::none();
                };
                self.start_track(first)
            }
            Message::RemoveFromPriorityQueue(idx) => {
                self.priority_queue.remove(idx);
                self.refresh_queue_covers_if_visible()
            }
            Message::PlayPriorityTrack(idx) => {
                if let Some(track) = self.priority_queue.remove(idx) {
                    return self.start_track(track);
                }
                Task::none()
            }
            Message::PlayContextTrack(idx) => {
                if let Some(track) = self.context_queue.get(idx).cloned() {
                    self.context_index = Some(idx);
                    return self.start_track(track);
                }
                Task::none()
            }
            Message::CreatePlaylist => {
                let title = self.new_playlist_title.trim().to_owned();
                if title.is_empty() {
                    self.status_message = Some(String::from("Введите название нового плейлиста"));
                    return Task::none();
                }
                let client = self.ytm_auth.clone();
                self.status_message = Some(format!("Создание плейлиста «{title}»..."));
                Task::perform(
                    async move {
                        client
                            .create_playlist(&title)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Message::PlaylistCreated,
                )
            }
            Message::PlaylistCreated(result) => match result {
                Ok(_new_id) => {
                    self.new_playlist_title.clear();
                    self.is_loading_playlists = true;
                    self.status_message = Some(String::from("Плейлист создан"));
                    self.fetch_playlists_task()
                }
                Err(err) => {
                    self.status_message = Some(format!("Ошибка создания плейлиста: {err}"));
                    Task::none()
                }
            },
            Message::RemoveTrackFromPlaylist(idx) => {
                self.close_track_menu();
                let (Some(playlist), Some(track)) = (
                    self.opened_playlist.as_ref(),
                    self.opened_playlist_tracks.get(idx),
                ) else {
                    return Task::none();
                };
                if track.set_video_id.is_empty() {
                    self.status_message = Some(String::from(
                        "Не найден set_video_id для удаления этого трека",
                    ));
                    return Task::none();
                }
                let playlist_id = playlist.id.clone();
                let video_id = track.video_id.clone();
                let set_video_id = track.set_video_id.clone();
                // Optimistically remove from UI list right away
                self.opened_playlist_tracks.remove(idx);
                let updated_count = self.opened_playlist_tracks.len() as u32;
                if let Some(playlist) = self.opened_playlist.as_mut() {
                    playlist.track_count = Some(updated_count);
                }
                if let Some(playlist) =
                    self.user_playlists.iter_mut().find(|p| p.id == playlist_id)
                {
                    playlist.track_count = Some(updated_count);
                }

                let client = self.ytm_auth.clone();
                Task::perform(
                    async move {
                        let result = client
                            .remove_track_from_playlist(&playlist_id, &video_id, &set_video_id)
                            .await
                            .map_err(|e| e.to_string());
                        (playlist_id, result)
                    },
                    |(playlist_id, result)| Message::TrackRemovedFromPlaylist {
                        playlist_id,
                        result,
                    },
                )
            }
            Message::TrackRemovedFromPlaylist {
                playlist_id,
                result,
            } => {
                match result {
                    Ok(()) => {
                        self.status_message = Some(String::from("Трек удалён из плейлиста"));
                        return self.fetch_playlists_task();
                    }
                    Err(err) => {
                        self.status_message =
                            Some(format!("Ошибка удаления трека: {err}"));
                        if self
                            .opened_playlist
                            .as_ref()
                            .is_some_and(|p| p.id == playlist_id)
                        {
                            return self.fetch_playlist_tracks_task(&playlist_id);
                        }
                    }
                }
                Task::none()
            }
            Message::StreamResolved { track_id, result } => {
                let is_pending = self
                    .pending_track
                    .as_ref()
                    .is_some_and(|t| t.id == track_id);
                if !is_pending {
                    return Task::none();
                }

                match result {
                    Ok(ResolvedStream::Url(stream_url)) => {
                        let _ = self.audio_cmd_tx.try_send(AudioCommand::PlayUrl {
                            track_id,
                            url: stream_url,
                        });
                        let _ = self
                            .audio_cmd_tx
                            .try_send(AudioCommand::SetVolume(self.volume));
                    }
                    Ok(ResolvedStream::LocalFile(path)) => {
                        let _ = self.audio_cmd_tx.try_send(AudioCommand::PlayFile {
                            track_id,
                            path,
                        });
                        let _ = self
                            .audio_cmd_tx
                            .try_send(AudioCommand::SetVolume(self.volume));
                    }
                    Err(err) => {
                        return self.retry_or_skip_pending_track(format!("Stream error: {err}"));
                    }
                }
                Task::none()
            }
            Message::PreloadStreamResolved { track_id, result } => {
                if self.in_flight_preload_id.as_deref() != Some(track_id.as_str()) {
                    return Task::none();
                }
                if self.pending_track.is_some() {
                    self.in_flight_preload_id = None;
                    return Task::none();
                }
                match result {
                    Ok(Some(url)) => {
                        let _ = self
                            .audio_cmd_tx
                            .try_send(AudioCommand::PreloadUrl { track_id, url });
                    }
                    Ok(None) => {}
                    Err(_) => {
                        self.in_flight_preload_id = None;
                    }
                }
                Task::none()
            }
            Message::LyricsLoaded { track_id, lyrics } => {
                if self
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == track_id)
                {
                    self.lyrics = lyrics;
                    self.last_active_lyric_idx = None;
                    return self.sync_lyrics_scroll();
                }
                if self
                    .pending_track
                    .as_ref()
                    .is_some_and(|t| t.id == track_id)
                {
                    self.pending_lyrics = Some((track_id, lyrics));
                }
                Task::none()
            }
            Message::CoverLoaded { track_id, handle } => {
                self.in_flight_covers.remove(&track_id);
                if let Some(handle) = handle {
                    self.insert_thumbnail(track_id, handle);
                }
                Task::none()
            }
            Message::TrackVisualsLoaded {
                track_id,
                hq_cover,
                thumbnail,
                ambient_bg,
            } => {
                if let Some(thumb) = thumbnail {
                    if !self.thumbnails.contains_key(&track_id) {
                        self.insert_thumbnail(track_id.clone(), thumb);
                    }
                }
                if self
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == track_id)
                {
                    self.current_track_hq_cover = hq_cover;
                    if let Some(bg) = ambient_bg {
                        self.start_ambient_crossfade(bg);
                    }
                } else if self
                    .pending_track
                    .as_ref()
                    .is_some_and(|t| t.id == track_id)
                {
                    self.pending_hq_cover = Some((track_id.clone(), hq_cover));
                    self.pending_ambient_bg = Some((track_id, ambient_bg));
                }
                Task::none()
            }
            Message::TogglePause => {
                self.set_paused(!self.is_paused);
                Task::none()
            }
            Message::NextTrack => self.play_next(true),
            Message::PrevTrack => self.play_prev(),
            Message::ToggleShuffle => self.toggle_shuffle(),
            Message::CycleRepeatMode => {
                self.repeat_mode = self.repeat_mode.next();
                self.schedule_next_track_preload()
            }
            Message::SeekChanged(seconds) => {
                let target = Duration::from_secs_f32(seconds.max(0.0));
                self.seek_to(target)
            }
            Message::SeekTo(target) => self.seek_to(target),
            Message::VolumeChanged(vol) => {
                self.volume = vol.clamp(0.0, 1.0);
                let _ = self
                    .audio_cmd_tx
                    .try_send(AudioCommand::SetVolume(self.volume));
                Task::none()
            }
            Message::SwitchScreen(screen) => {
                self.close_track_menu();
                self.set_screen(screen);
                self.last_scroll_window = None;
                match screen {
                    Screen::NowPlaying => {
                        self.last_active_lyric_idx = None;
                        let lyrics_task = self.sync_lyrics_scroll();
                        if self.right_panel_tab == RightPanelTab::Queue {
                            return Task::batch([
                                lyrics_task,
                                self.prefetch_initial_covers_for_list(ScrollList::Queue),
                            ]);
                        }
                        lyrics_task
                    }
                    Screen::Search => {
                        let list = if self.search_results.is_empty() && !self.history.is_empty() {
                            ScrollList::History
                        } else {
                            ScrollList::Search
                        };
                        self.prefetch_initial_covers_for_list(list)
                    }
                    Screen::Library => {
                        if !self.ytm_auth.is_authenticated() {
                            self.show_auth_screen = true;
                            return Task::none();
                        }
                        let list = if self.is_discover_mix_open {
                            ScrollList::DiscoverMix
                        } else if self.opened_playlist.is_some() {
                            ScrollList::OpenedPlaylist
                        } else {
                            ScrollList::Playlists
                        };
                        self.prefetch_initial_covers_for_list(list)
                    }
                }
            }
            Message::SwitchRightTab(tab) => {
                self.set_right_tab(tab);
                self.last_scroll_window = None;
                if tab == RightPanelTab::Lyrics {
                    self.last_active_lyric_idx = None;
                    return self.sync_lyrics_scroll();
                }
                self.prefetch_initial_covers_for_list(ScrollList::Queue)
            }
            Message::ListScrolled {
                list,
                offset_y,
                viewport_h,
                content_h,
            } => self.handle_list_scrolled(list, offset_y, viewport_h, content_h),
            Message::WindowResized(size) => {
                self.window_size = size;
                if let Some(id) = self.window_id {
                    window::get_maximized(id).map(Message::WindowMaximizedChanged)
                } else {
                    Task::none()
                }
            }
            Message::WindowMaximizedChanged(maximized) => {
                self.is_maximized = maximized;
                Task::none()
            }
            Message::DragWindow => match self.window_id {
                Some(id) => window::drag(id),
                None => window::get_latest().and_then(window::drag),
            },
            Message::MinimizeWindow => match self.window_id {
                Some(id) => window::minimize(id, true),
                None => window::get_latest().and_then(|id| window::minimize(id, true)),
            },
            Message::ToggleMaximizeWindow => {
                self.is_maximized = !self.is_maximized;
                match self.window_id {
                    Some(id) => window::toggle_maximize(id),
                    None => window::get_latest().and_then(window::toggle_maximize),
                }
            }
            Message::CloseWindow => {
                if self.tray.is_some() {
                    self.hide_to_tray(self.window_id)
                } else {
                    self.discord_rpc.shutdown();
                    match self.window_id {
                        Some(id) => window::close(id),
                        None => iced::exit(),
                    }
                }
            }
            Message::CloseRequested(id) => {
                self.window_id = Some(id);
                if self.tray.is_some() {
                    self.hide_to_tray(Some(id))
                } else {
                    self.discord_rpc.shutdown();
                    window::close(id)
                }
            }
            Message::AnimationTick(now) => self.handle_animation_tick(now),
            Message::Tray(event) => self.handle_tray_event(event),
            Message::ShowExistingWindow => self.restore_from_tray(),
            Message::FocusWindowHandle(hwnd) => {
                if let Some(hwnd) = hwnd {
                    bring_hwnd_to_front(hwnd);
                }
                self.window_id
                    .map(window::gain_focus)
                    .unwrap_or_else(Task::none)
            }
            Message::ToggleSettings => {
                self.close_track_menu();
                self.show_settings = !self.show_settings;
                Task::none()
            }
            Message::CloseSettings => {
                self.show_settings = false;
                Task::none()
            }
            Message::ToggleDiscordRpc(enabled) => {
                self.config.discord_rpc_enabled = enabled;
                config::save_config_async(&self.config);
                self.discord_rpc
                    .send(DiscordRpcEvent::ToggleEnabled(enabled));
                Task::none()
            }
            Message::Noop => Task::none(),
            Message::Audio(event) => match event {
                AudioEvent::TrackStarted(track_id) => self.promote_pending_track(&track_id),
                AudioEvent::Progress {
                    position,
                    is_paused,
                } => {
                    if self.current_track.is_none() || self.pending_track.is_some() {
                        return Task::none();
                    }
                    let paused_changed = self.is_paused != is_paused;
                    self.position = position;
                    self.is_paused = is_paused;

                    let secs = position.as_secs();
                    if paused_changed {
                        if is_paused {
                            self.discord_rpc.send(DiscordRpcEvent::PlaybackPaused);
                        } else if let Some(track) = &self.current_track {
                            self.discord_rpc.send(DiscordRpcEvent::PlaybackResumed {
                                elapsed_secs: secs,
                                duration_secs: track.duration_sec,
                            });
                        }
                    }
                    if paused_changed || secs != self.last_smtc_sync_secs {
                        self.last_smtc_sync_secs = secs;
                        if let Some(controls) = self.media_controls.as_mut() {
                            if self.current_track.is_some() {
                                controls.set_playback(is_paused, position);
                            }
                        }
                    }

                    self.sync_lyrics_scroll()
                }
                AudioEvent::TrackFinished => self.handle_track_finished(),
                AudioEvent::LoadError { track_id, error } => {
                    if self
                        .pending_track
                        .as_ref()
                        .is_some_and(|t| t.id == track_id)
                    {
                        self.retry_or_skip_pending_track(format!("Audio error: {error}"))
                    } else {
                        Task::none()
                    }
                }
                AudioEvent::Error(err) => {
                    self.status_message = Some(format!("Audio error: {err}"));
                    Task::none()
                }
            },
            Message::MediaControl(event) => self.handle_media_control(event),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        ui::view::view(self)
    }

    fn active_input_id(&self) -> text_input::Id {
        match self.active_input {
            ActiveInput::Search => ui::view::search_input_id(),
            ActiveInput::Cookie => ui::view::cookie_input_id(),
            ActiveInput::NewPlaylist => ui::view::new_playlist_input_id(),
        }
    }

    fn active_input_value(&self) -> &str {
        match self.active_input {
            ActiveInput::Search => &self.search_query,
            ActiveInput::Cookie => &self.cookie_input,
            ActiveInput::NewPlaylist => &self.new_playlist_title,
        }
    }

    fn active_input_value_mut(&mut self) -> &mut String {
        match self.active_input {
            ActiveInput::Search => &mut self.search_query,
            ActiveInput::Cookie => &mut self.cookie_input,
            ActiveInput::NewPlaylist => &mut self.new_playlist_title,
        }
    }

    fn fetch_library_sync_task(&self) -> Task<Message> {
        Task::batch([
            self.fetch_playlists_task(),
            self.fetch_discover_mix_task(),
        ])
    }

    fn fetch_playlists_task(&self) -> Task<Message> {
        let client = self.ytm_auth.clone();
        Task::perform(
            async move { client.fetch_user_playlists().await.map_err(|e| e.to_string()) },
            Message::PlaylistsLoaded,
        )
    }

    fn fetch_discover_mix_task(&self) -> Task<Message> {
        let client = self.ytm_auth.clone();
        Task::perform(
            async move { client.fetch_discover_mix().await.map_err(|e| e.to_string()) },
            Message::DiscoverMixLoaded,
        )
    }

    fn fetch_playlist_tracks_task(&self, playlist_id: &str) -> Task<Message> {
        let client = self.ytm_auth.clone();
        let pid = playlist_id.to_owned();
        Task::perform(
            async move {
                let res = client
                    .fetch_playlist_tracks(&pid)
                    .await
                    .map_err(|e| e.to_string());
                (pid, res)
            },
            |(playlist_id, result)| Message::PlaylistTracksLoaded {
                playlist_id,
                result,
            },
        )
    }

    fn set_paused(&mut self, paused: bool) {
        let Some(track) = self.current_track.as_ref() else {
            return;
        };
        if paused {
            let _ = self.audio_cmd_tx.try_send(AudioCommand::Pause);
            self.discord_rpc.send(DiscordRpcEvent::PlaybackPaused);
        } else {
            let _ = self.audio_cmd_tx.try_send(AudioCommand::Resume);
            self.discord_rpc.send(DiscordRpcEvent::PlaybackResumed {
                elapsed_secs: self.position.as_secs(),
                duration_secs: track.duration_sec,
            });
        }
        self.is_paused = paused;
        if let Some(controls) = self.media_controls.as_mut() {
            controls.set_playback(paused, self.position);
        }
    }

    fn enqueue_priority(&mut self, track: Track) {
        self.status_message = Some(format!("Далее в очереди: {} - {}", track.artist, track.title));
        self.priority_queue.push_back(track);
    }

    fn set_context_queue(
        &mut self,
        tracks: Vec<Track>,
        selected_index: Option<usize>,
    ) -> Option<Track> {
        self.original_context_queue = tracks.clone();
        if !self.shuffle_enabled {
            self.context_queue = tracks;
            self.context_index = selected_index.filter(|&i| i < self.context_queue.len());
        } else {
            let mut shuffled = tracks;
            let seed = next_entropy_seed();
            if let Some(idx) = selected_index.filter(|&i| i < shuffled.len()) {
                shuffled.swap(0, idx);
                shuffle_slice(&mut shuffled[1..], seed);
                self.context_queue = shuffled;
                self.context_index = Some(0);
            } else {
                shuffle_slice(&mut shuffled, seed);
                self.context_queue = shuffled;
                self.context_index = (!self.context_queue.is_empty()).then_some(0);
            }
        }
        self.context_index
            .and_then(|i| self.context_queue.get(i).cloned())
    }

    fn toggle_shuffle(&mut self) -> Task<Message> {
        self.shuffle_enabled = !self.shuffle_enabled;
        if self.shuffle_enabled {
            if self.original_context_queue.is_empty() && !self.context_queue.is_empty() {
                self.original_context_queue = self.context_queue.clone();
            }
            let seed = next_entropy_seed();
            if let Some(cur_idx) = self.context_index.filter(|&i| i < self.context_queue.len()) {
                self.context_queue.swap(0, cur_idx);
                shuffle_slice(&mut self.context_queue[1..], seed);
                self.context_index = Some(0);
            } else {
                shuffle_slice(&mut self.context_queue, seed);
            }
        } else if !self.original_context_queue.is_empty() {
            let active_id = self
                .context_index
                .and_then(|i| self.context_queue.get(i))
                .map(|t| t.id.clone())
                .or_else(|| {
                    self.pending_track
                        .as_ref()
                        .or(self.current_track.as_ref())
                        .map(|t| t.id.clone())
                });
            self.context_queue = self.original_context_queue.clone();
            self.context_index =
                active_id.and_then(|id| self.context_queue.iter().position(|t| t.id == id));
        }

        Task::batch([
            self.refresh_queue_covers_if_visible(),
            self.schedule_next_track_preload(),
        ])
    }

    fn handle_track_finished(&mut self) -> Task<Message> {
        if self.repeat_mode == RepeatMode::One {
            if let Some(track) = self.current_track.clone() {
                return self.start_track(track);
            }
        }
        self.play_next(self.repeat_mode == RepeatMode::All)
    }

    fn play_next(&mut self, wrap_context: bool) -> Task<Message> {
        if let Some(track) = take_next_track(
            &mut self.priority_queue,
            &self.context_queue,
            &mut self.context_index,
            wrap_context,
        ) {
            return self.start_track(track);
        }

        self.is_paused = true;
        self.discord_rpc.send(DiscordRpcEvent::PlaybackStopped);
        if let Some(controls) = self.media_controls.as_mut() {
            if self.current_track.is_some() {
                controls.set_playback(true, self.position);
            }
        }
        Task::none()
    }

    fn play_prev(&mut self) -> Task<Message> {
        if self.context_queue.is_empty() {
            return Task::none();
        }
        let len = self.context_queue.len() as isize;
        let current = self.context_index.unwrap_or(0) as isize;
        let prev_idx = (current - 1).rem_euclid(len) as usize;
        self.context_index = Some(prev_idx);
        let track = self.context_queue[prev_idx].clone();
        self.start_track(track)
    }

    fn handle_media_control(&mut self, event: MediaControlEvent) -> Task<Message> {
        match event {
            MediaControlEvent::Play => {
                if self.is_paused {
                    self.set_paused(false);
                }
                Task::none()
            }
            MediaControlEvent::Pause => {
                if !self.is_paused {
                    self.set_paused(true);
                }
                Task::none()
            }
            MediaControlEvent::Toggle => {
                self.set_paused(!self.is_paused);
                Task::none()
            }
            MediaControlEvent::Next => self.play_next(true),
            MediaControlEvent::Previous => self.play_prev(),
            MediaControlEvent::Stop => {
                let _ = self.audio_cmd_tx.try_send(AudioCommand::Stop);
                self.is_paused = true;
                self.position = Duration::ZERO;
                self.discord_rpc.send(DiscordRpcEvent::PlaybackStopped);
                if let Some(controls) = self.media_controls.as_mut() {
                    controls.set_stopped();
                }
                Task::none()
            }
            MediaControlEvent::SetPosition(MediaPosition(pos)) => self.seek_to(pos),
            MediaControlEvent::SeekBy(direction, offset) => {
                let target = match direction {
                    SeekDirection::Forward => self.position.saturating_add(offset),
                    SeekDirection::Backward => self.position.saturating_sub(offset),
                };
                self.seek_to(target)
            }
            MediaControlEvent::SetVolume(vol) => {
                self.volume = (vol as f32).clamp(0.0, 1.0);
                let _ = self
                    .audio_cmd_tx
                    .try_send(AudioCommand::SetVolume(self.volume));
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn seek_to(&mut self, target: Duration) -> Task<Message> {
        let Some(track) = &self.current_track else {
            return Task::none();
        };
        let clamped = if track.duration_sec > 0 {
            target.min(Duration::from_secs(track.duration_sec))
        } else {
            target
        };
        self.position = clamped;
        let _ = self.audio_cmd_tx.try_send(AudioCommand::Seek(clamped));
        self.discord_rpc.send(DiscordRpcEvent::TrackSeeked {
            elapsed_secs: clamped.as_secs(),
            duration_secs: track.duration_sec,
        });
        if let Some(controls) = self.media_controls.as_mut() {
            controls.set_playback(self.is_paused, clamped);
        }
        self.sync_lyrics_scroll()
    }

    fn hide_to_tray(&mut self, id: Option<window::Id>) -> Task<Message> {
        self.close_track_menu();
        self.is_hidden_to_tray = true;
        self.last_frame_at = None;
        match id {
            Some(wid) => window::change_mode(wid, window::Mode::Hidden),
            None => window::get_latest().and_then(|wid| window::change_mode(wid, window::Mode::Hidden)),
        }
    }

    fn restore_from_tray(&mut self) -> Task<Message> {
        let was_hidden = self.is_hidden_to_tray;
        self.is_hidden_to_tray = false;
        self.last_frame_at = None;

        let activate = move |wid: window::Id| {
            let mut tasks = Vec::with_capacity(4);
            if was_hidden {
                tasks.push(window::change_mode(wid, window::Mode::Windowed));
            }
            #[cfg(not(target_os = "windows"))]
            tasks.push(window::minimize(wid, false));
            tasks.push(window::run_with_handle(wid, |handle| {
                Message::FocusWindowHandle(extract_win32_hwnd(&handle))
            }));
            tasks.push(window::gain_focus(wid));
            Task::batch(tasks)
        };

        match self.window_id {
            Some(wid) => activate(wid),
            None => window::get_latest().and_then(activate),
        }
    }

    fn handle_tray_event(&mut self, event: TrayEvent) -> Task<Message> {
        match event {
            TrayEvent::Restore => self.restore_from_tray(),
            TrayEvent::TogglePause => {
                self.set_paused(!self.is_paused);
                Task::none()
            }
            TrayEvent::NextTrack => self.play_next(true),
            TrayEvent::Exit => {
                let _ = self.audio_cmd_tx.try_send(AudioCommand::Stop);
                self.discord_rpc.shutdown();
                self.tray.take();
                iced::exit()
            }
        }
    }

    fn sync_lyrics_scroll(&mut self) -> Task<Message> {
        if self.is_hidden_to_tray
            || self.screen != Screen::NowPlaying
            || self.right_panel_tab != RightPanelTab::Lyrics
        {
            return Task::none();
        }
        let Some(data) = &self.lyrics else {
            return Task::none();
        };
        if !data.is_synced || data.lines.is_empty() {
            return Task::none();
        }

        let active_idx = lyrics::find_active_line_index(&data.lines, self.position);
        if self.last_active_lyric_idx == Some(active_idx) {
            return Task::none();
        }
        self.prev_active_lyric_idx = self.last_active_lyric_idx;
        self.last_active_lyric_idx = Some(active_idx);

        let y = if data.lines.len() <= 1 {
            0.0
        } else {
            (active_idx as f32 / (data.lines.len() - 1) as f32).clamp(0.0, 1.0)
        };

        self.lyrics_scroll_target = y;
        self.active_line_progress = 0.0;
        self.last_frame_at = None;
        Task::none()
    }

    fn close_track_menu(&mut self) {
        self.active_menu_track = None;
        self.active_menu_playlist_index = None;
        self.menu_playlist_submenu = false;
    }

    fn set_screen(&mut self, screen: Screen) {
        if self.screen == screen {
            return;
        }
        self.prev_screen = Some(self.screen);
        self.screen = screen;
        self.screen_anim_progress = 0.0;
        self.last_frame_at = None;
    }

    fn set_right_tab(&mut self, tab: RightPanelTab) {
        if self.right_panel_tab == tab {
            return;
        }
        self.prev_right_tab = Some(self.right_panel_tab);
        self.right_panel_tab = tab;
        self.right_tab_anim_progress = 0.0;
        self.last_frame_at = None;
    }

    fn is_lyrics_animating(&self) -> bool {
        self.screen == Screen::NowPlaying
            && self.right_panel_tab == RightPanelTab::Lyrics
            && (self.active_line_progress < 1.0
                || (self.lyrics_scroll_target - self.lyrics_scroll_current).abs() > 0.0005)
    }

    fn is_animating(&self) -> bool {
        if self.is_hidden_to_tray {
            return false;
        }
        self.bg_fade < 1.0
            || self.prev_ambient_bg.is_some()
            || self.screen_anim_progress < 1.0
            || self.prev_screen.is_some()
            || self.right_tab_anim_progress < 1.0
            || self.prev_right_tab.is_some()
            || self.is_lyrics_animating()
    }

    fn handle_animation_tick(&mut self, now: Instant) -> Task<Message> {
        let dt = self.last_frame_at.map_or(1.0 / 60.0, |prev| {
            now.saturating_duration_since(prev)
                .as_secs_f32()
                .clamp(0.001, 0.05)
        });
        self.last_frame_at = Some(now);

        advance_bg_fade(&mut self.prev_ambient_bg, &mut self.bg_fade, dt);
        advance_tab_animation(&mut self.prev_screen, &mut self.screen_anim_progress, dt);
        advance_tab_animation(
            &mut self.prev_right_tab,
            &mut self.right_tab_anim_progress,
            dt,
        );

        let scroll_task = if self.is_lyrics_animating() {
            advance_lyrics_animation(
                &mut self.lyrics_scroll_current,
                self.lyrics_scroll_target,
                &mut self.active_line_progress,
                &mut self.prev_active_lyric_idx,
                dt,
            );
            scrollable::snap_to(
                ui::view::lyrics_scroll_id(),
                RelativeOffset {
                    x: 0.0,
                    y: self.lyrics_scroll_current,
                },
            )
        } else {
            Task::none()
        };

        if !self.is_animating() {
            self.last_frame_at = None;
        }

        scroll_task
    }

    fn clear_pending_track(&mut self) {
        self.pending_track = None;
        self.pending_hq_cover = None;
        self.pending_ambient_bg = None;
        self.pending_lyrics = None;
    }

    fn start_ambient_crossfade(&mut self, bg: image_widget::Handle) {
        self.prev_ambient_bg = self.current_ambient_bg.take();
        self.current_ambient_bg = Some(bg);
        self.bg_fade = 0.0;
        self.last_frame_at = None;
    }

    fn promote_pending_track(&mut self, track_id: &str) -> Task<Message> {
        let Some(pending) = self.pending_track.as_ref() else {
            return Task::none();
        };
        if pending.id != track_id {
            return Task::none();
        }
        let started = self.pending_track.take().expect("checked pending_track");

        if let Some(controls) = self.media_controls.as_mut() {
            controls.set_track(&started);
            controls.set_playback(false, Duration::ZERO);
        }
        if let Some(tray) = self.tray.as_ref() {
            tray.set_tooltip(&format!("noxx music — {} - {}", started.artist, started.title));
        }
        self.discord_rpc.send(DiscordRpcEvent::TrackStarted {
            title: started.title.clone(),
            artist: started.artist.clone(),
            album: started.album.clone(),
            duration_secs: started.duration_sec,
            elapsed_secs: 0,
            cover_url: (!started.thumbnail_url.is_empty()).then(|| started.thumbnail_url.clone()),
        });

        history::record_track(&mut self.history, started.clone());
        history::save_history_async(&self.history);

        self.current_track = Some(started);
        self.position = Duration::ZERO;
        self.is_paused = false;
        self.consecutive_load_errors = 0;
        self.last_active_lyric_idx = None;
        self.prev_active_lyric_idx = None;
        self.lyrics_scroll_current = 0.0;
        self.lyrics_scroll_target = 0.0;
        self.active_line_progress = 1.0;
        self.last_smtc_sync_secs = 0;
        self.status_message = None;

        self.lyrics = match self.pending_lyrics.take() {
            Some((pid, data)) if pid == track_id => data,
            _ => None,
        };

        self.current_track_hq_cover = match self.pending_hq_cover.take() {
            Some((pid, cover)) if pid == track_id => cover,
            _ => None,
        };

        if let Some((pid, Some(bg))) = self.pending_ambient_bg.take() {
            if pid == track_id {
                self.start_ambient_crossfade(bg);
            }
        }

        Task::batch([
            self.sync_lyrics_scroll(),
            self.schedule_next_track_preload(),
        ])
    }

    fn retry_or_skip_pending_track(&mut self, err_msg: String) -> Task<Message> {
        const MAX_SINGLE_TRACK_RETRIES: u8 = 1;

        if self.pending_track_retries < MAX_SINGLE_TRACK_RETRIES {
            if let Some(track) = self.pending_track.as_ref() {
                self.pending_track_retries += 1;
                let id = track.id.clone();
                self.status_message = Some(format!(
                    "Повторная попытка: {} - {}...",
                    track.artist, track.title
                ));
                return Self::resolve_stream_task(id);
            }
        }

        self.handle_track_load_error(err_msg)
    }

    fn resolve_stream_task(id: String) -> Task<Message> {
        Task::perform(
            async move {
                if let Some(cached_path) = audio_cache::get_cached_audio_path(&id).await {
                    return (id, Ok(ResolvedStream::LocalFile(cached_path)));
                }
                let result = ytm::get_audio_stream_url(&id)
                    .await
                    .map(ResolvedStream::Url)
                    .map_err(|e| e.to_string());
                (id, result)
            },
            |(track_id, result)| Message::StreamResolved { track_id, result },
        )
    }

    fn handle_track_load_error(&mut self, err_msg: String) -> Task<Message> {
        self.clear_pending_track();
        self.consecutive_load_errors = self.consecutive_load_errors.saturating_add(1);

        if self.consecutive_load_errors <= MAX_CONSECUTIVE_TRACK_ERRORS {
            if let Some(next_track) = take_next_track(
                &mut self.priority_queue,
                &self.context_queue,
                &mut self.context_index,
                false,
            ) {
                let notice = format!(
                    "Ошибка трека, пропуск → {} - {}...",
                    next_track.artist, next_track.title
                );
                return self.start_track_with_status(next_track, Some(notice));
            }
        }

        self.status_message = Some(err_msg);
        if self.current_track.is_none() {
            self.is_paused = true;
        }
        Task::none()
    }

    fn start_track(&mut self, track: Track) -> Task<Message> {
        self.consecutive_load_errors = 0;
        self.start_track_with_status(track, None)
    }

    fn start_track_with_status(
        &mut self,
        track: Track,
        custom_status: Option<String>,
    ) -> Task<Message> {
        let track_id = track.id.clone();
        let artist = track.artist.clone();
        let title = track.title.clone();
        let duration_sec = track.duration_sec;
        let thumbnail_url = track.thumbnail_url.clone();

        // Keep current_track, HQ cover, and ambient_bg unchanged until AudioEvent::TrackStarted.
        self.pending_track_retries = 0;
        if self.in_flight_preload_id.as_deref() == Some(track_id.as_str()) {
            self.in_flight_preload_id = None;
        }
        self.pending_track = Some(track);
        self.pending_hq_cover = None;
        self.pending_ambient_bg = None;
        self.pending_lyrics = None;
        self.status_message =
            Some(custom_status.unwrap_or_else(|| format!("Загрузка {artist} - {title}...")));

        let stream_task = Self::resolve_stream_task(track_id.clone());

        let lyrics_task = Task::perform(
            {
                let id = track_id.clone();
                async move {
                    let lyrics = lyrics::fetch_lyrics(&artist, &title, duration_sec).await;
                    (id, lyrics)
                }
            },
            |(track_id, lyrics)| Message::LyricsLoaded { track_id, lyrics },
        );

        let needs_thumb = !self.thumbnails.contains_key(&track_id);
        if !needs_thumb {
            self.touch_thumbnail(&track_id);
        }
        let visuals_task = if track_id.is_empty() && thumbnail_url.is_empty() {
            Task::none()
        } else {
            Task::perform(
                fetch_track_visuals(track_id, thumbnail_url, needs_thumb),
                |(track_id, hq_cover, thumbnail, ambient_bg)| Message::TrackVisualsLoaded {
                    track_id,
                    hq_cover,
                    thumbnail,
                    ambient_bg,
                },
            )
        };

        Task::batch([
            stream_task,
            lyrics_task,
            visuals_task,
            self.refresh_queue_covers_if_visible(),
        ])
    }

    fn schedule_next_track_preload(&mut self) -> Task<Message> {
        if self.pending_track.is_some() || self.current_track.is_none() {
            return Task::none();
        }
        let Some(next) = peek_next_track(
            &self.priority_queue,
            &self.context_queue,
            self.context_index,
            self.repeat_mode,
        ) else {
            return Task::none();
        };
        if next.id.is_empty()
            || self.current_track.as_ref().is_some_and(|t| t.id == next.id)
            || self.in_flight_preload_id.as_deref() == Some(next.id.as_str())
        {
            return Task::none();
        }

        let track_id = next.id.clone();
        self.in_flight_preload_id = Some(track_id.clone());

        Task::perform(
            async move {
                if audio_cache::get_cached_audio_path(&track_id).await.is_some() {
                    return (track_id, Ok(None));
                }
                let result = ytm::get_audio_stream_url(&track_id)
                    .await
                    .map(Some)
                    .map_err(|e| e.to_string());
                (track_id, result)
            },
            |(track_id, result)| Message::PreloadStreamResolved { track_id, result },
        )
    }

    fn refresh_queue_covers_if_visible(&mut self) -> Task<Message> {
        if self.last_scroll_window.is_some_and(|(list, _, _)| list == ScrollList::Queue) {
            self.last_scroll_window = None;
        }
        if self.right_panel_tab == RightPanelTab::Queue {
            self.prefetch_initial_covers_for_list(ScrollList::Queue)
        } else {
            Task::none()
        }
    }

    fn touch_thumbnail(&mut self, id: &str) {
        if self.thumbnails.contains_key(id) {
            self.thumbnail_order.retain(|existing| existing != id);
            self.thumbnail_order.push_back(id.to_owned());
        }
    }

    fn insert_thumbnail(&mut self, id: String, handle: image_widget::Handle) {
        let protected_current = self.current_track.as_ref().map(|t| t.id.as_str());
        let protected_pending = self.pending_track.as_ref().map(|t| t.id.as_str());
        insert_thumbnail_bounded(
            &mut self.thumbnails,
            &mut self.thumbnail_order,
            id,
            handle,
            MAX_THUMBNAILS_IN_RAM,
            protected_current,
            protected_pending,
        );
    }

    fn schedule_cover_downloads(&mut self, items: Vec<(String, String)>) -> Task<Message> {
        self.schedule_cover_slice(items.into_iter().take(INITIAL_COVER_PREFETCH))
    }

    fn schedule_cover_slice(
        &mut self,
        items: impl IntoIterator<Item = (String, String)>,
    ) -> Task<Message> {
        let mut tasks = Vec::new();
        for (track_id, url) in items {
            if track_id.is_empty() {
                continue;
            }
            if self.thumbnails.contains_key(&track_id) {
                self.touch_thumbnail(&track_id);
                continue;
            }
            if url.is_empty() {
                continue;
            }
            if self.in_flight_covers.insert(track_id.clone()) {
                tasks.push(Task::perform(
                    fetch_thumbnail_handle(track_id, url),
                    |(track_id, handle)| Message::CoverLoaded { track_id, handle },
                ));
            }
        }

        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    fn prefetch_initial_covers_for_list(&mut self, list: ScrollList) -> Task<Message> {
        let items = self.collect_list_cover_range(list, 0, INITIAL_COVER_PREFETCH);
        self.schedule_cover_slice(items)
    }

    fn handle_list_scrolled(
        &mut self,
        list: ScrollList,
        offset_y: f32,
        viewport_h: f32,
        content_h: f32,
    ) -> Task<Message> {
        let row_count = match list {
            ScrollList::Search => self.search_results.len(),
            ScrollList::History => self.history.len() + 1,
            ScrollList::Playlists => self.user_playlists.len().div_ceil(2) + 1,
            ScrollList::DiscoverMix => self.discover_mix_tracks.len(),
            ScrollList::OpenedPlaylist => self.opened_playlist_tracks.len(),
            ScrollList::Queue => {
                let start_idx = self.context_index.map_or(0, |i| i + 1);
                let upcoming_len = self.context_queue.len().saturating_sub(start_idx);
                let rendered_upcoming = upcoming_len.min(MAX_QUEUE_DISPLAY);
                let prio_rows = self.priority_queue.len().max(1);
                let ctx_rows =
                    rendered_upcoming.max(1) + usize::from(upcoming_len > MAX_QUEUE_DISPLAY);
                // +2 section headers + 1 spacer between sections
                prio_rows + ctx_rows + 3
            }
        };

        let Some((row_start, row_end)) =
            visible_item_range(row_count, offset_y, viewport_h, content_h)
        else {
            return Task::none();
        };

        let (item_start, item_end) = match list {
            ScrollList::History => {
                let total = self.history.len();
                (row_start.saturating_sub(1).min(total), row_end.min(total))
            }
            ScrollList::Playlists => {
                let total_playlists = self.user_playlists.len();
                let start = row_start.saturating_sub(1).saturating_mul(2).min(total_playlists);
                let end = row_end.saturating_sub(1).saturating_mul(2).min(total_playlists);
                (start, end)
            }
            ScrollList::Queue => {
                let header_offset = if self.priority_queue.is_empty() { 4 } else { 3 };
                let start = row_start.saturating_sub(header_offset);
                let end = row_end;
                (start, end)
            }
            _ => (row_start, row_end),
        };

        if self.last_scroll_window == Some((list, item_start, item_end)) {
            return Task::none();
        }
        self.last_scroll_window = Some((list, item_start, item_end));

        let items = self.collect_list_cover_range(list, item_start, item_end);
        self.schedule_cover_slice(items)
    }

    fn collect_list_cover_range(
        &self,
        list: ScrollList,
        start: usize,
        end: usize,
    ) -> Vec<(String, String)> {
        match list {
            ScrollList::Search => {
                let end = end.min(self.search_results.len());
                if start >= end {
                    return Vec::new();
                }
                self.search_results[start..end]
                    .iter()
                    .map(|t| (t.id.clone(), t.thumbnail_url.clone()))
                    .collect()
            }
            ScrollList::History => {
                let end = end.min(self.history.len());
                if start >= end {
                    return Vec::new();
                }
                self.history[start..end]
                    .iter()
                    .map(|t| (t.id.clone(), t.thumbnail_url.clone()))
                    .collect()
            }
            ScrollList::Playlists => {
                let mut out = Vec::new();
                if start == 0 {
                    if let Some(mix) = &self.discover_mix {
                        out.push((mix.id.clone(), mix.thumbnail_url.clone()));
                    }
                }
                let end = end.min(self.user_playlists.len());
                if start < end {
                    for p in &self.user_playlists[start..end] {
                        out.push((p.id.clone(), p.thumbnail_url.clone()));
                    }
                }
                out
            }
            ScrollList::DiscoverMix => {
                let end = end.min(self.discover_mix_tracks.len());
                if start >= end {
                    return Vec::new();
                }
                self.discover_mix_tracks[start..end]
                    .iter()
                    .map(|t| (t.video_id.clone(), t.thumbnail_url.clone()))
                    .collect()
            }
            ScrollList::OpenedPlaylist => {
                let end = end.min(self.opened_playlist_tracks.len());
                if start >= end {
                    return Vec::new();
                }
                self.opened_playlist_tracks[start..end]
                    .iter()
                    .map(|t| (t.video_id.clone(), t.thumbnail_url.clone()))
                    .collect()
            }
            ScrollList::Queue => {
                let ctx_start = self.context_index.map_or(0, |i| i + 1);
                let upcoming = self.context_queue.get(ctx_start..).unwrap_or(&[]);
                let total = self.priority_queue.len() + upcoming.len();
                let end = end.min(total);
                if start >= end {
                    return Vec::new();
                }
                self.priority_queue
                    .iter()
                    .chain(upcoming.iter())
                    .skip(start)
                    .take(end - start)
                    .map(|t| (t.id.clone(), t.thumbnail_url.clone()))
                    .collect()
            }
        }
    }
}

fn channel_subscription<E, F>(
    id: &'static str,
    rx_holder: Arc<Mutex<Option<mpsc::Receiver<E>>>>,
    map_event: F,
) -> Subscription<Message>
where
    E: Send + 'static,
    F: Fn(E) -> Message + Send + Sync + 'static,
{
    Subscription::run_with_id(
        id,
        stream::channel(32, move |mut output| async move {
            let maybe_rx = rx_holder.lock().ok().and_then(|mut guard| guard.take());
            let Some(mut rx) = maybe_rx else {
                std::future::pending::<()>().await;
                return;
            };

            while let Some(event) = rx.recv().await {
                if output.send(map_event(event)).await.is_err() {
                    break;
                }
            }
        }),
    )
}

fn extract_win32_hwnd(handle: &window::raw_window_handle::WindowHandle<'_>) -> Option<usize> {
    #[cfg(target_os = "windows")]
    {
        use window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(raw) = handle.window_handle() {
            if let RawWindowHandle::Win32(win32) = raw.as_raw() {
                return Some(win32.hwnd.get() as usize);
            }
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = handle;
        None
    }
}

fn bring_hwnd_to_front(hwnd_raw: usize) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{
                IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
            },
        };
        if hwnd_raw == 0 {
            return;
        }
        let hwnd = hwnd_raw as HWND;
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else if IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd_raw;
    }
}

#[cfg(test)]
fn image_handle_bytes(handle: &image_widget::Handle) -> usize {
    match handle {
        image_widget::Handle::Rgba { pixels, .. } => pixels.len(),
        image_widget::Handle::Bytes(_, bytes) => bytes.len(),
        image_widget::Handle::Path(_, _) => 0,
    }
}

fn insert_thumbnail_bounded(
    thumbnails: &mut HashMap<String, image_widget::Handle>,
    order: &mut VecDeque<String>,
    id: String,
    handle: image_widget::Handle,
    max_items: usize,
    protected_current: Option<&str>,
    protected_pending: Option<&str>,
) {
    if thumbnails.contains_key(&id) {
        order.retain(|existing| existing != &id);
    }
    thumbnails.insert(id.clone(), handle);
    order.push_back(id);

    let mut attempts = 0;
    let max_attempts = order.len();
    while thumbnails.len() > max_items && attempts < max_attempts {
        attempts += 1;
        let Some(candidate) = order.pop_front() else {
            break;
        };
        let is_protected = protected_current.is_some_and(|p| p == candidate)
            || protected_pending.is_some_and(|p| p == candidate);
        if is_protected {
            order.push_back(candidate);
        } else {
            thumbnails.remove(&candidate);
        }
    }
}

fn visible_item_range(
    item_count: usize,
    offset_y: f32,
    viewport_h: f32,
    content_h: f32,
) -> Option<(usize, usize)> {
    if item_count == 0 || content_h <= 0.0 || viewport_h <= 0.0 {
        return None;
    }

    let row_h = (content_h / item_count as f32).max(1.0);
    let clamped_offset = offset_y.max(0.0);
    let first_visible = (clamped_offset / row_h).floor() as usize;
    let visible_rows = (viewport_h / row_h).ceil() as usize + 1;

    let start = first_visible.saturating_sub(SCROLL_BUFFER_ABOVE);
    let end = first_visible
        .saturating_add(visible_rows)
        .saturating_add(SCROLL_BUFFER_BELOW)
        .min(item_count);

    (start < end).then_some((start, end))
}

fn list_thumbnail_rgba_from_image(img: &image::DynamicImage) -> Vec<u8> {
    let (w, h) = (img.width(), img.height());
    let side = w.min(h).max(1);
    let x = w.saturating_sub(side) / 2;
    let y = h.saturating_sub(side) / 2;
    let square = img.crop_imm(x, y, side, side);
    square
        .resize_exact(
            LIST_THUMBNAIL_SIZE,
            LIST_THUMBNAIL_SIZE,
            FilterType::Triangle,
        )
        .to_rgba8()
        .into_raw()
}

fn list_thumbnail_from_image(img: &image::DynamicImage) -> image_widget::Handle {
    image_widget::Handle::from_rgba(
        LIST_THUMBNAIL_SIZE,
        LIST_THUMBNAIL_SIZE,
        list_thumbnail_rgba_from_image(img),
    )
}

fn hq_cover_from_image(img: &image::DynamicImage) -> image_widget::Handle {
    let rgba = if img.width() > MAX_HQ_COVER_DIMENSION || img.height() > MAX_HQ_COVER_DIMENSION {
        img.resize(
            MAX_HQ_COVER_DIMENSION,
            MAX_HQ_COVER_DIMENSION,
            FilterType::Triangle,
        )
        .to_rgba8()
    } else {
        img.to_rgba8()
    };
    let (width, height) = rgba.dimensions();
    image_widget::Handle::from_rgba(width, height, rgba.into_raw())
}

#[cfg(test)]
fn decode_list_thumbnail_handle(bytes: &[u8]) -> Option<image_widget::Handle> {
    let img = image::load_from_memory(bytes).ok()?;
    Some(list_thumbnail_from_image(&img))
}

#[cfg(test)]
fn decode_hq_cover_handle(bytes: &[u8]) -> Option<image_widget::Handle> {
    let img = image::load_from_memory(bytes).ok()?;
    Some(hq_cover_from_image(&img))
}

async fn fetch_thumbnail_handle(
    track_id: String,
    url: String,
) -> (String, Option<image_widget::Handle>) {
    if let Some(rgba) = cover_cache::load_cached_thumbnail(&track_id, LIST_THUMBNAIL_SIZE).await {
        return (
            track_id,
            Some(image_widget::Handle::from_rgba(
                LIST_THUMBNAIL_SIZE,
                LIST_THUMBNAIL_SIZE,
                rgba,
            )),
        );
    }

    let Ok(_permit) = DECODE_SEMAPHORE.acquire().await else {
        return (track_id, None);
    };
    let Ok(bytes) = cover_cache::get_or_download_cover_bytes(&track_id, &url).await else {
        return (track_id, None);
    };

    let decoded_rgba = tokio::task::spawn_blocking(move || {
        let img = image::load_from_memory(&bytes).ok()?;
        drop(bytes);
        Some(list_thumbnail_rgba_from_image(&img))
    })
    .await
    .ok()
    .flatten();

    let Some(rgba) = decoded_rgba else {
        return (track_id, None);
    };

    let _ = cover_cache::save_cached_thumbnail(&track_id, LIST_THUMBNAIL_SIZE, &rgba).await;

    (
        track_id,
        Some(image_widget::Handle::from_rgba(
            LIST_THUMBNAIL_SIZE,
            LIST_THUMBNAIL_SIZE,
            rgba,
        )),
    )
}

async fn fetch_track_visuals(
    track_id: String,
    url: String,
    need_thumb: bool,
) -> (
    String,
    Option<image_widget::Handle>,
    Option<image_widget::Handle>,
    Option<image_widget::Handle>,
) {
    let Ok(bytes) = cover_cache::get_or_download_cover_bytes(&track_id, &url).await else {
        return (track_id, None, None, None);
    };

    let (hq_cover, thumb, ambient) = tokio::task::spawn_blocking(move || {
        let Ok(img) = image::load_from_memory(&bytes) else {
            return (None, None, None);
        };
        drop(bytes);
        let hq = Some(hq_cover_from_image(&img));
        let thumb = need_thumb.then(|| list_thumbnail_from_image(&img));
        let ambient = Some(theme::generate_ambient_bg_from_image(&img));
        (hq, thumb, ambient)
    })
    .await
    .unwrap_or((None, None, None));

    (track_id, hq_cover, thumb, ambient)
}

fn advance_tab_animation<T>(prev: &mut Option<T>, progress: &mut f32, dt_secs: f32) {
    if *progress < 1.0 {
        *progress = (*progress + dt_secs / TAB_ANIM_DURATION_SECS).min(1.0);
        if *progress >= 1.0 {
            *prev = None;
        }
    } else if prev.is_some() {
        *prev = None;
    }
}

fn advance_bg_fade(
    prev_ambient_bg: &mut Option<image_widget::Handle>,
    bg_fade: &mut f32,
    dt_secs: f32,
) {
    if *bg_fade < 1.0 {
        *bg_fade = (*bg_fade + dt_secs / BG_FADE_DURATION_SECS).min(1.0);
        if *bg_fade >= 1.0 {
            *prev_ambient_bg = None;
        }
    }
}

fn advance_lyrics_animation(
    scroll_current: &mut f32,
    scroll_target: f32,
    active_line_progress: &mut f32,
    prev_active_lyric_idx: &mut Option<usize>,
    dt_secs: f32,
) {
    *active_line_progress = (*active_line_progress + dt_secs / LYRICS_ANIM_DURATION_SECS).min(1.0);
    if *active_line_progress >= 1.0 {
        *scroll_current = scroll_target;
        *prev_active_lyric_idx = None;
    } else {
        *scroll_current += (scroll_target - *scroll_current) * 0.18;
    }
}

fn next_entropy_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64);
    let seq = SHUFFLE_ENTROPY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut x = nanos ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    if x == 0 {
        x = 0xD1B5_4A32_D192_ED03;
    }
    x
}

fn shuffle_slice<T>(items: &mut [T], mut state: u64) {
    if items.len() <= 1 {
        return;
    }
    if state == 0 {
        state = 0xD1B5_4A32_D192_ED03;
    }
    for i in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state as usize) % (i + 1);
        items.swap(i, j);
    }
}

fn take_next_track(
    priority_queue: &mut VecDeque<Track>,
    context_queue: &[Track],
    context_index: &mut Option<usize>,
    wrap_context: bool,
) -> Option<Track> {
    if let Some(track) = priority_queue.pop_front() {
        return Some(track);
    }

    if context_queue.is_empty() {
        return None;
    }

    let next_idx = match *context_index {
        Some(idx) if idx + 1 < context_queue.len() => idx + 1,
        Some(_) if wrap_context => 0,
        Some(_) => return None,
        None => 0,
    };
    *context_index = Some(next_idx);
    Some(context_queue[next_idx].clone())
}

fn peek_next_track<'a>(
    priority_queue: &'a VecDeque<Track>,
    context_queue: &'a [Track],
    context_index: Option<usize>,
    repeat_mode: RepeatMode,
) -> Option<&'a Track> {
    if let Some(track) = priority_queue.front() {
        return Some(track);
    }

    if repeat_mode == RepeatMode::One || context_queue.is_empty() {
        return None;
    }

    let wrap_context = repeat_mode == RepeatMode::All;
    let next_idx = match context_index {
        Some(idx) if idx + 1 < context_queue.len() => idx + 1,
        Some(_) if wrap_context => 0,
        Some(_) => return None,
        None => 0,
    };
    context_queue.get(next_idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn encode_test_png(width: u32, height: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(width, height, Rgba([120, 80, 200, 255]));
        let mut buf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    }

    #[test]
    fn list_thumbnail_resizes_to_64x64_rgba() {
        let png = encode_test_png(600, 600);
        let handle = decode_list_thumbnail_handle(&png).expect("thumbnail should decode");
        match handle {
            image_widget::Handle::Rgba {
                width,
                height,
                pixels,
                ..
            } => {
                assert_eq!(width, LIST_THUMBNAIL_SIZE);
                assert_eq!(height, LIST_THUMBNAIL_SIZE);
                assert_eq!(pixels.len(), 64 * 64 * 4);
            }
            other => panic!("expected Rgba handle, got {other:?}"),
        }
    }

    #[test]
    fn hq_cover_caps_resolution_to_360px() {
        let png = encode_test_png(600, 600);
        let handle = decode_hq_cover_handle(&png).expect("hq cover should decode");
        match handle {
            image_widget::Handle::Rgba { width, height, .. } => {
                assert_eq!(width, 360);
                assert_eq!(height, 360);
            }
            other => panic!("expected Rgba handle, got {other:?}"),
        }
    }

    #[test]
    fn thumbnail_cache_evicts_oldest_above_limit_preserving_current_track() {
        let mut map = HashMap::new();
        let mut order = VecDeque::new();
        let make_handle = || image_widget::Handle::from_rgba(64, 64, vec![0; 64 * 64 * 4]);

        for i in 0..125 {
            insert_thumbnail_bounded(
                &mut map,
                &mut order,
                format!("track_{i}"),
                make_handle(),
                MAX_THUMBNAILS_IN_RAM,
                Some("track_0"),
                None,
            );
        }

        assert_eq!(map.len(), MAX_THUMBNAILS_IN_RAM);
        assert!(map.contains_key("track_0"));
        assert!(!map.contains_key("track_1"));
        assert!(map.contains_key("track_124"));
        let total_bytes: usize = map.values().map(image_handle_bytes).sum();
        assert!(total_bytes < 5 * 1024 * 1024);
    }

    #[test]
    fn two_level_queue_plays_priority_without_shifting_context_then_resumes_context() {
        let track = |id: &str| Track {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: String::from("Artist"),
            album: None,
            duration_sec: 120,
            thumbnail_url: String::new(),
        };

        let context = vec![track("c0"), track("c1"), track("c2")];
        let mut priority = VecDeque::from([track("p0"), track("p1")]);
        let mut ctx_idx = Some(0);

        let first = take_next_track(&mut priority, &context, &mut ctx_idx, false).unwrap();
        assert_eq!(first.id, "p0");
        assert_eq!(ctx_idx, Some(0));

        let second = take_next_track(&mut priority, &context, &mut ctx_idx, false).unwrap();
        assert_eq!(second.id, "p1");
        assert_eq!(ctx_idx, Some(0));

        let third = take_next_track(&mut priority, &context, &mut ctx_idx, false).unwrap();
        assert_eq!(third.id, "c1");
        assert_eq!(ctx_idx, Some(1));

        let fourth = take_next_track(&mut priority, &context, &mut ctx_idx, false).unwrap();
        assert_eq!(fourth.id, "c2");
        assert_eq!(ctx_idx, Some(2));

        assert!(take_next_track(&mut priority, &context, &mut ctx_idx, false).is_none());
        let wrapped = take_next_track(&mut priority, &context, &mut ctx_idx, true).unwrap();
        assert_eq!(wrapped.id, "c0");
        assert_eq!(ctx_idx, Some(0));
    }

    #[test]
    fn bg_crossfade_completes_and_drops_previous_handle() {
        let mut prev = Some(image_widget::Handle::from_rgba(1, 1, vec![0, 0, 0, 255]));
        let mut fade = 0.0_f32;

        advance_bg_fade(&mut prev, &mut fade, 0.20);
        assert!((fade - 0.5).abs() < 1e-4);
        assert!(prev.is_some());

        advance_bg_fade(&mut prev, &mut fade, 0.25);
        assert!((fade - 1.0).abs() < 1e-4);
        assert!(prev.is_none());
    }

    #[test]
    fn lyrics_animation_interpolates_and_settles_within_350ms() {
        let mut current = 0.0_f32;
        let target = 1.0_f32;
        let mut progress = 0.0_f32;
        let mut prev_idx = Some(3);

        advance_lyrics_animation(&mut current, target, &mut progress, &mut prev_idx, 0.0175);
        assert!((current - 0.18).abs() < 1e-4);
        assert!((progress - 0.05).abs() < 1e-4);
        assert_eq!(prev_idx, Some(3));

        advance_lyrics_animation(&mut current, target, &mut progress, &mut prev_idx, 0.35);
        assert!((current - 1.0).abs() < 1e-4);
        assert!((progress - 1.0).abs() < 1e-4);
        assert!(prev_idx.is_none());
    }

    #[test]
    fn tab_animation_advances_and_clears_previous_tab() {
        let mut prev = Some(Screen::Search);
        let mut progress = 0.0_f32;

        advance_tab_animation(&mut prev, &mut progress, 0.12);
        assert!((progress - 0.5).abs() < 1e-4);
        assert_eq!(prev, Some(Screen::Search));

        advance_tab_animation(&mut prev, &mut progress, 0.15);
        assert!((progress - 1.0).abs() < 1e-4);
        assert!(prev.is_none());
    }

    #[tokio::test]
    async fn track_load_error_skips_to_next_track_and_stops_at_error_limit() {
        let (mut state, _) = AppState::boot();
        let make_track = |id: &str| Track {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: String::from("Artist"),
            album: None,
            duration_sec: 120,
            thumbnail_url: String::new(),
        };

        state.context_queue = (0..8).map(|i| make_track(&format!("t{i}"))).collect();
        state.context_index = Some(0);
        state.pending_track = Some(make_track("t0"));

        for expected_idx in 1..=MAX_CONSECUTIVE_TRACK_ERRORS {
            let _ = state.handle_track_load_error(String::from("Stream error: unavailable"));
            assert_eq!(state.context_index, Some(expected_idx as usize));
            assert_eq!(
                state.pending_track.as_ref().map(|t| t.id.as_str()),
                Some(format!("t{expected_idx}").as_str())
            );
        }

        // Next error beyond MAX_CONSECUTIVE_TRACK_ERRORS stops skipping.
        let _ = state.handle_track_load_error(String::from("Stream error: final"));
        assert_eq!(state.context_index, Some(MAX_CONSECUTIVE_TRACK_ERRORS as usize));
        assert!(state.pending_track.is_none());
        assert_eq!(
            state.status_message.as_deref(),
            Some("Stream error: final")
        );
    }

    #[test]
    fn visible_window_range_covers_scroll_positions() {
        // 500 tracks, ~68px each -> content_h = 34000, viewport = 540 (~8 visible rows)
        assert_eq!(
            visible_item_range(500, 0.0, 540.0, 34_000.0),
            Some((0, 25))
        );

        let mid = visible_item_range(500, 13_600.0, 540.0, 34_000.0).unwrap();
        assert_eq!(mid, (190, 225));

        let bottom = visible_item_range(500, 33_460.0, 540.0, 34_000.0).unwrap();
        assert_eq!(bottom.1, 500);
        assert!(bottom.0 <= 485);
    }

    #[tokio::test]
    async fn queue_covers_schedule_for_enqueued_next_and_scrolled_large_queue() {
        let (mut state, _) = AppState::boot();
        let make_track = |id: &str| Track {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: String::from("Artist"),
            album: None,
            duration_sec: 120,
            thumbnail_url: format!("https://example.com/{id}.jpg"),
        };

        // 1. EnqueueTrackNext fetches thumbnail immediately even on Lyrics tab.
        state.right_panel_tab = RightPanelTab::Lyrics;
        let _ = state.update(Message::EnqueueTrackNext(make_track("prio_1")));
        assert!(state.in_flight_covers.contains("prio_1"));

        // 2. Large context queue (> MAX_QUEUE_DISPLAY) scrolls accurately into items 36..100.
        state.priority_queue.clear();
        state.in_flight_covers.clear();
        state.context_queue = (0..300).map(|i| make_track(&format!("q{i}"))).collect();
        state.context_index = Some(0);
        state.right_panel_tab = RightPanelTab::Queue;

        let _ = state.handle_list_scrolled(ScrollList::Queue, 2_800.0, 480.0, 5_880.0);
        assert!(
            state.in_flight_covers.contains("q50"),
            "scrolled queue window should schedule upcoming item q50"
        );

        // 3. Advancing track while Queue is open schedules newly visible queue covers.
        state.in_flight_covers.clear();
        state.context_index = Some(40);
        let _ = state.play_next(true);
        assert!(
            state.in_flight_covers.contains("q42"),
            "play_next should refresh covers for upcoming queue items when Queue tab is active"
        );
    }

    #[tokio::test]
    async fn shuffle_keeps_current_track_first_and_restores_original_order() {
        let (mut state, _) = AppState::boot();
        let tracks: Vec<Track> = (0..12)
            .map(|i| Track {
                id: format!("s{i}"),
                title: format!("Song {i}"),
                artist: String::from("Artist"),
                album: None,
                duration_sec: 180,
                thumbnail_url: String::new(),
            })
            .collect();

        let selected = state.set_context_queue(tracks.clone(), Some(5)).unwrap();
        assert_eq!(selected.id, "s5");
        assert_eq!(state.context_index, Some(5));

        // Enable shuffle: active track s5 moves to index 0, all 12 items preserved.
        let _ = state.update(Message::ToggleShuffle);
        assert!(state.shuffle_enabled);
        assert_eq!(state.context_index, Some(0));
        assert_eq!(state.context_queue[0].id, "s5");
        assert_eq!(state.context_queue.len(), 12);

        let mut sorted_ids: Vec<String> =
            state.context_queue.iter().map(|t| t.id.clone()).collect();
        sorted_ids.sort();
        let mut expected_ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
        expected_ids.sort();
        assert_eq!(sorted_ids, expected_ids);

        // Advance to some shuffled track, then disable shuffle: original order restores at that track.
        let active_id = state.context_queue[3].id.clone();
        state.context_index = Some(3);
        let _ = state.update(Message::ToggleShuffle);
        assert!(!state.shuffle_enabled);
        assert_eq!(
            state.context_queue.iter().map(|t| &t.id).collect::<Vec<_>>(),
            tracks.iter().map(|t| &t.id).collect::<Vec<_>>()
        );
        let restored_idx = state.context_index.expect("restored context index");
        assert_eq!(state.context_queue[restored_idx].id, active_id);
    }

    #[tokio::test]
    async fn repeat_mode_cycles_and_controls_track_finished_behavior() {
        let (mut state, _) = AppState::boot();
        let make_track = |id: &str| Track {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: String::from("Artist"),
            album: None,
            duration_sec: 120,
            thumbnail_url: String::new(),
        };

        state.set_context_queue(vec![make_track("t0"), make_track("t1")], Some(1));
        state.current_track = Some(make_track("t1"));

        // Off: finishing last track stops advancing.
        assert_eq!(state.repeat_mode, RepeatMode::Off);
        let _ = state.handle_track_finished();
        assert!(state.pending_track.is_none());
        assert_eq!(state.context_index, Some(1));

        // All: finishing last track wraps back to index 0.
        let _ = state.update(Message::CycleRepeatMode);
        assert_eq!(state.repeat_mode, RepeatMode::All);
        let _ = state.handle_track_finished();
        assert_eq!(state.context_index, Some(0));
        assert_eq!(
            state.pending_track.as_ref().map(|t| t.id.as_str()),
            Some("t0")
        );

        // One: finishing current track replays the same track without advancing context_index.
        state.current_track = Some(make_track("t0"));
        state.pending_track = None;
        let _ = state.update(Message::CycleRepeatMode);
        assert_eq!(state.repeat_mode, RepeatMode::One);
        let _ = state.handle_track_finished();
        assert_eq!(state.context_index, Some(0));
        assert_eq!(
            state.pending_track.as_ref().map(|t| t.id.as_str()),
            Some("t0")
        );

        // Next cycle returns to Off.
        let _ = state.update(Message::CycleRepeatMode);
        assert_eq!(state.repeat_mode, RepeatMode::Off);
    }

    #[tokio::test]
    async fn show_existing_window_clears_hidden_to_tray_state() {
        let (mut state, _) = AppState::boot();
        state.is_hidden_to_tray = true;
        let _ = state.update(Message::ShowExistingWindow);
        assert!(!state.is_hidden_to_tray);
    }

    #[tokio::test]
    async fn toggle_settings_and_discord_rpc_updates_state() {
        let (mut state, _) = AppState::boot();
        assert!(!state.show_settings);

        let _ = state.update(Message::ToggleSettings);
        assert!(state.show_settings);

        let initial = state.config.discord_rpc_enabled;
        let _ = state.update(Message::ToggleDiscordRpc(!initial));
        assert_eq!(state.config.discord_rpc_enabled, !initial);

        let _ = state.update(Message::ToggleDiscordRpc(initial));
        assert_eq!(state.config.discord_rpc_enabled, initial);

        let _ = state.update(Message::CloseSettings);
        assert!(!state.show_settings);
    }

    #[tokio::test]
    async fn load_error_retries_once_before_skipping_track() {
        let (mut state, _) = AppState::boot();
        let make_track = |id: &str| Track {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: String::from("Artist"),
            album: None,
            duration_sec: 120,
            thumbnail_url: String::new(),
        };

        state.set_context_queue(vec![make_track("t0"), make_track("t1")], Some(0));
        state.pending_track = Some(make_track("t0"));
        assert_eq!(state.pending_track_retries, 0);

        // First error retries the same track instead of advancing context_index.
        let _ = state.update(Message::Audio(AudioEvent::LoadError {
            track_id: String::from("t0"),
            error: String::from("403"),
        }));
        assert_eq!(state.context_index, Some(0));
        assert_eq!(
            state.pending_track.as_ref().map(|t| t.id.as_str()),
            Some("t0")
        );
        assert_eq!(state.pending_track_retries, 1);

        // Second error skips to t1 and resets pending_track_retries.
        let _ = state.update(Message::Audio(AudioEvent::LoadError {
            track_id: String::from("t0"),
            error: String::from("403"),
        }));
        assert_eq!(state.context_index, Some(1));
        assert_eq!(
            state.pending_track.as_ref().map(|t| t.id.as_str()),
            Some("t1")
        );
        assert_eq!(state.pending_track_retries, 0);
    }

    #[test]
    fn peek_next_track_respects_priority_and_repeat_modes() {
        let track = |id: &str| Track {
            id: id.to_owned(),
            title: id.to_owned(),
            artist: String::from("Artist"),
            album: None,
            duration_sec: 120,
            thumbnail_url: String::new(),
        };
        let context = vec![track("c0"), track("c1")];
        let mut priority = VecDeque::new();

        assert_eq!(
            peek_next_track(&priority, &context, Some(0), RepeatMode::Off).map(|t| t.id.as_str()),
            Some("c1")
        );
        assert_eq!(
            peek_next_track(&priority, &context, Some(1), RepeatMode::Off).map(|t| t.id.as_str()),
            None
        );
        assert_eq!(
            peek_next_track(&priority, &context, Some(1), RepeatMode::All).map(|t| t.id.as_str()),
            Some("c0")
        );
        assert_eq!(
            peek_next_track(&priority, &context, Some(0), RepeatMode::One).map(|t| t.id.as_str()),
            None
        );

        priority.push_back(track("p0"));
        assert_eq!(
            peek_next_track(&priority, &context, Some(0), RepeatMode::One).map(|t| t.id.as_str()),
            Some("p0")
        );
    }
}
