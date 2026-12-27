//! Renames that are saved in every file straight away and taken back as one. The files needn't be
//! open: the project keeps the buffers of the last few renames.

use std::path::PathBuf;

use fs::RenameOptions;
use gpui::App;
use gpui::Context;
use gpui::Entity;
use gpui::Task;
use language::Buffer;
use language::TransactionId;
use rustc_hash::FxHashSet;

use crate::Project;
use crate::buffer_store::ProjectTransaction;
use crate::lsp_store::LspStore;

/// How many renames can be taken back. Each one keeps its buffers in memory.
const MAX_SAVED_RENAMES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenameId(usize);

pub(crate) struct SavedRename {
    id: RenameId,
    old_name: String,
    new_name: String,
    edits: Vec<RenamedFile>,
    /// Files the language server moved along, from and to.
    moves: Vec<(PathBuf, PathBuf)>,
    undone: bool,
}

struct RenamedFile {
    buffer: Entity<Buffer>,
    transaction_id: TransactionId,
    /// The inserted texts: taking the rename back is only safe where they are still there.
    inserted: Vec<String>,
}

/// What saving, undoing or redoing a rename did, for the notification.
#[derive(Debug, Default)]
pub struct RenameReport {
    pub message: String,
    /// The files left out or not saved, with the reason.
    pub problems: Option<String>,
    pub unsaved: Vec<Entity<Buffer>>,
}

fn count(number: usize, noun: &str) -> String {
    format!("{number} {noun}{}", if number == 1 { "" } else { "s" })
}

/// `had_edits`: files whose unsaved edits were saved along.
fn saved_message(old: &str, new: &str, usages: usize, files: usize, had_edits: &[String]) -> String {
    let message = format!("Renamed {old} to {new}: {} in {}", count(usages, "usage"), count(files, "file"));
    if had_edits.is_empty() {
        return message;
    }
    format!("{message}. Earlier unsaved edits were saved too: {}", had_edits.join(", "))
}

fn problems_message(problems: &[(String, String)]) -> Option<String> {
    let files: Vec<_> = problems.iter().map(|(path, reason)| format!("{path} ({reason})")).collect();
    (!files.is_empty()).then(|| format!("Not saved: {}", files.join(", ")))
}

/// The moves that undo (`back`) or redo `moves`, in the order to make them.
fn moves_to_make(moves: &[(PathBuf, PathBuf)], back: bool) -> Vec<(PathBuf, PathBuf)> {
    if back { moves.iter().rev().map(|(from, to)| (to.clone(), from.clone())).collect() } else { moves.to_vec() }
}

fn path_of(buffer: &Entity<Buffer>, cx: &App) -> String {
    let file = buffer.read(cx).file();
    file.map_or_else(|| "untitled".into(), |file| file.path().as_std_path().to_string_lossy().into_owned())
}

fn inserted_texts(buffer: &Buffer, transaction_id: TransactionId) -> Vec<String> {
    buffer
        .edited_ranges_for_transaction_id::<usize>(transaction_id)
        .map(|range| buffer.text_for_range(range).collect())
        .collect()
}

impl Project {
    /// The open files with unsaved edits, to ask for before a rename adds its own.
    pub fn unsaved_buffers(&self, cx: &App) -> FxHashSet<Entity<Buffer>> {
        self.buffer_store.read(cx).buffers().filter(|buffer| buffer.read(cx).is_dirty()).collect()
    }

    /// Saves a rename just made in the buffers of `transaction` and remembers it for undo.
    pub fn save_rename(
        &mut self,
        (old_name, new_name): (String, String),
        transaction: ProjectTransaction,
        unsaved_before: &FxHashSet<Entity<Buffer>>,
        cx: &mut Context<Self>,
    ) -> (RenameId, Task<RenameReport>) {
        let id = RenameId(self.next_rename_id);
        self.next_rename_id += 1;
        let edits: Vec<_> = transaction
            .0
            .into_iter()
            .map(|(buffer, transaction)| RenamedFile {
                inserted: inserted_texts(buffer.read(cx), transaction.id),
                transaction_id: transaction.id,
                buffer,
            })
            .collect();
        let usages = edits.iter().map(|edit| edit.inserted.len()).sum();
        let mut had_edits: Vec<_> =
            edits.iter().map(|edit| &edit.buffer).filter(|buffer| unsaved_before.contains(*buffer)).collect();
        had_edits.sort_by_key(|buffer| path_of(buffer, cx));
        let had_edits: Vec<_> = had_edits.into_iter().map(|buffer| path_of(buffer, cx)).collect();
        let message = saved_message(&old_name, &new_name, usages, edits.len(), &had_edits);
        let saved = self.save_renamed(edits.iter().map(|edit| edit.buffer.clone()).collect(), Vec::new(), cx);
        self.saved_renames.push(SavedRename { id, old_name, new_name, edits, moves: transaction.1, undone: false });
        if self.saved_renames.len() > MAX_SAVED_RENAMES {
            self.saved_renames.remove(0);
        }
        let report = cx.spawn(async move |_, _| RenameReport { message, ..saved.await });
        (id, report)
    }

    /// The rename that undo (or `redo`) in `buffer` is about, if it was the last change there.
    pub fn saved_rename_at(&self, buffer: &Entity<Buffer>, redo: bool, cx: &App) -> Option<RenameId> {
        let last = {
            let buffer = buffer.read(cx);
            if redo { buffer.peek_redo_stack() } else { buffer.peek_undo_stack() }?.transaction_id()
        };
        let rename = self.saved_renames.iter().find(|rename| {
            rename.undone == redo
                && rename.edits.iter().any(|edit| edit.buffer == *buffer && edit.transaction_id == last)
        })?;
        Some(rename.id)
    }

    /// Takes a saved rename back in every file, or makes it again when it was taken back, and saves
    /// that. Later edits stay; a file where the renamed text itself changed since is left out.
    pub fn toggle_saved_rename(&mut self, id: RenameId, cx: &mut Context<Self>) -> Task<RenameReport> {
        let Some(rename) = self.saved_renames.iter_mut().find(|rename| rename.id == id) else {
            return Task::ready(RenameReport::default());
        };
        let undo = !rename.undone;
        rename.undone = undo;
        let mut changed = Vec::new();
        let mut problems = Vec::new();
        for RenamedFile { buffer, transaction_id, inserted } in &rename.edits {
            let done = buffer.update(cx, |buffer, cx| {
                if undo {
                    inserted_texts(buffer, *transaction_id) == *inserted && buffer.undo_transaction(*transaction_id, cx)
                } else {
                    buffer.peek_redo_stack().is_some_and(|entry| entry.transaction_id() == *transaction_id)
                        && buffer.redo(cx).is_some()
                }
            });
            if done {
                changed.push(buffer.clone());
            } else {
                problems.push((path_of(buffer, cx), "changed since the rename".to_string()));
            }
        }
        let (from, to) = if undo { (&rename.new_name, &rename.old_name) } else { (&rename.old_name, &rename.new_name) };
        let verb = if undo { "Took the rename back" } else { "Renamed again" };
        let message = format!("{verb}, {from} to {to}, in {}", count(changed.len(), "file"));
        let moves = moves_to_make(&rename.moves, undo);
        let saved = self.save_renamed(changed, problems, cx);
        let lsp_store = self.lsp_store.clone();
        cx.spawn(async move |_, cx| {
            let mut report = RenameReport { message, ..saved.await };
            for (from, to) in moves {
                let options = RenameOptions { overwrite: false, ignore_if_exists: false, create_parents: true };
                if let Err(error) = LspStore::move_file(&lsp_store, &from, &to, options, cx).await {
                    let problem = format!("Can't move {} back to {}: {error:#}", from.display(), to.display());
                    report.problems =
                        Some(report.problems.map_or(problem.clone(), |other| format!("{other}. {problem}")));
                }
            }
            report
        })
    }

    /// Saves `buffers` one by one, so that one failure doesn't keep the others from being saved.
    fn save_renamed(
        &self,
        buffers: Vec<Entity<Buffer>>,
        mut problems: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) -> Task<RenameReport> {
        let saves: Vec<_> = buffers
            .into_iter()
            .map(|buffer| {
                let (read_only, conflict) = (buffer.read(cx).read_only(), buffer.read(cx).has_conflict());
                let save = if read_only {
                    Err("read-only")
                } else if conflict {
                    Err("changed on disk")
                } else {
                    Ok(self.save_buffer(buffer.clone(), cx))
                };
                (path_of(&buffer, cx), buffer, save)
            })
            .collect();
        cx.spawn(async move |_, _| {
            let mut unsaved = Vec::new();
            for (path, buffer, save) in saves {
                let reason = match save {
                    Ok(save) => save.await.err().map(|error| error.root_cause().to_string()),
                    Err(reason) => Some(reason.to_string()),
                };
                if let Some(reason) = reason {
                    problems.push((path, reason));
                    unsaved.push(buffer);
                }
            }
            problems.sort();
            RenameReport { message: String::new(), problems: problems_message(&problems), unsaved }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_saved_message_counts_usages_and_files() {
        assert_eq!(saved_message("area", "surface", 3, 2, &[]), "Renamed area to surface: 3 usages in 2 files");
        assert_eq!(
            saved_message("a", "b", 1, 1, &["src/main.rs".into(), "src/x.rs".into()]),
            "Renamed a to b: 1 usage in 1 file. Earlier unsaved edits were saved too: src/main.rs, src/x.rs"
        );
    }

    #[test]
    fn test_problems_message_names_each_file_with_its_reason() {
        assert_eq!(problems_message(&[]), None);
        let problems =
            [("a.rs".to_string(), "read-only".to_string()), ("b.rs".into(), "changed since the rename".into())];
        assert_eq!(
            problems_message(&problems).as_deref(),
            Some("Not saved: a.rs (read-only), b.rs (changed since the rename)")
        );
    }

    #[test]
    fn test_moves_are_undone_in_reverse() {
        let path = PathBuf::from;
        let moves = [(path("a"), path("b")), (path("b/c"), path("b/d"))];
        assert_eq!(moves_to_make(&moves, false), moves);
        assert_eq!(moves_to_make(&moves, true), [(path("b/d"), path("b/c")), (path("b"), path("a"))]);
    }
}
