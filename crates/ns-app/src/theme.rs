//! The colour themes of the interface.

use std::borrow::Cow;

use eframe::egui::{self, Color32, Stroke, ThemePreference, Visuals};
use rust_i18n::t;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// Light or dark, like the rest of the desktop.
    #[default]
    System,
    Light,
    Dark,
    Nord,
    Dracula,
    SolarizedLight,
    HighContrast,
}

/// Colours of what this application draws itself, which egui does not know.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    /// Behind the views.
    pub background: Color32,
    pub signal: Color32,
    pub too_loud: Color32,
    pub grid: Color32,
    pub playhead: Color32,
    pub text: Color32,
    pub weak_text: Color32,
    // The help calls these green, orange and purple.
    pub audio_pin: Color32,
    pub control_pin: Color32,
    pub video_pin: Color32,
}

impl Colors {
    pub const DARK: Self = Self {
        background: Color32::from_rgb(16, 18, 22),
        signal: Color32::from_rgb(80, 200, 140),
        too_loud: Color32::from_rgb(235, 80, 70),
        grid: Color32::from_gray(60),
        playhead: Color32::from_gray(230),
        text: Color32::GRAY,
        weak_text: Color32::DARK_GRAY,
        audio_pin: Color32::from_rgb(80, 200, 140),
        control_pin: Color32::from_rgb(230, 160, 60),
        video_pin: Color32::from_rgb(170, 120, 230),
    };

    const LIGHT: Self = Self {
        background: Color32::WHITE,
        signal: Color32::from_rgb(20, 135, 80),
        too_loud: Color32::from_rgb(205, 40, 30),
        grid: Color32::from_gray(205),
        playhead: Color32::from_gray(40),
        text: Color32::from_gray(90),
        weak_text: Color32::from_gray(130),
        audio_pin: Color32::from_rgb(20, 135, 80),
        control_pin: Color32::from_rgb(190, 105, 0),
        video_pin: Color32::from_rgb(125, 75, 200),
    };

    const NORD: Self = Self {
        background: Color32::from_rgb(36, 41, 51),
        signal: Color32::from_rgb(163, 190, 140),
        too_loud: Color32::from_rgb(224, 133, 141),
        grid: Color32::from_rgb(76, 86, 106),
        playhead: Color32::from_rgb(236, 239, 244),
        text: Color32::from_rgb(180, 188, 204),
        weak_text: Color32::from_rgb(129, 140, 162),
        audio_pin: Color32::from_rgb(163, 190, 140),
        control_pin: Color32::from_rgb(222, 150, 115),
        video_pin: Color32::from_rgb(190, 150, 200),
    };

    const DRACULA: Self = Self {
        background: Color32::from_rgb(30, 31, 41),
        signal: Color32::from_rgb(80, 250, 123),
        too_loud: Color32::from_rgb(255, 110, 110),
        grid: Color32::from_rgb(68, 71, 90),
        playhead: Color32::from_rgb(248, 248, 242),
        text: Color32::from_rgb(190, 192, 205),
        weak_text: Color32::from_rgb(125, 137, 180),
        audio_pin: Color32::from_rgb(80, 250, 123),
        control_pin: Color32::from_rgb(255, 184, 108),
        video_pin: Color32::from_rgb(189, 147, 249),
    };

    const SOLARIZED_LIGHT: Self = Self {
        background: Color32::from_rgb(255, 252, 243),
        signal: Color32::from_rgb(100, 120, 0),
        too_loud: Color32::from_rgb(196, 35, 31),
        grid: Color32::from_rgb(216, 209, 188),
        playhead: Color32::from_rgb(7, 54, 66),
        text: Color32::from_rgb(74, 96, 104),
        weak_text: Color32::from_rgb(112, 128, 130),
        audio_pin: Color32::from_rgb(85, 125, 0),
        control_pin: Color32::from_rgb(195, 100, 0),
        video_pin: Color32::from_rgb(130, 80, 195),
    };

    const HIGH_CONTRAST: Self = Self {
        background: Color32::BLACK,
        signal: Color32::from_rgb(0, 255, 128),
        too_loud: Color32::from_rgb(255, 110, 110),
        grid: Color32::from_gray(120),
        playhead: Color32::WHITE,
        text: Color32::WHITE,
        weak_text: Color32::from_gray(200),
        audio_pin: Color32::from_rgb(0, 255, 128),
        control_pin: Color32::from_rgb(255, 170, 0),
        video_pin: Color32::from_rgb(205, 150, 255),
    };
}

/// What the widgets of a coloured theme are made of.
struct Palette {
    dark: bool,
    /// Panels, windows and nodes.
    panel: Color32,
    /// The editor behind the nodes, and text fields.
    canvas: Color32,
    /// Buttons, then under the pointer.
    button: Color32,
    hovered: Color32,
    border: Color32,
    /// Around buttons too.
    outlined: bool,
    text: Color32,
    strong_text: Color32,
    weak_text_alpha: f32,
    accent: Color32,
    selection: Color32,
    warning: Color32,
    error: Color32,
}

const NORD: Palette = Palette {
    dark: true,
    panel: Color32::from_rgb(46, 52, 64),
    canvas: Color32::from_rgb(36, 41, 51),
    button: Color32::from_rgb(67, 76, 94),
    hovered: Color32::from_rgb(76, 86, 106),
    border: Color32::from_rgb(76, 86, 106),
    outlined: false,
    text: Color32::from_rgb(216, 222, 233),
    strong_text: Color32::from_rgb(236, 239, 244),
    weak_text_alpha: 0.7,
    accent: Color32::from_rgb(136, 192, 208),
    selection: Color32::from_rgb(62, 92, 120),
    warning: Color32::from_rgb(235, 203, 139),
    error: Color32::from_rgb(224, 133, 141),
};

const DRACULA: Palette = Palette {
    dark: true,
    panel: Color32::from_rgb(40, 42, 54),
    canvas: Color32::from_rgb(30, 31, 41),
    button: Color32::from_rgb(68, 71, 90),
    hovered: Color32::from_rgb(86, 90, 117),
    border: Color32::from_rgb(80, 84, 110),
    outlined: false,
    text: Color32::from_rgb(226, 226, 222),
    strong_text: Color32::from_rgb(248, 248, 242),
    weak_text_alpha: 0.7,
    accent: Color32::from_rgb(189, 147, 249),
    selection: Color32::from_rgb(92, 74, 138),
    warning: Color32::from_rgb(255, 184, 108),
    error: Color32::from_rgb(255, 110, 110),
};

const SOLARIZED_LIGHT: Palette = Palette {
    dark: false,
    panel: Color32::from_rgb(253, 246, 227),
    canvas: Color32::from_rgb(255, 252, 243),
    button: Color32::from_rgb(238, 232, 213),
    hovered: Color32::from_rgb(226, 218, 194),
    border: Color32::from_rgb(200, 193, 172),
    outlined: false,
    text: Color32::from_rgb(74, 96, 104),
    strong_text: Color32::from_rgb(7, 54, 66),
    weak_text_alpha: 0.8,
    accent: Color32::from_rgb(26, 105, 165),
    selection: Color32::from_rgb(178, 212, 234),
    warning: Color32::from_rgb(138, 100, 0),
    error: Color32::from_rgb(196, 35, 31),
};

const HIGH_CONTRAST: Palette = Palette {
    dark: true,
    panel: Color32::BLACK,
    canvas: Color32::BLACK,
    button: Color32::from_gray(26),
    hovered: Color32::from_gray(64),
    border: Color32::from_gray(190),
    outlined: true,
    text: Color32::WHITE,
    strong_text: Color32::WHITE,
    weak_text_alpha: 0.85,
    accent: Color32::from_rgb(255, 255, 0),
    selection: Color32::from_rgb(0, 80, 160),
    warning: Color32::from_rgb(255, 208, 0),
    error: Color32::from_rgb(255, 140, 140),
};

impl Palette {
    fn visuals(&self) -> Visuals {
        let mut visuals = if self.dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.panel;
        visuals.window_stroke.color = self.border;
        visuals.extreme_bg_color = self.canvas;
        visuals.code_bg_color = self.button;
        visuals.weak_text_alpha = self.weak_text_alpha;
        visuals.hyperlink_color = self.accent;
        visuals.warn_fg_color = self.warning;
        visuals.error_fg_color = self.error;
        visuals.text_cursor.stroke.color = self.accent;
        visuals.selection.bg_fill = self.selection;
        visuals.selection.stroke.color = self.strong_text;

        let widgets = &mut visuals.widgets;
        for (state, fill, border, text) in [
            (
                &mut widgets.noninteractive,
                self.panel,
                self.border,
                self.text,
            ),
            (&mut widgets.inactive, self.button, self.border, self.text),
            (
                &mut widgets.hovered,
                self.hovered,
                self.accent,
                self.strong_text,
            ),
            (
                &mut widgets.active,
                self.selection,
                self.accent,
                self.strong_text,
            ),
            (
                &mut widgets.open,
                self.hovered,
                self.border,
                self.strong_text,
            ),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke.color = border;
            state.fg_stroke.color = text;
        }
        widgets.inactive.bg_stroke = if self.outlined {
            Stroke::new(1.0, self.border)
        } else {
            Stroke::NONE
        };
        visuals
    }
}

impl Theme {
    /// In menu order.
    pub const ALL: [Self; 7] = [
        Self::System,
        Self::Light,
        Self::Dark,
        Self::Nord,
        Self::Dracula,
        Self::SolarizedLight,
        Self::HighContrast,
    ];

    /// The name under which the choice is remembered.
    pub fn code(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Nord => "nord",
            Self::Dracula => "dracula",
            Self::SolarizedLight => "solarized-light",
            Self::HighContrast => "high-contrast",
        }
    }

    /// The theme of the system if `code` is unknown.
    pub fn from_code(code: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|theme| theme.code() == code)
            .unwrap_or_default()
    }

    pub fn label(self) -> Cow<'static, str> {
        match self {
            Self::System => t!("theme.system"),
            Self::Light => t!("theme.light"),
            Self::Dark => t!("theme.dark"),
            Self::Nord => "Nord".into(),
            Self::Dracula => "Dracula".into(),
            Self::SolarizedLight => t!("theme.solarized_light"),
            Self::HighContrast => t!("theme.high_contrast"),
        }
    }

    /// `None` for the themes of egui.
    fn palette(self) -> Option<&'static Palette> {
        match self {
            Self::System | Self::Light | Self::Dark => None,
            Self::Nord => Some(&NORD),
            Self::Dracula => Some(&DRACULA),
            Self::SolarizedLight => Some(&SOLARIZED_LIGHT),
            Self::HighContrast => Some(&HIGH_CONTRAST),
        }
    }

    pub fn apply(self, ctx: &egui::Context) {
        // A coloured theme may have replaced one of them.
        ctx.set_visuals_of(egui::Theme::Dark, Visuals::dark());
        ctx.set_visuals_of(egui::Theme::Light, Visuals::light());
        let preference = match self.palette() {
            Some(palette) => {
                let base = if palette.dark {
                    egui::Theme::Dark
                } else {
                    egui::Theme::Light
                };
                ctx.set_visuals_of(base, palette.visuals());
                base.into()
            }
            None => match self {
                Self::Light => ThemePreference::Light,
                Self::Dark => ThemePreference::Dark,
                _ => ThemePreference::System,
            },
        };
        ctx.set_theme(preference);
        ctx.request_repaint();
    }

    pub fn colors(self, ctx: &egui::Context) -> Colors {
        match self {
            Self::System => match ctx.theme() {
                egui::Theme::Dark => Colors::DARK,
                egui::Theme::Light => Colors::LIGHT,
            },
            Self::Light => Colors::LIGHT,
            Self::Dark => Colors::DARK,
            Self::Nord => Colors::NORD,
            Self::Dracula => Colors::DRACULA,
            Self::SolarizedLight => Colors::SOLARIZED_LIGHT,
            Self::HighContrast => Colors::HIGH_CONTRAST,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The WCAG contrast ratio, from 1 to 21.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |color: Color32| {
            let [r, g, b, _] = egui::Rgba::from(color).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn codes_give_their_theme_back() {
        for theme in Theme::ALL {
            assert_eq!(Theme::from_code(theme.code()), theme);
        }
        assert_eq!(Theme::from_code("unknown"), Theme::System);
    }

    #[test]
    fn text_is_readable() {
        for theme in Theme::ALL {
            let Some(palette) = theme.palette() else {
                continue;
            };
            let least = if theme == Theme::HighContrast {
                7.0
            } else {
                4.5
            };
            let visuals = palette.visuals();
            let widgets = &visuals.widgets;
            let mut pairs = vec![
                (visuals.selection.stroke.color, visuals.selection.bg_fill),
                (visuals.text_color(), visuals.extreme_bg_color),
                (visuals.hyperlink_color, visuals.panel_fill),
                (visuals.warn_fg_color, visuals.panel_fill),
                (visuals.error_fg_color, visuals.panel_fill),
            ];
            for state in [
                &widgets.noninteractive,
                &widgets.inactive,
                &widgets.hovered,
                &widgets.active,
                &widgets.open,
            ] {
                pairs.push((state.text_color(), state.bg_fill));
            }
            for (text, fill) in pairs {
                let ratio = contrast(text, fill);
                assert!(ratio >= least, "{theme:?}: {text:?} on {fill:?}: {ratio}");
            }
        }
    }

    #[test]
    fn signals_and_pins_stand_out() {
        for theme in Theme::ALL {
            let ctx = egui::Context::default();
            theme.apply(&ctx);
            let visuals = ctx.style_of(ctx.theme()).visuals.clone();
            let colors = theme.colors(&ctx);
            let mut pairs = vec![
                (colors.signal, colors.background),
                (colors.too_loud, colors.background),
                (colors.playhead, colors.background),
                (colors.text, colors.background),
            ];
            for pin in [colors.audio_pin, colors.control_pin, colors.video_pin] {
                pairs.push((pin, visuals.window_fill));
                pairs.push((pin, visuals.extreme_bg_color));
            }
            for (color, fill) in pairs {
                let ratio = contrast(color, fill);
                assert!(ratio >= 3.0, "{theme:?}: {color:?} on {fill:?}: {ratio}");
            }
        }
    }

    #[test]
    fn coloured_themes_leave_nothing_behind() {
        let ctx = egui::Context::default();
        for coloured in Theme::ALL.into_iter().filter(|t| t.palette().is_some()) {
            for (theme, base, visuals) in [
                (Theme::Light, egui::Theme::Light, Visuals::light()),
                (Theme::Dark, egui::Theme::Dark, Visuals::dark()),
            ] {
                coloured.apply(&ctx);
                theme.apply(&ctx);
                assert_eq!(ctx.theme(), base);
                assert_eq!(ctx.style_of(base).visuals, visuals);
            }
        }
    }
}
