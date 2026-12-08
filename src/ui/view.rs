use std::time::Duration;

use iced::{
    widget::{
        button, column, container, image as image_widget, mouse_area, row, scrollable, slider,
        stack, text, text_input, toggler, Space,
    },
    Alignment, Background, Border, Color, ContentFit, Element, Length, Padding, Theme,
};

use crate::{
    app::{
        AppState, Message, RepeatMode, RightPanelTab, Screen, ScrollList, MAX_QUEUE_DISPLAY,
    },
    lyrics,
    ui::{
        icons, theme,
        transition::{ease_out_cubic, SlideTransition},
    },
    ytm::Track,
    ytm_auth::YtmPlaylist,
};

pub fn lyrics_scroll_id() -> scrollable::Id {
    scrollable::Id::new("lyrics-scroll")
}

pub fn search_input_id() -> text_input::Id {
    text_input::Id::new("search-input")
}

pub fn cookie_input_id() -> text_input::Id {
    text_input::Id::new("cookie-input")
}

pub fn new_playlist_input_id() -> text_input::Id {
    text_input::Id::new("new-playlist-input")
}

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mut backdrop_layers: Vec<Element<'_, Message>> = vec![
        container(Space::new(Length::Fill, Length::Fill))
            .style(|_| iced::widget::container::Style {
                background: Some(Background::Color(theme::BG_DARK)),
                ..Default::default()
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    ];

    if let Some(prev) = &state.prev_ambient_bg {
        if state.bg_fade < 1.0 {
            backdrop_layers.push(
                image_widget(prev.clone())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::Cover)
                    .opacity((1.0 - state.bg_fade).clamp(0.0, 1.0))
                    .into(),
            );
        }
    }

    if let Some(curr) = &state.current_ambient_bg {
        backdrop_layers.push(
            image_widget(curr.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Cover)
                .opacity(state.bg_fade.clamp(0.0, 1.0))
                .into(),
        );
    }

    let backdrop = stack(backdrop_layers)
        .width(Length::Fill)
        .height(Length::Fill);

    let header = view_header(state);

    let involves_now_playing =
        state.screen == Screen::NowPlaying || state.prev_screen == Some(Screen::NowPlaying);

    let main_content = view_animated_screen(state, involves_now_playing);

    let mut body_col = column![main_content]
        .spacing(16)
        .width(Length::Fill)
        .height(Length::Fill);

    if !involves_now_playing {
        if let Some(track) = state.current_track.as_ref().or(state.pending_track.as_ref()) {
            body_col = body_col.push(view_mini_player(state, track));
        }
    }

    let body_area = container(body_col)
        .padding(Padding {
            top: 0.0,
            right: 20.0,
            bottom: 20.0,
            left: 20.0,
        })
        .width(Length::Fill)
        .height(Length::Fill);

    let layout = column![header, body_area]
        .spacing(16)
        .width(Length::Fill)
        .height(Length::Fill);

    let foreground = container(layout)
        .style(move |_| iced::widget::container::Style {
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                width: if state.is_maximized { 0.0 } else { 1.0 },
                radius: 0.0.into(),
            },
            ..Default::default()
        })
        .width(Length::Fill)
        .height(Length::Fill);

    let mut root_layers: Vec<Element<'_, Message>> = vec![backdrop.into(), foreground.into()];

    if let Some(menu_track) = &state.active_menu_track {
        root_layers.push(view_track_context_overlay(state, menu_track));
    }
    if state.show_settings {
        root_layers.push(view_settings_overlay(state));
    }

    stack(root_layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn view_header(state: &AppState) -> Element<'_, Message> {
    let tabs = container(
        row![
            button(text("Поиск").size(14))
                .style(theme::tab_button_animated(screen_tab_weight(state, Screen::Search)))
                .on_press(Message::SwitchScreen(Screen::Search))
                .padding([6, 10]),
            button(text("Библиотека").size(14))
                .style(theme::tab_button_animated(screen_tab_weight(state, Screen::Library)))
                .on_press(Message::SwitchScreen(Screen::Library))
                .padding([6, 10]),
            button(text("Сейчас играет").size(14))
                .style(theme::tab_button_animated(screen_tab_weight(state, Screen::NowPlaying)))
                .on_press(Message::SwitchScreen(Screen::NowPlaying))
                .padding([6, 10]),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .style(theme::glass_container)
    .padding(4);

    let search_capsule = container(
        row![
            icons::search(18.0, theme::TEXT_SECONDARY),
            text_input("Поиск треков...", &state.search_query)
                .id(search_input_id())
                .style(theme::search_input)
                .on_input(Message::SearchQueryChanged)
                .on_submit(Message::SubmitSearch)
                .size(14)
                .padding([6, 4])
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .style(theme::pill_glass_container)
    .padding([4, 14])
    .max_width(420)
    .width(Length::Fill);

    let volume_control = row![
        icons::volume(18.0, theme::TEXT_SECONDARY),
        slider(0.0..=1.0, state.volume, Message::VolumeChanged)
            .style(theme::sleek_slider)
            .step(0.01_f32)
            .width(Length::Fixed(86.0)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let max_icon = if state.is_maximized {
        icons::window_restore(14.0, theme::TEXT_PRIMARY)
    } else {
        icons::window_maximize(14.0, theme::TEXT_PRIMARY)
    };

    let window_controls = container(
        row![
            button(icons::window_minimize(14.0, theme::TEXT_PRIMARY))
                .style(theme::window_control_button)
                .on_press(Message::MinimizeWindow)
                .padding([6, 8]),
            button(max_icon)
                .style(theme::window_control_button)
                .on_press(Message::ToggleMaximizeWindow)
                .padding([6, 8]),
            button(icons::window_close(14.0, theme::TEXT_PRIMARY))
                .style(theme::window_close_button)
                .on_press(Message::CloseWindow)
                .padding([6, 8]),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .style(theme::pill_glass_container)
    .padding(3);

    let settings_button = button(icons::settings(
        16.0,
        if state.show_settings {
            theme::TEXT_PRIMARY
        } else {
            theme::TEXT_SECONDARY
        },
    ))
    .style(theme::playback_toggle_button(state.show_settings))
    .on_press(Message::ToggleSettings)
    .padding([7, 7]);

    let header_row = row![
        container(tabs)
            .width(Length::Shrink)
            .align_x(Alignment::Start),
        container(search_capsule)
            .width(Length::Fill)
            .center_x(Length::Fill),
        row![volume_control, settings_button, window_controls]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Shrink),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    mouse_area(
        container(header_row)
            .padding(Padding {
                top: 16.0,
                right: 20.0,
                bottom: 0.0,
                left: 20.0,
            })
            .width(Length::Fill),
    )
    .on_press(Message::DragWindow)
    .into()
}

fn view_status_banner(state: &AppState) -> Element<'_, Message> {
    match &state.status_message {
        Some(msg) => container(text(msg).size(13).color(theme::TEXT_SECONDARY))
            .padding([0, 4])
            .into(),
        None => Space::with_height(0).into(),
    }
}

fn view_settings_overlay(state: &AppState) -> Element<'_, Message> {
    let header = row![
        text("Настройки")
            .size(18)
            .font(theme::bold_font())
            .color(theme::TEXT_PRIMARY),
        Space::with_width(Length::Fill),
        button(icons::window_close(14.0, theme::TEXT_PRIMARY))
            .style(theme::window_control_button)
            .on_press(Message::CloseSettings)
            .padding([6, 6]),
    ]
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let discord_row = container(
        row![
            column![
                text("Показывать активность в Discord (Rich Presence)")
                    .size(14)
                    .color(theme::TEXT_PRIMARY),
                text("Отображает статус «Слушает noxx music», обложку и прогресс трека")
                    .size(12)
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(3)
            .width(Length::Fill),
            toggler(state.config.discord_rpc_enabled)
                .on_toggle(Message::ToggleDiscordRpc)
                .size(22)
                .style(theme::sleek_toggler),
        ]
        .spacing(16)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .style(theme::glass_container)
    .padding([14, 16])
    .width(Length::Fill);

    let card = mouse_area(
        container(
            column![header, discord_row]
                .spacing(16)
                .width(Length::Fill),
        )
        .style(theme::floating_menu_container)
        .padding(22)
        .max_width(480)
        .width(Length::Fill),
    )
    .on_press(Message::Noop);

    mouse_area(
        container(card)
            .style(|_| iced::widget::container::Style {
                background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.45))),
                ..Default::default()
            })
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .padding(24)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .on_press(Message::CloseSettings)
    .into()
}

fn view_search_screen(state: &AppState) -> Element<'_, Message> {
    let body: Element<'_, Message> = if state.is_searching {
        container(text("Поиск...").size(16).color(theme::TEXT_SECONDARY))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if state.search_results.is_empty() && !state.history.is_empty() {
        let heading = text("Недавно прослушанные")
            .size(14)
            .font(theme::bold_font())
            .color(theme::TEXT_SECONDARY);
        let list = state.history.iter().enumerate().fold(
            column![container(heading).padding([4, 12])].spacing(4),
            |col, (idx, track)| {
                col.push(view_track_card(
                    state,
                    &track.id,
                    &track.title,
                    &track.artist,
                    track.duration_sec,
                    Message::SelectHistoryTrack(idx),
                    track.clone(),
                    None,
                ))
            },
        );

        styled_scrollable(
            None,
            Some(ScrollList::History),
            container(list).max_width(820).width(Length::Fill),
        )
    } else if state.search_results.is_empty() {
        container(
            text("Введите название трека и нажмите Enter")
                .size(15)
                .color(theme::TEXT_SECONDARY),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
    } else {
        let list = state
            .search_results
            .iter()
            .enumerate()
            .fold(column![].spacing(4), |col, (idx, track)| {
                col.push(view_track_card(
                    state,
                    &track.id,
                    &track.title,
                    &track.artist,
                    track.duration_sec,
                    Message::SelectTrack(idx),
                    track.clone(),
                    None,
                ))
            });

        styled_scrollable(
            None,
            Some(ScrollList::Search),
            container(list).max_width(820).width(Length::Fill),
        )
    };

    container(
        column![view_status_banner(state), body]
            .spacing(8)
            .max_width(820)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .center_x(Length::Fill)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

#[allow(clippy::too_many_arguments)]
fn view_track_card<'a>(
    state: &'a AppState,
    track_id: &'a str,
    title: &'a str,
    artist: &'a str,
    duration_sec: u64,
    on_play: Message,
    menu_track: Track,
    playlist_index: Option<usize>,
) -> Element<'a, Message> {
    let thumb = cover_box(state.thumbnails.get(track_id), 48.0, 8.0, 20.0, false);

    let meta = column![
        text(title).size(16).color(theme::TEXT_PRIMARY),
        text(artist).size(14).color(theme::TEXT_SECONDARY),
    ]
    .spacing(2)
    .width(Length::Fill);

    let duration = text(format_duration(Duration::from_secs(duration_sec)))
        .size(14)
        .color(theme::TEXT_SECONDARY);

    let play_area = button(
        row![thumb, meta, duration]
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .style(theme::hover_row_button)
    .on_press(on_play)
    .padding([8, 12])
    .width(Length::Fill);

    let menu_btn = button(icons::more(18.0, theme::TEXT_PRIMARY))
        .style(theme::hover_row_button)
        .on_press(Message::ToggleTrackMenu {
            track: menu_track,
            playlist_index,
        })
        .padding(10);

    row![play_area, menu_btn]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
}

fn view_track_context_overlay<'a>(
    state: &'a AppState,
    track: &'a Track,
) -> Element<'a, Message> {
    let mut menu_items = column![
        button(
            row![
                icons::play_next(16.0, theme::TEXT_PRIMARY),
                text("Включить следующим").size(13)
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        )
        .style(theme::hover_row_button)
        .on_press(Message::EnqueueTrackNext(track.clone()))
        .padding([8, 10])
        .width(Length::Fill),
        button(
            row![
                icons::plus(16.0, theme::TEXT_PRIMARY),
                text("Добавить в плейлист...").size(13)
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        )
        .style(theme::hover_row_button)
        .on_press(Message::ToggleMenuPlaylistSubmenu)
        .padding([8, 10])
        .width(Length::Fill),
    ]
    .spacing(4)
    .width(Length::Fill);

    if state.menu_playlist_submenu {
        let submenu: Element<'a, Message> = if state.user_playlists.is_empty() {
            container(
                text("Нет плейлистов")
                    .size(12)
                    .color(theme::TEXT_SECONDARY),
            )
            .padding([4, 10])
            .into()
        } else {
            let mut pl_col = column![].spacing(2).width(Length::Fill);
            for pl in &state.user_playlists {
                pl_col = pl_col.push(
                    button(text(&pl.title).size(12).color(theme::TEXT_SECONDARY))
                        .style(theme::hover_row_button)
                        .on_press(Message::AddTrackToPlaylist {
                            playlist_id: pl.id.clone(),
                            playlist_title: pl.title.clone(),
                            video_id: track.id.clone(),
                            track_title: track.title.clone(),
                        })
                        .padding([6, 10])
                        .width(Length::Fill),
                );
            }
            container(pl_col)
                .padding(Padding {
                    top: 2.0,
                    right: 0.0,
                    bottom: 4.0,
                    left: 8.0,
                })
                .into()
        };
        menu_items = menu_items.push(submenu);
    }

    if let Some(playlist_idx) = state.active_menu_playlist_index {
        menu_items = menu_items.push(
            button(
                row![
                    icons::trash(16.0, theme::TEXT_SECONDARY),
                    text("Удалить из плейлиста")
                        .size(13)
                        .color(theme::TEXT_SECONDARY)
                ]
                .spacing(8)
                .align_y(Alignment::Center)
            )
            .style(theme::hover_row_button)
            .on_press(Message::RemoveTrackFromPlaylist(playlist_idx))
            .padding([8, 10])
            .width(Length::Fill),
        );
    }

    let menu_width = 210.0;
    let est_height = 110.0
        + if state.active_menu_playlist_index.is_some() {
            40.0
        } else {
            0.0
        }
        + if state.menu_playlist_submenu {
            (state.user_playlists.len().max(1) as f32) * 30.0
        } else {
            0.0
        };

    let left = (state.menu_position.x - 190.0)
        .clamp(8.0, (state.window_size.width - menu_width - 8.0).max(8.0));
    let top = state
        .menu_position
        .y
        .clamp(8.0, (state.window_size.height - est_height - 8.0).max(8.0));

    let menu_card = container(menu_items)
        .style(theme::floating_menu_container)
        .padding(6)
        .width(Length::Fixed(menu_width));

    let dismiss_backdrop = mouse_area(Space::new(Length::Fill, Length::Fill))
        .on_press(Message::CloseTrackMenu);

    let positioned_menu = container(menu_card)
        .padding(Padding {
            top,
            right: 0.0,
            bottom: 0.0,
            left,
        })
        .width(Length::Fill)
        .height(Length::Fill);

    stack![dismiss_backdrop, positioned_menu]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn view_library_screen(state: &AppState) -> Element<'_, Message> {
    if !state.ytm_auth.is_authenticated() || state.show_auth_screen {
        return view_auth_screen(state);
    }

    if state.is_discover_mix_open {
        return view_discover_mix_playlist(state);
    }

    if let Some(playlist) = &state.opened_playlist {
        return view_opened_playlist(state, playlist);
    }

    view_playlists_grid(state)
}

fn view_auth_screen(state: &AppState) -> Element<'_, Message> {
    let instructions = column![
        text("Подключение аккаунта YouTube Music")
            .size(20)
            .font(theme::bold_font())
            .color(theme::TEXT_PRIMARY),
        text("1. Откройте https://music.youtube.com в браузере и войдите в аккаунт.")
            .size(14)
            .color(theme::TEXT_SECONDARY),
        text("2. Откройте DevTools (F12) -> Network -> выберите любой запрос к music.youtube.com.")
            .size(14)
            .color(theme::TEXT_SECONDARY),
        text("3. В Request Headers скопируйте значение заголовка Cookie (содержит SAPISID).")
            .size(14)
            .color(theme::TEXT_SECONDARY),
    ]
    .spacing(6);

    let input_box = container(
        text_input("Вставьте строку Cookie...", &state.cookie_input)
            .id(cookie_input_id())
            .style(theme::search_input)
            .on_input(Message::CookieInputChanged)
            .on_submit(Message::SaveCookieAndSync)
            .size(14)
            .padding([8, 6])
            .width(Length::Fill),
    )
    .style(theme::glass_container)
    .padding([4, 10])
    .width(Length::Fill);

    let mut actions = row![button(
        text("Сохранить и синхронизировать")
            .size(14)
            .font(theme::bold_font())
    )
    .style(theme::primary_play_button)
    .on_press(Message::SaveCookieAndSync)
    .padding([10, 18])]
    .spacing(10)
    .align_y(Alignment::Center);

    if state.ytm_auth.is_authenticated() {
        actions = actions.push(
            button(text("Назад").size(14))
                .style(theme::hover_row_button)
                .on_press(Message::CloseAuthScreen)
                .padding([10, 16]),
        );
    }

    let card = container(
        column![instructions, input_box, view_status_banner(state), actions]
            .spacing(14)
            .width(Length::Fill),
    )
    .style(theme::glass_container)
    .padding(24)
    .max_width(620)
    .width(Length::Fill);

    container(card)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn view_playlists_grid(state: &AppState) -> Element<'_, Message> {
    let create_input = container(
        text_input("Название нового плейлиста...", &state.new_playlist_title)
            .id(new_playlist_input_id())
            .style(theme::search_input)
            .on_input(Message::NewPlaylistTitleChanged)
            .on_submit(Message::CreatePlaylist)
            .size(14)
            .padding([6, 4])
            .width(Length::Fill),
    )
    .style(theme::pill_glass_container)
    .padding([2, 12])
    .width(Length::Fill);

    let toolbar = row![
        create_input,
        button(
            row![icons::plus(16.0, theme::TEXT_PRIMARY), text("Создать плейлист").size(14)]
                .spacing(6)
                .align_y(Alignment::Center)
        )
        .style(theme::hover_row_button)
        .on_press(Message::CreatePlaylist)
        .padding([8, 12]),
        button(
            row![icons::refresh(16.0, theme::TEXT_PRIMARY), text("Обновить").size(14)]
                .spacing(6)
                .align_y(Alignment::Center)
        )
        .style(theme::hover_row_button)
        .on_press(Message::RefreshPlaylists)
        .padding([8, 12]),
        button(text("Аккаунт / Cookie").size(14))
            .style(theme::hover_row_button)
            .on_press(Message::OpenAuthScreen)
            .padding([8, 12]),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let rec_cover_handle = state
        .discover_mix
        .as_ref()
        .and_then(|mix| state.thumbnails.get(&mix.id));
    let rec_meta = if state.is_loading_discover_mix {
        String::from("Находки дня • Обновление микса...")
    } else if let Some(mix) = &state.discover_mix {
        let count = mix
            .track_count
            .unwrap_or(state.discover_mix_tracks.len() as u32);
        format!("Находки дня • Треков: {count}")
    } else {
        String::from("Находки дня • Персональная подборка YouTube Music")
    };

    let recommendations_card = container(
        row![
            button(
                row![
                    cover_box(rec_cover_handle, 64.0, 10.0, 24.0, false),
                    column![
                        text("Рекомендации для вас")
                            .size(17)
                            .font(theme::bold_font())
                            .color(theme::TEXT_PRIMARY),
                        text(rec_meta).size(13).color(theme::TEXT_SECONDARY),
                    ]
                    .spacing(4)
                    .width(Length::Fill),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .style(theme::hover_row_button)
            .on_press(Message::OpenDiscoverMix)
            .padding(10)
            .width(Length::Fill),
            button(
                row![
                    icons::refresh(16.0, theme::TEXT_PRIMARY),
                    text("Обновить").size(13)
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .style(theme::hover_row_button)
            .on_press(Message::RefreshDiscoverMix)
            .padding([8, 12]),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .style(theme::glass_container)
    .padding(Padding {
        top: 2.0,
        right: 8.0,
        bottom: 2.0,
        left: 2.0,
    })
    .width(Length::Fill);

    let mut content = column![recommendations_card].spacing(10).width(Length::Fill);

    if state.is_loading_playlists && state.user_playlists.is_empty() {
        content = content.push(
            container(text("Загрузка плейлистов...").size(15).color(theme::TEXT_SECONDARY))
                .padding([16, 4]),
        );
    } else if state.user_playlists.is_empty() {
        content = content.push(
            container(
                text("Плейлисты не найдены. Создайте новый или нажмите «Обновить».")
                    .size(15)
                    .color(theme::TEXT_SECONDARY),
            )
            .padding([16, 4]),
        );
    } else {
        for chunk in state.user_playlists.chunks(2) {
            let mut r = row![].spacing(10).width(Length::Fill);
            for (local_idx, playlist) in chunk.iter().enumerate() {
                let global_idx = state
                    .user_playlists
                    .iter()
                    .position(|p| p.id == playlist.id)
                    .unwrap_or(local_idx);

                let cover = cover_box(
                    state.thumbnails.get(&playlist.id),
                    64.0,
                    10.0,
                    24.0,
                    false,
                );
                let count_label = playlist
                    .track_count
                    .map(|c| format!("Треков: {c}"))
                    .unwrap_or_else(|| String::from("Плейлист"));

                let card = button(
                    row![
                        cover,
                        column![
                            text(&playlist.title)
                                .size(16)
                                .font(theme::bold_font())
                                .color(theme::TEXT_PRIMARY),
                            text(count_label).size(13).color(theme::TEXT_SECONDARY),
                        ]
                        .spacing(4)
                        .width(Length::Fill),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .style(theme::hover_row_button)
                .on_press(Message::OpenPlaylist(global_idx))
                .padding(10)
                .width(Length::FillPortion(1));

                r = r.push(container(card).style(theme::glass_container).width(Length::FillPortion(1)));
            }
            if chunk.len() == 1 {
                r = r.push(Space::with_width(Length::FillPortion(1)));
            }
            content = content.push(r);
        }
    }

    let body = styled_scrollable(None, Some(ScrollList::Playlists), content);

    container(
        column![toolbar, view_status_banner(state), body]
            .spacing(10)
            .max_width(820)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .center_x(Length::Fill)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn view_discover_mix_playlist(state: &AppState) -> Element<'_, Message> {
    let header_bar = row![
        button(
            row![
                icons::back(18.0, theme::TEXT_PRIMARY),
                text("Назад к плейлистам").size(14)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .style(theme::hover_row_button)
        .on_press(Message::ClosePlaylist)
        .padding([8, 12]),
        column![
            text("Рекомендации для вас")
                .size(20)
                .font(theme::bold_font())
                .color(theme::TEXT_PRIMARY),
            text("Находки дня • Персональная подборка YouTube Music")
                .size(12)
                .color(theme::TEXT_SECONDARY),
        ]
        .spacing(2)
        .width(Length::Fill),
        button(
            row![
                icons::refresh(16.0, theme::TEXT_PRIMARY),
                text("Обновить").size(14)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .style(theme::hover_row_button)
        .on_press(Message::RefreshDiscoverMix)
        .padding([8, 12]),
        button(
            row![
                icons::play(16.0, theme::ICON_ON_PRIMARY),
                text("Слушать всё")
                    .size(14)
                    .font(theme::bold_font())
                    .color(theme::ICON_ON_PRIMARY)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .style(theme::primary_play_button)
        .on_press(Message::PlayAllPlaylist)
        .padding([8, 16]),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let body: Element<'_, Message> =
        if state.is_loading_discover_mix && state.discover_mix_tracks.is_empty() {
            container(
                text("Загрузка микса «Рекомендации для вас»...")
                    .size(16)
                    .color(theme::TEXT_SECONDARY),
            )
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
        } else if state.discover_mix_tracks.is_empty() {
            container(
                text("Треки микса не найдены. Нажмите «Обновить».")
                    .size(15)
                    .color(theme::TEXT_SECONDARY),
            )
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
        } else {
            let list = state
                .discover_mix_tracks
                .iter()
                .enumerate()
                .fold(column![].spacing(4), |col, (idx, pt)| {
                    col.push(view_track_card(
                        state,
                        &pt.video_id,
                        &pt.title,
                        &pt.artist,
                        pt.duration_sec,
                        Message::SelectDiscoverMixTrack(idx),
                        Track::from(pt),
                        None,
                    ))
                });

            styled_scrollable(None, Some(ScrollList::DiscoverMix), list)
        };

    container(
        column![header_bar, view_status_banner(state), body]
            .spacing(10)
            .max_width(820)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .center_x(Length::Fill)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn view_opened_playlist<'a>(
    state: &'a AppState,
    playlist: &'a YtmPlaylist,
) -> Element<'a, Message> {
    let header_bar = row![
        button(
            row![
                icons::back(18.0, theme::TEXT_PRIMARY),
                text("Назад к плейлистам").size(14)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .style(theme::hover_row_button)
        .on_press(Message::ClosePlaylist)
        .padding([8, 12]),
        text(&playlist.title)
            .size(20)
            .font(theme::bold_font())
            .color(theme::TEXT_PRIMARY)
            .width(Length::Fill),
        button(
            row![
                icons::play(16.0, theme::ICON_ON_PRIMARY),
                text("Слушать всё")
                    .size(14)
                    .font(theme::bold_font())
                    .color(theme::ICON_ON_PRIMARY)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        )
        .style(theme::primary_play_button)
        .on_press(Message::PlayAllPlaylist)
        .padding([8, 16]),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let body: Element<'_, Message> = if state.is_loading_playlist_tracks {
        container(text("Загрузка треков...").size(16).color(theme::TEXT_SECONDARY))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else if state.opened_playlist_tracks.is_empty() {
        container(text("В этом плейлисте пока нет треков").size(15).color(theme::TEXT_SECONDARY))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else {
        let list = state
            .opened_playlist_tracks
            .iter()
            .enumerate()
            .fold(column![].spacing(4), |col, (idx, pt)| {
                col.push(view_track_card(
                    state,
                    &pt.video_id,
                    &pt.title,
                    &pt.artist,
                    pt.duration_sec,
                    Message::SelectPlaylistTrack(idx),
                    Track::from(pt),
                    Some(idx),
                ))
            });

        styled_scrollable(None, Some(ScrollList::OpenedPlaylist), list)
    };

    container(
        column![header_bar, view_status_banner(state), body]
            .spacing(10)
            .max_width(820)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .center_x(Length::Fill)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn view_now_playing_screen(state: &AppState) -> Element<'_, Message> {
    let Some(track) = &state.current_track else {
        if let Some(pending) = &state.pending_track {
            return container(
                column![
                    icons::spinner(32.0, theme::TEXT_PRIMARY, 0.0),
                    text(format!("Загрузка {} — {}...", pending.artist, pending.title))
                        .size(16)
                        .color(theme::TEXT_SECONDARY),
                ]
                .spacing(12)
                .align_x(Alignment::Center),
            )
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into();
        }
        return container(
            text("Выберите трек на вкладке «Поиск» или «Библиотека»")
                .size(16)
                .color(theme::TEXT_SECONDARY),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    };

    let cover = cover_box(
        state
            .current_track_hq_cover
            .as_ref()
            .or_else(|| state.thumbnails.get(&track.id)),
        300.0,
        16.0,
        64.0,
        true,
    );

    let seek_bar = container(view_seek_bar(state.position, track.duration_sec, 12, 10))
        .max_width(340)
        .width(Length::Fill);

    let controls = row![
        view_shuffle_button(state, 18.0, 10),
        button(icons::prev(22.0, theme::TEXT_PRIMARY))
            .style(theme::hover_row_button)
            .on_press(Message::PrevTrack)
            .padding(10),
        button(play_button_icon(state, 26.0))
            .style(theme::primary_play_button)
            .on_press(Message::TogglePause)
            .padding(14),
        button(icons::next(22.0, theme::TEXT_PRIMARY))
            .style(theme::hover_row_button)
            .on_press(Message::NextTrack)
            .padding(10),
        view_repeat_button(state, 18.0, 10),
    ]
    .spacing(14)
    .align_y(Alignment::Center);

    let mut title_block = column![
        text(&track.title)
            .size(22)
            .font(theme::bold_font())
            .color(theme::TEXT_PRIMARY),
        text(&track.artist)
            .size(16)
            .color(theme::TEXT_ARTIST_HERO),
    ]
    .spacing(4)
    .align_x(Alignment::Center);

    if let Some(pending) = &state.pending_track {
        title_block = title_block.push(
            row![
                icons::spinner(14.0, theme::TEXT_SECONDARY, 0.0),
                text(format!("Загрузка: {}...", pending.title))
                    .size(13)
                    .color(theme::TEXT_SECONDARY),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }

    let left_col = container(
        column![cover, title_block, seek_bar, controls]
            .spacing(18)
            .align_x(Alignment::Center),
    )
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .width(Length::FillPortion(45))
    .height(Length::Fill);

    let switcher = container(
        row![
            button(text("Текст").size(14))
                .style(theme::tab_button_animated(right_tab_weight(
                    state,
                    RightPanelTab::Lyrics
                )))
                .on_press(Message::SwitchRightTab(RightPanelTab::Lyrics))
                .padding([6, 16]),
            button(text("Очередь").size(14))
                .style(theme::tab_button_animated(right_tab_weight(
                    state,
                    RightPanelTab::Queue
                )))
                .on_press(Message::SwitchRightTab(RightPanelTab::Queue))
                .padding([6, 16]),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .style(theme::pill_glass_container)
    .padding(4);

    let tab_content = view_animated_right_tab(state);

    let right_col = column![
        container(switcher).width(Length::Fill).center_x(Length::Fill),
        container(tab_content)
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .spacing(14)
    .width(Length::FillPortion(55))
    .height(Length::Fill);

    row![left_col, right_col]
        .spacing(28)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn view_queue_panel(state: &AppState) -> Element<'_, Message> {
    let start_idx = state.context_index.map_or(0, |i| i + 1);
    let upcoming_context: Vec<(usize, &Track)> = state
        .context_queue
        .iter()
        .enumerate()
        .skip(start_idx)
        .collect();

    if state.priority_queue.is_empty() && upcoming_context.is_empty() {
        return container(
            text("Очередь воспроизведения пуста")
                .size(16)
                .color(theme::TEXT_LYRIC_INACTIVE),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    }

    let mut content = column![].spacing(10).width(Length::Fill);

    content = content.push(
        text("Далее (в очереди)")
            .size(14)
            .font(theme::bold_font())
            .color(theme::TEXT_SECONDARY),
    );
    if state.priority_queue.is_empty() {
        content = content.push(
            text("Нет добавленных треков")
                .size(13)
                .color(theme::TEXT_LYRIC_INACTIVE),
        );
    } else {
        for (idx, track) in state.priority_queue.iter().enumerate() {
            content = content.push(view_queue_row(
                state,
                track,
                Message::PlayPriorityTrack(idx),
                Some(Message::RemoveFromPriorityQueue(idx)),
            ));
        }
    }

    content = content.push(Space::with_height(4));
    content = content.push(
        text("Далее из плейлиста / поиска")
            .size(14)
            .font(theme::bold_font())
            .color(theme::TEXT_SECONDARY),
    );
    if upcoming_context.is_empty() {
        content = content.push(
            text("Конец списка")
                .size(13)
                .color(theme::TEXT_LYRIC_INACTIVE),
        );
    } else {
        let total_upcoming = upcoming_context.len();
        for (abs_idx, track) in upcoming_context.into_iter().take(MAX_QUEUE_DISPLAY) {
            content = content.push(view_queue_row(
                state,
                track,
                Message::PlayContextTrack(abs_idx),
                None,
            ));
        }
        if total_upcoming > MAX_QUEUE_DISPLAY {
            content = content.push(
                container(
                    text(format!("И ещё {} треков в очереди", total_upcoming - MAX_QUEUE_DISPLAY))
                        .size(12)
                        .color(theme::TEXT_LYRIC_INACTIVE),
                )
                .padding([4, 10]),
            );
        }
    }

    styled_scrollable(None, Some(ScrollList::Queue), content)
}

fn view_queue_row<'a>(
    state: &'a AppState,
    track: &'a Track,
    on_play: Message,
    on_remove: Option<Message>,
) -> Element<'a, Message> {
    let thumb = cover_box(state.thumbnails.get(&track.id), 40.0, 6.0, 16.0, false);

    let meta = column![
        text(&track.title).size(14).color(theme::TEXT_PRIMARY),
        text(&track.artist).size(12).color(theme::TEXT_SECONDARY),
    ]
    .spacing(2)
    .width(Length::Fill);

    let duration = text(format_duration(Duration::from_secs(track.duration_sec)))
        .size(12)
        .color(theme::TEXT_SECONDARY);

    let play_btn = button(
        row![thumb, meta, duration]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .style(theme::hover_row_button)
    .on_press(on_play)
    .padding([6, 10])
    .width(Length::Fill);

    let mut row_items = row![play_btn]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill);

    if let Some(remove_msg) = on_remove {
        row_items = row_items.push(
            button(icons::trash(16.0, theme::TEXT_SECONDARY))
                .style(theme::hover_row_button)
                .on_press(remove_msg)
                .padding(8),
        );
    }

    row_items.into()
}

fn view_lyrics_panel(state: &AppState) -> Element<'_, Message> {
    let Some(data) = &state.lyrics else {
        return container(
            text("Текст песни не найден")
                .size(16)
                .color(theme::TEXT_LYRIC_INACTIVE),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    };

    if data.lines.is_empty() {
        return container(
            text("Текст песни не найден")
                .size(16)
                .color(theme::TEXT_LYRIC_INACTIVE),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into();
    }

    let active_idx = if data.is_synced {
        Some(lyrics::find_active_line_index(&data.lines, state.position))
    } else {
        None
    };

    let progress = state.active_line_progress.clamp(0.0, 1.0);
    let mut lines_col = column![Space::with_height(160)].spacing(14);
    for (idx, line) in data.lines.iter().enumerate() {
        let is_active = active_idx == Some(idx);
        let line_color = if !data.is_synced {
            theme::TEXT_SECONDARY
        } else if is_active {
            lerp_color(theme::TEXT_LYRIC_INACTIVE, Color::WHITE, progress)
        } else if state.prev_active_lyric_idx == Some(idx) {
            lerp_color(Color::WHITE, theme::TEXT_LYRIC_INACTIVE, progress)
        } else {
            theme::TEXT_LYRIC_INACTIVE
        };

        let mut line_label = text(&line.text).size(21).color(line_color);
        if is_active {
            line_label = line_label.font(theme::bold_font());
        }

        let mut btn = button(line_label)
            .style(theme::transparent_button)
            .padding([4, 8])
            .width(Length::Fill);

        if data.is_synced {
            btn = btn.on_press(Message::SeekTo(line.timestamp));
        }

        lines_col = lines_col.push(btn);
    }
    lines_col = lines_col.push(Space::with_height(160));

    styled_scrollable(Some(lyrics_scroll_id()), None, lines_col)
}

fn view_mini_player<'a>(
    state: &'a AppState,
    track: &'a crate::ytm::Track,
) -> Element<'a, Message> {
    let cover = cover_box(
        state
            .thumbnails
            .get(&track.id)
            .or(state.current_track_hq_cover.as_ref()),
        40.0,
        8.0,
        18.0,
        true,
    );

    let subtitle = match &state.pending_track {
        Some(pending) if state.current_track.is_some() => {
            format!("{} • Загрузка: {}...", track.artist, pending.title)
        }
        Some(_) => format!("{} • Загрузка...", track.artist),
        None => track.artist.clone(),
    };

    let title_btn = button(
        column![
            text(&track.title).size(15).color(theme::TEXT_PRIMARY),
            text(subtitle).size(12).color(theme::TEXT_SECONDARY),
        ]
        .spacing(2)
        .width(Length::Fill),
    )
    .style(theme::transparent_button)
    .on_press(Message::SwitchScreen(Screen::NowPlaying))
    .padding(0)
    .width(Length::Fill);

    let shuffle_btn = view_shuffle_button(state, 16.0, 8);

    let prev_btn = button(icons::prev(18.0, theme::TEXT_PRIMARY))
        .style(theme::hover_row_button)
        .on_press(Message::PrevTrack)
        .padding(8);

    let play_btn = button(play_button_icon(state, 18.0))
        .style(theme::primary_play_button)
        .on_press(Message::TogglePause)
        .padding(10);

    let next_btn = button(icons::next(18.0, theme::TEXT_PRIMARY))
        .style(theme::hover_row_button)
        .on_press(Message::NextTrack)
        .padding(8);

    let repeat_btn = view_repeat_button(state, 16.0, 8);

    let mini_controls = row![shuffle_btn, prev_btn, play_btn, next_btn, repeat_btn]
        .spacing(6)
        .align_y(Alignment::Center);

    let top_row = row![cover, title_btn, mini_controls]
        .spacing(12)
        .align_y(Alignment::Center)
        .width(Length::Fill);

    let shown_pos = if state.current_track.is_some() {
        state.position
    } else {
        Duration::ZERO
    };
    let seek_row = view_seek_bar(shown_pos, track.duration_sec, 11, 8);

    container(
        column![top_row, seek_row]
            .spacing(8)
            .width(Length::Fill),
    )
    .style(theme::glass_container)
    .padding([10, 14])
    .width(Length::Fill)
    .into()
}

fn view_seek_bar<'a>(
    position: Duration,
    duration_sec: u64,
    text_size: u16,
    spacing: u16,
) -> Element<'a, Message> {
    let total_secs = duration_sec.max(1) as f32;
    let pos_secs = position.as_secs_f32().min(total_secs);

    row![
        text(format_duration(position))
            .size(text_size)
            .color(theme::TEXT_SECONDARY),
        slider(0.0..=total_secs, pos_secs, Message::SeekChanged)
            .style(theme::sleek_slider)
            .step(0.5_f32)
            .width(Length::Fill),
        text(format_duration(Duration::from_secs(duration_sec)))
            .size(text_size)
            .color(theme::TEXT_SECONDARY),
    ]
    .spacing(spacing)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

fn cover_box<'a>(
    handle: Option<&image_widget::Handle>,
    size: f32,
    radius: f32,
    icon_size: f32,
    clip: bool,
) -> Element<'a, Message> {
    let content: Element<'a, Message> = match handle {
        Some(h) => image_widget(h.clone())
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .content_fit(ContentFit::Cover)
            .into(),
        None => container(icons::lyrics(icon_size, theme::TEXT_SECONDARY))
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .center_x(Length::Fixed(size))
            .center_y(Length::Fixed(size))
            .into(),
    };

    container(content)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .clip(clip)
        .style(move |_| iced::widget::container::Style {
            background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.06))),
            border: Border {
                color: Color::from_rgba(1.0, 1.0, 1.0, 0.1),
                width: 1.0,
                radius: radius.into(),
            },
            ..Default::default()
        })
        .into()
}

fn play_button_icon<'a>(state: &'a AppState, size: f32) -> iced::widget::svg::Svg<'a, Theme> {
    if state.pending_track.is_some() {
        icons::spinner(size, theme::ICON_ON_PRIMARY, 0.0)
    } else if state.is_paused {
        icons::play(size, theme::ICON_ON_PRIMARY)
    } else {
        icons::pause(size, theme::ICON_ON_PRIMARY)
    }
}

fn view_shuffle_button(state: &AppState, icon_size: f32, pad: u16) -> Element<'_, Message> {
    let active = state.shuffle_enabled;
    let color = if active {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    button(icons::shuffle(icon_size, color))
        .style(theme::playback_toggle_button(active))
        .on_press(Message::ToggleShuffle)
        .padding(pad)
        .into()
}

fn view_repeat_button(state: &AppState, icon_size: f32, pad: u16) -> Element<'_, Message> {
    let active = state.repeat_mode != RepeatMode::Off;
    let color = if active {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_SECONDARY
    };
    let icon = match state.repeat_mode {
        RepeatMode::One => icons::repeat_one(icon_size, color),
        RepeatMode::Off | RepeatMode::All => icons::repeat(icon_size, color),
    };
    button(icon)
        .style(theme::playback_toggle_button(active))
        .on_press(Message::CycleRepeatMode)
        .padding(pad)
        .into()
}

fn styled_scrollable<'a>(
    id: Option<scrollable::Id>,
    scroll_list: Option<ScrollList>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut widget = scrollable(
        container(content)
            .padding(Padding {
                top: 0.0,
                right: 16.0,
                bottom: 0.0,
                left: 0.0,
            })
            .width(Length::Fill),
    )
    .direction(theme::thin_scrollbar())
    .style(theme::sleek_scrollable)
    .width(Length::Fill)
    .height(Length::Fill);

    if let Some(scroll_id) = id {
        widget = widget.id(scroll_id);
    }

    if let Some(list) = scroll_list {
        widget = widget.on_scroll(move |vp| Message::ListScrolled {
            list,
            offset_y: vp.absolute_offset().y,
            viewport_h: vp.bounds().height,
            content_h: vp.content_bounds().height,
        });
    }

    widget.into()
}

fn lerp_color(from: Color, to: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a + (to.a - from.a) * t,
    }
}

fn screen_index(screen: Screen) -> i32 {
    match screen {
        Screen::Search => 0,
        Screen::Library => 1,
        Screen::NowPlaying => 2,
    }
}

fn right_tab_index(tab: RightPanelTab) -> i32 {
    match tab {
        RightPanelTab::Lyrics => 0,
        RightPanelTab::Queue => 1,
    }
}

fn screen_tab_weight(state: &AppState, screen: Screen) -> f32 {
    let animating = state.prev_screen.is_some() && state.screen_anim_progress < 1.0;
    if state.screen == screen {
        if animating {
            ease_out_cubic(state.screen_anim_progress)
        } else {
            1.0
        }
    } else if animating && state.prev_screen == Some(screen) {
        1.0 - ease_out_cubic(state.screen_anim_progress)
    } else {
        0.0
    }
}

fn right_tab_weight(state: &AppState, tab: RightPanelTab) -> f32 {
    let animating = state.prev_right_tab.is_some() && state.right_tab_anim_progress < 1.0;
    if state.right_panel_tab == tab {
        if animating {
            ease_out_cubic(state.right_tab_anim_progress)
        } else {
            1.0
        }
    } else if animating && state.prev_right_tab == Some(tab) {
        1.0 - ease_out_cubic(state.right_tab_anim_progress)
    } else {
        0.0
    }
}

fn view_screen_page(
    state: &AppState,
    screen: Screen,
    include_mini_player: bool,
) -> Element<'_, Message> {
    let body: Element<'_, Message> = match screen {
        Screen::Search => view_search_screen(state),
        Screen::Library => view_library_screen(state),
        Screen::NowPlaying => view_now_playing_screen(state),
    };

    if include_mini_player && screen != Screen::NowPlaying {
        if let Some(track) = state.current_track.as_ref().or(state.pending_track.as_ref()) {
            return column![body, view_mini_player(state, track)]
                .spacing(16)
                .width(Length::Fill)
                .height(Length::Fill)
                .into();
        }
    }

    body
}

fn view_animated_screen(state: &AppState, include_mini_player: bool) -> Element<'_, Message> {
    let curr = view_screen_page(state, state.screen, include_mini_player);
    let Some(prev_screen) = state.prev_screen.filter(|_| state.screen_anim_progress < 1.0) else {
        return curr;
    };

    let dir = if screen_index(state.screen) >= screen_index(prev_screen) {
        1.0
    } else {
        -1.0
    };
    SlideTransition::new(curr, state.screen_anim_progress, dir, 28.0).into()
}

fn view_animated_right_tab(state: &AppState) -> Element<'_, Message> {
    let view_tab = |tab| match tab {
        RightPanelTab::Lyrics => view_lyrics_panel(state),
        RightPanelTab::Queue => view_queue_panel(state),
    };

    let curr = view_tab(state.right_panel_tab);
    let Some(prev_tab) = state
        .prev_right_tab
        .filter(|_| state.right_tab_anim_progress < 1.0)
    else {
        return curr;
    };

    let dir = if right_tab_index(state.right_panel_tab) >= right_tab_index(prev_tab) {
        1.0
    } else {
        -1.0
    };
    SlideTransition::new(curr, state.right_tab_anim_progress, dir, 16.0).into()
}

fn format_duration(duration: Duration) -> String {
    let total = duration.as_secs();
    format!("{:02}:{:02}", total / 60, total % 60)
}
