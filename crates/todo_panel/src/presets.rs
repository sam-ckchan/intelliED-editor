//! The saved filters and scopes and which of them is chosen, in `<data dir>/todo.json`, shared by every
//! project and window.

use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use gpui::App;
use gpui::Global;
use serde::Deserialize;
use serde::Serialize;
use util::ResultExt as _;

use crate::scan::PathScope;
use crate::scan::filter_regex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PresetKind {
    /// Patterns are regular expressions; a line matching any of them is listed.
    Filter,
    /// Patterns are paths and globs of the files to look into.
    Scope,
}

impl PresetKind {
    /// Why `patterns` can't be used.
    fn check(self, patterns: &[String]) -> Result<(), String> {
        match self {
            Self::Filter => filter_regex(patterns).map(drop).map_err(|error| last_line(&error.to_string()).to_string()),
            Self::Scope => PathScope::new(patterns).map(drop).map_err(|error| error.to_string()),
        }
    }
}

/// The reason in a multi-line error of the regex parser.
fn last_line(error: &str) -> &str {
    error.lines().last().unwrap_or_default().trim().trim_start_matches("error: ")
}

/// A named filter or scope.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Preset {
    pub(crate) name: String,
    pub(crate) patterns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Presets {
    pub(crate) items: Vec<Preset>,
    /// The chosen item's name; `None` is any TODO, or any file.
    pub(crate) chosen: Option<String>,
}

impl Presets {
    fn one(name: &str, patterns: &[&str]) -> Self {
        let patterns = patterns.iter().map(ToString::to_string).collect();
        Self { items: vec![Preset { name: name.into(), patterns }], chosen: Some(name.into()) }
    }

    pub(crate) fn chosen(&self) -> Option<&Preset> {
        self.items.iter().find(|item| Some(&item.name) == self.chosen.as_ref())
    }

    /// The chosen item's patterns; none when nothing is chosen.
    pub(crate) fn patterns(&self) -> &[String] {
        self.chosen().map_or(&[], |item| &item.patterns)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TodoPresets {
    pub(crate) filters: Presets,
    pub(crate) scopes: Presets,
}

impl Global for TodoPresets {}

/// Used until the first change is saved, so that deleting these or choosing none of them lasts.
impl Default for TodoPresets {
    fn default() -> Self {
        let sam = [r"\bTODO sam\b.*", r"\bTODO @sam\b.*", r"\bTODO: @sam\b.*", r"\bTODO/sam\b.*"];
        Self {
            filters: Presets::one("TODO sam", &sam),
            scopes: Presets::one("Project without .claude", &["!/.claude/"]),
        }
    }
}

impl TodoPresets {
    pub(crate) const fn get(&self, kind: PresetKind) -> &Presets {
        match kind {
            PresetKind::Filter => &self.filters,
            PresetKind::Scope => &self.scopes,
        }
    }

    /// Replaces the presets of `kind` and saves all of them.
    pub(crate) fn set(kind: PresetKind, presets: Presets, cx: &mut App) {
        let mut all = cx.global::<Self>().clone();
        match kind {
            PresetKind::Filter => all.filters = presets,
            PresetKind::Scope => all.scopes = presets,
        }
        // Not in the background, where two quick changes could be written in the wrong order.
        all.save(&presets_file()).log_err();
        cx.set_global(all);
    }

    fn load(file: &Path) -> Self {
        let Ok(json) = std::fs::read(file) else {
            return Self::default();
        };
        serde_json::from_slice(&json)
            .with_context(|| format!("reading {}", file.display()))
            .log_err()
            .unwrap_or_default()
    }

    fn save(&self, file: &Path) -> Result<()> {
        std::fs::write(file, serde_json::to_vec_pretty(self)?).with_context(|| format!("writing {}", file.display()))
    }
}

fn presets_file() -> PathBuf {
    paths::data_dir().join("todo.json")
}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(TodoPresets::load(&presets_file()));
}

/// The patterns typed one per line.
pub(crate) fn parse_patterns(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(String::from).collect()
}

/// `base`, numbered if an item has that name already.
pub(crate) fn unused_name(items: &[Preset], base: &str) -> String {
    let is_used = |name: &str| items.iter().any(|item| item.name == name);
    let numbered = (2..).map(|n| format!("{base} {n}"));
    std::iter::once(base.to_string()).chain(numbered).find(|name| !is_used(name)).unwrap_or_default()
}

/// The first item that can't be saved, and why.
pub(crate) fn find_invalid(kind: PresetKind, items: &[Preset]) -> Option<(usize, String)> {
    items.iter().enumerate().find_map(|(ix, item)| {
        let error = if item.name.is_empty() {
            "Enter a name".into()
        } else if items[..ix].iter().any(|other| other.name == item.name) {
            format!("The name \"{}\" is already used", item.name)
        } else if item.patterns.is_empty() {
            "Enter at least one pattern".into()
        } else {
            kind.check(&item.patterns).err()?
        };
        Some((ix, error))
    })
}

#[cfg(test)]
mod tests {
    use util::rel_path::RelPath;

    use super::*;

    fn preset(name: &str, patterns: &[&str]) -> Preset {
        Presets::one(name, patterns).items.remove(0)
    }

    #[test]
    fn test_default_filter_matches_each_spelling() {
        let regex = filter_regex(TodoPresets::default().filters.patterns()).unwrap();
        for text in
            ["TODO sam", "TODO @Sam", "todo sam", "Todo Sam", "TODO: @Sam", "TODO/sam", "todo/sam", "// TODO sam: x"]
        {
            assert!(regex.is_match(text), "{text}");
        }
        for text in ["TODO", "TODO: other", "TODO sample", "TODO @samuel", "sam", "mastodo sam"] {
            assert!(!regex.is_match(text), "{text}");
        }
    }

    #[test]
    fn test_default_scope_excludes_claude_folder() {
        let scope = PathScope::new(TodoPresets::default().scopes.patterns()).unwrap();
        let contains = |path: &str| scope.contains(RelPath::new(Path::new(path)).unwrap().as_ref());
        assert!(!contains(".claude/skills/deploy/SKILL.md"));
        assert!(contains("src/main.rs"));
        assert!(contains(".claude.json"));
        assert!(contains("docs/.claude/a.md"));
    }

    #[test]
    fn test_choice_survives_a_restart() {
        let file = std::env::temp_dir().join(format!("todo-presets-{}.json", std::process::id()));
        let mut presets = TodoPresets::load(&file);
        assert_eq!(presets, TodoPresets::default());
        assert_eq!(presets.filters.chosen().unwrap().name, "TODO sam");
        assert_eq!(presets.scopes.chosen().unwrap().name, "Project without .claude");

        presets.filters.items.push(preset("Hacks", &["hack"]));
        presets.filters.chosen = Some("Hacks".into());
        presets.scopes.chosen = None;
        presets.save(&file).unwrap();
        let loaded = TodoPresets::load(&file);
        assert_eq!(loaded, presets);
        assert_eq!(loaded.filters.patterns(), ["hack"]);
        assert_eq!(loaded.scopes.patterns(), [""; 0]);

        presets.filters = Presets::default();
        presets.scopes = Presets::default();
        presets.save(&file).unwrap();
        assert_eq!(TodoPresets::load(&file), presets);

        std::fs::write(&file, "{").unwrap();
        assert_eq!(TodoPresets::load(&file), TodoPresets::default());
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn test_get() {
        let presets = TodoPresets::default();
        assert_eq!(presets.get(PresetKind::Filter), &presets.filters);
        assert_eq!(presets.get(PresetKind::Scope), &presets.scopes);
    }

    #[test]
    fn test_chosen_item_that_is_gone() {
        let presets = Presets { chosen: Some("gone".into()), ..Presets::one("a", &["x"]) };
        assert_eq!(presets.chosen(), None);
        assert_eq!(presets.patterns(), [""; 0]);
    }

    #[test]
    fn test_parse_patterns() {
        assert_eq!(parse_patterns("  todo\n\n!/.claude/ \n"), ["todo", "!/.claude/"]);
        assert_eq!(parse_patterns(" \n"), [""; 0]);
    }

    #[test]
    fn test_unused_name() {
        let items = [preset("New filter", &[]), preset("New filter 2", &[])];
        assert_eq!(unused_name(&items, "New filter"), "New filter 3");
        assert_eq!(unused_name(&[], "New filter"), "New filter");
    }

    #[test]
    fn test_find_invalid() {
        let error = |kind, items: &[Preset]| find_invalid(kind, items);
        let valid = preset("a", &["x"]);
        assert_eq!(error(PresetKind::Filter, std::slice::from_ref(&valid)), None);
        assert_eq!(error(PresetKind::Filter, &[preset("", &["x"])]), Some((0, "Enter a name".into())));
        assert_eq!(
            error(PresetKind::Scope, &[valid.clone(), valid.clone()]),
            Some((1, "The name \"a\" is already used".into()))
        );
        assert_eq!(
            error(PresetKind::Scope, &[valid.clone(), preset("b", &[])]),
            Some((1, "Enter at least one pattern".into()))
        );
        assert_eq!(error(PresetKind::Filter, &[valid, preset("b", &["x", "("])]), Some((1, "unclosed group".into())));
        assert!(error(PresetKind::Scope, &[preset("b", &["a[", "b"])]).is_some());
    }

    #[test]
    fn test_last_line() {
        assert_eq!(last_line("regex parse error:\n    (\n    ^\nerror: unclosed group"), "unclosed group");
        assert_eq!(last_line(""), "");
    }
}
