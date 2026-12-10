//! CSS colour literals: recognised in copied text, written back as HEX, RGB
//! or HSL. Conversions follow CSS Color 4 (sRGB, HSL as defined there).

/// An sRGB colour with alpha, 8 bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

/// Longer text is never a single colour literal (`rgba(255, 255, 255, 0.5)`
/// is 24 characters); the cap keeps detection O(1) on large clips.
const MAX_LITERAL: usize = 48;

impl Rgba {
    /// The colour `text` is, when the whole trimmed text is one literal:
    /// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`/`rgba()` or
    /// `hsl()`/`hsla()` in comma or space syntax. Bare hex and colour names
    /// are not colours here: too many words and ids look like them.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.len() > MAX_LITERAL {
            return None;
        }
        if let Some(hex) = text.strip_prefix('#') {
            return parse_hex(hex);
        }
        let lower = text.to_ascii_lowercase();
        let (name, rest) = lower.split_once('(')?;
        let body = rest.strip_suffix(')')?;
        let (channels, alpha) = arguments(body)?;
        let alpha = match alpha {
            Some(a) => unit(a, 1.0)?,
            None => 1.0,
        };
        let [r, g, b] = match name.trim() {
            "rgb" | "rgba" => [
                unit(channels[0], 255.0)?,
                unit(channels[1], 255.0)?,
                unit(channels[2], 255.0)?,
            ],
            "hsl" | "hsla" => hsl_to_rgb(
                hue(channels[0])?,
                percent(channels[1])?,
                percent(channels[2])?,
            ),
            _ => return None,
        };
        Some(Self {
            red: to_byte(r),
            green: to_byte(g),
            blue: to_byte(b),
            alpha: to_byte(alpha),
        })
    }

    fn opaque(self) -> bool {
        self.alpha == u8::MAX
    }

    fn alpha_fraction(self) -> String {
        let alpha = f64::from(self.alpha) / 255.0;
        // Two decimals tell 8-bit alphas apart well enough; trailing zeros go.
        let text = format!("{alpha:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }

    /// `#1E90FF`, or `#1E90FF80` with alpha.
    pub fn hex(self) -> String {
        let Self {
            red,
            green,
            blue,
            alpha,
        } = self;
        if self.opaque() {
            format!("#{red:02X}{green:02X}{blue:02X}")
        } else {
            format!("#{red:02X}{green:02X}{blue:02X}{alpha:02X}")
        }
    }

    /// `rgb(30, 144, 255)`, or `rgba(30, 144, 255, 0.5)`.
    pub fn rgb(self) -> String {
        let Self {
            red, green, blue, ..
        } = self;
        if self.opaque() {
            format!("rgb({red}, {green}, {blue})")
        } else {
            format!("rgba({red}, {green}, {blue}, {})", self.alpha_fraction())
        }
    }

    /// `hsl(210, 100%, 56%)`, or `hsla(210, 100%, 56%, 0.5)`.
    pub fn hsl(self) -> String {
        let (h, s, l) = rgb_to_hsl(self);
        if self.opaque() {
            format!("hsl({h:.0}, {s:.0}%, {l:.0}%)")
        } else {
            format!("hsla({h:.0}, {s:.0}%, {l:.0}%, {})", self.alpha_fraction())
        }
    }
}

fn parse_hex(hex: &str) -> Option<Rgba> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok();
    let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    // A short form's digit d stands for dd (0xd * 17).
    let short = |i: usize| digit(i).map(|d| d * 17);
    match hex.len() {
        3 | 4 => Some(Rgba {
            red: short(0)?,
            green: short(1)?,
            blue: short(2)?,
            alpha: if hex.len() == 4 { short(3)? } else { u8::MAX },
        }),
        6 | 8 => Some(Rgba {
            red: pair(0)?,
            green: pair(2)?,
            blue: pair(4)?,
            alpha: if hex.len() == 8 { pair(6)? } else { u8::MAX },
        }),
        _ => None,
    }
}

/// Three channels and an optional alpha: `a, b, c[, d]` or `a b c[ / d]`.
fn arguments(body: &str) -> Option<([&str; 3], Option<&str>)> {
    let (channels, alpha) = if body.contains(',') {
        let mut parts = body.split(',').map(str::trim);
        let channels = [parts.next()?, parts.next()?, parts.next()?];
        let alpha = parts.next();
        if parts.next().is_some() {
            return None;
        }
        (channels, alpha)
    } else {
        let (channels, alpha) = match body.split_once('/') {
            Some((c, a)) => (c, Some(a.trim())),
            None => (body, None),
        };
        let mut parts = channels.split_whitespace();
        let channels = [parts.next()?, parts.next()?, parts.next()?];
        if parts.next().is_some() {
            return None;
        }
        (channels, alpha)
    };
    Some((channels, alpha))
}

/// A number scaled by `max`, or a percentage, as a fraction in `0..=1`.
fn unit(text: &str, max: f64) -> Option<f64> {
    let value = match text.strip_suffix('%') {
        Some(p) => p.trim().parse::<f64>().ok()? / 100.0,
        None => text.parse::<f64>().ok()? / max,
    };
    value.is_finite().then(|| value.clamp(0.0, 1.0))
}

fn percent(text: &str) -> Option<f64> {
    let value = text
        .strip_suffix('%')
        .unwrap_or(text)
        .trim()
        .parse::<f64>()
        .ok()?;
    value.is_finite().then(|| (value / 100.0).clamp(0.0, 1.0))
}

/// Degrees in `0..360`.
fn hue(text: &str) -> Option<f64> {
    let value: f64 = text
        .strip_suffix("deg")
        .unwrap_or(text)
        .trim()
        .parse()
        .ok()?;
    value.is_finite().then(|| value.rem_euclid(360.0))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255 first"
)]
fn to_byte(fraction: f64) -> u8 {
    (fraction.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// CSS Color 4, `hslToRgb`.
fn hsl_to_rgb(hue: f64, saturation: f64, lightness: f64) -> [f64; 3] {
    let f = |n: f64| {
        let k = (n + hue / 30.0) % 12.0;
        let a = saturation * lightness.min(1.0 - lightness);
        lightness - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [f(0.0), f(8.0), f(4.0)]
}

/// CSS Color 4, `rgbToHsl`: hue in degrees, saturation and lightness in %.
#[expect(
    clippy::float_cmp,
    reason = "max and min are r, g or b themselves: exact comparison, as in the spec"
)]
fn rgb_to_hsl(color: Rgba) -> (f64, f64, f64) {
    let [r, g, b] = [color.red, color.green, color.blue].map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let lightness = f64::midpoint(min, max);
    let delta = max - min;
    if delta == 0.0 {
        return (0.0, 0.0, lightness * 100.0);
    }
    let saturation = if lightness == 0.0 || lightness == 1.0 {
        0.0
    } else {
        (max - lightness) / lightness.min(1.0 - lightness)
    };
    let hue = if max == r {
        (g - b) / delta + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    } * 60.0;
    (hue, saturation * 100.0, lightness * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DODGER_BLUE: Rgba = Rgba {
        red: 30,
        green: 144,
        blue: 255,
        alpha: 255,
    };

    #[test]
    fn every_literal_form_reads_the_same_colour() {
        for text in [
            "#1e90ff",
            "#1E90FF",
            "  #1e90ffff\n",
            "rgb(30, 144, 255)",
            "rgb(30 144 255)",
            "rgba(30,144,255,1)",
            "RGB(30 144 255 / 100%)",
            "rgb(11.76% 56.47% 100%)",
            "hsl(209.6, 100%, 55.88%)",
            "hsl(209.6deg 100% 55.88% / 1)",
        ] {
            assert_eq!(Rgba::parse(text), Some(DODGER_BLUE), "{text}");
        }
    }

    #[test]
    fn short_hex_doubles_each_digit() {
        assert_eq!(
            Rgba::parse("#f80").map(Rgba::hex).as_deref(),
            Some("#FF8800")
        );
        assert_eq!(
            Rgba::parse("#f808").map(Rgba::hex).as_deref(),
            Some("#FF880088")
        );
    }

    #[test]
    fn text_that_only_looks_like_a_colour_is_not_one() {
        for text in [
            "1e90ff",
            "red",
            "#12345",
            "#ggg",
            "#1e90ff is blue",
            "rgb(1, 2)",
            "rgb(1, 2, 3, 4, 5)",
            "cmyk(1, 2, 3)",
            "rgb(1, 2, 3",
            "",
        ] {
            assert_eq!(Rgba::parse(text), None, "{text}");
        }
    }

    #[test]
    fn formats_round_trip() {
        let translucent = Rgba {
            alpha: 128,
            ..DODGER_BLUE
        };
        for color in [DODGER_BLUE, translucent] {
            for text in [color.hex(), color.rgb()] {
                assert_eq!(Rgba::parse(&text), Some(color), "{text}");
            }
        }
        assert_eq!(DODGER_BLUE.rgb(), "rgb(30, 144, 255)");
        assert_eq!(DODGER_BLUE.hsl(), "hsl(210, 100%, 56%)");
        assert_eq!(translucent.rgb(), "rgba(30, 144, 255, 0.5)");
        assert_eq!(translucent.hex(), "#1E90FF80");
    }

    #[test]
    fn greys_have_no_hue_or_saturation() {
        let grey = Rgba::parse("#808080").unwrap();
        assert_eq!(grey.hsl(), "hsl(0, 0%, 50%)");
    }
}
