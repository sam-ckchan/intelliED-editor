//! Reads zip files, such as jars and the JDK's sources, without taking them out.

use std::fs::File;
use std::io::Result;
use std::os::unix::fs::FileExt as _;
use std::path::Path;
use std::path::PathBuf;

use flate2::Decompress;
use flate2::FlushDecompress;

pub(crate) struct Archive {
    file: File,
    /// The central directory, which lists the entries.
    directory: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    /// Where its name is in the directory.
    name: (u32, u16),
    offset: u32,
    compressed: u32,
    size: u32,
    is_deflated: bool,
}

/// More than any source or class file has; what a broken archive says isn't allocated.
const LARGEST: u32 = 64 << 20;

impl Archive {
    #[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
    pub(crate) fn open(path: &Path) -> Option<Archive> {
        // The record at the end, and the longest comment that may follow it.
        const END: usize = 22;
        const LONGEST: usize = END + u16::MAX as usize;
        let file = File::open(path).ok()?;
        let length = file.metadata().ok()?.len();
        let mut tail = vec![0; LONGEST.min(length as usize)];
        let start = length - tail.len() as u64;
        file.read_exact_at(&mut tail, start).ok()?;
        let end = (0..=tail.len().checked_sub(END)?).rev().find(|at| tail[*at..].starts_with(b"PK\x05\x06"))?;
        let (size, start) = (number(&tail, end + 12, 4)?, number(&tail, end + 16, 4)?);
        if (start + size) as u64 > length {
            return None;
        }
        let mut directory = vec![0; size];
        file.read_exact_at(&mut directory, start as u64).ok()?;
        Some(Archive { file, directory })
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = Entry> {
        const NAME: usize = 46;
        let mut at = 0;
        std::iter::from_fn(move || {
            if !self.directory.get(at..)?.starts_with(b"PK\x01\x02") {
                return None;
            }
            let field = |offset: usize, length: usize| number(&self.directory, at + offset, length);
            let (name, extra, comment) = (field(28, 2)?, field(30, 2)?, field(32, 2)?);
            let entry = Entry {
                name: ((at + NAME) as u32, name as u16),
                offset: field(42, 4)? as u32,
                compressed: field(20, 4)? as u32,
                size: field(24, 4)? as u32,
                is_deflated: field(10, 2)? == 8,
            };
            at += NAME + name + extra + comment;
            Some(entry)
        })
    }

    pub(crate) fn name(&self, entry: Entry) -> &str {
        let start = entry.name.0 as usize;
        let name = self.directory.get(start..start + entry.name.1 as usize);
        name.and_then(|name| std::str::from_utf8(name).ok()).unwrap_or_default()
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.entries().map(|entry| self.name(entry))
    }

    pub(crate) fn read(&self, entry: Entry) -> Option<Vec<u8>> {
        const HEADER: usize = 30;
        if entry.size > LARGEST || entry.compressed > LARGEST {
            return None;
        }
        let mut header = [0; HEADER];
        self.file.read_exact_at(&mut header, u64::from(entry.offset)).ok()?;
        let start = HEADER + number(&header, 26, 2)? + number(&header, 28, 2)?;
        let mut compressed = vec![0; entry.compressed as usize];
        self.file.read_exact_at(&mut compressed, u64::from(entry.offset) + start as u64).ok()?;
        if !entry.is_deflated {
            return Some(compressed);
        }
        let mut content = Vec::with_capacity(entry.size as usize + 1);
        Decompress::new(false).decompress_vec(&compressed, &mut content, FlushDecompress::Finish).ok()?;
        (content.len() == entry.size as usize).then_some(content)
    }

    pub(crate) fn read_named(&self, name: &str) -> Option<Vec<u8>> {
        self.read(self.entries().find(|entry| self.name(*entry) == name)?)
    }
}

fn number(bytes: &[u8], at: usize, length: usize) -> Option<usize> {
    Some(bytes.get(at..at + length)?.iter().rev().fold(0, |number, byte| number << 8 | usize::from(*byte)))
}

/// Writes a file that others may be reading or writing at the same time: it is there as a whole or not at all.
#[allow(clippy::disallowed_methods, reason = "running on a background thread, so blocking is fine")]
pub(crate) fn write_file(path: &Path, content: &[u8]) -> Result<()> {
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    let unfinished =
        PathBuf::from(format!("{}.{}-{}", path.display(), std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&unfinished, content)?;
    std::fs::rename(unfinished, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java_maven::tests::add_jar_with;

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_reads_an_archive() {
        let directory = tempfile::tempdir().unwrap();
        let long = "class B { int b; }\n".repeat(1000);
        let jar =
            add_jar_with(directory.path(), "org.a/a", "1", "", &[("org/a/A.java", "class A {}"), ("B.java", &long)]);
        let archive = Archive::open(&jar).unwrap();
        let mut names: Vec<_> = archive.names().filter(|name| !name.ends_with('/')).collect();
        names.sort_unstable();
        assert_eq!(names, ["B.java", "org/a/A.java"]);
        assert_eq!(archive.read_named("org/a/A.java").unwrap(), b"class A {}");
        assert_eq!(archive.read_named("B.java").unwrap(), long.as_bytes());
        assert_eq!(archive.read_named("C.java"), None);
        let entry = archive.entries().find(|entry| archive.name(*entry) == "B.java").unwrap();
        assert!(entry.is_deflated && entry.compressed < entry.size);
        assert_eq!(archive.read(Entry { size: entry.size + 1, ..entry }), None);
        assert_eq!(archive.read(Entry { size: u32::MAX, ..entry }), None);

        let text = directory.path().join("text.jar");
        std::fs::write(&text, "no archive, but long enough for its record").unwrap();
        assert!(Archive::open(&text).is_none());
        assert!(Archive::open(&directory.path().join("none.jar")).is_none());
    }

    #[test]
    fn test_number() {
        assert_eq!(number(&[1, 2, 0], 0, 2), Some(513));
        assert_eq!(number(&[1], 0, 2), None);
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "a test on a few small files")]
    fn test_write_file() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("a/A.java");
        write_file(&file, b"one").unwrap();
        write_file(&file, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        assert_eq!(std::fs::read_dir(directory.path().join("a")).unwrap().count(), 1);
    }
}
