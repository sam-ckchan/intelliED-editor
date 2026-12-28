//! Picks the people whose commits the log shows, as IntelliJ's User filter does. Each choice applies
//! at once and the list stays open for more.

use std::sync::Arc;

use git::authors::Author;
use git::authors::CommitAuthors;
use gpui::DismissEvent;
use gpui::Entity;
use gpui::EventEmitter;
use gpui::FocusHandle;
use gpui::Focusable;
use gpui::Subscription;
use gpui::Task;
use picker::Picker;
use picker::PickerDelegate;
use project::git_store::Repository;
use ui::HighlightedLabel;
use ui::ListItem;
use ui::ListItemSpacing;
use ui::prelude::*;
use util::ResultExt as _;

const WIDTH: Rems = rems(26.);

type OnChange = Arc<dyn Fn(Vec<Author>, &mut Window, &mut App)>;

pub(crate) struct AuthorPicker {
    picker: Entity<Picker<AuthorPickerDelegate>>,
    _subscription: Subscription,
}

impl AuthorPicker {
    pub(crate) fn new(
        repository: &Entity<Repository>,
        chosen: Vec<Author>,
        on_change: OnChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let delegate = AuthorPickerDelegate {
            picker: cx.weak_entity(),
            choices: Vec::new(),
            chosen,
            matches: Vec::new(),
            selected_index: 0,
            status: "Loading…".into(),
            on_change,
        };
        let picker = cx.new(|cx| Picker::uniform_list(delegate, window, cx).initial_width(WIDTH).show_scrollbar(true));
        let authors = repository.update(cx, |repository, cx| repository.commit_authors(cx));
        cx.spawn_in(window, async move |this, cx| {
            let authors = authors.await;
            this.update_in(cx, |this, window, cx| {
                this.picker.update(cx, |picker, cx| {
                    match authors {
                        Ok(authors) => {
                            let delegate = &mut picker.delegate;
                            delegate.choices = choices(&authors);
                            // The refs may have changed since, and with them who has which name first.
                            for author in &mut delegate.chosen {
                                if let Some(person) = authors.person(author) {
                                    *author = person.author().clone();
                                }
                            }
                        }
                        Err(error) => log::error!("reading the commit authors: {error}"),
                    }
                    picker.delegate.status = "No users found".into();
                    picker.refresh(window, cx);
                });
            })
            .log_err();
        })
        .detach();
        let subscription = cx.subscribe(&picker, |_, _, _: &DismissEvent, cx| cx.emit(DismissEvent));
        Self { picker, _subscription: subscription }
    }
}

impl EventEmitter<DismissEvent> for AuthorPicker {}

impl Focusable for AuthorPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl Render for AuthorPicker {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().child(self.picker.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    author: Author,
    /// What is searched and shown: the name, with "me" before the own one.
    name: String,
    /// The addresses, of which only the first is shown.
    emails: String,
}

/// Everyone who committed, the most active first, after whoever commits here.
fn choices(authors: &CommitAuthors) -> Vec<Choice> {
    let me = authors.me.as_ref();
    let own = me.map(|me| authors.person(me).map_or(me, |person| person.author()));
    let mut choices: Vec<Choice> = Vec::with_capacity(authors.people.len() + 1);
    if let Some(own) = own {
        let emails = authors.person(own).map_or_else(|| own.email.to_string(), |person| emails(&person.known_as));
        choices.push(Choice { author: own.clone(), name: format!("me ({})", own.name), emails });
    }
    for person in authors.people.iter().filter(|person| Some(person.author()) != own) {
        let author = person.author();
        choices.push(Choice {
            author: author.clone(),
            name: author.name.to_string(),
            emails: emails(&person.known_as),
        });
    }
    choices
}

fn emails(known_as: &[Author]) -> String {
    let mut emails: Vec<&str> = Vec::new();
    for email in known_as.iter().map(|author| author.email.as_str()).filter(|email| !email.is_empty()) {
        if !emails.iter().any(|other| other.eq_ignore_ascii_case(email)) {
            emails.push(email);
        }
    }
    emails.join(" ")
}

fn shown_email(emails: &str) -> String {
    let mut emails = emails.split(' ');
    let first = emails.next().unwrap_or_default();
    match emails.count() {
        0 => first.to_string(),
        more => format!("{first} +{more}"),
    }
}

/// The choices that have every word of `query` in the name or an address, with the places in the
/// name that match. Not fuzzy: over several addresses that finds the wrong people.
fn matches(choices: &[Choice], query: &str) -> Vec<(usize, Vec<usize>)> {
    let query = query.to_ascii_lowercase();
    let positions = |choice: &Choice| {
        let (name, emails) = (choice.name.to_ascii_lowercase(), choice.emails.to_ascii_lowercase());
        let mut positions = Vec::new();
        for word in query.split_whitespace() {
            match name.find(word) {
                Some(at) => positions.extend(name[at..at + word.len()].char_indices().map(|(offset, _)| at + offset)),
                None if emails.contains(word) => {}
                None => return None,
            }
        }
        positions.sort_unstable();
        positions.dedup();
        Some(positions)
    };
    choices.iter().enumerate().filter_map(|(index, choice)| Some((index, positions(choice)?))).collect()
}

/// Adds or takes away `author`.
fn toggled(mut chosen: Vec<Author>, author: &Author) -> Vec<Author> {
    let before = chosen.len();
    chosen.retain(|other| other != author);
    if chosen.len() == before {
        chosen.push(author.clone());
    }
    chosen
}

/// What the filter's button says: the name, or the first with the number of others.
pub(crate) fn filter_label(chosen: &[Author]) -> SharedString {
    match chosen {
        [] => "User".into(),
        [only] => only.name.clone(),
        [first, others @ ..] => format!("{} +{}", first.name, others.len()).into(),
    }
}

struct AuthorPickerDelegate {
    picker: gpui::WeakEntity<AuthorPicker>,
    choices: Vec<Choice>,
    chosen: Vec<Author>,
    /// Of the choices, with the places in the name that match.
    matches: Vec<(usize, Vec<usize>)>,
    selected_index: usize,
    status: SharedString,
    on_change: OnChange,
}

impl PickerDelegate for AuthorPickerDelegate {
    type ListItem = ListItem;

    fn placeholder_text(&self, _: &mut Window, _: &mut App) -> Arc<str> {
        "Select users…".into()
    }

    fn no_matches_text(&self, _: &mut Window, _: &mut App) -> Option<SharedString> {
        Some(self.status.clone())
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected_index = ix;
    }

    fn update_matches(&mut self, query: String, _: &mut Window, _: &mut Context<Picker<Self>>) -> Task<()> {
        self.matches = matches(&self.choices, &query);
        self.selected_index = 0;
        Task::ready(())
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some((index, _)) = self.matches.get(self.selected_index) else {
            return;
        };
        self.chosen = toggled(std::mem::take(&mut self.chosen), &self.choices[*index].author);
        (self.on_change)(self.chosen.clone(), window, cx);
        cx.notify();
    }

    fn dismissed(&mut self, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.picker.update(cx, |_, cx| cx.emit(DismissEvent)).log_err();
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let (index, positions) = self.matches.get(ix)?;
        let choice = self.choices.get(*index)?;
        let is_chosen = self.chosen.contains(&choice.author);
        Some(
            ListItem::new(("author", ix))
                .inset(true)
                .spacing(ListItemSpacing::Sparse)
                .toggle_state(selected)
                .start_slot(div().size(IconSize::Small.rems()).when(is_chosen, |this| {
                    this.child(Icon::new(IconName::Check).size(IconSize::Small).color(Color::Accent))
                }))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .justify_between()
                        .child(div().flex_none().child(HighlightedLabel::new(choice.name.clone(), positions.clone())))
                        .child(
                            Label::new(shown_email(&choice.emails))
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .truncate(),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authors(me: Option<Author>) -> CommitAuthors {
        let line =
            |(id, name, email): (u8, &str, &str)| format!("{}\0{name}\0{email}\n", format!("{id:02x}").repeat(20));
        let commits = [(1, "Bob", "b@x"), (2, "Ann", "a@x"), (3, "ann", "a@y"), (4, "Ann", "A@x"), (5, "Bob", "b@x")];
        CommitAuthors::parse(&commits.map(line).concat(), me)
    }

    #[test]
    fn test_choices() {
        let shown = |me| {
            let choices = choices(&authors(me));
            choices.iter().map(|it| format!("{} <{}>", it.name, shown_email(&it.emails))).collect::<Vec<_>>()
        };
        assert_eq!(shown(None), ["Ann <a@x +1>", "Bob <b@x>"]);
        // Found by the address, and not listed twice.
        assert_eq!(shown(Some(Author::new("Robert", "b@x"))), ["me (Bob) <b@x>", "Ann <a@x +1>"]);
        let new = Some(Author::new("Cid", "c@x"));
        assert_eq!(shown(new), ["me (Cid) <c@x>", "Ann <a@x +1>", "Bob <b@x>"]);
    }

    #[test]
    fn test_matches() {
        let choices = choices(&authors(Some(Author::new("Émil Bo", "e@z"))));
        let found = |query| {
            let name = |(index, positions): (usize, Vec<usize>)| (choices[index].name.clone(), positions);
            matches(&choices, query).into_iter().map(name).collect::<Vec<_>>()
        };
        assert_eq!(found("").len(), 3);
        assert_eq!(found("AN"), [("Ann".to_string(), vec![0, 1])]);
        assert_eq!(found("bo mil"), [("me (Émil Bo)".to_string(), vec![6, 7, 8, 10, 11])]);
        // By any address, in whole words.
        assert_eq!(found("a@y ann"), [("Ann".to_string(), vec![0, 1, 2])]);
        assert_eq!(found("abx"), []);
    }

    #[test]
    fn test_toggled_and_label() {
        let (ann, bob) = (Author::new("Ann", "a@x"), Author::new("Bob", "b@x"));
        let one = toggled(Vec::new(), &ann);
        let two = toggled(one.clone(), &bob);
        assert_eq!([filter_label(&[]), filter_label(&one), filter_label(&two)], ["User", "Ann", "Ann +1"]);
        assert_eq!(toggled(two, &ann), [bob]);
    }
}
