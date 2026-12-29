# macOS measurements

[Documentation](README.md) · [Current measurement commands](CLI.md)

## Metal benchmark

### Dense pages with the Metal ink cache

Apple A18 Pro, release build, 1280×900 offscreen, three runs with 30 warm
frames per page. The baseline is `12f1d5b`. Times are in milliseconds.
The fixture, warm loop and timing boundaries are the same in both builds.

| Strokes | Frame before | Frame after | GPU before | GPU after | Mean of worst frames before | Mean of worst frames after |
|---:|---:|---:|---:|---:|---:|---:|
| 1024 | 8.70 | 8.17 | 5.85 | 0.96 | 11.90 | 9.41 |
| 2048 | 9.51 | 8.24 | 7.87 | 1.14 | 21.48 | 14.00 |
| 4096 | 10.66 | 8.16 | 9.78 | 0.78 | 29.17 | 10.13 |
| 8192 | 18.37 | 8.19 | 17.30 | 0.73 | 31.65 | 12.58 |

At 8192 strokes the first frame took 28.98 ms. A full change in detail took
91.63 ms including outline generation and GPU completion. The draw's CPU
work (`rebuild_work`) was 5.73 ms. The current benchmark runs the same
parallel detail generation as the app and publishes the changed rung.
Use [the timing definitions](CLI.md#cheap-note---bench) to distinguish
these costs from the steady frame interval and from display latency.

### Earlier measurements

The table below predates the retained ink layer. Those runs advanced the
benchmark's revision counter without publishing the new detail rung.
Use a fresh [benchmark](CLI.md#cheap-note---bench) for current rebuild costs.

MacBook Neo, release build, 1280×900 offscreen. Each row is the arithmetic mean of three
runs of `cheap-note --bench` with 30 warm frames per page. These runs used the explicit
[stroke list](CLI.md#cheap-note---bench) now supplied by default. The source timing values
were rounded to 0.01 ms by the table output. The installer now reads full precision JSON.

All durations are in milliseconds. `worst` averages three per-run maxima. GPU execution
(`present`) is included in `frame`. Equivalent FPS is 1000 divided by the mean frame time.
Onscreen delivery and pen latency require a separate trace.

| strokes | first | warm | worst | rebuild | rebuild_work | pan | present | frame | FPS |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 | 6.56 | 8.20 | 15.04 | 9.78 | 0.14 | 7.46 | 2.26 | 8.20 | 122.0 |
| 1 | 9.77 | 8.32 | 13.91 | 7.56 | 0.14 | 12.03 | 2.00 | 8.32 | 120.2 |
| 2 | 4.62 | 8.33 | 15.15 | 12.10 | 0.18 | 4.39 | 2.32 | 8.33 | 120.0 |
| 4 | 9.52 | 8.38 | 13.18 | 5.95 | 0.18 | 9.64 | 1.89 | 8.38 | 119.4 |
| 8 | 7.47 | 8.33 | 14.59 | 11.34 | 0.17 | 5.27 | 1.86 | 8.33 | 120.1 |
| 16 | 11.15 | 8.32 | 14.34 | 5.85 | 0.15 | 12.29 | 1.84 | 8.32 | 120.2 |
| 32 | 3.94 | 8.40 | 15.26 | 10.36 | 0.18 | 6.18 | 2.26 | 8.40 | 119.1 |
| 64 | 9.30 | 8.31 | 14.20 | 7.52 | 0.23 | 9.15 | 1.94 | 8.31 | 120.3 |
| 128 | 6.39 | 8.57 | 15.11 | 7.13 | 0.27 | 7.97 | 2.49 | 8.57 | 116.7 |
| 256 | 6.46 | 8.51 | 15.05 | 10.45 | 0.19 | 6.87 | 2.88 | 8.51 | 117.5 |
| 512 | 9.98 | 8.88 | 15.28 | 14.99 | 0.19 | 8.91 | 4.82 | 8.88 | 112.6 |
| 1024 | 18.66 | 9.09 | 16.03 | 25.29 | 0.14 | 14.19 | 5.26 | 9.09 | 110.0 |
| 2048 | 34.83 | 10.39 | 26.00 | 32.75 | 0.09 | 10.38 | 8.10 | 10.39 | 96.2 |
| 4096 | 38.45 | 12.00 | 28.67 | 38.84 | 0.08 | 9.20 | 10.94 | 12.00 | 83.4 |
| 8192 | 59.29 | 21.78 | 42.74 | 76.10 | 0.11 | 20.85 | 20.19 | 21.78 | 45.9 |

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
either. The gate applies to individual runs. The installer averages are descriptive.
The renderer excludes drawable acquisition from `rebuild_work` so display waits do not
dominate this measurement. A passing run can still miss a display deadline.
See the [timing definitions](CLI.md#cheap-note---bench) for each backend.
