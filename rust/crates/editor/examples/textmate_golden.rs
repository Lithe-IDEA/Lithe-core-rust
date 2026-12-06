//! Compare the Core-owned state machine with the desktop's VS Code oracle.
use lithe_editor::textmate::Grammars;
use std::{collections::BTreeMap, error::Error, fs, path::PathBuf, sync::Arc};

fn main() -> Result<(), Box<dyn Error>> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("expected desktop/internal/editor")?,
    );
    let only = std::env::args().nth(2);
    let data = root.join("textmate/testdata");
    let mut registry = Grammars::default();
    for dir in [root.join("syntax/grammars"), data.join("grammars")] {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_some_and(|s| s == "json") {
                registry
                    .add(&fs::read_to_string(&path)?)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
    }
    let registry = Arc::new(registry);
    let samples: BTreeMap<String, String> =
        serde_json::from_slice(&fs::read(data.join("samples.json"))?)?;
    let mut passed = 0;
    let mut ran = 0;
    for (file, scope) in samples {
        if only.as_ref().is_some_and(|name| name != &file) {
            continue;
        }
        ran += 1;
        let mut worker = registry.tokenizer(&scope).ok_or("unknown grammar")?;
        let mut state = worker.initial();
        let source = fs::read_to_string(data.join(&file))?
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let expected = fs::read_to_string(data.join(format!("{file}.tokens")))?;
        let mut want_lines = expected.lines();
        let mut ok = true;
        for (num, line) in source.split('\n').enumerate() {
            let want: Vec<(usize, String)> =
                serde_json::from_str(want_lines.next().ok_or("missing expected line")?)?;
            let result = worker
                .line(line, &mut state, None, &|| false)
                .map_err(|e| format!("{file}: {e:?}"))?;
            let got: Vec<_> = result
                .tokens
                .iter()
                .map(|t| (line[..t.start].encode_utf16().count(), t.scopes.join(" ")))
                .collect();
            if got != want || result.stopped.is_some() {
                let pos = got
                    .iter()
                    .zip(&want)
                    .position(|(a, b)| a != b)
                    .unwrap_or(got.len().min(want.len()));
                eprintln!(
                    "{file}:{} token {pos}, {:?}: got {:?}, expected {:?}",
                    num + 1,
                    result.stopped,
                    got.get(pos),
                    want.get(pos)
                );
                ok = false;
                break;
            }
        }
        if ok && want_lines.next().is_none() {
            passed += 1;
        }
    }
    println!("{passed}/{ran} samples match");
    if passed != ran || ran == 0 {
        return Err("token mismatch".into());
    }
    let mut worker = registry
        .tokenizer("source.toml")
        .ok_or("missing TOML grammar")?;
    let mut state = worker.initial();
    let lock_entry = concat!(
        r#"sdist = { url = "https://files.pythonhosted.org/packages/0b/7d/bdbf3062e5dae31da8b3de1e3269110beb93d268df4a7f6d22b167c6cee0/annotated_doc-0.0.7.tar.gz", "#,
        r#"hash = "sha256:0a30ef8f5322a4173720ae6712dc9a5e58f5a19868f3f167b4b5778db066c2b5", size = 10764, upload-time = "2026-11-18T11:06:55.181Z" }"#,
    );
    let row = worker
        .line(lock_entry, &mut state, None, &|| false)
        .map_err(|e| format!("{e:?}"))?;
    for key in ["sdist", "url", "hash", "size", "upload-time"] {
        let byte = lock_entry
            .find(&format!("{key} ="))
            .ok_or("missing test key")?;
        let token = row
            .tokens
            .iter()
            .rev()
            .find(|t| t.start <= byte)
            .ok_or("missing token")?;
        if row.stopped.is_some()
            || !token
                .scopes
                .iter()
                .any(|s| s.as_ref() == "support.type.property-name.toml")
        {
            return Err(format!(
                "TOML key {key} has wrong scopes; line status {:?}",
                row.stopped
            )
            .into());
        }
    }
    println!("TOML lock entry: all 5 keys match");
    Ok(())
}
