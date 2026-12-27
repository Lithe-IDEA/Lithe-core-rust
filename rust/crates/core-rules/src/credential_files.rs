//! Names of files that commonly hold credentials.

/// Whether `path` names a file that commonly holds a secret: an `.env` file, a
/// private key, or the login a command-line tool stores. Only the file name
/// counts, without regard to case; the file is never read.
pub fn may_hold_credentials(path: &str) -> bool {
    let path = path.replace('\\', "/").to_lowercase();
    let name = path.rsplit('/').next().unwrap_or("");
    name == ".env"
        || name.starts_with(".env.")
        || name == "credentials.json"
        || name == ".credentials.json"
        || name == "auth.json"
        || name == "id_rsa"
        || name == "id_ed25519"
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.ends_with(".p12")
        || name.ends_with(".pfx")
}

#[cfg(test)]
mod tests {
    use super::may_hold_credentials;

    #[test]
    fn only_the_file_name_decides() {
        for path in [
            ".env",
            "app/.ENV.local",
            "keys\\server.PEM",
            "home/.ssh/id_ed25519",
            "auth.json",
        ] {
            assert!(may_hold_credentials(path), "{path}");
        }
        for path in [
            "environment.ts",
            ".env/readme.md",
            "docs/keys.md",
            "auth.jsonc",
            "",
        ] {
            assert!(!may_hold_credentials(path), "{path}");
        }
    }
}
