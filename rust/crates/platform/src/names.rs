//! Windows file-name rules, checkable on every host.
//!
//! Windows reserves device names in every directory and strips or rejects
//! some characters, so a name that is ordinary on Unix can address a device,
//! open an alternate data stream, or be stored under a different name there.

use crate::Platform;

/// Whether `component` names a Windows device such as `CON` or `COM1`.
///
/// Windows ignores everything from the first `.` and compares without case,
/// so `con.txt` and `Lpt1.log` address devices too. Superscript digits count
/// because Windows treats `COM¹` to `COM³` and `LPT¹` to `LPT³` as devices.
pub fn is_reserved_device_name(component: &str) -> bool {
    let base = component
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        base.strip_prefix(prefix).is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

/// Whether Windows stores a file called `component` under exactly that name.
///
/// Rejects device names, a trailing `.` or space (Windows strips both),
/// control characters, and `< > : " | ? *`; a `:` would also open an
/// alternate data stream of another file.
pub fn is_portable_windows_component(component: &str) -> bool {
    !component.ends_with(['.', ' '])
        && !component
            .chars()
            .any(|character| character.is_control() || "<>:\"|?*".contains(character))
        && !is_reserved_device_name(component)
}

/// Whether two file names address the same file in one directory on
/// `platform`.
///
/// Windows compares file names without case, so `Helper.dll` and `helper.dll`
/// are one file there and two on Unix. A portable declaration that must stay
/// distinct in one directory on every platform checks both.
pub fn same_file_name(left: &str, right: &str, platform: Platform) -> bool {
    if platform.is_windows() {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

/// Whether two portable `/`-separated package-relative paths address the same
/// file on `platform`, comparing every component (directories included) with
/// the platform's file-name rule. `Lib/Panel.dll` and `lib/panel.dll` are one
/// file on Windows but two on Unix; `lib/panel.dll` and `other/panel.dll` stay
/// two files everywhere.
pub fn same_path(left: &str, right: &str, platform: Platform) -> bool {
    let mut left = left.split('/');
    let mut right = right.split('/');
    loop {
        match (left.next(), right.next()) {
            (Some(a), Some(b)) => {
                if !same_file_name(a, b, platform) {
                    return false;
                }
            }
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_portable_windows_component, is_reserved_device_name, same_file_name};
    use crate::Platform;

    #[test]
    fn device_names_are_reserved_with_any_extension_and_case() {
        for name in [
            "CON",
            "con.txt",
            "Prn",
            "aux.log",
            "NUL",
            "CONIN$",
            "conout$.x",
            "COM1",
            "lpt9.txt",
            "COM¹",
            "LPT³.log",
        ] {
            assert!(is_reserved_device_name(name), "{name}");
        }
    }

    #[test]
    fn names_that_only_resemble_devices_are_not_reserved() {
        for name in [
            "CONSOLE", "COM0", "COM10", "LPT", "xCON", "nul_file", ".CON",
        ] {
            assert!(!is_reserved_device_name(name), "{name}");
        }
    }

    #[test]
    fn windows_rejects_names_it_would_store_differently() {
        for name in [
            "file:stream",
            "CON.txt",
            "LPT1",
            "trailing.",
            "space ",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "a?b",
            "a*b",
            "tab\tname",
        ] {
            assert!(!is_portable_windows_component(name), "{name}");
        }
    }

    #[test]
    fn ordinary_names_are_portable() {
        for name in [
            "App.java",
            "mvnw",
            ".gitignore",
            "name with spaces.txt",
            "äpfel",
        ] {
            assert!(is_portable_windows_component(name), "{name}");
        }
    }

    #[test]
    fn windows_compares_file_names_without_case() {
        assert!(same_file_name(
            "Helper.dll",
            "helper.dll",
            Platform::Windows
        ));
        assert!(!same_file_name("Helper.dll", "helper.dll", Platform::Unix));
        assert!(same_file_name("helper.dll", "helper.dll", Platform::Unix));
        assert!(!same_file_name(
            "helper.dll",
            "other.dll",
            Platform::Windows
        ));
    }
}
