//! URI and method validation.

use super::*;

pub(crate) fn validate_uri(value: &str) -> Result<(), CoreError> {
    if value.trim().is_empty() || value.contains('\0') {
        Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "LSP request requires a valid URI.",
        ))
    } else {
        Ok(())
    }
}

const MAX_LOCALE_BYTES: usize = 64;

const IRREGULAR_GRANDFATHERED_TAGS: &[&str] = &[
    "en-gb-oed",
    "i-ami",
    "i-bnn",
    "i-default",
    "i-enochian",
    "i-hak",
    "i-klingon",
    "i-lux",
    "i-mingo",
    "i-navajo",
    "i-pwn",
    "i-tao",
    "i-tay",
    "i-tsu",
    "sgn-be-fr",
    "sgn-be-nl",
    "sgn-ch-de",
];

/// Validates an optional LSP `initialize.locale` value as a bounded,
/// well-formed BCP 47 language tag (RFC 5646 §2.1).
pub fn validate_locale(locale: &str) -> Result<(), CoreError> {
    if is_bcp47_language_tag(locale) {
        Ok(())
    } else {
        Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Invalid language-server locale: expected a BCP 47 language tag.",
        )
        .with_details("locale"))
    }
}

fn is_bcp47_language_tag(tag: &str) -> bool {
    if tag.is_empty() || tag.len() > MAX_LOCALE_BYTES || !tag.is_ascii() {
        return false;
    }
    if IRREGULAR_GRANDFATHERED_TAGS
        .iter()
        .any(|grandfathered| tag.eq_ignore_ascii_case(grandfathered))
    {
        return true;
    }
    if tag.split('-').any(str::is_empty) {
        return false;
    }
    let mut parts = tag.split('-').peekable();
    if parts
        .peek()
        .is_some_and(|part| part.eq_ignore_ascii_case("x"))
    {
        parts.next();
        return consume_private_use(parts);
    }

    let Some(primary) = parts.next() else {
        return false;
    };
    if !is_ascii_alpha(primary) {
        return false;
    }
    match primary.len() {
        2..=3 => {
            for _ in 0..3 {
                if parts
                    .peek()
                    .is_some_and(|part| part.len() == 3 && is_ascii_alpha(part))
                {
                    parts.next();
                } else {
                    break;
                }
            }
        }
        4..=8 => {}
        _ => return false,
    }

    if parts
        .peek()
        .is_some_and(|part| part.len() == 4 && is_ascii_alpha(part))
    {
        parts.next();
    }
    if parts.peek().is_some_and(|part| {
        (part.len() == 2 && is_ascii_alpha(part))
            || (part.len() == 3 && part.bytes().all(|byte| byte.is_ascii_digit()))
    }) {
        parts.next();
    }

    let mut seen_variants: Vec<&str> = Vec::new();
    while let Some(&part) = parts.peek() {
        if !is_variant_subtag(part) {
            break;
        }
        if seen_variants
            .iter()
            .any(|seen| seen.eq_ignore_ascii_case(part))
        {
            return false;
        }
        seen_variants.push(part);
        parts.next();
    }

    // Track singletons (0-9, a-z except 'x') in a bitmask to reject duplicates.
    let mut seen_singletons: u64 = 0;
    while let Some(&singleton) = parts.peek() {
        let Some(bit) = extension_singleton_bit(singleton) else {
            break;
        };
        if (seen_singletons & bit) != 0 {
            return false;
        }
        seen_singletons |= bit;
        parts.next();
        let mut count = 0usize;
        while let Some(&part) = parts.peek() {
            if !(2..=8).contains(&part.len()) || !is_ascii_alnum(part) {
                break;
            }
            count += 1;
            parts.next();
        }
        if count == 0 {
            return false;
        }
    }

    if parts
        .peek()
        .is_some_and(|part| part.eq_ignore_ascii_case("x"))
    {
        parts.next();
        return consume_private_use(parts);
    }

    parts.next().is_none()
}

fn consume_private_use<'a>(mut parts: impl Iterator<Item = &'a str>) -> bool {
    let mut count = 0usize;
    for part in &mut parts {
        if !(1..=8).contains(&part.len()) || !is_ascii_alnum(part) {
            return false;
        }
        count += 1;
    }
    count > 0
}

fn is_ascii_alpha(value: &str) -> bool {
    value.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn is_ascii_alnum(value: &str) -> bool {
    value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn is_variant_subtag(value: &str) -> bool {
    let bytes = value.as_bytes();
    ((5..=8).contains(&bytes.len()) && bytes.iter().all(u8::is_ascii_alphanumeric))
        || (bytes.len() == 4
            && bytes[0].is_ascii_digit()
            && bytes[1..].iter().all(u8::is_ascii_alphanumeric))
}

fn extension_singleton_bit(value: &str) -> Option<u64> {
    let [byte] = value.as_bytes() else {
        return None;
    };
    let lower = byte.to_ascii_lowercase();
    let index = match lower {
        b'0'..=b'9' => lower - b'0',
        b'a'..=b'z' if lower != b'x' => 10 + (lower - b'a'),
        _ => return None,
    };
    Some(1u64 << index)
}

pub(crate) fn normalize_uri_for_comparison(uri: &str) -> String {
    let serialized = url::Url::parse(uri)
        .map(|url| url.to_string())
        .unwrap_or_else(|_| uri.to_owned());
    let bytes = serialized.as_bytes();
    let mut canonical = Vec::with_capacity(bytes.len());
    let mut index = 0;
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                let decoded = (high << 4) | low;
                if decoded.is_ascii_alphanumeric() || b"-._~".contains(&decoded) {
                    canonical.push(decoded);
                } else {
                    canonical.extend_from_slice(&[b'%', HEX[high as usize], HEX[low as usize]]);
                }
                index += 3;
                continue;
            }
        }
        canonical.push(bytes[index]);
        index += 1;
    }
    // The input was UTF-8 and only ASCII escapes were replaced.
    let mut normalized = String::from_utf8(canonical).expect("URI normalization preserves UTF-8");
    const FILE_PREFIX: &str = "file:///";
    if let Some(path) = normalized.strip_prefix(FILE_PREFIX) {
        let bytes = path.as_bytes();
        if bytes.len() >= 4 && bytes[0].is_ascii_alphabetic() && &bytes[1..4] == b"%3A" {
            let drive_index = FILE_PREFIX.len();
            normalized.replace_range(drive_index + 1..drive_index + 4, ":");
        }
        let bytes = normalized.as_bytes();
        let drive_index = FILE_PREFIX.len();
        if bytes.len() > drive_index + 1
            && bytes[drive_index].is_ascii_alphabetic()
            && bytes[drive_index + 1] == b':'
        {
            normalized[drive_index..drive_index + 1].make_ascii_lowercase();
        }
    }
    normalized
}

pub(crate) fn workspace_name_from_uri(uri: &str) -> String {
    let decoded = file_path_from_uri(uri);
    let separator = |character: char| {
        lithe_platform::paths::is_separator(character, lithe_platform::Platform::HOST)
    };
    decoded
        .trim_end_matches(separator)
        .rsplit(separator)
        .find(|component| !component.is_empty())
        .unwrap_or("workspace")
        .to_string()
}

pub(crate) fn validate_lsp_method(method: &str) -> Result<(), CoreError> {
    match method {
        "textDocument/completion"
        | "textDocument/hover"
        | "textDocument/signatureHelp"
        | "textDocument/definition"
        | "textDocument/declaration"
        | "textDocument/typeDefinition"
        | "textDocument/implementation"
        | "textDocument/references"
        | "textDocument/documentHighlight"
        | "textDocument/rename"
        | "textDocument/formatting"
        | "textDocument/rangeFormatting"
        | "textDocument/documentSymbol"
        | "textDocument/inlayHint"
        | "inlayHint/resolve"
        | "textDocument/semanticTokens/full"
        | "textDocument/foldingRange"
        | "textDocument/documentLink"
        | "workspace/symbol"
        | "textDocument/codeLens"
        | "textDocument/codeAction"
        | "completionItem/resolve"
        | "codeAction/resolve"
        | "workspace/executeCommand" => Ok(()),
        _ => Err(CoreError::new(
            ErrorCode::NotSupported,
            "Unsupported LSP client request method.",
        )
        .with_details(method.to_string())),
    }
}
