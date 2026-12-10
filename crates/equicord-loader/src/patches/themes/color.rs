#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u32);

impl Rgba {
    fn from_channels(red: u8, green: u8, blue: u8, alpha: u8) -> Rgba {
        Rgba(u32::from_be_bytes([red, green, blue, alpha]))
    }

    pub fn hex(text: &str) -> Option<Rgba> {
        let digits = text.strip_prefix('#')?;
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let nibble = |at: usize| u8::from_str_radix(&digits[at..=at], 16).ok().map(|value| value * 17);
        let byte = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
        match digits.len() {
            3 => Some(Rgba::from_channels(nibble(0)?, nibble(1)?, nibble(2)?, 0xff)),
            4 => Some(Rgba::from_channels(nibble(0)?, nibble(1)?, nibble(2)?, nibble(3)?)),
            6 => Some(Rgba::from_channels(byte(0)?, byte(2)?, byte(4)?, 0xff)),
            8 => Some(Rgba::from_channels(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => None,
        }
    }

    pub fn parse(text: &str) -> Option<Rgba> {
        let text = text.trim();
        if text.starts_with('#') {
            return Rgba::hex(text);
        }
        let open = text.find('(')?;
        let name = text[..open].trim().to_ascii_lowercase();
        let inner = text[open + 1..].strip_suffix(')')?;
        let (channels, alpha) = arguments(inner)?;
        let alpha = match alpha {
            Some(alpha) => unit(alpha)?,
            None => 1.0,
        };
        let [red, green, blue] = match name.as_str() {
            "rgb" | "rgba" => channels.map(rgb_channel),
            "hsl" | "hsla" => hsl(hue(channels[0])?, percent(channels[1])?, percent(channels[2])?).map(Some),
            _ => return None,
        };
        Some(Rgba::from_channels(
            byte(red?),
            byte(green?),
            byte(blue?),
            byte(alpha * 255.0),
        ))
    }
}

fn byte(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

fn arguments(inner: &str) -> Option<([&str; 3], Option<&str>)> {
    let (main, slashed) = match inner.split_once('/') {
        Some((main, alpha)) => (main, Some(alpha.trim())),
        None => (inner, None),
    };
    let parts: Vec<&str> = if main.contains(',') {
        main.split(',').map(str::trim).collect()
    } else {
        main.split_whitespace().collect()
    };
    match (parts.as_slice(), slashed) {
        (&[a, b, c], alpha) => Some(([a, b, c], alpha)),
        (&[a, b, c, alpha], None) if main.contains(',') => Some(([a, b, c], Some(alpha))),
        _ => None,
    }
}

fn number(text: &str) -> Option<f64> {
    let value: f64 = text.parse().ok()?;
    value.is_finite().then_some(value)
}

fn percent(text: &str) -> Option<f64> {
    match text.strip_suffix('%') {
        Some(value) => number(value).map(|value| value / 100.0),
        None => number(text).map(|value| value / 100.0),
    }
}

fn unit(text: &str) -> Option<f64> {
    match text.strip_suffix('%') {
        Some(value) => number(value).map(|value| value / 100.0),
        None => number(text),
    }
    .map(|value| value.clamp(0.0, 1.0))
}

fn rgb_channel(text: &str) -> Option<f64> {
    match text.strip_suffix('%') {
        Some(value) => number(value).map(|value| value / 100.0 * 255.0),
        None => number(text),
    }
}

fn hue(text: &str) -> Option<f64> {
    let lower = text.to_ascii_lowercase();
    let degrees = if let Some(value) = lower.strip_suffix("deg") {
        number(value)?
    } else if let Some(value) = lower.strip_suffix("grad") {
        number(value)? * 0.9
    } else if let Some(value) = lower.strip_suffix("rad") {
        number(value)?.to_degrees()
    } else if let Some(value) = lower.strip_suffix("turn") {
        number(value)? * 360.0
    } else {
        number(&lower)?
    };
    Some(degrees.rem_euclid(360.0))
}

fn hsl(hue: f64, saturation: f64, lightness: f64) -> [f64; 3] {
    let (saturation, lightness) = (saturation.clamp(0.0, 1.0), lightness.clamp(0.0, 1.0));
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let side = hue / 60.0;
    let second = chroma * (1.0 - (side % 2.0 - 1.0).abs());
    let (red, green, blue) = match side as u32 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let lift = lightness - chroma / 2.0;
    [red, green, blue].map(|channel| (channel + lift) * 255.0)
}

#[cfg(test)]
mod tests {
    use super::Rgba;

    #[test]
    fn hex_colors_of_every_length_pack_as_rgba() {
        assert_eq!(Rgba::hex("#1a2"), Some(Rgba(0x11aa22ff)));
        assert_eq!(Rgba::hex("#1a28"), Some(Rgba(0x11aa2288)));
        assert_eq!(Rgba::hex("#5865F2"), Some(Rgba(0x5865f2ff)));
        assert_eq!(Rgba::hex("#5865f240"), Some(Rgba(0x5865f240)));
        for bad in ["5865f2", "#58", "#5865f", "#5865f2400", "#zzzzzz", "#", "#+1a2"] {
            assert_eq!(Rgba::hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn rgb_reads_commas_spaces_percentages_and_alpha() {
        assert_eq!(Rgba::parse("rgb(88, 101, 242)"), Some(Rgba(0x5865f2ff)));
        assert_eq!(Rgba::parse("RGBA(88,101,242,0.5)"), Some(Rgba(0x5865f280)));
        assert_eq!(Rgba::parse("rgb(88 101 242 / 25%)"), Some(Rgba(0x5865f240)));
        assert_eq!(Rgba::parse("rgb(100% 0% 50%)"), Some(Rgba(0xff0080ff)));
        assert_eq!(Rgba::parse("rgb(300, -4, 0)"), Some(Rgba(0xff0000ff)));
        for bad in [
            "rgb(1, 2)",
            "rgb(1 2 3 4)",
            "rgb(a, b, c)",
            "rgb(1, 2, 3",
            "rgb(1, 2, NaN)",
            "lab(1 2 3)",
        ] {
            assert_eq!(Rgba::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn hsl_converts_with_every_hue_unit() {
        assert_eq!(Rgba::parse("hsl(0, 100%, 50%)"), Some(Rgba(0xff0000ff)));
        assert_eq!(Rgba::parse("hsl(120deg 100% 25%)"), Some(Rgba(0x008000ff)));
        assert_eq!(Rgba::parse("hsla(240, 100%, 50%, 0.2)"), Some(Rgba(0x0000ff33)));
        assert_eq!(Rgba::parse("hsl(0.5turn 100% 50%)"), Some(Rgba(0x00ffffff)));
        assert_eq!(Rgba::parse("hsl(30, 100%, 50%)"), Some(Rgba(0xff8000ff)));
        assert_eq!(Rgba::parse("hsl(-120, 100%, 50%)"), Some(Rgba(0x0000ffff)));
        assert_eq!(Rgba::parse("hsl(0, 0%, 100%)"), Some(Rgba(0xffffffff)));
    }
}
