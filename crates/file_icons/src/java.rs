//! IntelliJ's icons for Java files, by the kind of type a file declares. The kind is read from
//! the file in the background the first time its icon shows.

use std::cell::RefCell;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use gpui::App;
use gpui::Global;
use rustc_hash::FxHashMap;

/// Enough to get past the license, imports and class comment.
const MAX_BYTES_READ: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum JavaKind {
    #[default]
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
}

impl JavaKind {
    pub(crate) const fn icon(self) -> &'static str {
        match self {
            JavaKind::Class => "icons/java/class.svg",
            JavaKind::Interface => "icons/java/interface.svg",
            JavaKind::Enum => "icons/java/enum.svg",
            JavaKind::Record => "icons/java/record.svg",
            JavaKind::Annotation => "icons/java/annotation.svg",
        }
    }

    fn from_keyword(keyword: &str) -> Option<Self> {
        Some(match keyword {
            "class" => JavaKind::Class,
            "interface" => JavaKind::Interface,
            "enum" => JavaKind::Enum,
            "record" => JavaKind::Record,
            "@interface" => JavaKind::Annotation,
            _ => return None,
        })
    }

    /// The kind of the type named `name` in `source`, or of the first type when none has that name.
    fn of_type(source: &str, name: &str) -> Self {
        let mut first = None;
        let mut in_comment = false;
        for line in source.lines() {
            let mut line = line.trim_start();
            if in_comment {
                let Some((_, rest)) = line.split_once("*/") else {
                    continue;
                };
                (line, in_comment) = (rest, false);
            }
            if line.starts_with("/*") && !line.contains("*/") {
                in_comment = true;
                continue;
            }
            let code = line.split("//").next().unwrap_or_default();
            let mut words =
                code.split(|c: char| c.is_whitespace() || "{(<*/;".contains(c)).filter(|word| !word.is_empty());
            let mut previous = words.next();
            for word in words {
                if let Some(kind) = previous.and_then(Self::from_keyword) {
                    if word == name {
                        return kind;
                    }
                    first.get_or_insert(kind);
                }
                previous = Some(word);
            }
        }
        first.unwrap_or_default()
    }

    fn read(path: &Path) -> Self {
        let mut bytes = Vec::new();
        // A deleted file shows as a class.
        if let Ok(file) = File::open(path) {
            file.take(MAX_BYTES_READ).read_to_end(&mut bytes).ok();
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        Self::of_type(&String::from_utf8_lossy(&bytes), &name)
    }
}

#[derive(Clone, Copy, Default)]
struct KnownKind {
    kind: JavaKind,
    modified: Option<SystemTime>,
}

/// Files whose icon was asked for, by absolute path.
#[derive(Default)]
struct JavaKinds(RefCell<FxHashMap<PathBuf, KnownKind>>);

impl Global for JavaKinds {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(JavaKinds::default());
}

/// The kind of the Java file at `path`. It is a class until the file is read, then the windows
/// redraw; a `modified` other than the last one reads it again.
pub(crate) fn kind_of_file(path: &Path, modified: Option<SystemTime>, cx: &App) -> JavaKind {
    let Some(kinds) = cx.try_global::<JavaKinds>() else {
        return JavaKind::default();
    };
    let mut kinds = kinds.0.borrow_mut();
    if let Some(known) = kinds.get(path)
        && (modified.is_none() || modified == known.modified)
    {
        return known.kind;
    }
    let shown = kinds.get(path).map(|known| known.kind).unwrap_or_default();
    kinds.insert(path.to_path_buf(), KnownKind { kind: shown, modified });

    let path = path.to_path_buf();
    let read = cx.background_executor().spawn({
        let path = path.clone();
        async move { JavaKind::read(&path) }
    });
    cx.spawn(async move |cx| {
        let kind = read.await;
        cx.update(|cx| {
            if let Some(known) = cx.global::<JavaKinds>().0.borrow_mut().get_mut(&path) {
                known.kind = kind;
            }
            if kind != shown {
                cx.refresh_windows();
            }
        });
    })
    .detach();
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kind_of_type() {
        let kind = |source| JavaKind::of_type(source, "Order");
        assert_eq!(kind("package a;\npublic final class Order {}"), JavaKind::Class);
        assert_eq!(kind("public sealed interface Order<T> permits A {}"), JavaKind::Interface);
        assert_eq!(kind("@Getter\npublic enum Order { A }"), JavaKind::Enum);
        assert_eq!(kind("public record Order(String name) {}"), JavaKind::Record);
        assert_eq!(kind("public @interface Order {}"), JavaKind::Annotation);
        assert_eq!(kind("public class Order{"), JavaKind::Class);
        assert_eq!(kind(""), JavaKind::Class);
    }

    #[test]
    fn test_kind_skips_comments_and_other_types() {
        let kind = |source| JavaKind::of_type(source, "Order");
        assert_eq!(kind("/**\n * An enum Order.\n */\n// enum Order\npublic class Order {}"), JavaKind::Class);
        assert_eq!(kind("/* enum Order\n*/ interface Order {}"), JavaKind::Interface);
        assert_eq!(kind("enum Side { A }\nclass Order { enum Kind { X } }"), JavaKind::Class);
        // None has the file's name.
        assert_eq!(kind("enum Side { A }\nclass Other {}"), JavaKind::Enum);
    }

    #[test]
    fn test_read() {
        let dir = std::env::temp_dir().join(format!("java-kind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Side.java");
        std::fs::write(&path, "enum Side { A }").unwrap();
        assert_eq!(JavaKind::read(&path), JavaKind::Enum);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(JavaKind::read(&path), JavaKind::Class);
    }

    #[test]
    fn test_every_kind_has_its_icon() {
        for keyword in ["class", "interface", "enum", "record", "@interface"] {
            let icon = JavaKind::from_keyword(keyword).unwrap().icon();
            assert!(Path::new("../../assets").join(icon).exists(), "{icon}");
        }
    }
}
