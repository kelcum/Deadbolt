use std::collections::HashMap;

use serde_json::Value;

use super::color::Rgba;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Base {
    Dark,
    Light,
    Midnight,
    Darker,
}

impl Base {
    pub const ALL: [Base; 4] = [Base::Dark, Base::Light, Base::Midnight, Base::Darker];

    pub fn index(self) -> usize {
        match self {
            Base::Dark => 0,
            Base::Light => 1,
            Base::Midnight => 2,
            Base::Darker => 3,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Base::Dark => "dark",
            Base::Light => "light",
            Base::Midnight => "midnight",
            Base::Darker => "darker",
        }
    }

    pub fn from_index(index: u8) -> Option<Base> {
        Base::ALL.get(usize::from(index)).copied()
    }

    fn from_id(id: &str) -> Option<Base> {
        Base::ALL.into_iter().find(|base| base.id() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TokenIndex(pub usize);

pub const MOST_TOKENS: usize = 4096;

pub struct Tokens {
    names: Vec<String>,
    index: HashMap<String, TokenIndex>,
}

impl Tokens {
    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn find(&self, name: &str) -> Option<TokenIndex> {
        self.index.get(name).copied()
    }

    pub fn name(&self, token: TokenIndex) -> &str {
        self.names.get(token.0).map_or("", String::as_str)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Colors {
    tokens: usize,
    values: Vec<Rgba>,
}

impl Colors {
    pub fn of(&self, base: Base) -> &[Rgba] {
        &self.values[base.index() * self.tokens..][..self.tokens]
    }

    #[cfg(test)]
    pub fn get(&self, base: Base, token: TokenIndex) -> Option<Rgba> {
        self.of(base).get(token.0).copied()
    }

    fn set(&mut self, base: Base, token: TokenIndex, color: Rgba) {
        if token.0 < self.tokens {
            self.values[base.index() * self.tokens + token.0] = color;
        }
    }

    pub fn apply(&mut self, overrides: &Overrides) {
        for (base, token, color) in overrides.iter() {
            self.set(base, token, color);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides(Vec<(Base, TokenIndex, Rgba)>);

impl Overrides {
    pub fn push(&mut self, base: Base, token: TokenIndex, color: Rgba) {
        self.0.push((base, token, color));
    }

    pub fn iter(&self) -> impl Iterator<Item = (Base, TokenIndex, Rgba)> + '_ {
        self.0.iter().copied()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

pub fn build<'a>(originals: &Colors, layers: impl IntoIterator<Item = &'a Overrides>) -> Colors {
    let mut built = originals.clone();
    for layer in layers {
        built.apply(layer);
    }
    built
}

#[derive(Debug, PartialEq, Eq)]
pub enum ManaRefusal {
    NoThemes,
    MissingBase(Base),
    TwiceBase(Base),
    NoColors(Base),
    TooManyTokens(usize),
    KeysDiffer(Base),
    NotAColor { base: Base, token: String },
}

impl ManaRefusal {
    pub fn describe(&self) -> String {
        match self {
            ManaRefusal::NoThemes => "the built-in theme file has no themes list".to_owned(),
            ManaRefusal::MissingBase(base) => format!("the built-in theme file has no {} theme", base.id()),
            ManaRefusal::TwiceBase(base) => format!("the built-in theme file has the {} theme twice", base.id()),
            ManaRefusal::NoColors(base) => format!("the built-in {} theme has no colors", base.id()),
            ManaRefusal::TooManyTokens(count) => {
                format!("the built-in theme file has {count} colors, more than the {MOST_TOKENS} Equicord reads")
            }
            ManaRefusal::KeysDiffer(base) => {
                format!("the built-in {} theme names other colors than the dark one", base.id())
            }
            ManaRefusal::NotAColor { base, token } => {
                format!("the built-in {} theme's {token} is not a hex color", base.id())
            }
        }
    }
}

pub fn parse_mana(json: &Value) -> Result<(Tokens, Colors), ManaRefusal> {
    let themes = json
        .get("themes")
        .and_then(Value::as_array)
        .ok_or(ManaRefusal::NoThemes)?;
    let mut found: [Option<&serde_json::Map<String, Value>>; 4] = [None; 4];
    for theme in themes {
        let Some(base) = theme.get("id").and_then(Value::as_str).and_then(Base::from_id) else {
            continue;
        };
        let colors = theme
            .get("colors")
            .and_then(Value::as_object)
            .ok_or(ManaRefusal::NoColors(base))?;
        if found[base.index()].replace(colors).is_some() {
            return Err(ManaRefusal::TwiceBase(base));
        }
    }
    let mut maps = Vec::with_capacity(4);
    for base in Base::ALL {
        maps.push((base, found[base.index()].ok_or(ManaRefusal::MissingBase(base))?));
    }
    let mut names: Vec<String> = maps[0].1.keys().cloned().collect();
    names.sort_unstable();
    if names.len() > MOST_TOKENS {
        return Err(ManaRefusal::TooManyTokens(names.len()));
    }
    let mut values = Vec::with_capacity(names.len() * 4);
    for (base, colors) in maps {
        if colors.len() != names.len() {
            return Err(ManaRefusal::KeysDiffer(base));
        }
        for name in &names {
            let not_a_color = || ManaRefusal::NotAColor {
                base,
                token: name.clone(),
            };
            let text = colors.get(name).ok_or(ManaRefusal::KeysDiffer(base))?;
            let color = text.as_str().and_then(Rgba::hex).ok_or_else(not_a_color)?;
            values.push(color);
        }
    }
    let index = names
        .iter()
        .enumerate()
        .map(|(at, name)| (name.clone(), TokenIndex(at)))
        .collect();
    let tokens = names.len();
    Ok((Tokens { names, index }, Colors { tokens, values }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Difference {
    pub base: Base,
    pub token: TokenIndex,
    pub found: u32,
    pub expected: Rgba,
}

pub fn first_difference(expected: &Colors, base: Base, found: &[u32]) -> Option<Difference> {
    let wanted = expected.of(base);
    if let Some(at) = (0..wanted.len()).find(|&at| found.get(at) != Some(&wanted[at].0)) {
        return Some(Difference {
            base,
            token: TokenIndex(at),
            found: found.get(at).copied().unwrap_or_default(),
            expected: wanted[at],
        });
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn mana(dark: &[(&str, &str)], light: &[(&str, &str)]) -> Value {
        let colors = |pairs: &[(&str, &str)]| {
            Value::Object(
                pairs
                    .iter()
                    .map(|(name, color)| ((*name).to_owned(), Value::from(*color)))
                    .collect(),
            )
        };
        serde_json::json!({ "themes": [
            { "id": "dark", "colors": colors(dark) },
            { "id": "light", "colors": colors(light) },
            { "id": "midnight", "colors": colors(dark) },
            { "id": "darker", "colors": colors(dark) },
        ] })
    }

    pub(crate) fn sample() -> (Tokens, Colors) {
        parse_mana(&mana(
            &[
                ("text-link", "#00a8fcff"),
                ("background-base-low", "#36373eff"),
                ("text-default", "#dbdee1ff"),
            ],
            &[
                ("text-link", "#006be7ff"),
                ("background-base-low", "#fbfbfbff"),
                ("text-default", "#313338ff"),
            ],
        ))
        .unwrap()
    }

    #[test]
    fn tokens_are_indexed_in_sorted_order_and_bases_by_their_id() {
        let (tokens, colors) = sample();
        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens.find("background-base-low"), Some(TokenIndex(0)));
        assert_eq!(tokens.find("text-default"), Some(TokenIndex(1)));
        assert_eq!(tokens.find("text-link"), Some(TokenIndex(2)));
        assert_eq!(tokens.find("text-normal"), None);
        assert_eq!(
            colors.of(Base::Dark),
            &[Rgba(0x36373eff), Rgba(0xdbdee1ff), Rgba(0x00a8fcff)]
        );
        assert_eq!(
            colors.of(Base::Light),
            &[Rgba(0xfbfbfbff), Rgba(0x313338ff), Rgba(0x006be7ff)]
        );
        assert_eq!(colors.of(Base::Darker), colors.of(Base::Dark));
    }

    #[test]
    fn a_theme_file_without_one_base_or_with_other_names_is_refused() {
        let mut json = mana(&[("a", "#000000ff")], &[("a", "#ffffffff")]);
        json["themes"].as_array_mut().unwrap().pop();
        assert_eq!(parse_mana(&json).err(), Some(ManaRefusal::MissingBase(Base::Darker)));
        let json = mana(&[("a", "#000000ff")], &[("b", "#ffffffff")]);
        assert_eq!(parse_mana(&json).err(), Some(ManaRefusal::KeysDiffer(Base::Light)));
        let json = mana(&[("a", "#000000ff")], &[("a", "white")]);
        assert_eq!(
            parse_mana(&json).err(),
            Some(ManaRefusal::NotAColor {
                base: Base::Light,
                token: "a".to_owned()
            })
        );
        let mut json = mana(&[("a", "#000000ff")], &[("a", "#ffffffff")]);
        json["themes"][2]["id"] = Value::from("light");
        assert_eq!(parse_mana(&json).err(), Some(ManaRefusal::TwiceBase(Base::Light)));
    }

    #[test]
    fn later_layers_win_and_no_layer_gives_the_originals_back() {
        let (tokens, originals) = sample();
        let link = tokens.find("text-link").unwrap();
        let low = tokens.find("background-base-low").unwrap();
        let mut first = Overrides::default();
        first.push(Base::Dark, link, Rgba(0x111111ff));
        first.push(Base::Light, low, Rgba(0x222222ff));
        let mut second = Overrides::default();
        second.push(Base::Dark, link, Rgba(0x333333ff));
        let mut quick = Overrides::default();
        quick.push(Base::Light, low, Rgba(0x44444480));

        let built = build(&originals, [&first, &second, &quick]);
        assert_eq!(
            built.of(Base::Dark),
            &[Rgba(0x36373eff), Rgba(0xdbdee1ff), Rgba(0x333333ff)]
        );
        assert_eq!(
            built.of(Base::Light),
            &[Rgba(0x44444480), Rgba(0x313338ff), Rgba(0x006be7ff)]
        );
        assert_eq!(built.of(Base::Midnight), originals.of(Base::Midnight));

        assert_eq!(build(&originals, []), originals);
    }

    #[test]
    fn the_first_color_that_differs_is_named() {
        let (_, colors) = sample();
        assert_eq!(
            first_difference(&colors, Base::Light, &[0xfbfbfbff, 0x313338ff, 0x006be7ff]),
            None
        );
        assert_eq!(
            first_difference(&colors, Base::Light, &[0xfbfbfbff, 0x31333800, 0x00000000]),
            Some(Difference {
                base: Base::Light,
                token: TokenIndex(1),
                found: 0x31333800,
                expected: Rgba(0x313338ff),
            })
        );
        assert_eq!(
            first_difference(&colors, Base::Dark, &[0x36373eff]),
            Some(Difference {
                base: Base::Dark,
                token: TokenIndex(1),
                found: 0,
                expected: Rgba(0xdbdee1ff),
            })
        );
    }
}
