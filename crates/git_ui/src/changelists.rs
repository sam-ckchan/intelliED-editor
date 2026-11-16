//! IntelliJ-style changelists: named groups of changed files, kept per
//! repository in `<git dir>/intellied/changelists.json`. Purely local
//! bookkeeping; git never sees them.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Result;
use anyhow::bail;
use serde::Deserialize;
use serde::Serialize;

pub(crate) const DEFAULT_CHANGELIST_NAME: &str = "Changes";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Changelist {
    pub id: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Changelists {
    /// In display order; never empty.
    pub lists: Vec<Changelist>,
    /// Where newly changed files go.
    pub active: u32,
    /// Changed file (repo path) to its changelist. Files not listed belong to the active one.
    #[serde(default)]
    pub files: BTreeMap<String, u32>,
}

impl Default for Changelists {
    fn default() -> Self {
        Self {
            lists: vec![Changelist { id: 0, name: DEFAULT_CHANGELIST_NAME.to_string() }],
            active: 0,
            files: BTreeMap::new(),
        }
    }
}

impl Changelists {
    pub fn file_path(repository_dir: &Path) -> PathBuf {
        repository_dir.join("intellied").join("changelists.json")
    }

    /// Reads the saved changelists; missing or unreadable files give the default.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|lists| lists.is_valid())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    fn is_valid(&self) -> bool {
        !self.lists.is_empty() && self.get(self.active).is_some()
    }

    pub fn get(&self, id: u32) -> Option<&Changelist> {
        self.lists.iter().find(|list| list.id == id)
    }

    pub fn list_of(&self, path: &str) -> u32 {
        self.files.get(path).copied().filter(|id| self.get(*id).is_some()).unwrap_or(self.active)
    }

    /// Pins every changed tracked file to a changelist (new ones to the active list)
    /// and forgets files that no longer have changes. Untracked files keep a
    /// changelist they were moved to (it applies once they're staged) but aren't
    /// given one. Returns whether anything changed.
    pub fn sync<'a>(
        &mut self,
        tracked: impl IntoIterator<Item = &'a str>,
        untracked: impl IntoIterator<Item = &'a str>,
    ) -> bool {
        let mut files = BTreeMap::new();
        for path in tracked {
            files.insert(path.to_string(), self.list_of(path));
        }
        for path in untracked {
            if let Some(list) = self.files.get(path).filter(|id| self.get(**id).is_some()) {
                files.insert(path.to_string(), *list);
            }
        }
        let changed = files != self.files;
        self.files = files;
        changed
    }

    fn check_name(&self, name: &str, except: Option<u32>) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            bail!("Changelist name can't be empty");
        }
        if self.lists.iter().any(|list| Some(list.id) != except && list.name == name) {
            bail!("Changelist \"{name}\" already exists");
        }
        Ok(name.to_string())
    }

    pub fn add(&mut self, name: &str) -> Result<u32> {
        let name = self.check_name(name, None)?;
        let id = self.lists.iter().map(|list| list.id + 1).max().unwrap_or(0);
        self.lists.push(Changelist { id, name });
        Ok(id)
    }

    pub fn rename(&mut self, id: u32, name: &str) -> Result<()> {
        let name = self.check_name(name, Some(id))?;
        if let Some(list) = self.lists.iter_mut().find(|list| list.id == id) {
            list.name = name;
        }
        Ok(())
    }

    /// Deletes a changelist other than the active one; its files move to the active list.
    pub fn remove(&mut self, id: u32) -> Result<()> {
        if id == self.active {
            bail!("The active changelist can't be deleted");
        }
        self.lists.retain(|list| list.id != id);
        let active = self.active;
        for list in self.files.values_mut() {
            if *list == id {
                *list = active;
            }
        }
        Ok(())
    }

    pub fn set_active(&mut self, id: u32) {
        if self.get(id).is_some() {
            self.active = id;
        }
    }

    pub fn move_files<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>, id: u32) {
        if self.get(id).is_none() {
            return;
        }
        for path in paths {
            self.files.insert(path.to_string(), id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Changelists;

    #[test]
    fn test_sync_assigns_new_files_to_active_and_forgets_committed() {
        let mut lists = Changelists::default();
        let fix = lists.add("fix").unwrap();
        assert!(lists.sync(["a", "b"], []));
        lists.set_active(fix);
        assert!(lists.sync(["a", "b", "c"], []));
        assert_eq!(lists.list_of("a"), 0);
        assert_eq!(lists.list_of("c"), fix);
        assert!(lists.sync(["c"], []));
        assert_eq!(lists.files.len(), 1);
        assert!(!lists.sync(["c"], []));
    }

    #[test]
    fn test_sync_keeps_untracked_files_moved_to_a_list() {
        let mut lists = Changelists::default();
        let fix = lists.add("fix").unwrap();
        lists.move_files(["new"], fix);
        assert!(!lists.sync([], ["new", "other"]));
        assert_eq!(lists.files.len(), 1);
        assert!(!lists.sync(["new"], ["other"]));
        assert_eq!(lists.list_of("new"), fix);
        assert!(lists.sync([], []));
        assert!(lists.files.is_empty());
    }

    #[test]
    fn test_unknown_file_belongs_to_active() {
        let mut lists = Changelists::default();
        let other = lists.add("other").unwrap();
        lists.files.insert("gone".into(), 42);
        assert_eq!(lists.list_of("gone"), 0);
        lists.set_active(other);
        assert_eq!(lists.list_of("x"), other);
        lists.set_active(99);
        assert_eq!(lists.active, other);
    }

    #[test]
    fn test_names_are_trimmed_unique_and_non_empty() {
        let mut lists = Changelists::default();
        lists.add("  ").unwrap_err();
        lists.add("Changes").unwrap_err();
        let id = lists.add(" fix ").unwrap();
        assert_eq!(lists.get(id).unwrap().name, "fix");
        lists.rename(id, "Changes").unwrap_err();
        lists.rename(id, "fix").unwrap();
        lists.rename(id, "fix 2").unwrap();
        assert_eq!(lists.get(id).unwrap().name, "fix 2");
        assert_ne!(lists.add("b").unwrap(), id);
    }

    #[test]
    fn test_remove_moves_files_to_active() {
        let mut lists = Changelists::default();
        let fix = lists.add("fix").unwrap();
        lists.sync(["a"], []);
        lists.move_files(["a"], fix);
        assert_eq!(lists.list_of("a"), fix);
        lists.remove(0).unwrap_err();
        lists.remove(fix).unwrap();
        assert_eq!(lists.lists.len(), 1);
        assert_eq!(lists.files["a"], 0);
    }

    #[test]
    fn test_move_files_ignores_unknown_list() {
        let mut lists = Changelists::default();
        lists.move_files(["a"], 7);
        assert!(lists.files.is_empty());
    }

    #[test]
    fn test_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = Changelists::file_path(dir.path());
        assert_eq!(Changelists::load(&path), Changelists::default());
        let mut lists = Changelists::default();
        let fix = lists.add("fix").unwrap();
        lists.set_active(fix);
        lists.sync(["a"], []);
        lists.save(&path).unwrap();
        assert_eq!(Changelists::load(&path), lists);
        std::fs::write(&path, r#"{"lists":[],"active":0}"#).unwrap();
        assert_eq!(Changelists::load(&path), Changelists::default());
    }
}
