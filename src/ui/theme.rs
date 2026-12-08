use iced::{
    font,
    widget::{button, container, image::Handle, scrollable, slider, text_input, toggler},
    Background, Border, Color, Font, Theme,
};
use image::imageops::{self, FilterType};

pub const BG_DARK: Color = Color::from_rgb(9.0 / 255.0, 9.0 / 255.0, 11.0 / 255.0);
pub const TEXT_PRIMARY: Color = Color::WHITE;
pub const TEXT_SECONDARY: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.65);
pub const TEXT_ARTIST_HERO: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.70);
pub const TEXT_LYRIC_INACTIVE: Color = Color::from_rgba(1.0, 1.0, 1.0, 0.35);
pub const ICON_ON_PRIMARY: Color = Color::from_rgb(10.0 / 255.0, 10.0 / 255.0, 10.0 / 255.0);

pub fn system_font() -> Font {
    if cfg!(target_os = "windows") {
        Font::with_name("Segoe UI")
    } else if cfg!(target_os = "macos") {
        Font::with_name("San Francisco")
    } else {
        Font::with_name("Inter")
    }
}

pub fn bold_font() -> Font {
    Font {
        weight: font::Weight::Bold,
        ..system_font()
    }
}

/// Decodes a cover image and builds a blurred, darkened 32x32 ambient backdrop handle.
#[cfg(test)]
pub fn generate_ambient_bg(image_bytes: &[u8]) -> Option<Handle> {
    let img = image::load_from_memory(image_bytes).ok()?;
    Some(generate_ambient_bg_from_image(&img))
}

/// Scales an already-decoded cover image to 32x32 (`FilterType::Triangle`), applies
/// Gaussian blur (`sigma = 4.0`), and darkens RGB channels by 45% (`* 0.55`).
pub fn generate_ambient_bg_from_image(img: &image::DynamicImage) -> Handle {
    let small = img.resize_exact(32, 32, FilterType::Triangle).to_rgba8();
    let mut blurred = imageops::blur(&small, 4.0);

    for pixel in blurred.pixels_mut() {
        pixel[0] = ((pixel[0] as f32) * 0.55).round() as u8;
        pixel[1] = ((pixel[1] as f32) * 0.55).round() as u8;
        pixel[2] = ((pixel[2] as f32) * 0.55).round() as u8;
    }

    Handle::from_rgba(32, 32, blurred.into_raw())
}

/// Translucent glassmorphism container style (`iced` 0.13).
pub fn glass_container(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.06))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.1),
            width: 1.0,
            radius: 14.0.into(),
        },
        ..container::Style::default()
    }
}

/// Capsule glass container style for header search bar and tab group.
pub fn pill_glass_container(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.06))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.1),
            width: 1.0,
            radius: 999.0.into(),
        },
        ..container::Style::default()
    }
}

/// Elevated glass popover container for track context menus.
pub fn floating_menu_container(_theme: &Theme) -> container::Style {
    container::Style {
        text_color: Some(TEXT_PRIMARY),
        background: Some(Background::Color(Color::from_rgba(0.11, 0.11, 0.14, 0.92))),
        border: Border {
            color: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            width: 1.0,
            radius: 14.0.into(),
        },
        ..container::Style::default()
    }
}

/// Row button style: transparent at rest, subtle white tint on hover/press.
pub fn hover_row_button(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => {
            Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.08)))
        }
        button::Status::Active | button::Status::Disabled => None,
    };

    button::Style {
        background,
        text_color: TEXT_PRIMARY,
        border: Border {
            radius: 10.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Circular toggle button style for Shuffle / Repeat playback controls.
pub fn playback_toggle_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let background = match (active, status) {
            (true, button::Status::Hovered | button::Status::Pressed) => {
                Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.24)))
            }
            (true, _) => Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.16))),
            (false, button::Status::Hovered | button::Status::Pressed) => {
                Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.10)))
            }
            (false, _) => None,
        };

        button::Style {
            background,
            text_color: if active { TEXT_PRIMARY } else { TEXT_SECONDARY },
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

/// Circular glass control button for custom window title bar (minimize / maximize).
pub fn window_control_button(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered => Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.14))),
        button::Status::Pressed => Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.22))),
        button::Status::Active | button::Status::Disabled => None,
    };

    button::Style {
        background,
        text_color: TEXT_PRIMARY,
        border: Border {
            radius: 999.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Circular close button for custom window title bar with red accent on hover/press.
pub fn window_close_button(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered => Some(Background::Color(Color::from_rgba(0.91, 0.24, 0.28, 0.85))),
        button::Status::Pressed => Some(Background::Color(Color::from_rgba(0.80, 0.18, 0.22, 0.95))),
        button::Status::Active | button::Status::Disabled => None,
    };

    button::Style {
        background,
        text_color: TEXT_PRIMARY,
        border: Border {
            radius: 999.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Tab button style for header navigation pills.
#[allow(dead_code)]
pub fn tab_button(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    tab_button_animated(if active { 1.0 } else { 0.0 })
}

/// Smoothly interpolated tab button style (`active_amount` in `0.0..=1.0`).
pub fn tab_button_animated(
    active_amount: f32,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let t = active_amount.clamp(0.0, 1.0);
    move |_theme, status| {
        let rest_alpha = 0.16 * t;
        let bg_alpha = match status {
            button::Status::Hovered | button::Status::Pressed => rest_alpha.max(0.08),
            button::Status::Active | button::Status::Disabled => rest_alpha,
        };
        let background = (bg_alpha > 0.001)
            .then(|| Background::Color(Color::from_rgba(1.0, 1.0, 1.0, bg_alpha)));

        let text_alpha = 0.65 + (1.0 - 0.65) * t;

        button::Style {
            background,
            text_color: Color::from_rgba(1.0, 1.0, 1.0, text_alpha),
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

/// Circular white primary Play/Pause button (`#FFFFFF`, radius `999.0`).
pub fn primary_play_button(_theme: &Theme, status: button::Status) -> button::Style {
    let bg_color = match status {
        button::Status::Hovered => Color::from_rgb(0.92, 0.92, 0.92),
        button::Status::Pressed => Color::from_rgb(0.84, 0.84, 0.84),
        button::Status::Disabled => Color::from_rgba(1.0, 1.0, 1.0, 0.5),
        button::Status::Active => Color::WHITE,
    };

    button::Style {
        background: Some(Background::Color(bg_color)),
        text_color: ICON_ON_PRIMARY,
        border: Border {
            radius: 999.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    }
}

/// Transparent button style for clickable lyric lines and mini-player track title.
pub fn transparent_button(_theme: &Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: None,
        text_color: TEXT_PRIMARY,
        ..button::Style::default()
    }
}

/// Borderless search input placed inside a glass capsule container.
pub fn search_input(_theme: &Theme, _status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: TEXT_SECONDARY,
        placeholder: TEXT_LYRIC_INACTIVE,
        value: TEXT_PRIMARY,
        selection: Color::from_rgba(1.0, 1.0, 1.0, 0.25),
    }
}

/// Clean translucent slider style for seek and volume controls.
pub fn sleek_slider(_theme: &Theme, status: slider::Status) -> slider::Style {
    let handle_color = match status {
        slider::Status::Hovered | slider::Status::Dragged => Color::WHITE,
        slider::Status::Active => Color::from_rgba(1.0, 1.0, 1.0, 0.9),
    };

    slider::Style {
        rail: slider::Rail {
            backgrounds: (
                Background::Color(Color::WHITE),
                Background::Color(Color::from_rgba(1.0, 1.0, 1.0, 0.22)),
            ),
            width: 4.0,
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 6.0 },
            background: Background::Color(handle_color),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
    }
}

/// Clean glassmorphic switch style for settings toggles.
pub fn sleek_toggler(_theme: &Theme, status: toggler::Status) -> toggler::Style {
    match status {
        toggler::Status::Active { is_toggled: true } => toggler::Style {
            background: Color::from_rgba(1.0, 1.0, 1.0, 0.90),
            background_border_width: 0.0,
            background_border_color: Color::TRANSPARENT,
            foreground: ICON_ON_PRIMARY,
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
        },
        toggler::Status::Hovered { is_toggled: true } => toggler::Style {
            background: Color::WHITE,
            background_border_width: 0.0,
            background_border_color: Color::TRANSPARENT,
            foreground: ICON_ON_PRIMARY,
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
        },
        toggler::Status::Active { is_toggled: false } => toggler::Style {
            background: Color::from_rgba(1.0, 1.0, 1.0, 0.14),
            background_border_width: 1.0,
            background_border_color: Color::from_rgba(1.0, 1.0, 1.0, 0.18),
            foreground: Color::from_rgba(1.0, 1.0, 1.0, 0.80),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
        },
        toggler::Status::Hovered { is_toggled: false } => toggler::Style {
            background: Color::from_rgba(1.0, 1.0, 1.0, 0.22),
            background_border_width: 1.0,
            background_border_color: Color::from_rgba(1.0, 1.0, 1.0, 0.28),
            foreground: Color::WHITE,
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
        },
        toggler::Status::Disabled => toggler::Style {
            background: Color::from_rgba(1.0, 1.0, 1.0, 0.08),
            background_border_width: 0.0,
            background_border_color: Color::TRANSPARENT,
            foreground: Color::from_rgba(1.0, 1.0, 1.0, 0.35),
            foreground_border_width: 0.0,
            foreground_border_color: Color::TRANSPARENT,
        },
    }
}

/// Slim 6px vertical scrollbar configuration shared across all scrollable lists.
pub fn thin_scrollbar() -> scrollable::Direction {
    scrollable::Direction::Vertical(
        scrollable::Scrollbar::new()
            .width(6.0)
            .scroller_width(6.0),
    )
}

/// Custom translucent white scrollbar with transparent rail (no default blue accent).
pub fn sleek_scrollable(_theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let active_color = Color::from_rgba(1.0, 1.0, 1.0, 0.22);
    let active_hover_color = Color::from_rgba(1.0, 1.0, 1.0, 0.55);

    let scroller_color = match status {
        scrollable::Status::Active => active_color,
        scrollable::Status::Hovered {
            is_horizontal_scrollbar_hovered,
            is_vertical_scrollbar_hovered,
        } => {
            if is_vertical_scrollbar_hovered || is_horizontal_scrollbar_hovered {
                active_hover_color
            } else {
                active_color
            }
        }
        scrollable::Status::Dragged {
            is_horizontal_scrollbar_dragged,
            is_vertical_scrollbar_dragged,
        } => {
            if is_vertical_scrollbar_dragged || is_horizontal_scrollbar_dragged {
                active_hover_color
            } else {
                active_color
            }
        }
    };

    let rail = scrollable::Rail {
        background: Some(Background::Color(Color::TRANSPARENT)),
        border: Border::default(),
        scroller: scrollable::Scroller {
            color: scroller_color,
            border: Border {
                radius: 999.0.into(),
                ..Border::default()
            },
        },
    };

    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn generates_darkened_32x32_ambient_handle() {
        let white_img = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 255, 255, 255]));
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(white_img)
            .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .unwrap();

        let handle = generate_ambient_bg(&png_bytes).expect("ambient bg handle");
        match handle {
            Handle::Rgba {
                width,
                height,
                pixels,
                ..
            } => {
                assert_eq!(width, 32);
                assert_eq!(height, 32);
                assert_eq!(pixels.len(), 32 * 32 * 4);
                let center = ((16 * 32) + 16) * 4;
                assert!(pixels[center] <= 145 && pixels[center] >= 135);
                assert_eq!(pixels[center + 3], 255);
            }
            _ => panic!("expected Handle::Rgba"),
        }
    }
}
