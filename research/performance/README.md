# Performance

Our own measurements of intelliED: memory now, launch time or typing speed later. Each investigation has its own dated
file, so numbers can be compared. Rules that come out of one go in `spec/`.

## Current state

- **What uses memory:** the window pictures first (about 95 MB for each window on a 4K screen, plus about 32 MB while a
  Git graph is shown), then the data of the open projects, then freed memory that macOS' allocator keeps for a while.
- **Leaks:** none found so far. Opening, using and closing everything again levels off.
- **Idle:** 0 to 5 MB for each hour awake, freed memory that is kept and not more data.
- **Sleep and wake:** nothing that stays. Without the external displays the app uses less. Connecting them again is not
  measured.
- **Very large files:** 5 to 10 MB for each MB of an open file, twice that while its diff is open. Given back when it is
  closed.
- **Big project searches:** 140 KB for a small file with a match, 330 for a large one, so hundreds of MB for a word that is
  everywhere. Given back when the tab is closed, not when its files are folded.
- **Normal size:** 250 to 400 MB with one 4K window in use, about 130 MB more for each further window.
  With the savings 180 to 320 MB on the built-in screen; not measured on a 4K screen yet.
- **Decided:** idle windows give back the pictures they don't show, and files over 5 MB aren't compared with Git in the
  editor. The other savings that were looked at are skipped.

## Investigations

- [2026-12-30 Memory](2026-12-30-memory.md): why the app grows to about 550 MB, and whether it grows while idle or
  asleep. [Short version with charts](2026-12-30-memory.html), for a browser
