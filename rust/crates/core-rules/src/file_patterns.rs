//! Bounded file patterns: which files a rule means.
//!
//! A pattern without `/` matches the file name in any directory; one with `/`
//! matches the whole relative path. `*` and `?` stay within one path segment
//! and `**` stands for any number of whole segments. Matching ignores ASCII
//! case. File type mappings and the custom editors of plugins share it, so a
//! pattern means the same files everywhere.

/// Maximum UTF-8 byte length of a normalized pattern.
pub const MAX_PATTERN_BYTES: usize = 256;
/// Maximum wildcard tokens (`*`, `**`, or `?`) permitted in a single pattern.
pub const MAX_WILDCARDS_PER_PATTERN: usize = 4;

/// A checked pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePattern(String);

impl FilePattern {
    /// Normalizes `raw`: trims it and turns `\` into `/`. `None` for a pattern
    /// that is empty, too long, absolute, has too many wildcards, or has an
    /// empty, `.` or `..` segment.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_PATTERN_BYTES {
            return None;
        }
        if trimmed.contains(['\0', '\r', '\n']) {
            return None;
        }
        let normalized = trimmed.replace('\\', "/");
        if normalized.starts_with('/') || normalized.ends_with('/') {
            return None;
        }
        let mut wildcards = 0usize;
        for segment in normalized.split('/') {
            if segment.is_empty() || segment == "." || segment == ".." {
                return None;
            }
            if segment == "**" {
                wildcards += 1;
            } else if segment.contains("**") {
                return None;
            } else {
                wildcards += segment.bytes().filter(|b| matches!(b, b'*' | b'?')).count();
            }
            if wildcards > MAX_WILDCARDS_PER_PATTERN {
                return None;
            }
        }
        Some(Self(normalized))
    }

    /// The normalized pattern.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The normalized pattern, owned.
    pub fn into_string(self) -> String {
        self.0
    }

    /// Whether the pattern means `target`.
    pub fn matches(&self, target: &FileTarget) -> bool {
        let lower = self.0.to_ascii_lowercase();
        let segments: Vec<&str> = lower.split('/').collect();
        if segments.len() == 1 && segments[0] != "**" {
            return match_glob_segment(segments[0].as_bytes(), target.file_name().as_bytes());
        }
        match_segments(&segments, &target.segments)
    }

    /// How closely the pattern describes a file: the greater of two matching
    /// patterns wins.
    pub fn specificity(&self) -> Specificity {
        let has_slash = self.0.contains('/');
        let has_glob = self.0.contains(['*', '?']);
        let tier = match (has_slash, has_glob) {
            (true, false) => 4,
            (false, false) => 3,
            (true, true) => 2,
            (false, true) => 1,
        };
        let literal_bytes = self
            .0
            .bytes()
            .filter(|b| !matches!(b, b'*' | b'?' | b'/'))
            .count();
        Specificity {
            tier,
            literal_bytes,
            pattern_bytes: self.0.len(),
        }
    }
}

/// Orders matching patterns: an exact path, then an exact name, then a path
/// glob, then a name glob, and the longer one among equals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Specificity {
    tier: u8,
    literal_bytes: usize,
    pattern_bytes: usize,
}

/// A file a pattern is matched against.
#[derive(Debug, Clone)]
pub struct FileTarget {
    /// ASCII-lowercase path segments, at least one.
    segments: Vec<String>,
}

impl FileTarget {
    /// Reads a file name, a relative path or a full path. `None` for a blank
    /// path or one that names a directory.
    pub fn parse(raw: &str) -> Option<Self> {
        let mut trimmed = raw.trim().replace('\\', "/");
        if trimmed.is_empty() || trimmed.contains('\0') {
            return None;
        }
        // Strip optional Windows drive prefix (e.g. `C:/repo/uv.lock`) when a full path is supplied.
        let bytes = trimmed.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'/'
        {
            trimmed = trimmed[2..].to_owned();
        }
        while let Some(rest) = trimmed.strip_prefix("./") {
            trimmed = rest.to_owned();
        }
        let trimmed = trimmed.trim_start_matches('/');
        if trimmed.is_empty() || trimmed.ends_with('/') {
            return None;
        }
        let segments: Vec<String> = trimmed
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .map(str::to_ascii_lowercase)
            .collect();
        (!segments.is_empty()).then_some(Self { segments })
    }

    /// The file name in ASCII lower case.
    pub fn file_name(&self) -> &str {
        self.segments.last().map_or("", String::as_str)
    }
}

fn match_segments(pat: &[&str], path: &[String]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < path.len() {
        if pi < pat.len() && pat[pi] == "**" {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if pi < pat.len() && match_glob_segment(pat[pi].as_bytes(), path[ti].as_bytes()) {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == "**" {
        pi += 1;
    }
    pi == pat.len()
}

fn match_glob_segment(pat: &[u8], text: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < text.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_paths_match_their_files() {
        for (pattern, path, matches) in [
            ("*.md", "README.MD", true),
            ("*.md", "docs/guide/a.md", true),
            ("*.md", "a.mdx", false),
            ("docs/**/*.md", "docs/a.md", true),
            ("docs/**/*.md", "docs/guide/a.md", true),
            ("docs/**/*.md", "src/docs/a.md", false),
            ("docs/*.md", "docs/guide/a.md", false),
            ("Makefile", "sub/makefile", true),
            ("**", "any/file", true),
        ] {
            let parsed = FilePattern::parse(pattern).expect(pattern);
            let target = FileTarget::parse(path).expect(path);
            assert_eq!(parsed.matches(&target), matches, "{pattern} {path}");
        }
        for refused in ["", " ", "/a", "a/", "a//b", "../a", "a**", "*?*?*", "a\nb"] {
            assert_eq!(FilePattern::parse(refused), None, "{refused:?}");
        }
    }
}
