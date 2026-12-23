use std::ops::Range;

use tree_sitter::Node;

use crate::BufferSnapshot;

const IMPORT_KINDS: [&str; 5] = [
    "import_declaration",      // Java, Go
    "import_statement",        // JavaScript, TypeScript, Python
    "import_from_statement",   // Python
    "future_import_statement", // Python
    "use_declaration",         // Rust
];
/// What may stand between two imports of one block, if another import follows.
const BETWEEN_IMPORTS_KINDS: [&str; 4] = ["comment", "line_comment", "block_comment", "attribute_item"];
const IMPORT_KEYWORDS: [&str; 3] = ["import", "from", "use"];

impl BufferSnapshot {
    /// What to fold of each block of imports: all but the first keyword, so that `import ⋯` is left.
    pub fn import_blocks(&self) -> Vec<Range<usize>> {
        self.syntax_layers().next().map(|layer| import_blocks(layer.node())).unwrap_or_default()
    }
}

/// The runs of top-level imports that take more than one line, each from after its first keyword.
pub fn import_blocks(root: Node<'_>) -> Vec<Range<usize>> {
    let mut blocks = Vec::new();
    // The open block, and the row it starts and ends on.
    let mut block: Option<(Range<usize>, usize, usize)> = None;
    for node in root.children(&mut root.walk()) {
        if IMPORT_KINDS.contains(&node.kind()) {
            match &mut block {
                Some((range, _, end_row)) => {
                    range.end = node.end_byte();
                    *end_row = node.end_position().row;
                }
                None => {
                    block = start_after_keyword(node)
                        .map(|start| (start..node.end_byte(), node.start_position().row, node.end_position().row));
                }
            }
        } else if !BETWEEN_IMPORTS_KINDS.contains(&node.kind()) {
            blocks.extend(block.take());
        }
    }
    blocks.extend(block);
    blocks.into_iter().filter(|(_, start_row, end_row)| end_row > start_row).map(|(range, ..)| range).collect()
}

fn start_after_keyword(import: Node<'_>) -> Option<usize> {
    let keyword = import.children(&mut import.walk()).find(|child| IMPORT_KEYWORDS.contains(&child.kind()))?;
    Some(keyword.next_sibling()?.start_byte())
}
