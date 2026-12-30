//! Looks through the sources of whole libraries in their archives: nothing is taken out for it, and nothing is kept.

use std::hash::Hash as _;
use std::hash::Hasher as _;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use rustc_hash::FxHasher;

use crate::java_archive::Archive;
use crate::java_archive::Entry;
use crate::java_archive::write_file;
use crate::java_index::with_unix_line_ends;
use crate::java_search::Effort;
use crate::java_search::inherited_names;

#[derive(Default)]
pub(crate) struct Libraries {
    archives: Vec<Library>,
    /// The Java files, with the number of the archive.
    files: Vec<(u32, Entry)>,
    /// Files by the hash of their package path, those of the first archives first.
    by_path: Vec<(u64, u32)>,
    /// Files by the hashes of the names that types in them extend or implement.
    by_supertype: Vec<(u64, u32)>,
}

struct Library {
    archive: Archive,
    /// Where its files are taken out to. They are known by these paths, whether they are there or not.
    folder: String,
    /// Its folders are modules, which have those of the packages.
    has_modules: bool,
    is_searched: bool,
}

fn hash(text: &str) -> u64 {
    let mut hasher = FxHasher::default();
    text.hash(&mut hasher);
    hasher.finish()
}

fn having(sorted: &[(u64, u32)], hash: u64) -> impl Iterator<Item = usize> {
    let start = sorted.partition_point(|(other, _)| *other < hash);
    sorted[start..].iter().take_while(move |(other, _)| *other == hash).map(|(_, file)| *file as usize)
}

impl Libraries {
    pub(crate) fn add_jar(&mut self, jar: &Path, folder: PathBuf) {
        self.add(jar, folder, false, true);
    }

    /// `is_searched`: the JDK can only implement what it declares itself. Else its files are just found by name.
    pub(crate) fn add_jdk(&mut self, archive: &Path, folder: PathBuf, is_searched: bool) {
        self.add(archive, folder, true, is_searched);
    }

    fn add(&mut self, archive: &Path, folder: PathBuf, has_modules: bool, is_searched: bool) {
        let folder = folder.to_string_lossy().into_owned();
        if self.archives.iter().any(|library| library.folder == folder) {
            return;
        }
        let Some(archive) = Archive::open(archive) else { return };
        let number = self.archives.len() as u32;
        let is_source = |name: &str| name.ends_with(".java") && !name.starts_with("META-INF/");
        let sources = archive.entries().filter(|entry| is_source(archive.name(*entry)));
        self.files.extend(sources.map(|entry| (number, entry)));
        self.archives.push(Library { archive, folder, has_modules, is_searched });
    }

    /// To be called after the last `add`.
    pub(crate) fn list(&mut self) {
        let hashes = (0..self.files.len()).map(|file| (hash(self.package_path(file)), file as u32));
        self.by_path = hashes.collect();
        self.by_path.sort_unstable();
    }

    /// `a/b/C.java`
    fn package_path(&self, file: usize) -> &str {
        let (library, entry) = self.files[file];
        let library = &self.archives[library as usize];
        let name = library.archive.name(entry);
        if library.has_modules { name.split_once('/').map_or(name, |(_, path)| path) } else { name }
    }

    fn path(&self, file: usize) -> String {
        let (library, entry) = self.files[file];
        let library = &self.archives[library as usize];
        format!("{}/{}", library.folder, library.archive.name(entry))
    }

    fn library_of(&self, path: &str) -> Option<usize> {
        let is_in = |folder: &str| path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'));
        self.archives.iter().position(|library| is_in(&library.folder))
    }

    /// The file of `relative` (`a/b/C.java`) that code in the file `from` means: that of its own library first.
    pub(crate) fn source(&self, from: &str, relative: &str) -> Option<PathBuf> {
        let own = self.library_of(from);
        let mut found = having(&self.by_path, hash(relative)).filter(|file| self.package_path(*file) == relative);
        let first = found.next()?;
        let is_own = |file: &usize| Some(self.files[*file].0 as usize) == own;
        let file = if own.is_none() || is_own(&first) { first } else { found.find(is_own).unwrap_or(first) };
        Some(self.path(file).into())
    }

    fn read_file(&self, file: usize) -> Option<String> {
        let (library, entry) = self.files[file];
        let content = self.archives[library as usize].archive.read(entry)?;
        Some(with_unix_line_ends(String::from_utf8(content).ok()?))
    }

    fn file_at(&self, path: &str) -> Option<usize> {
        let library = &self.archives[self.library_of(path)?];
        let name = &path[library.folder.len() + 1..];
        let relative = if library.has_modules { name.split_once('/')?.1 } else { name };
        having(&self.by_path, hash(relative)).find(|file| self.path(*file) == path)
    }

    pub(crate) fn has(&self, path: &str) -> bool {
        self.library_of(path).is_some()
    }

    pub(crate) fn read(&self, path: &str) -> Option<String> {
        self.read_file(self.file_at(path)?)
    }

    /// Puts the file where it can be opened.
    pub(crate) fn take_out(&self, path: &Path) -> Option<()> {
        if path.is_file() {
            return Some(());
        }
        let (library, entry) = self.files[self.file_at(&path.to_string_lossy())?];
        write_file(path, &self.archives[library as usize].archive.read(entry)?).ok()
    }

    /// Finds out which types all files extend and implement.
    pub(crate) fn look_for_supertypes(&mut self, effort: &Effort) {
        let next = AtomicUsize::new(0);
        let work = || {
            let mut found = Vec::new();
            while !effort.is_stopped() {
                let file = next.fetch_add(1, Ordering::Relaxed);
                if file >= self.files.len() {
                    break;
                }
                if !self.archives[self.files[file].0 as usize].is_searched {
                    continue;
                }
                let source = self.read_file(file).unwrap_or_default();
                found.extend(inherited_names(&source).into_iter().map(|name| (hash(name), file as u32)));
            }
            found
        };
        let found = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..effort.workers()).map(|_| scope.spawn(work)).collect();
            workers.into_iter().flat_map(|worker| worker.join().unwrap_or_default()).collect()
        });
        self.by_supertype = found;
        self.by_supertype.sort_unstable();
    }

    /// The files with types that may extend or implement one with this simple name.
    pub(crate) fn heirs(&self, name: &str) -> impl Iterator<Item = String> {
        having(&self.by_supertype, hash(name)).map(|file| self.path(file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_maven::tests::add_jar_with;

    fn libraries(directory: &Path) -> Libraries {
        let shape = "package a; public interface Shape {}\r\n";
        let jar = |name: &str, files: &[(&str, &str)]| add_jar_with(directory, name, "1", "-sources", files);
        let one = jar("org.a/one", &[("a/Shape.java", shape), ("a/Dot.java", "class Dot implements Shape {}")]);
        let two =
            jar("org.a/two", &[("a/Shape.java", "// a copy"), ("META-INF/versions/9/a/X.java", ""), ("a/b.txt", "")]);
        let jdk = jar("jdk/src", &[("java.base/java/lang/Object.java", "class Object implements Shape {}")]);
        let mut libraries = Libraries::default();
        libraries.add_jar(&one, "/out/one".into());
        libraries.add_jar(&two, "/out/two".into());
        libraries.add_jar(&two, "/out/two".into());
        libraries.add_jar(&directory.join("none.jar"), "/out/none".into());
        libraries.add_jdk(&jdk, directory.join("jdk-out"), false);
        libraries.list();
        libraries.look_for_supertypes(&Effort::default());
        libraries
    }

    #[test]
    fn test_finds_files_by_package_and_by_supertype() {
        let directory = tempfile::tempdir().unwrap();
        let libraries = libraries(directory.path());
        assert_eq!((libraries.archives.len(), libraries.files.len()), (3, 4));
        let source = |from: &str, relative: &str| libraries.source(from, relative).map(|it| it.display().to_string());
        assert_eq!(source("/project/A.java", "a/Shape.java").as_deref(), Some("/out/one/a/Shape.java"));
        assert_eq!(source("/out/two/a/B.java", "a/Shape.java").as_deref(), Some("/out/two/a/Shape.java"));
        assert_eq!(source("/out/two/a/B.java", "a/Dot.java").as_deref(), Some("/out/one/a/Dot.java"));
        assert_eq!(source("/project/A.java", "a/None.java"), None);
        let object = directory.path().join("jdk-out/java.base/java/lang/Object.java");
        assert_eq!(libraries.source("/project/A.java", "java/lang/Object.java"), Some(object));
        // The JDK is only looked through for types of its own.
        assert_eq!(libraries.heirs("Shape").collect::<Vec<_>>(), ["/out/one/a/Dot.java"]);
        assert_eq!(libraries.heirs("Dot").count(), 0);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_reads_and_takes_out_files() {
        let directory = tempfile::tempdir().unwrap();
        let libraries = libraries(directory.path());
        assert_eq!(libraries.read("/out/one/a/Shape.java").unwrap(), "package a; public interface Shape {}\n");
        assert_eq!(libraries.read("/out/two/a/Shape.java").unwrap(), "// a copy");
        assert_eq!(libraries.read("/out/two/a/Dot.java"), None);
        assert!(libraries.has("/out/one/any") && !libraries.has("/out/onetwo/a") && !libraries.has("/project/A.java"));
        let object = directory.path().join("jdk-out/java.base/java/lang/Object.java");
        assert!(!object.exists());
        libraries.take_out(&object).unwrap();
        assert_eq!(std::fs::read_to_string(&object).unwrap(), "class Object implements Shape {}");
        assert_eq!(libraries.take_out(&object), Some(()));
        assert_eq!(libraries.take_out(Path::new("/project/A.java")), None);
    }

    #[test]
    fn test_having() {
        let sorted = [(1, 5), (3, 2), (3, 7), (9, 1)];
        assert_eq!(having(&sorted, 3).collect::<Vec<_>>(), [2, 7]);
        assert_eq!(having(&sorted, 4).count(), 0);
    }
}
