use std::sync::OnceLock;

use iced::{
    widget::{
        self,
        svg::{self, Handle, Svg},
    },
    Color, Length, Radians, Theme,
};

pub const PLAY: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M8 5.14v13.72a1 1 0 0 0 1.52.85l10.86-6.86a1 1 0 0 0 0-1.7L9.52 4.29A1 1 0 0 0 8 5.14Z"/></svg>"##;

pub const PAUSE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#FFFFFF"><rect x="6" y="4" width="4" height="16" rx="1.2"/><rect x="14" y="4" width="4" height="16" rx="1.2"/></svg>"##;

pub const NEXT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#FFFFFF"><path d="M5.5 5.65v12.7a1 1 0 0 0 1.57.82l8.93-6.35a1 1 0 0 0 0-1.64L7.07 4.83a1 1 0 0 0-1.57.82Z"/><rect x="17" y="5" width="2.2" height="14" rx="1"/></svg>"##;

pub const PREV: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#FFFFFF"><rect x="4.8" y="5" width="2.2" height="14" rx="1"/><path d="M18.5 5.65v12.7a1 1 0 0 1-1.57.82L8 12.82a1 1 0 0 1 0-1.64l8.93-6.35a1 1 0 0 1 1.57.82Z"/></svg>"##;

pub const SEARCH: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>"##;

pub const VOLUME: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6 9H3v6h3l5 4V5Z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg>"##;

pub const LYRICS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l10-2v11"/><circle cx="6" cy="18" r="3"/><circle cx="16" cy="16" r="3"/></svg>"##;

pub const BACK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m15 18-6-6 6-6"/></svg>"##;

pub const PLUS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14"/><path d="M5 12h14"/></svg>"##;

pub const TRASH: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>"##;

pub const REFRESH: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><path d="M21 3v6h-6"/></svg>"##;

pub const PLAY_NEXT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6h10"/><path d="M4 12h7"/><path d="M4 18h10"/><path d="m16 11 4 3-4 3v-6Z"/></svg>"##;

pub const MORE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="#FFFFFF"><circle cx="12" cy="5.5" r="1.75"/><circle cx="12" cy="12" r="1.75"/><circle cx="12" cy="18.5" r="1.75"/></svg>"##;

pub const LOADER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2.4" stroke-linecap="round"><path d="M12 3a9 9 0 1 1-6.36 2.64"/></svg>"##;

pub const WIN_MINIMIZE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><path d="M5 12h14"/></svg>"##;

pub const WIN_MAXIMIZE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.9" stroke-linejoin="round"><rect x="5.5" y="5.5" width="13" height="13" rx="1.8"/></svg>"##;

pub const WIN_RESTORE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="8" width="11" height="11" rx="1.5"/><path d="M8 8V6.5A1.5 1.5 0 0 1 9.5 5H17.5A1.5 1.5 0 0 1 19 6.5V14.5A1.5 1.5 0 0 1 17.5 16H16"/></svg>"##;

pub const WIN_CLOSE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round"><path d="M6 6 18 18"/><path d="M18 6 6 18"/></svg>"##;

pub const SHUFFLE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 3h5v5"/><path d="M4 20 21 3"/><path d="M21 16v5h-5"/><path d="m15 15 6 6"/><path d="m4 4 5 5"/></svg>"##;

pub const REPEAT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/></svg>"##;

pub const REPEAT_ONE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/><path d="m10.8 10.2 1.6-1.2v6"/><path d="M10.8 15h3.2"/></svg>"##;

pub const SETTINGS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z"/></svg>"##;

/// Builds an `iced::widget::svg::Svg` from a cached `svg::Handle` with size and tint color.
pub fn icon<'a>(handle: &OnceLock<Handle>, svg_str: &'static str, size: f32, color: Color) -> Svg<'a, Theme> {
    let cached = handle.get_or_init(|| Handle::from_memory(svg_str.as_bytes()));
    widget::svg(cached.clone())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_theme, _status| svg::Style { color: Some(color) })
}

pub fn play<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, PLAY, size, color)
}

pub fn pause<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, PAUSE, size, color)
}

pub fn next<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, NEXT, size, color)
}

pub fn prev<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, PREV, size, color)
}

pub fn search<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, SEARCH, size, color)
}

pub fn volume<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, VOLUME, size, color)
}

pub fn lyrics<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, LYRICS, size, color)
}

pub fn back<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, BACK, size, color)
}

pub fn plus<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, PLUS, size, color)
}

pub fn trash<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, TRASH, size, color)
}

pub fn refresh<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, REFRESH, size, color)
}

pub fn play_next<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, PLAY_NEXT, size, color)
}

pub fn more<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, MORE, size, color)
}

pub fn spinner<'a>(size: f32, color: Color, angle_rad: f32) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, LOADER, size, color).rotation(Radians(angle_rad))
}

pub fn window_minimize<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, WIN_MINIMIZE, size, color)
}

pub fn window_maximize<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, WIN_MAXIMIZE, size, color)
}

pub fn window_restore<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, WIN_RESTORE, size, color)
}

pub fn window_close<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, WIN_CLOSE, size, color)
}

pub fn shuffle<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, SHUFFLE, size, color)
}

pub fn repeat<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, REPEAT, size, color)
}

pub fn repeat_one<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, REPEAT_ONE, size, color)
}

pub fn settings<'a>(size: f32, color: Color) -> Svg<'a, Theme> {
    static HANDLE: OnceLock<Handle> = OnceLock::new();
    icon(&HANDLE, SETTINGS, size, color)
}
