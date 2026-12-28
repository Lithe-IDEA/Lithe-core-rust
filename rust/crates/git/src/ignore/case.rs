//! Adapts case-insensitive Git patterns to the case-sensitive glob matcher.

/// The caller folds the path. Git folds ordinary pattern letters, preserves
/// escaped literals and bracket list members, and checks bracket ranges against
/// both cases of each letter. `gix-glob` folds the pattern uniformly in its
/// own case-insensitive mode, which changes literal sets and range endpoints.
pub(super) fn fold_pattern(mut remaining: &[u8]) -> Option<Vec<u8>> {
    let mut folded = Vec::with_capacity(remaining.len());
    while let Some((&byte, rest)) = remaining.split_first() {
        remaining = rest;
        match byte {
            b'\\' => {
                let (&escaped, rest) = remaining.split_first()?;
                folded.extend_from_slice(&[byte, escaped]);
                remaining = rest;
            }
            b'[' => remaining = fold_class(remaining, &mut folded)?,
            _ => folded.push(byte.to_ascii_lowercase()),
        }
    }
    Some(folded)
}

fn fold_class<'a>(mut remaining: &'a [u8], folded: &mut Vec<u8>) -> Option<&'a [u8]> {
    folded.push(b'[');
    if let Some((&negation @ (b'!' | b'^'), rest)) = remaining.split_first() {
        folded.push(negation);
        remaining = rest;
    }

    let mut members = [false; 256];
    let mut previous = None;
    let mut first = true;
    while let Some((&byte, rest)) = remaining.split_first() {
        if byte == b']' && !first {
            for member in u8::MIN..=u8::MAX {
                if members[member as usize] {
                    if matches!(member, b'\\' | b'[' | b']' | b'-' | b'!' | b'^') {
                        folded.push(b'\\');
                    }
                    folded.push(member);
                }
            }
            folded.push(b']');
            return Some(rest);
        }
        first = false;
        if byte == b'[' {
            if let Some((name, rest)) = named_class(rest) {
                folded.extend_from_slice(b"[:");
                folded.extend_from_slice(if name == b"upper" { b"lower" } else { name });
                folded.extend_from_slice(b":]");
                previous = None;
                remaining = rest;
                continue;
            }
        }
        if byte == b'-' && rest.first().is_some_and(|&next| next != b']') {
            if let Some(start) = previous.take() {
                let (end, rest) = literal(rest)?;
                for member in start..=end {
                    members[member.to_ascii_lowercase() as usize] = true;
                }
                remaining = rest;
                continue;
            }
        }
        let (member, rest) = literal(remaining)?;
        members[member as usize] = true;
        previous = Some(member);
        remaining = rest;
    }
    None
}

fn literal(pattern: &[u8]) -> Option<(u8, &[u8])> {
    let (&byte, rest) = pattern.split_first()?;
    if byte == b'\\' {
        let (&escaped, rest) = rest.split_first()?;
        Some((escaped, rest))
    } else {
        Some((byte, rest))
    }
}

fn named_class(pattern: &[u8]) -> Option<(&[u8], &[u8])> {
    let pattern = pattern.strip_prefix(b":")?;
    let closing = pattern.iter().position(|&byte| byte == b']')?;
    let name = pattern[..closing].strip_suffix(b":")?;
    Some((name, &pattern[closing + 1..]))
}
