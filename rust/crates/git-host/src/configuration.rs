//! Native executable resolution and per-child Git environment configuration.
use lithe_platform::fs::is_launchable_file;
use lithe_platform::paths::slash_separated;
use lithe_platform::Platform;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

const WINDOWS_GIT_SIBLINGS: &[&str] = &[
    "mingw64/bin/git.exe",
    "clangarm64/bin/git.exe",
    "mingw32/bin/git.exe",
    "ucrt64/bin/git.exe",
    "usr/bin/git.exe",
];

/// Resolves a user-selected executable or the first runnable Git on PATH.
///
/// On Windows, avoids double-spawning through the `Git\cmd\git.exe` wrapper
/// when its real sibling binary (such as `mingw64\bin\git.exe` or
/// `clangarm64\bin\git.exe`) exists under the same Git root and passes the
/// same launchability and containment checks.
pub fn executable(selected: Option<&str>) -> Option<PathBuf> {
    let platform = Platform::HOST;
    if selected.is_some() {
        return resolve_executable(selected, None, platform);
    }
    type ExecutableCache = Mutex<Option<(Option<OsString>, PathBuf)>>;
    static CACHE: OnceLock<ExecutableCache> = OnceLock::new();
    let path_env = std::env::var_os("PATH");
    let cache = CACHE.get_or_init(Default::default);
    if let Some((cached_env, cached_path)) = cache
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()
    {
        if *cached_env == path_env
            && cached_path
                .metadata()
                .is_ok_and(|metadata| is_launchable_file(&metadata))
        {
            return Some(cached_path.clone());
        }
    }
    let resolved = resolve_executable(None, path_env.as_deref(), platform);
    if let Some(ref resolved_path) = resolved {
        *cache.lock().unwrap_or_else(|poison| poison.into_inner()) =
            Some((path_env, resolved_path.clone()));
    }
    resolved
}

fn resolve_executable(
    selected: Option<&str>,
    path_env: Option<&std::ffi::OsStr>,
    platform: Platform,
) -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = match selected {
        Some(path) => vec![PathBuf::from(path)],
        None => {
            let name = platform.executable_name("git");
            std::env::split_paths(path_env.unwrap_or_default())
                .map(|directory| directory.join(&name))
                .collect()
        }
    };
    candidates
        .into_iter()
        .find(|path| {
            path.metadata()
                .is_ok_and(|metadata| is_launchable_file(&metadata))
        })
        .map(|path| unwrap_git_launcher(launch_path(path, platform), platform))
}

/// Replaces a Windows `...\cmd\git.exe` wrapper path with the underlying
/// real Git binary when present under the same Git installation root.
fn unwrap_git_launcher(path: PathBuf, platform: Platform) -> PathBuf {
    if !platform.is_windows() {
        return path;
    }
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return path;
    };
    if !file_name.eq_ignore_ascii_case("git.exe") {
        return path;
    }
    let Some(cmd_dir) = path.parent() else {
        return path;
    };
    let Some(cmd_name) = cmd_dir.file_name().and_then(|name| name.to_str()) else {
        return path;
    };
    if !cmd_name.eq_ignore_ascii_case("cmd") {
        return path;
    }
    let Some(root) = cmd_dir.parent() else {
        return path;
    };
    for sibling in WINDOWS_GIT_SIBLINGS {
        let candidate = root.join(sibling);
        if is_trusted_sibling(&candidate, root) {
            return launch_path(candidate, platform);
        }
    }
    path
}

fn is_trusted_sibling(candidate: &Path, root: &Path) -> bool {
    let Ok(symlink_meta) = candidate.symlink_metadata() else {
        return false;
    };
    if !candidate
        .metadata()
        .is_ok_and(|metadata| is_launchable_file(&metadata))
    {
        return false;
    }
    if !symlink_meta.file_type().is_symlink() {
        return true;
    }
    // Reject symlinks that escape the trusted Git installation root.
    let (Ok(canonical_candidate), Ok(canonical_root)) =
        (candidate.canonicalize(), root.canonicalize())
    else {
        return false;
    };
    canonical_candidate.starts_with(&canonical_root)
}

/// Some Windows hosts (disk-encryption or endpoint-security filters) make a Git started through a
/// backslash path print nothing to a captured pipe, while the same executable started through a
/// forward-slash path behaves normally. Windows accepts both separators, so launch with `/`.
/// Verbatim (`\\?\`) and UNC (`\\server`) paths keep their native form because `/` is not valid
/// there.
fn launch_path(path: PathBuf, platform: Platform) -> PathBuf {
    match path.to_str() {
        Some(text) if !text.starts_with(r"\\") => {
            PathBuf::from(slash_separated(text, platform).into_owned())
        }
        _ => path,
    }
}

/// Preserves inherited config entries and appends named invocation overrides.
/// When `values` is empty, `GIT_CONFIG_*` is left untouched while non-interactive
/// baseline environment variables (`GIT_PAGER`, `LC_ALL`, `GIT_TERMINAL_PROMPT`)
/// are still applied. No global process environment or config file is changed.
pub fn configure(command: &mut Command, values: &[(String, String)]) -> std::io::Result<()> {
    if !values.is_empty() {
        let inherited = inherited_count(std::env::var("GIT_CONFIG_COUNT").ok().as_deref())?;
        for (offset, (key, value)) in values.iter().enumerate() {
            command
                .env(format!("GIT_CONFIG_KEY_{}", inherited + offset), key)
                .env(format!("GIT_CONFIG_VALUE_{}", inherited + offset), value);
        }
        command.env("GIT_CONFIG_COUNT", (inherited + values.len()).to_string());
    }
    command
        .env("GIT_PAGER", "cat")
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0");
    Ok(())
}

fn inherited_count(value: Option<&str>) -> std::io::Result<usize> {
    match value {
        None => Ok(0),
        Some(value) => value
            .parse::<usize>()
            .ok()
            .filter(|count| *count <= 4096)
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "Invalid inherited Git configuration count",
                )
            }),
    }
}

/// Bounded native version probe cached by executable identity; replacement invalidates the cache.
pub fn version(
    program: &std::ffi::OsStr,
    mut cancelled: impl FnMut() -> bool,
) -> std::io::Result<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant, SystemTime};
    type Cache = HashMap<PathBuf, (u64, Option<SystemTime>, String)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let path = PathBuf::from(program);
    let metadata = path.metadata()?;
    let identity = (metadata.len(), metadata.modified().ok());
    let cache = CACHE.get_or_init(Default::default);
    if let Some((size, modified, version)) = cache
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&path)
    {
        if (*size, *modified) == identity {
            return Ok(version.clone());
        }
    }
    let started = Instant::now();
    let output = crate::run(
        Command::new(program).arg("--version"),
        None,
        || cancelled() || started.elapsed() >= Duration::from_secs(5),
        || {},
        |_, _| {},
    );
    if output.failure.is_some() || !output.status.is_some_and(|status| status.success()) {
        return Err(std::io::Error::other(
            "Could not determine Git version within the operation deadline",
        ));
    }
    let version = String::from_utf8(output.stdout)
        .map_err(|_| std::io::Error::other("Git version is not UTF-8"))?
        .trim()
        .to_owned();
    // An empty report is a broken probe, not an old Git; keep it out of the cache and name it.
    if version.is_empty() {
        return Err(std::io::Error::other(
            "Git exited successfully but printed no version output",
        ));
    }
    let mut cache = cache.lock().unwrap_or_else(|poison| poison.into_inner());
    if cache.len() >= 16 {
        cache.clear();
    }
    cache.insert(path, (identity.0, identity.1, version.clone()));
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inherited_configuration_rejects_invalid_and_unbounded_counts() {
        assert_eq!(inherited_count(None).unwrap(), 0);
        assert_eq!(inherited_count(Some("2")).unwrap(), 2);
        for value in ["", "-1", "bad", "4097", "18446744073709551615"] {
            assert!(inherited_count(Some(value)).is_err());
        }
    }

    #[test]
    fn windows_launch_paths_use_forward_slashes_except_unc_and_verbatim() {
        let launch = |path: &str| launch_path(PathBuf::from(path), Platform::Windows);
        assert_eq!(
            launch(r"D:\Program Files\Git\cmd\git.exe"),
            PathBuf::from("D:/Program Files/Git/cmd/git.exe")
        );
        assert_eq!(
            launch("D:/Git/cmd/git.exe"),
            PathBuf::from("D:/Git/cmd/git.exe")
        );
        for native in [r"\\server\share\git.exe", r"\\?\D:\Git\cmd\git.exe"] {
            assert_eq!(launch(native), PathBuf::from(native));
        }
    }

    #[test]
    fn unix_launch_paths_keep_backslashes_as_name_characters() {
        let path = PathBuf::from(r"/opt/odd\name/git");
        assert_eq!(launch_path(path.clone(), Platform::Unix), path);
    }

    struct TempTree(PathBuf);
    impl TempTree {
        fn new(name: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "lithe-git-host-config-{name}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn write_file(&self, rel: &str) -> PathBuf {
            let target = self.0.join(rel);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(&target, b"").unwrap();
            lithe_platform::fs::add_execute_bits(&target).unwrap();
            target
        }
    }
    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn windows_cmd_launcher_unwraps_to_real_sibling_while_unix_keeps_path() {
        let root = TempTree::new("unwrap");
        let cmd_git = root.write_file("cmd/git.exe");
        let mingw_git = root.write_file("mingw64/bin/git.exe");

        let resolved_win = unwrap_git_launcher(
            launch_path(cmd_git.clone(), Platform::Windows),
            Platform::Windows,
        );
        assert_eq!(resolved_win, launch_path(mingw_git, Platform::Windows));

        // Platform::Unix never rewrites a Windows launcher path.
        assert_eq!(
            unwrap_git_launcher(cmd_git.clone(), Platform::Unix),
            cmd_git
        );
    }

    #[test]
    fn windows_cmd_launcher_prefers_arch_sibling_order_and_falls_back() {
        let root = TempTree::new("order");
        let cmd_git = root.write_file("cmd/git.exe");
        // Without siblings, the launcher itself stays selected.
        assert_eq!(
            unwrap_git_launcher(
                launch_path(cmd_git.clone(), Platform::Windows),
                Platform::Windows
            ),
            launch_path(cmd_git.clone(), Platform::Windows)
        );

        let usr_git = root.write_file("usr/bin/git.exe");
        assert_eq!(
            unwrap_git_launcher(
                launch_path(cmd_git.clone(), Platform::Windows),
                Platform::Windows
            ),
            launch_path(usr_git, Platform::Windows)
        );

        let clangarm64_git = root.write_file("clangarm64/bin/git.exe");
        assert_eq!(
            unwrap_git_launcher(launch_path(cmd_git, Platform::Windows), Platform::Windows),
            launch_path(clangarm64_git, Platform::Windows)
        );
    }

    #[test]
    fn non_cmd_directory_is_not_rewritten_as_launcher() {
        let root = TempTree::new("non-cmd");
        let bin_git = root.write_file("bin/git.exe");
        let _mingw_git = root.write_file("mingw64/bin/git.exe");
        assert_eq!(
            unwrap_git_launcher(
                launch_path(bin_git.clone(), Platform::Windows),
                Platform::Windows
            ),
            launch_path(bin_git, Platform::Windows)
        );
    }
}
