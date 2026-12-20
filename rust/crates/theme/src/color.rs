//! The registry is compiled into Core. User input never contains executable formulas.
//! Use sorted maps for stable CLI output and stable diagnostic ordering across hosts.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub(crate) type Colors = BTreeMap<String, String>;

#[derive(Clone, Deserialize)]
pub(crate) struct Entry {
    pub light: String,
    pub dark: String,
    pub description: String,
    pub derive: Option<Formula>,
}

/// Only the bundled registry can refer to other roles.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum Formula {
    Alias(String),
    Mix {
        base: String,
        tint: String,
        amount: f64,
    },
    Alpha {
        base: String,
        alpha: f64,
    },
}

pub(crate) static REGISTRY: LazyLock<BTreeMap<String, Entry>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("colors.json")).expect("bundled theme registry")
});

pub(crate) fn normalize(input: &str) -> Option<String> {
    let digits = input.strip_prefix('#')?;
    if !matches!(digits.len(), 3 | 4 | 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut result = String::from("#");
    for digit in digits.chars() {
        result.push(digit.to_ascii_uppercase());
        if digits.len() < 5 {
            result.push(digit.to_ascii_uppercase());
        }
    }
    if result.len() == 9 && result.ends_with("FF") {
        result.truncate(7);
    }
    Some(result)
}

/// Receives only validated six- or eight-digit colors.
fn channels(color: &str) -> [u8; 4] {
    let mut bytes = [255; 4];
    for (i, value) in bytes.iter_mut().take((color.len() - 1) / 2).enumerate() {
        *value = u8::from_str_radix(&color[1 + 2 * i..3 + 2 * i], 16).expect("normalized channel");
    }
    bytes
}

fn encode([r, g, b, a]: [u8; 4]) -> String {
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

pub(crate) fn mix(base: &str, tint: &str, weight: f64) -> String {
    let mut a = channels(base);
    for (value, other) in a.iter_mut().zip(channels(tint)) {
        *value = (f64::from(*value) * (1. - weight) + f64::from(other) * weight).round() as u8;
    }
    encode(a)
}

/// Composite in display sRGB. Terminal cells and syntax glyphs have no alpha.
pub(crate) fn opaque(color: &str, background: &str) -> String {
    if color.len() == 7 {
        return color.into();
    }
    mix(
        &background[..7],
        &color[..7],
        f64::from(channels(color)[3]) / 255.,
    )
}

impl Formula {
    /// A compatibility default does not count as an explicit dependency.
    fn evaluate(&self, colors: &Colors, origins: &Colors) -> Option<String> {
        let changed = |id: &str| origins[id] != "default";
        match self {
            Self::Alias(id) if changed(id) => Some(colors[id].clone()),
            Self::Mix { base, tint, amount } if changed(base) || changed(tint) => {
                Some(mix(&colors[base], &colors[tint], *amount))
            }
            Self::Alpha { base, alpha } if changed(base) => {
                let mut c = channels(&colors[base]);
                c[3] = (f64::from(c[3]) * alpha).round() as u8;
                Some(encode(c))
            }
            _ => None,
        }
    }
}

pub(crate) fn derive(colors: &mut Colors, origins: &mut Colors) {
    // The fixed dependency graph is shallow. Each pass marks only newly
    // reached nodes or refines a mix whose other input just changed.
    for _ in 0..REGISTRY.len() {
        let mut changed = false;
        for (id, entry) in REGISTRY.iter() {
            if !matches!(origins[id].as_str(), "default" | "derived") {
                continue;
            }
            if let Some(value) = entry
                .derive
                .as_ref()
                .and_then(|f| f.evaluate(colors, origins))
            {
                if origins[id] == "default" || colors[id] != value {
                    colors.insert(id.clone(), value);
                    origins.insert(id.clone(), "derived".into());
                    changed = true;
                }
            }
        }
        if !changed {
            return;
        }
    }
    unreachable!("the bundled color dependencies form an acyclic graph");
}

fn luminance(color: &str) -> f64 {
    let [r, g, b, _] = channels(color);
    let linear = |v: u8| {
        let v = f64::from(v) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

pub(crate) fn contrast(a: &str, b: &str) -> f64 {
    let (a, b) = (luminance(&opaque(a, b)), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
