//! Native paths named by `file:` URIs, read with one platform's syntax.
//!
//! A host opens, reveals and searches the files a language server names, so
//! the rule that turns a `file:` URI into a local path belongs to Core: the
//! scheme, the authority, percent escapes and the Windows drive and UNC shapes
//! are decided here instead of in every platform layer that needs a path.

use crate::{hex_value, MAX_PATH_BYTES};
use lithe_platform::Platform;
use lithe_protocol::{CoreError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};

/// Largest number of URIs one `lsp.documentPath` request may carry. A host
/// resolves a whole answer at once, and a larger set is a caller bug.
pub const MAX_DOCUMENT_PATH_URIS: usize = 1024;

/// Path syntax of the host that opens the resolved paths.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NativePathPlatform {
    /// POSIX syntax: only an empty or `localhost` authority is local.
    Posix,
    /// Windows syntax: drive paths and UNC shares.
    Windows,
}

impl NativePathPlatform {
    /// The platform whose path rules the answers follow.
    pub const fn platform(self) -> Platform {
        match self {
            Self::Posix => Platform::Unix,
            Self::Windows => Platform::Windows,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    uris: Vec<String>,
    platform: NativePathPlatform,
}

/// `lsp.documentPath`: the native paths of `uris` under `platform`, one entry
/// per URI in the same order, `null` where a URI names no local file.
pub fn document_path_command(payload: Value) -> Result<Value, CoreError> {
    let request: Request = serde_json::from_value(payload).map_err(|error| {
        CoreError::new(ErrorCode::InvalidRequest, "Invalid document path request")
            .with_details(error.to_string())
    })?;
    if request.uris.len() > MAX_DOCUMENT_PATH_URIS {
        return Err(CoreError::new(
            ErrorCode::InvalidRequest,
            "Too many document URIs",
        ));
    }
    let platform = request.platform.platform();
    let paths: Vec<Option<String>> = request
        .uris
        .iter()
        .map(|uri| native_path_for_uri(uri, platform))
        .collect();
    Ok(json!({ "paths": paths }))
}

/// Native path a `file:` URI names on `platform`, or `None` when the URI names
/// no local file there.
///
/// Only a `file:` URI with an empty or `localhost` authority, no userinfo and
/// no port resolves; percent escapes are decoded first, so `file:///D%3A/x`
/// is the drive path `D:\x`. A malformed escape, bytes that are not UTF-8 and
/// a NUL in the decoded host or path name nothing. `?query` and `#fragment` are not
/// part of a path and are ignored, as the file a link target names is the one
/// before them. POSIX answers keep `/` and refuse every other authority.
/// Windows answers turn `/` into `\`: a drive path keeps its letter and loses
/// the leading slash of `file:///D:/…`, and a remote authority must name a UNC
/// share. This is lexical: it reads no file and grants no access to one.
pub fn native_path_for_uri(uri: &str, platform: Platform) -> Option<String> {
    if uri.len() > MAX_PATH_BYTES || uri.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return None;
    }
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    // A path is named through an authority (`file://host/p`) or rooted
    // (`file:/p`); an opaque `file:relative` names no local file.
    let (authority, raw_path) = match rest.strip_prefix("//") {
        Some(after) => {
            let end = after.find(['/', '?', '#']).unwrap_or(after.len());
            (Some(&after[..end]), &after[end..])
        }
        None => (None, rest),
    };
    let raw_path = &raw_path[..raw_path.find(['?', '#']).unwrap_or(raw_path.len())];
    if !raw_path.starts_with('/') {
        return None;
    }
    let host = match authority {
        // An `@` makes the authority carry userinfo, which no local file has.
        Some(authority) if authority.contains('@') => return None,
        Some(authority) => decode_component(authority)?,
        None => String::new(),
    };
    let path = decode_component(raw_path)?;
    if host.contains('\0') || path.contains('\0') {
        return None;
    }
    let local = host.is_empty() || host.eq_ignore_ascii_case("localhost");
    match platform {
        Platform::Unix => local.then_some(path),
        Platform::Windows => {
            if !local {
                if host.contains([':', '/', '\\']) || !has_unc_share(&path) {
                    return None;
                }
                return Some(windows_text(&format!("//{host}{path}")));
            }
            if let Some(after) = path.strip_prefix("//") {
                // `file:////host/share/x` leaves the share in the path.
                let (host, rest) = after.split_once('/')?;
                if host.is_empty()
                    || host.contains([':', '/', '\\'])
                    || !has_unc_share(&format!("/{rest}"))
                {
                    return None;
                }
                return Some(windows_text(&path));
            }
            let path = match path.as_bytes() {
                [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
                _ => path.as_str(),
            };
            is_windows_drive_absolute(path).then(|| windows_text(path))
        }
    }
}

/// Whether `path`, which starts with `/`, names a Windows share: its first
/// component is a real name, not empty, `.`, `..` or a drive.
fn has_unc_share(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    let share = rest.split(['/', '\\']).next().unwrap_or_default();
    !share.is_empty() && share != "." && share != ".." && !share.contains(':')
}

/// Whether `path` is `D:\…` or `D:/…`; a bare `D:` still needs a current
/// drive, so it names no file on its own.
fn is_windows_drive_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

/// `path` with every `/` written as the Windows separator.
fn windows_text(path: &str) -> String {
    path.replace('/', r"\")
}

/// Percent-decoded `value`, or `None` when an escape is malformed or the
/// decoded bytes are not UTF-8: a URI that cannot be read exactly names no
/// file, and a JSON answer cannot carry the bytes either.
fn decode_component(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_value(*bytes.get(index + 1)?)?;
            let low = hex_value(*bytes.get(index + 2)?)?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}
