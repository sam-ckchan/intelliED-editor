//! Who wrote the commits of a repository, and the log limited to some of them.

use std::sync::Arc;

use gpui::SharedString;
use rustc_hash::FxHashMap;

use crate::Oid;
use crate::repository::InitialGraphCommitData;
use crate::repository::ParentLink;

/// A name and an address, as a commit has them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Author {
    pub name: SharedString,
    pub email: SharedString,
}

impl Author {
    pub fn new(name: &str, email: &str) -> Self {
        Self { name: name.to_string().into(), email: email.to_string().into() }
    }

    /// Reads `Name <address>`, with anything after it.
    pub fn parse(ident: &str) -> Option<Self> {
        let (name, rest) = ident.split_once('<')?;
        Some(Self::new(name.trim(), rest.split_once('>')?.0))
    }
}

/// Someone who may have committed under several names and addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    /// The one with the most commits, first.
    pub known_as: Vec<Author>,
    pub commits: usize,
}

impl Person {
    pub fn author(&self) -> &Author {
        &self.known_as[0]
    }
}

/// The authors of all commits, with `.mailmap` applied.
#[derive(Debug, Default)]
pub struct CommitAuthors {
    /// Those with the most commits first.
    pub people: Vec<Person>,
    /// Who commits here.
    pub me: Option<Author>,
    by_commit: FxHashMap<Oid, u32>,
    by_key: FxHashMap<Key, u32>,
}

/// What two entries of the same person have in common.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Name(String),
    Email(String),
}

fn keys(author: &Author) -> impl Iterator<Item = Key> {
    let name = Key::Name(author.name.to_lowercase());
    let email = Key::Email(author.email.to_lowercase());
    [email, name].into_iter().filter(|key| !matches!(key, Key::Name(it) | Key::Email(it) if it.is_empty()))
}

impl CommitAuthors {
    /// From lines of a commit, a name and an address, with a NUL between them.
    pub fn parse(log: &str, me: Option<Author>) -> Self {
        let mut entries: Vec<(Author, usize)> = Vec::new();
        let mut known: FxHashMap<(&str, &str), u32> = FxHashMap::default();
        let mut commits = Vec::new();
        for line in log.lines() {
            let mut parts = line.splitn(3, '\0');
            let (Some(sha), Some(name), Some(email)) = (parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let Ok(oid) = sha.parse::<Oid>() else {
                continue;
            };
            let entry = *known.entry((name, email)).or_insert_with(|| {
                entries.push((Author::new(name, email), 0));
                (entries.len() - 1) as u32
            });
            entries[entry as usize].1 += 1;
            commits.push((oid, entry));
        }

        // The first entry of the person that each entry belongs to.
        let mut first: Vec<usize> = (0..entries.len()).collect();
        let mut owners: FxHashMap<Key, usize> = FxHashMap::default();
        for (index, (author, _)) in entries.iter().enumerate() {
            for key in keys(author) {
                let other = *owners.entry(key).or_insert(index);
                let (from, to) = (first[index].max(first[other]), first[index].min(first[other]));
                first.iter_mut().filter(|it| **it == from).for_each(|it| *it = to);
            }
        }

        let mut grouped: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
        for (index, first) in first.iter().enumerate() {
            grouped.entry(*first).or_default().push(index);
        }
        let mut grouped: Vec<(usize, Vec<usize>)> = grouped
            .into_values()
            .map(|mut group| {
                group.sort_by_key(|index| (std::cmp::Reverse(entries[*index].1), *index));
                (group.iter().map(|index| entries[*index].1).sum(), group)
            })
            .collect();
        grouped.sort_by_key(|(commits, group)| (std::cmp::Reverse(*commits), group[0]));

        let mut person_of = vec![0; entries.len()];
        let mut people = Vec::with_capacity(grouped.len());
        for (person, (commits, group)) in grouped.into_iter().enumerate() {
            group.iter().for_each(|index| person_of[*index] = person as u32);
            people.push(Person { known_as: group.iter().map(|index| entries[*index].0.clone()).collect(), commits });
        }
        Self {
            people,
            me,
            by_commit: commits.into_iter().map(|(oid, entry)| (oid, person_of[entry as usize])).collect(),
            by_key: owners.into_iter().map(|(key, entry)| (key, person_of[entry])).collect(),
        }
    }

    fn index_of(&self, author: &Author) -> Option<u32> {
        keys(author).find_map(|key| self.by_key.get(&key).copied())
    }

    /// The person who commits as `author`.
    pub fn person(&self, author: &Author) -> Option<&Person> {
        self.people.get(self.index_of(author)? as usize)
    }

    pub fn author_of(&self, commit: &Oid) -> Option<&Person> {
        self.people.get(*self.by_commit.get(commit)? as usize)
    }

    /// Whether a commit is by one of `authors`.
    pub fn by_any_of(&self, authors: &[Author]) -> impl Fn(&Oid) -> bool + '_ {
        let chosen: Vec<u32> = authors.iter().filter_map(|author| self.index_of(author)).collect();
        move |commit| self.by_commit.get(commit).is_some_and(|person| chosen.contains(person))
    }
}

/// The commits that `is_shown`, each linked to its nearest shown ancestors. `commits` has the newest
/// first and no parent before its child. A commit that isn't shown passes on one of its parents
/// only, so that lines don't multiply with every merge.
pub fn limited_log(
    commits: &[Arc<InitialGraphCommitData>],
    is_shown: impl Fn(&Oid) -> bool,
) -> Vec<Arc<InitialGraphCommitData>> {
    let rows: FxHashMap<Oid, usize> = commits.iter().enumerate().map(|(row, commit)| (commit.sha, row)).collect();
    let mut nearest: Vec<Option<Oid>> = vec![None; commits.len()];
    let mut limited = Vec::new();
    for (row, commit) in commits.iter().enumerate().rev() {
        let reached = |parent: &Oid| rows.get(parent).and_then(|row| nearest[*row]);
        if !is_shown(&commit.sha) {
            nearest[row] = commit.parents.iter().find_map(reached);
            continue;
        }
        let mut links: Vec<ParentLink> = Vec::with_capacity(commit.parents.len());
        for parent in &commit.parents {
            if let Some(shown) = reached(parent)
                && !links.iter().any(|link| link.parent == shown)
            {
                links.push(ParentLink { parent: shown, is_direct: shown == *parent });
            }
        }
        nearest[row] = Some(commit.sha);
        limited.push(Arc::new(InitialGraphCommitData {
            sha: commit.sha,
            parents: commit.parents.clone(),
            ref_names: commit.ref_names.clone(),
            links: Some(links.into()),
        }));
    }
    limited.reverse();
    limited
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oid(id: u8) -> Oid {
        Oid::from_bytes(&[id; 20]).unwrap()
    }

    fn authors(commits: &[(u8, &str, &str)]) -> CommitAuthors {
        let line = |(id, name, email): &(u8, &str, &str)| format!("{}\0{name}\0{email}\n", oid(*id));
        CommitAuthors::parse(&commits.iter().map(line).collect::<String>(), None)
    }

    #[test]
    fn test_parse_author() {
        assert_eq!(Author::parse("Ann Lee <a@b.c> 17 +0800"), Some(Author::new("Ann Lee", "a@b.c")));
        assert_eq!(Author::parse("nobody"), None);
    }

    #[test]
    fn test_people_are_joined_by_address_and_by_name_in_any_case() {
        let found = authors(&[
            (1, "Ann", "ann@a"),
            (2, "Jordanlee", "1@a"),
            (3, "JordanLee", "2@a"),
            (4, "JordanLee", "2@a"),
            // Joins the two before it with what comes after.
            (5, "J. Lee", "1@A"),
            (6, "Jordan", "3@a"),
            (7, "ann", ""),
            (8, "Bob", ""),
        ]);
        let names = |person: &Person| person.known_as.iter().map(|it| it.name.to_string()).collect::<Vec<_>>();
        let people: Vec<_> = found.people.iter().map(|person| (names(person).join("/"), person.commits)).collect();
        let expected = [("JordanLee/Jordanlee/J. Lee", 4), ("Ann/ann", 2), ("Jordan", 1), ("Bob", 1)];
        assert_eq!(people, expected.map(|(names, commits)| (names.to_string(), commits)));
        assert_eq!(found.author_of(&oid(5)).unwrap().author().name, "JordanLee");
        assert_eq!(found.person(&Author::new("someone", "2@a")).unwrap().commits, 4);
        assert_eq!(found.person(&Author::new("someone", "")), None);
        assert_eq!(found.author_of(&oid(9)), None);
    }

    #[test]
    fn test_by_any_of() {
        let found = authors(&[(1, "Ann", "a"), (2, "Bob", "b"), (3, "Cid", "c")]);
        let is_shown = found.by_any_of(&[Author::new("bob", ""), Author::new("", "c"), Author::new("Dan", "d")]);
        assert_eq!([1, 2, 3, 4].map(|id| is_shown(&oid(id))), [false, true, true, false]);
    }

    /// The shown commits with their links, `~` where commits between them aren't shown.
    fn limited(commits: &[(u8, &[u8])], shown: &[u8]) -> Vec<String> {
        let commit = |(id, parents): &(u8, &[u8])| {
            let parents = parents.iter().map(|id| oid(*id)).collect();
            Arc::new(InitialGraphCommitData { sha: oid(*id), parents, ref_names: Vec::new(), links: None })
        };
        let commits: Vec<_> = commits.iter().map(commit).collect();
        let number = |oid: &Oid| oid.as_bytes()[0];
        let line = |commit: Arc<InitialGraphCommitData>| {
            let link = |link: ParentLink| format!("{}{}", if link.is_direct { "-" } else { "~" }, number(&link.parent));
            format!("{}{}", number(&commit.sha), commit.links().map(link).collect::<String>())
        };
        limited_log(&commits, |commit| shown.contains(&number(commit))).into_iter().map(line).collect()
    }

    #[test]
    fn test_limited_log() {
        let row: [(u8, &[u8]); 5] = [(5, &[4]), (4, &[3]), (3, &[2]), (2, &[1]), (1, &[])];
        assert_eq!(limited(&row, &[1, 2, 3, 4, 5]), ["5-4", "4-3", "3-2", "2-1", "1"]);
        assert_eq!(limited(&row, &[5, 4, 1]), ["5-4", "4~1", "1"]);
        assert_eq!(limited(&row, &[5, 3]), ["5~3", "3"]);
        // 5 merges 4 into 3; both come from 2.
        let merge: [(u8, &[u8]); 5] = [(5, &[3, 4]), (4, &[2]), (3, &[2]), (2, &[1]), (1, &[])];
        assert_eq!(limited(&merge, &[5, 4, 2]), ["5~2-4", "4-2", "2"]);
        assert_eq!(limited(&merge, &[5, 1]), ["5~1", "1"]);
        // A merge that isn't shown passes on its first parent.
        let above: [(u8, &[u8]); 4] = [(4, &[3]), (3, &[1, 2]), (2, &[]), (1, &[])];
        assert_eq!(limited(&above, &[4, 2, 1]), ["4~1", "2", "1"]);
        assert_eq!(limited(&above, &[4, 2]), ["4~2", "2"]);
    }
}
