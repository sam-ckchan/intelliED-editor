# Performance

Our own measurements of intelliED: memory now, launch time or typing speed later. Each investigation has its own dated
file, so numbers can be compared. Rules that come out of one go in `spec/`.

## Current state

- **What uses memory:** the window pictures first (about 95 MB for each window on a 4K screen, plus about 32 MB while a
  Git graph is shown), then the data of the open projects, then freed memory that macOS' allocator keeps for a while.
- **Leaks:** none found so far. Opening, using and closing everything again levels off.
- **Idle:** 0 to 5 MB for each hour awake, freed memory that is kept and not more data. What sleep and wake add is still
  being measured.
- **Very large files:** about 5 MB for each MB of an open file, about 13 when it is changed since the last commit. Given back
  when it is closed.
- **Normal size:** 250 to 400 MB with one 4K window in use, about 130 MB more for each further window.
- **Decided:** nothing yet. The possible savings are listed in the investigation.

## Investigations

- [2026-12-30 Memory](2026-12-30-memory.md): why the app grows to about 550 MB, and whether it grows while idle
