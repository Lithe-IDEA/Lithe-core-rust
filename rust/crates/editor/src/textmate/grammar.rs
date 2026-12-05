//! Rules in a frozen collection of grammars. Includes resolve against the
//! grammar containing the rule, its enclosing repositories, and the root
//! grammar of the tokenizer. Compiled regexes are shared across sessions.

use super::{matcher::Pattern, selector::Selector, Tokenizer};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

pub(super) type Id = usize;

#[derive(Default)]
pub(super) struct Rule {
    pub parent: Option<Id>,
    pub owner: Id,
    pub repository: HashMap<String, Id>,
    pub children: Vec<Id>,
    pub include: String,
    pub name: String,
    pub content: String,
    pub start: Option<Pattern>,
    pub is_match: bool,
    pub end: Option<Pattern>,
    pub is_while: bool,
    pub end_last: bool,
    pub matches: Vec<(usize, Id)>,
    pub begin_caps: Option<Vec<(usize, Id)>>,
    pub end_caps: Option<Vec<(usize, Id)>>,
    pub while_caps: Option<Vec<(usize, Id)>>,
    pub retokenize: bool,
}

/// Registered TextMate grammars. Finish registration before sharing the set with workers.
#[derive(Default)]
pub struct Grammars {
    pub(super) rules: Vec<Rule>,
    roots: HashMap<String, Id>,
    pub(super) injections: HashMap<Id, Vec<(i8, Selector, Id)>>,
}

impl Grammars {
    /// Register a JSON grammar with a scope name. Reject excessive resource sizes
    /// and roll back its rules if building the grammar fails.
    pub fn add(&mut self, source: &str) -> Result<(), String> {
        if source.len() > 2 * 1024 * 1024 {
            return Err("grammar exceeds 2 MiB".into());
        }
        let raw: Value = serde_json::from_str(source).map_err(|e| e.to_string())?;
        let name = raw["scopeName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing grammar scope")?;
        if self.roots.contains_key(name) {
            return Err(format!("duplicate grammar {name}"));
        }
        let root = self.rules.len();
        let built = (|| {
            self.read(&raw, None, root)?;
            self.rules[root].name = name.to_owned();
            let mut injections = Vec::new();
            if let Some(map) = raw["injections"].as_object() {
                // vscode-textmate enumerates JavaScript object keys. Array
                // indices precede named selectors even when declared later.
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by_key(|(name, _)| {
                    name.parse::<u32>()
                        .ok()
                        .filter(|i| i.to_string() == name.as_str())
                        .unwrap_or(u32::MAX)
                });
                for (source, rule) in entries {
                    let id = self.read(rule, Some(root), root)?;
                    for (priority, selector) in Selector::parse(source) {
                        injections.push((priority, selector, id));
                    }
                }
            }
            injections.sort_by_key(|i| i.0);
            Ok::<_, String>(injections)
        })();
        match built {
            Ok(injections) => {
                self.injections.insert(root, injections);
                self.roots.insert(name.to_owned(), root);
                Ok(())
            }
            Err(error) => {
                self.rules.truncate(root);
                Err(error)
            }
        }
    }

    /// Create a worker for one registered root. Other workers may reuse this collection.
    pub fn tokenizer(self: &Arc<Self>, scope: &str) -> Option<Tokenizer> {
        self.roots
            .get(scope)
            .map(|&root| Tokenizer::new(self.clone(), root))
    }

    fn read(&mut self, raw: &Value, parent: Option<Id>, owner: Id) -> Result<Id, String> {
        let id = self.rules.len();
        if id - owner >= 16_384 {
            return Err("too many grammar rules".into());
        }
        self.rules.push(Rule::default());
        let string = |key: &str| raw[key].as_str().unwrap_or_default();
        if ["match", "begin", "end", "while"]
            .iter()
            .any(|key| string(key).len() > super::MAX_PATTERN_BYTES)
        {
            return Err("regex exceeds 32 KiB".into());
        }
        let pattern = |key: &str| {
            raw[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(Pattern::new)
        };
        if !raw.is_object() {
            return Err("expected a grammar rule object".into());
        }
        if ["name", "contentName"]
            .iter()
            .any(|key| string(key).len() > 1024)
        {
            return Err("scope name list exceeds 1024 bytes".into());
        }
        let mut r = Rule {
            parent,
            owner,
            name: string("name").into(),
            content: string("contentName").into(),
            include: string("include").into(),
            is_match: !string("match").is_empty(),
            start: pattern("match").or_else(|| pattern("begin")),
            is_while: !string("while").is_empty(),
            end: pattern("while").or_else(|| pattern("end")),
            end_last: match &raw["applyEndPatternLast"] {
                Value::Bool(flag) => *flag,
                Value::Number(number) => number.as_f64().is_some_and(|f| f != 0.0),
                Value::String(flag) => !matches!(flag.as_str(), "" | "0" | "false"),
                _ => false,
            },
            retokenize: raw["patterns"].is_array(),
            ..Default::default()
        };
        if r.start.is_some() && !r.is_match && r.end.is_none() {
            r.end = Some(Pattern::new("(?!)"));
        }
        if let Some(entries) = raw["repository"].as_object() {
            for (key, value) in entries {
                if value.is_object() {
                    r.repository
                        .insert(key.clone(), self.read(value, Some(id), owner)?);
                }
            }
        }
        if let Some(list) = raw["patterns"].as_array() {
            for value in list {
                if value.is_object() {
                    r.children.push(self.read(value, Some(id), owner)?);
                }
            }
        }
        for (key, target) in [
            ("captures", 0),
            ("beginCaptures", 1),
            ("endCaptures", 2),
            ("whileCaptures", 3),
        ] {
            let mut caps = Vec::new();
            match &raw[key] {
                Value::Object(entries) => {
                    // TextMate ignores note fields. For numeric aliases, the
                    // canonical spelling wins, then the lexically last spelling.
                    let mut numbered = std::collections::BTreeMap::new();
                    for (key, value) in entries {
                        if let Ok(n @ 0..=4096) = key.parse::<i32>() {
                            let canonical = n.to_string();
                            let entry = numbered.entry(n as usize).or_insert((key, value));
                            if key == &canonical || (entry.0 != &canonical && key > entry.0) {
                                *entry = (key, value);
                            }
                        }
                    }
                    for (n, (_, value)) in numbered {
                        if !value.is_null() {
                            caps.push((n, self.read(value, Some(id), owner)?));
                        }
                    }
                }
                Value::Array(entries) => {
                    for (n, value) in entries.iter().take(4097).enumerate() {
                        if value.is_object() {
                            caps.push((n, self.read(value, Some(id), owner)?));
                        }
                    }
                }
                _ => continue,
            }
            caps.sort_unstable_by_key(|pair| pair.0);
            match target {
                0 => r.matches = caps,
                1 => r.begin_caps = Some(caps),
                2 => r.end_caps = Some(caps),
                _ => r.while_caps = Some(caps),
            }
        }
        self.rules[id] = r;
        Ok(id)
    }

    pub(super) fn include(&self, id: Id, base: Id) -> Option<Id> {
        let r = &self.rules[id];
        match r.include.as_str() {
            "$self" => Some(r.owner),
            "$base" => Some(base),
            path => {
                if let Some(name) = path.strip_prefix('#') {
                    let mut at = Some(id);
                    while let Some(i) = at {
                        if let Some(found) = self.rules[i].repository.get(name) {
                            return Some(*found);
                        }
                        at = self.rules[i].parent;
                    }
                    None
                } else if let Some((scope, key)) = path.split_once('#') {
                    self.rules[*self.roots.get(scope)?]
                        .repository
                        .get(key)
                        .copied()
                } else {
                    self.roots.get(path).copied()
                }
            }
        }
    }
}
