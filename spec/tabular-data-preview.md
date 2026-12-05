# Tabular data preview

`tabular_data_preview` shows CSV-like files as a grid, opened through the shared
preview actions (see ui-layout.md).

## Column widths

- Every data column can be resized by dragging its right edge, from the header or
  from any row. The row-identifier column is pinned and not resizable.
- Double-clicking a column's header or its edge resets that column to its initial width.
- Columns start fitted to their content, like IntelliJ's data grid: the
  heading or the widest value in the first 200 rows (first line only, CJK
  counted double), measured with the buffer font, capped at 48 characters.
- Widths are view state only: they are not persisted, and they are fitted
  again when the headings change (another query, or a column added); editing
  values keeps hand-resized widths.
- Built on `ui::Table` with `ColumnWidthConfig::Resizable`; for that mode the
  table draws its resize handles over the header and the body, while
  redistributable tables keep handles over the body only.

## Grid

- `ui::Table::grid_lines`: a line after every column and a shaded header row
  (`editor_subheader_background`); other tables don't use it.

## Cells

- Cells are read-only text with no keyboard cell cursor; arrow keys are not
  bound in the grid.
- A database NULL is its own cell kind, shown as a muted italic `<null>`.
