# Past macOS measurements

[Documentation](README.md) · [Current measurement commands](CLI.md)

These observations explain why memory mapping, the page limit and the frame budget were
introduced. The original runs used different workloads and builds. Treat the numbers as
historical examples. For a regression check, measure both builds on the same machine.

## Memory after closing a document

This run opened a chemistry textbook, closed it, then exercised ink and the note writer in
the same process. Compare the `baseline`, `close` and `end` rows. The [memory report](CLI.md#cheap-note---memory-report)
defines each column and the separate document and ink allowances.

```
                               RSS     delta     cache       gpu  pages
baseline                    11 MiB         —      0 MB      0 MB      0
open 화학-7f07d9fa            80 MiB   +69 MiB     11 MB      0 MB      1
close 화학-7f07d9fa           63 MiB   -16 MiB      0 MB      0 MB      0
ink: 16 pages written       64 MiB    +1 MiB      0 MB      0 MB      9
ink: turned back through    64 MiB    +0 MiB      0 MB      0 MB      9
ink: dropped                64 MiB    +0 MiB      0 MB      0 MB      0
ink: 400 strokes drawn      75 MiB   +11 MiB      0 MB      0 MB      0
ink: cleared, 0 left        75 MiB    +0 MiB      0 MB      0 MB      0
ink: undone, 400 back       75 MiB    +0 MiB      0 MB      0 MB      0
ink: page dropped           75 MiB    +0 MiB      0 MB      0 MB      0
ink: 6 zoom rungs           76 MiB    +1 MiB      0 MB      0 MB      1
ink: page dropped           76 MiB    +0 MiB      0 MB      0 MB      0
note: 16 pages written      79 MiB    +2 MiB      0 MB      0 MB      0
note: closed                79 MiB    +0 MiB      0 MB      0 MB      0
end                         79 MiB    +0 MiB      0 MB      0 MB      0
──────────────────────────────────────────────────────────────────────
peak 80 MiB   final 79 MiB   growth +68 MiB   ok
```

### Document mapping and the page limit

Measuring the 1 218-page chemistry textbook: memory used to grow **with the document's size** —
130 MiB left behind for a 62 MB PDF, 63 MiB for a 14 MB one — because the document's bytes were read
into the heap, and macOS does not return a freed large block to the system. Mapping them instead (see
`note_format::mapped`) took the 62 MB case to 70 MiB and the 14 MB case to 35 MiB, and a document
opened twice now costs nothing the second time.

Measuring the ink half found the thing the PDF half could not: a note held **every page ever written**
in derived geometry, at 71x its readings, so opening a long note cost memory in proportion to how much
had been written on it. `ink::PAGES_KEPT` (8 pages, LRU) fixed it, and the report now shows the count
stopping at 9 rather than climbing with the pages written — 52 MB at 10, 20 or 40 pages instead of
52/104/208, and 294 MB at 8x zoom instead of climbing again.

### What it cannot see

A headless run renders bitmaps but never presents them, so the `gpu` column reports what the process
allocated rather than what a compositor pooled. Read it for its direction, not its size.

**Resident memory cannot say whether a specific allocation was freed** — a freed block stays resident and
the next one reuses it, so a page that gave its 12 MiB back reads `+0 MiB`. What the report is good at is
the question that matters: does a figure *climb and stay climbed* by the `end` row. It was measured that
way once: 156 MB of live ink read as `+0.1 MiB` in `ps`.

### Allocation checks with `leaks`

To inspect allocations on macOS, the original runs used:

```sh
leaks --atExit -- ./target/release/cheap-note --memory-report
leaks --atExit -- ./target/release/cheap-note --memory-report "$HOME/Library/Application Support/cheap-note/notes/<note>"
```

What it found:

- **An ink-only report: 0 leaks for 0 bytes.** The page cache, the undo history, the zoom rebuilds and the
  writer thread all give their memory back.
- **A report that opens a note: 2 leaks for 208 bytes**, and the stack is `report::Options::parse` →
  `RawVec<String>` growing — the command line's own path strings, which are alive until `process::exit`.
  That is argument memory, not the document. Three notes in one run report 4 leaks for 400 bytes, so it
  follows the arguments and not the pages.

A binary built with `--profile release-sym` is what makes that stack readable; `[profile.release]` strips
symbols on purpose, and a stripped binary's leak report names addresses only.

## Choosing a frame budget

`cheap-note --bench --max-ms 8.33` gates `rebuild_work` and `present`, and exits `1` when a row exceeds
either. An earlier macOS run produced these results. `8.33` → `FAILED — over the 8.33 ms budget: 8182 strokes rebuild_work 18.44` /
`1`; `25` → `ok` / `0`; `--max-ms abc` → exit `2` with the usage.

**Two corrections were needed to get here, and both are worth keeping written down.**

*First*, every other duration in the bench (`warm`, `rebuild`, `frame`) is timed from the start of a draw,
whose first act is to ask `CAMetalLayer` for a drawable — a call that waits for the display. `warm` and
`rebuild` both read ~8.2 ms on an **empty** page, so a 120 Hz budget on them fails the app for the panel's
clock. That is why `rebuild_work` exists: it is the rebuild's draw stage with the measured wait subtracted
(0.09 ms at 0 strokes, 22.28 ms at 8 182, where `rebuild` is 8.42 and 30.78).

*Second*, an earlier version gated `present` alone — a figure with no wait in it, but one that a renderer
optimisation barely moves. The chunking work took 8 182 strokes of rebuild from 70.7 ms to 18.2 ms and moved
`present` by **+1.6 ms**, so that gate passed identically before and after the improvement it was meant to
protect. `rebuild_work` is the column that moves: 62.5 ms of work before, 10.0 ms after.

**What this gate is not:** latency. A frame that meets it can still miss a tick, because reaching the glass
within 8.33 ms also depends on the display's rate and the compositor. `frame` stays ungated for that reason.

**Result on the measured build.** at 8 182 strokes the rebuild's own work is 18.4–22.3 ms against an 8.33 ms
budget, so the 120 Hz gate fails on the largest page by roughly 10 ms. See the [current renderer benchmark](CLI.md#cheap-note---bench) for the timing boundaries on each platform.
