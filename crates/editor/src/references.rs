//! From a declaration to where it is used: straight there if that is one place, else through a
//! list to choose from.

use std::ops::Range;

use anyhow::Result;
use gpui::Entity;
use gpui::Global;
use gpui::Task;
use gpui::WeakEntity;
use language::Buffer;
use project::Location;
use project::Project;
use project::References;
use project::Usage;
use project::UsageKind;
use project::java_search::Places;
use project::java_usages::Undeclared;
use text::ToOffset as _;
use ui::prelude::*;
use util::ResultExt as _;
use workspace::Toast;
use workspace::Workspace;
use workspace::notifications::NotificationId;

use crate::Anchor;
use crate::Editor;
use crate::MultibufferSelectionMode;
use crate::Navigated;
use crate::rename_review::locations;

/// Opens the list of places for a name. The picker is in a crate that builds on this one.
#[derive(Clone, Copy)]
pub struct ReferencesPicker(pub fn(References, ListKind, String, WeakEntity<Editor>, &mut Window, &mut App));

impl Global for ReferencesPicker {}

/// Opens the tab that lists the usages of a name.
#[derive(Clone, Copy)]
pub struct UsagesOpener(pub fn(References, String, &Entity<Workspace>, &mut Window, &mut App));

impl Global for UsagesOpener {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    Usages,
    Implementations,
    /// What a method implements or overrides.
    Overridden,
}

/// Places that a tab with code locations lists in a tab of their own.
#[derive(Clone)]
pub(crate) struct PlacesApart {
    /// Of the button that opens it.
    pub(crate) label: String,
    pub(crate) places: Places,
    /// Of the tab that lists them.
    pub(crate) title: String,
    pub(crate) tooltip: &'static str,
}

impl PlacesApart {
    pub(crate) fn count(&self) -> usize {
        self.places.iter().map(|(_, ranges)| ranges.len()).sum()
    }
}

pub(crate) fn unsure_label(count: usize) -> String {
    if count == 1 { "1 place is uncertain".to_string() } else { format!("{count} places are uncertain") }
}

pub(crate) fn writes_label(count: usize) -> String {
    if count == 1 { "1 write".to_string() } else { format!("{count} writes") }
}

/// The usages that change the value and how many they are, if that isn't what all of them do. The value given in the
/// declaration is one of the places but no usage.
pub(crate) fn writes(found: &References) -> Option<(Vec<Location>, usize)> {
    let writes = found.usages.iter().filter(|usage| usage.kind == Some(UsageKind::Write));
    let mut places: Vec<Location> = writes.map(|usage| usage.location.clone()).collect();
    let count = places.len();
    places.extend(found.initial_value.clone());
    (count > 0 && count < found.usages.len()).then_some((places, count))
}

pub(crate) fn by_buffer(locations: Vec<Location>) -> Places {
    let mut places = Places::new();
    for Location { buffer, range } in locations {
        match places.iter_mut().find(|(other, _)| *other == buffer) {
            Some((_, ranges)) => ranges.push(range),
            None => places.push((buffer, vec![range])),
        }
    }
    places
}

/// What a click on a declaration leads to.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// The name isn't at its declaration, so that comes first.
    Declaration,
    Only,
    List,
    Nothing,
}

const fn next(on_declaration: bool, certain: usize, unsure: usize) -> Next {
    match (certain, unsure) {
        _ if !on_declaration => Next::Declaration,
        (0, 0) => Next::Nothing,
        (1, 0) => Next::Only,
        _ => Next::List,
    }
}

fn contains(range: &Range<text::Anchor>, position: text::Anchor, buffer: &Buffer) -> bool {
    let offset = position.to_offset(buffer);
    range.start.to_offset(buffer) <= offset && offset <= range.end.to_offset(buffer)
}

/// The full `name`, or the `line` where nothing with a full name is. An error is why neither is copied.
pub(crate) fn reference_to_copy(name: Result<Option<String>>, line: Option<String>) -> Result<String, String> {
    match name {
        Ok(name) => name.or(line).ok_or_else(|| "Not copied: this text isn't in a file".to_string()),
        Err(error) => Err(format!("Not copied. {}", why_nowhere(&error))),
    }
}

/// For a click or a search on something that isn't a name, or that nothing is known about.
pub(crate) const NOTHING_HERE: &str = "There is nothing to go to here";

/// Why a click on a name goes nowhere.
fn why_nowhere(error: &anyhow::Error) -> String {
    error.downcast_ref::<Undeclared>().map_or_else(|| error.to_string(), Undeclared::why_no_definition)
}

type Search = Task<Result<Option<References>>>;

impl Editor {
    /// Starts to look for the usages of the name at `position`, unless that isn't possible there.
    pub(crate) fn references_at<T: multi_buffer::ToOffset + Copy>(
        &self,
        position: T,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<Buffer>, text::Anchor, Search)> {
        let (buffer, position) = self.semantics_position(position, cx)?;
        let references = self.semantics_provider.as_ref()?.references(&buffer, position, cx)?;
        Some((buffer, position, references))
    }

    /// Goes to the usages of what is declared at `position`.
    pub(crate) fn go_to_usages(
        &self,
        position: Anchor,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<Navigated>> {
        let Some(workspace) = self.workspace().map(|workspace| workspace.downgrade()) else {
            return Task::ready(Ok(Navigated::No));
        };
        let Some((buffer, position, references)) = self.references_at(position, cx) else {
            show_message(NOTHING_HERE.to_string(), &workspace, cx);
            return Task::ready(Ok(Navigated::No));
        };
        cx.spawn_in(window, async move |editor, cx| {
            let mut found = match references.await {
                Ok(Some(found)) => found,
                failed => {
                    let why = failed.err().map_or_else(|| NOTHING_HERE.to_string(), |error| why_nowhere(&error));
                    cx.update(|_, cx| show_message(why, &workspace, cx))?;
                    return Ok(Navigated::No);
                }
            };
            let opened = editor.update_in(cx, |editor, window, cx| {
                // Language servers list the declaration too.
                let before = found.usages.len();
                found.usages.retain(|Usage { location, .. }| {
                    location.buffer != buffer || !contains(&location.range, position, buffer.read(cx))
                });
                let known = Project::is_java(&buffer, cx) || found.usages.len() < before;
                match next(found.declaration.is_none(), found.usages.len(), found.unsure.len()) {
                    Next::Declaration => found.declaration.map(|it| editor.open_location(it, false, window, cx)),
                    Next::Only => found.usages.pop().map(|it| editor.open_location(it.location, false, window, cx)),
                    Next::List => {
                        let name = name_at(&buffer, position, cx);
                        Self::open_list(found, ListKind::Usages, name, window, cx);
                        Some(Task::ready(Ok(Navigated::Yes)))
                    }
                    Next::Nothing => {
                        if known {
                            show_no_usages(&buffer, position, found.called_by_library, &workspace, cx);
                        } else {
                            show_message(NOTHING_HERE.to_string(), &workspace, cx);
                        }
                        None
                    }
                }
            })?;
            match opened {
                Some(opened) => opened.await,
                None => Ok(Navigated::No),
            }
        })
    }

    pub(crate) fn open_list(found: References, kind: ListKind, name: String, window: &Window, cx: &mut Context<Self>) {
        if let Some(ReferencesPicker(open)) = cx.try_global::<ReferencesPicker>().copied() {
            let editor = cx.entity().downgrade();
            window.defer(cx, move |window, cx| open(found, kind, name, editor, window, cx));
        }
    }

    pub fn name_at_caret(&self, cx: &App) -> String {
        let caret = self.semantics_position(self.selections.newest_anchor().head(), cx);
        caret.map(|(buffer, position)| name_at(&buffer, position, cx)).unwrap_or_default()
    }

    /// Lists the places in a tab with the code around them, which can be edited there.
    pub fn open_references_as_code(
        workspace: &mut Workspace,
        found: References,
        title: String,
        uncertain_title: String,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let writes = writes(&found);
        let places = |usages: Vec<Usage>| by_buffer(usages.into_iter().map(|usage| usage.location).collect());
        let (certain, unsure) = (places(found.usages), places(found.unsure));
        let mode = MultibufferSelectionMode::First;
        if certain.is_empty() {
            let places = locations(&unsure, cx);
            Self::open_locations_in_multibuffer(workspace, places, uncertain_title, false, mode, window, cx);
            return;
        }
        let writes_title = format!("Writes: {title}");
        let mut places = locations(&certain, cx);
        for ranges in places.values_mut() {
            // Several language servers may find the same.
            ranges.sort_unstable_by_key(|range| (range.start, range.end));
            ranges.dedup();
        }
        let opened = Self::open_locations_in_multibuffer(workspace, places, title, false, mode, window, cx);
        let Some((editor, _)) = opened else {
            return;
        };
        editor.update(cx, |editor, cx| {
            if let Some((places, count)) = writes {
                let writes = PlacesApart {
                    label: writes_label(count),
                    places: by_buffer(places),
                    title: writes_title,
                    tooltip: "Show only where the value changes",
                };
                editor.set_written_occurrences(writes, cx);
            }
            if !unsure.is_empty()
                && let Some(occurrences) = &mut editor.occurrences
            {
                occurrences.unsure = Some(PlacesApart {
                    label: unsure_label(unsure.iter().map(|(_, ranges)| ranges.len()).sum()),
                    places: unsure,
                    title: uncertain_title,
                    tooltip: "The name may mean the same thing there",
                });
            }
            cx.notify();
        });
    }

    /// Lists places that belong, or may belong, to this tab.
    pub(crate) fn open_places_apart(&self, apart: PlacesApart, window: &Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace() else {
            return;
        };
        let places = locations(&apart.places, cx);
        window.defer(cx, move |window, cx| {
            workspace.update(cx, |workspace, cx| {
                let mode = MultibufferSelectionMode::First;
                Self::open_locations_in_multibuffer(workspace, places, apart.title, false, mode, window, cx);
            });
        });
    }
}

pub(crate) fn name_at(buffer: &Entity<Buffer>, position: text::Anchor, cx: &App) -> String {
    let snapshot = buffer.read(cx).snapshot();
    let (range, _) = snapshot.surrounding_word(position, None);
    snapshot.text_for_range(range).collect()
}

/// Says that the name at `position` isn't used.
pub(crate) fn show_no_usages(
    buffer: &Entity<Buffer>,
    position: text::Anchor,
    called_by_library: bool,
    workspace: &WeakEntity<Workspace>,
    cx: &mut App,
) {
    let name = name_at(buffer, position, cx);
    let library = workspace.upgrade().zip(buffer.read(cx).file()).and_then(|(workspace, file)| {
        let worktree = workspace.read(cx).project().read(cx).worktree_for_id(file.worktree_id(cx), cx)?;
        worktree.read(cx).library_name().cloned()
    });
    show_message(no_usages(&name, library.as_deref(), called_by_library), workspace, cx);
}

/// `library`: the one that the name is in.
fn no_usages(name: &str, library: Option<&str>, called_by_library: bool) -> String {
    let library = library.map(|library| format!(" or in {library}")).unwrap_or_default();
    let more = if called_by_library { ". It overrides a method of a library, which may call it" } else { "" };
    format!("{name} has no usages in the project{library}{more}")
}

pub(crate) fn show_message(message: String, workspace: &WeakEntity<Workspace>, cx: &mut App) {
    struct NoUsages;
    let toast = Toast::new(NotificationId::unique::<NoUsages>(), message).autohide();
    let workspace = workspace.clone();
    cx.defer(move |cx| {
        workspace.update(cx, |workspace, cx| workspace.show_toast(toast, cx)).log_err();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_next_after_a_click_on_a_name() {
        assert_eq!(next(false, 3, 0), Next::Declaration);
        assert_eq!(next(true, 1, 0), Next::Only);
        assert_eq!(next(true, 2, 0), Next::List);
        // One certain place isn't all there is, and an uncertain one isn't an answer.
        assert_eq!([next(true, 1, 1), next(true, 0, 1)], [Next::List, Next::List]);
        assert_eq!(next(true, 0, 0), Next::Nothing);
    }

    #[test]
    fn test_no_usages() {
        assert_eq!(no_usages("a", None, false), "a has no usages in the project");
        assert_eq!(no_usages("a", Some("core"), false), "a has no usages in the project or in core");
        assert!(no_usages("run", None, true).ends_with("a library, which may call it"));
    }

    #[test]
    fn test_unsure_label() {
        assert_eq!(unsure_label(1), "1 place is uncertain");
        assert_eq!(unsure_label(3), "3 places are uncertain");
    }

    #[test]
    fn test_writes_label() {
        assert_eq!([writes_label(1), writes_label(2)], ["1 write", "2 writes"]);
    }

    #[test]
    fn test_reference_to_copy() {
        let line = || Some("a/A.java:2".to_string());
        assert_eq!(reference_to_copy(Ok(Some("a.A#b".into())), line()), Ok("a.A#b".into()));
        assert_eq!(reference_to_copy(Ok(None), line()), Ok("a/A.java:2".into()));
        reference_to_copy(Ok(None), None).unwrap_err();
        // The line isn't what was asked for, so it doesn't stand in for an uncertain name.
        assert_eq!(reference_to_copy(Err(anyhow::anyhow!("Why")), line()), Err("Not copied. Why".into()));
    }
}
