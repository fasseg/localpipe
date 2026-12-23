//! Every colour, distance, radius and text size, plus the styles of the built-in widgets.
//!
//! All surfaces are neutral greys so that they do not tint how generated images are perceived.

use iced::widget::{container, scrollable, slider, text_editor, text_input, toggler};
use iced::{Background, Border, Color, Font, Shadow, Theme, Vector, border};

pub const FONT: Font = Font::with_name("Fira Sans");

pub mod color {
    use iced::{Color, color};

    /// Behind images.
    pub const CANVAS: Color = color!(0x131313);
    pub const WINDOW: Color = color!(0x1a1a1a);
    pub const PANEL: Color = color!(0x202020);
    pub const CARD: Color = color!(0x262626);
    pub const CONTROL: Color = color!(0x323232);
    pub const CONTROL_HOVER: Color = color!(0x3d3d3d);
    pub const CONTROL_PRESSED: Color = color!(0x2a2a2a);
    pub const LINE: Color = color!(0x323232);
    /// Outlines of controls.
    pub const OUTLINE: Color = color!(0x4c4c4c);

    pub const TEXT: Color = color!(0xededed);
    pub const TEXT_SOFT: Color = color!(0xbababa);
    pub const TEXT_MUTED: Color = color!(0x9a9a9a);
    pub const TEXT_DISABLED: Color = color!(0x6e6e6e);

    pub const ACCENT: Color = color!(0x5cc5a5);
    pub const ACCENT_HOVER: Color = color!(0x74d6b8);
    pub const ACCENT_PRESSED: Color = color!(0x49ab8e);
    pub const ON_ACCENT: Color = color!(0x0c1f19);

    /// Only for errors and irreversible actions.
    pub const DANGER: Color = color!(0xf08a80);
    pub const DANGER_FILL: Color = color!(0x3a2624);
    pub const DANGER_FILL_HOVER: Color = color!(0x4a2f2c);

    pub const FOCUS: Color = color!(0xffffff);
    pub const SCRIM: Color = color!(0x0a0a0a, 0.72);
}

/// Spacing scale.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 56.0;
}

pub mod radius {
    pub const S: f32 = 4.0;
    pub const M: f32 = 8.0;
    pub const L: f32 = 12.0;
}

pub mod size {
    pub const CAPTION: f32 = 12.0;
    pub const LABEL: f32 = 13.0;
    pub const BODY: f32 = 14.0;
    pub const SUBTITLE: f32 = 16.0;
    pub const TITLE: f32 = 22.0;
    pub const HERO: f32 = 30.0;

    pub const ICON: f32 = 16.0;
    pub const CONTROL_HEIGHT: f32 = 36.0;
}

pub fn theme() -> Theme {
    Theme::custom(
        "localpipe",
        iced::theme::Palette {
            background: color::WINDOW,
            text: color::TEXT,
            primary: color::ACCENT,
            success: color::ACCENT,
            warning: color::TEXT_SOFT,
            danger: color::DANGER,
        },
    )
}

pub fn fill(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style::default().background(color)
}

pub fn card(_: &Theme) -> container::Style {
    container::Style::default().background(color::CARD).border(border::rounded(radius::L))
}

/// Holds text the user can read but not change, such as logs.
pub fn well(_: &Theme) -> container::Style {
    container::Style::default()
        .background(color::CANVAS)
        .border(border::rounded(radius::M).width(1).color(color::LINE))
}

pub fn alert(_: &Theme) -> container::Style {
    container::Style::default()
        .background(color::DANGER_FILL)
        .border(border::rounded(radius::L))
        .color(color::TEXT)
}

pub fn hint(_: &Theme) -> container::Style {
    container::Style::default()
        .background(color::CARD)
        .border(border::rounded(radius::L).width(1).color(color::OUTLINE))
}

pub fn floating(_: &Theme) -> container::Style {
    container::Style::default()
        .background(color::CARD)
        .border(border::rounded(radius::L).width(1).color(color::OUTLINE))
        .shadow(Shadow {
            color: Color::BLACK.scale_alpha(0.5),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 24.0,
        })
}

pub fn tooltip(_: &Theme) -> container::Style {
    container::Style::default()
        .background(color::CONTROL)
        .color(color::TEXT)
        .border(border::rounded(radius::S).width(1).color(color::OUTLINE))
}

fn field_border(focused: bool, hovered: bool) -> Border {
    let color = match (focused, hovered) {
        (true, _) => color::ACCENT,
        (_, true) => color::TEXT_DISABLED,
        _ => color::OUTLINE,
    };
    border::rounded(radius::M).width(1).color(color)
}

pub fn editor(_: &Theme, status: text_editor::Status) -> text_editor::Style {
    use text_editor::Status;
    text_editor::Style {
        background: color::CANVAS.into(),
        border: field_border(
            matches!(status, Status::Focused { .. }),
            matches!(status, Status::Hovered),
        ),
        placeholder: color::TEXT_MUTED,
        value: color::TEXT,
        selection: color::ACCENT.scale_alpha(0.35),
    }
}

pub fn input(_: &Theme, status: text_input::Status) -> text_input::Style {
    use text_input::Status;
    text_input::Style {
        background: color::CANVAS.into(),
        border: field_border(
            matches!(status, Status::Focused { .. }),
            matches!(status, Status::Hovered),
        ),
        icon: color::TEXT_MUTED,
        placeholder: color::TEXT_MUTED,
        value: color::TEXT,
        selection: color::ACCENT.scale_alpha(0.35),
    }
}

pub fn slider_style(_: &Theme, status: slider::Status) -> slider::Style {
    let handle = match status {
        slider::Status::Active => color::TEXT,
        slider::Status::Hovered | slider::Status::Dragged => color::FOCUS,
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (color::ACCENT.into(), color::OUTLINE.into()),
            width: 4.0,
            border: border::rounded(2),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 8.0 },
            background: handle.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
    }
}

pub fn toggler_style(_: &Theme, status: toggler::Status) -> toggler::Style {
    let (on, hovered) = match status {
        toggler::Status::Active { is_toggled } => (is_toggled, false),
        toggler::Status::Hovered { is_toggled } => (is_toggled, true),
        toggler::Status::Disabled { is_toggled } => (is_toggled, false),
    };
    let track = match (on, hovered) {
        (true, false) => color::ACCENT,
        (true, true) => color::ACCENT_HOVER,
        (false, false) => color::OUTLINE,
        (false, true) => color::TEXT_DISABLED,
    };
    toggler::Style {
        background: track.into(),
        background_border_width: 0.0,
        background_border_color: Color::TRANSPARENT,
        foreground: if on { color::ON_ACCENT } else { color::TEXT }.into(),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
        text_color: None,
        border_radius: None,
        padding_ratio: 0.16,
    }
}

pub fn scrollbar(_: &Theme, status: scrollable::Status) -> scrollable::Style {
    let hovered = match status {
        scrollable::Status::Active { .. } => false,
        scrollable::Status::Hovered {
            is_horizontal_scrollbar_hovered: x,
            is_vertical_scrollbar_hovered: y,
            ..
        } => x || y,
        scrollable::Status::Dragged { .. } => true,
    };
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: if hovered { color::TEXT_MUTED } else { color::OUTLINE }.into(),
            border: border::rounded(3),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(color::CONTROL),
            border: border::rounded(99).width(1).color(color::OUTLINE),
            shadow: Shadow::default(),
            icon: color::TEXT,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::color::*;
    use iced::Color;

    fn contrast(a: Color, b: Color) -> f32 {
        let (a, b) = (a.relative_luminance() + 0.05, b.relative_luminance() + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_meets_wcag_aa_on_every_surface_it_is_used_on() {
        for surface in [CANVAS, WINDOW, PANEL, CARD] {
            for text in [TEXT, TEXT_SOFT, TEXT_MUTED, ACCENT, DANGER] {
                assert!(contrast(text, surface) >= 4.5, "{text:?} on {surface:?}");
            }
        }
        for (text, surface) in [
            (TEXT, CONTROL),
            (TEXT, CONTROL_HOVER),
            (TEXT_SOFT, CONTROL),
            (TEXT, DANGER_FILL),
            (TEXT_SOFT, DANGER_FILL),
            (DANGER, DANGER_FILL),
            (DANGER, DANGER_FILL_HOVER),
            (ON_ACCENT, ACCENT),
            (ON_ACCENT, ACCENT_HOVER),
            (ON_ACCENT, ACCENT_PRESSED),
        ] {
            assert!(contrast(text, surface) >= 4.5, "{text:?} on {surface:?}");
        }
    }
}
