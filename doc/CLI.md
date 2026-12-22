# Measurement commands

[Documentation](README.md) · [Live diagnostics](STATUS.md) · [Past measurements](MEASUREMENTS.md)

Choose a command by the question you need to answer. Run `cheap-note --help` for the list on your platform.

| Question | Command | Availability |
|---|---|---|
| Does memory return after closing a note? | [`cheap-note --memory-report`](#cheap-note---memory-report) | Windows and macOS |
| How much time does a frame take? | [`cheap-note --bench`](#cheap-note---bench) | Windows and macOS |
| What does a rebuild cost in CPU time or energy? | [`cheap-note --power-report`](#power-report) | macOS release builds |

The default output is a table. For scripts use [JSON](#machine-readable-output) and check
the exit code. **0** means the run passed, **1** means failure, and **2** means the command
could not run, could not deliver its report, or lacked a required measurement. Check the command-specific rules
below, especially [memory report failures](#exit-codes).

For interactive latency tests see [large-note qualification](LONG-NOTES.md).
For backend work see [platform responsibilities](#what-a-platform-has-to-provide).

## `cheap-note --memory-report`

Measure how much memory remains after closing documents, editing ink and writing a note.
Use `--memory-report --help` or `--memory-report -h` to print usage without running measurements.
Put `--` before a note path that starts with a dash.

```sh
cheap-note --memory-report
cheap-note --memory-report <note-folder> [<note-folder> ...]
cheap-note --memory-report --format json <note-folder> [<note-folder> ...]
```

No window opens. Every note is opened, measured, closed, and measured again **in one process** — two
processes would answer a question about the operating system rather than about the app.

**The ink and note scenarios run whether or not a note is given**, because they need none: an ink-only
leak is invisible to a report of a textbook, and the ink is the larger half of what the app holds (a page
is 71x its readings in derived geometry — see [VIEW.md](VIEW.md), "What the note holds in memory"). Each
`<note>` adds a pair of rows for opening and closing its document.

Both apps accept `--format json`. For output redirection and the fallback file, see
[Windows console behavior](WINDOWS.md#build-and-run-on-windows).

### What each row measures

| Rows | What a figure that does not come back would mean |
|---|---|
| `open` / `close <note>` | a document's bytes, bitmaps or Pdfium handle outliving its note |
| `ink: N pages written` | the page cache growing without bound (`ink::PAGES_KEPT`; the `pages` column is the count it holds) |
| `ink: turned back through` | a page given up and never given back — the bound turning into lost ink |
| `ink: M strokes drawn` / `cleared` / `undone` | the undo history outliving its bound (`history::HISTORY_EDITS`) |
| `ink: 6 zoom rungs` | a rebuild leaking the geometry it replaced |
| `note: N pages written` / `closed` | the writer thread and its SQLite connection outliving the note |
| `end` | the process after everything above was dropped |

Each scenario releases its resources before the next starts. The temporary note holds both
SQLite connections at `pages written`. The `closed` reading waits for the writer to finish its
checkpoint and exit. The report then removes its temporary directory.

### What each column means

| Field | Meaning |
|---|---|
| `rss` | resident memory, from the same counters the status line reads |
| `delta` | change in resident memory since the preceding row. A zero delta can include memory freed and retained for reuse |
| `cache` | what the PDF page cache holds, in bytes |
| `gpu` | the graphics ledger when the platform can report it, else `null` |
| `pages` | how many pages the thing being measured is holding — the PDF cache's bitmaps, or the note's pages |

`cache` and `pages` going to zero on a `close` is what makes that row worth reading: the cache
emptied, so any resident figure still standing is something *else* holding on. The `pages` column on an
`ink:` row is deliberately bounded: it reads the note's own page count, which never exceeds
`PAGES_KEPT + 1`, and a figure that climbed would be the page cache leaking.

### The two halves, and why each has its own allowance

The verdict is not one number. A run is judged on **documents** and on **ink** separately, because their
legitimate costs are different sizes and neither is a leak:

| Half | Measured from → to | Allowance | Typical |
|---|---|---|---|
| documents | `baseline` → last `close` | `LEAK_TOLERANCE_BYTES`, 64 MiB | 42–53 MiB |
| ink and note | last row before the first `ink:` row → `end` | `INK_TOLERANCE_BYTES`, 32 MiB | 14 MiB |

**The document allowance** is sized for Pdfium's fixed per-process cost — 30–50 MiB whatever the
document's size. It is not sized for a leak: a document's bytes held in the heap left 130 MiB behind for a
62 MB PDF, and mapping them instead (see `note_format::mapped`) left 70. The allowance sits between the two,
so a fixed cost passes and a proportional one fails.

**The ink allowance** is smaller because this half pays nothing like Pdfium's cost: the 400-stroke page is
11 MiB and the scenarios finish about 14 MiB above where they started. It is tight enough that a page cache
that stopped evicting would cross it — a note holding every page ever written was 52 MiB at 10 pages.

The halves were split after measuring that they do not fit one allowance together. Summed, one document
plus the ink scenarios read 56–67 MiB, and the verdict flipped between `ok` and `failed` with the document
and **not with its size** (a 175 MB PDF read 56, a 32 MB one 64). Split, every local note passes with room:
documents 42–53 of 64, ink 14 of 32. Both tripwires were verified by injecting a leak: 40 MiB held by the
ink made the run fail and named the ink; 40 MiB leaked per note failed and named the documents.

A run fails when **either** half does. A half that was not measured is not counted either way, so
`--memory-report` with no paths is judged on the ink alone.

### Reading a row that does not move

Resident memory is the right figure for "did the process come back", and the wrong one for "was this
freed": **a freed block stays resident and the next allocation reuses it**. So an `ink: dropped` that
reads `+0 MiB` is the normal case, not a pass by itself — what it means is that nothing *grew*.

For an example of checking specific allocations, see [macOS leak checks](MEASUREMENTS.md#allocation-checks-with-leaks).

### Exit codes

| Code | Meaning |
|---|---|
| `0` | both halves came back within their allowances |
| `1` | one did not, or the build cannot measure memory at all |
| `2` | invalid arguments, a failed open, render, write or cleanup, or no output destination |

## `cheap-note --bench`

### Run the shipped renderer benchmark

```sh
cheap-note --bench --format json --strokes 0,1,2,4,8,16,32,64,128,256,512,1024,2048,4096,8192 --frames 30
cheap-note --bench --max-ms 8.33
```

A single run measures 15 pages, with 30 unchanged frames per page. The empty page is a baseline.
The remaining pages double from 1 to 8192 strokes (2⁰ through 2¹³). The macOS installer runs
the full sequence three times and prints [arithmetic means by stroke count](MEASUREMENTS.md#metal-benchmark).
Both backends use the
[same fixture](../crates/note-ui/src/bench.rs) with 24 points per stroke on a 1280×900 canvas.
The offscreen run checks renderer regressions. To measure the time from a pen action to a
visible update, use the [large-note protocol](LONG-NOTES.md).

| Field (ms) | macOS | Windows |
|---|---|---|
| `first`, `pan` | First draw or one-unit pan, through GPU settle | Time in draw, before present |
| `warm`, `worst` | Mean and maximum of unchanged frames through settle, including drawable waits | Mean and maximum unchanged draw time |
| `present` | Mean GPU execution time from command buffer timestamps | Mean CPU wall time inside present |
| `rebuild` | Detail generation plus draw through settle | Draw after invalidating the revision |
| `rebuild_work` | Rebuild draw time less drawable wait, excluding detail generation and settle | Same interval as `rebuild` |
| `frame` | Same elapsed time as `warm`, including GPU completion once | Sum of mean draw and mean present time |

Use `warm` for Mac offscreen elapsed time. Use a windowed presentation trace for frame delivery. Each backend has different timing boundaries. Compare changes within a backend and machine. [Mac timing loop](../apps/macos/src/platform/bench.rs) · [Windows timing loop](../apps/windows/src/platform/bench.rs)

### `--max-ms` — the budget a CI job can hold

The shipped gate applies its millisecond limit to each row's `rebuild_work` and `present`. A measured overrun fails (1), all measured rows within budget pass (0), and a required measurement missing without a measured failure skips (2). An offscreen pass covers only these two reported quantities. Thirty unchanged frames contain no pen-up events.

## Power report

On macOS, `cheap-note --power-report` measures wall time and process CPU time.
Supply an external meter CSV for joules and operations per joule. The Windows app does
not expose this command.

```sh
cheap-note --power-report [--format table|json]
    [--workload rung|frame|both] [--strokes COUNTS]
    [--repeats 20] [--warmup 2] [--threads N] [--frames 30]
    [--energy-source auto|meter|platform|none] [--meter meter.csv] [--meter-offset 0]
    [--require-energy] [--max-ms N] [--max-joules-per-op N] [--min-ops-per-joule N]
```

`--help` prints a usage block and exits `0`; an unknown flag, a missing value, or two flags that
contradict each other exits `2`.

The command runs the whole workload **in one process**, as the memory report does: a meter around
two processes would answer a question about the operating system. No note is opened or written; the
page is synthetic and lives in memory, and a run leaves the app's own settings and pool alone.

### The two workloads

`--workload rung` (the default) measures the view's half of a detail rung: the request and the build
that `InkDocument::set_zoom` performs when a zoom crosses a rung (`ink.rs`: `request_detail`,
`build_detail`). It is the workload `measures_the_rung_costs` already takes, made repeatable and
given an energy window.

It builds a synthetic page of `--strokes` strokes — the same 40-point, 2 px-apart strokes
`written_page` writes — at the page's initial rung, then alternates between two rungs, `1.0` and
`2.25`, for `--repeats` timed rebuilds. `--warmup` rebuilds in each direction run first and are
discarded; the page is built before the window opens and dropped after it closes. Before every timed
rebuild, one `Arc` clone of the page's finished list is held the way a frame's description holds one;
that is what makes the rebuild pay the `Arc::make_mut` copy it pays in the app, rather than measuring
an unshared page as a lower bound.

The power report has separate [defaults](../crates/note-ui/src/power_report.rs) for larger pages
because small rebuilds can fall below the meter's resolution. Pass `--strokes 1024,2048,4096,8192`
to compare the four largest renderer workloads.

This is **the view's half only.** On Windows a rung also rebakes the canvas's realizations, which is
the bench's `rebuild` column (see [Windows rendering](WINDOWS.md)). That is a
platform renderer's cost and belongs to `--bench`; the two reports are kept separate so the seam
stays visible.

`--workload frame` measures a **warm** frame of the same synthetic page through the platform's
canvas, reusing the bench's surface and its `--frames` count (default 30). The first frame, which
bakes every realization, is warmup; the measured frames are the steady drawing cost a pan or a still
page pays. On macOS the elapsed interval includes GPU completion once, as in `frame`. The bench remains the contract for `first`, `rebuild` and `pan`;
this command does not repeat them.

`--workload both` runs the rung phase first and the frame phase second for each stroke count, and
records one row per phase.

### What one row is

Every number in a row is **per operation** except `count` and `strokes`:

| Field | Meaning |
|---|---|
| `strokes` | the page's stroke count |
| `phase` | `rung` or `frame` |
| `threads` | the Rayon pool size the phase used; absent for `frame` |
| `count` | how many operations were timed (`repeats` for `rung`, `frames` for `frame`) |
| `wall` | mean wall-clock time per operation, ms |
| `median` | median wall-clock time per operation, ms |
| `worst` | the slowest operation, ms — a mean hides the one a hand would feel |
| `cpu` | mean process CPU time per operation, ms of **core-time** (all threads summed) |
| `joules_per_op` | mean energy per operation, J; absent when no energy source |
| `ops_per_joule` | operations per joule, `1 / joules_per_op`; absent with it |

`cpu` is **core-time, not power**: a row whose `wall` is 10.6 ms and whose `cpu` is 42.0 ms ran
about four cores' worth of work. It is reported even when a meter is available, because the meter
measures the machine and `cpu` measures the process.

### Where the joules come from

`--energy-source` chooses the source, and the report always says which one it used:

| Source | What it is | Where it exists |
|---|---|---|
| `meter` | Integrate readings from `--meter` | macOS with a CSV file |
| `platform` | Request a native package-energy counter | Unavailable on the shipped macOS backend. Explicit requests skip. |
| `none` | Report wall and CPU times only | macOS |
| `auto` (default) | Use the supplied CSV, otherwise try the platform counter and fall back to CPU time | macOS |

An explicit `--energy-source` wins over `auto`; `--meter` is meaningful only with `meter` (or `auto`),
and `--require-energy` together with `none` is a usage error — the two flags ask for opposite things.
`--energy-source meter` without `--meter` is a usage error too.

The meter file is the one source that is the same on every platform, so the contract is written
around it:

```csv
epoch_s,watts
1720000000.000,12.4
1720000000.100,13.1
```

Timestamps are Unix epoch seconds and must be monotonic; the meter's clock must be the machine's
clock, and `--meter-offset` (seconds, default 0) is added to every sample for a meter that keeps its
own. The command integrates the samples over the measurement window with the trapezoid rule. It
requires **at least two samples inside the window**: one sample is a fact about a moment, not an
integral, and a window with fewer than two is `skipped` (`meter-window-too-short`). A sample that is
negative, NaN, or out of order is `skipped` (`meter-invalid`), and so is a window whose integrated
energy is zero: a zero joule count is not an infinite efficiency. A meter run needs enough repeats
to span the meter's own sample interval — a rung is milliseconds, not seconds, so `--repeats 20` is
a CPU-time run and `--repeats 2000` is a meter run.

**CPU time is never reported as energy.** `cpu` is a proxy for work and the summary says so
(`basis: "cpu-time"`); `joules_per_op` and `ops_per_joule` are `null` when no energy source was read.
`--require-energy` turns that absence into a `skipped` run, because a command whose purpose is joules
cannot pass without one.

### The window, the repeats and the build

- The page, the surface and the warmup are **outside** the window; teardown is after it. The window
  covers the timed operations only.
- Energy is integrated over the same window as CPU time and wall time. `wall` is `Instant` around
  each operation; `cpu` is the process's CPU-time delta over the phase divided by `count`.
- `--repeats` is at least 3, because a median of one is a mean and a mean of one is a guess. The
  default is 20; the default warmup is 2.
- A wall meter and a platform counter use the system clock for their window. If the clock moves
  backwards during a run, the integration is `skipped` (`meter-clock-jumped`) rather than guessed.
- Use a release build. A debug build returns a skipped report and exits `2`.

### Threads

`--threads N` runs the rung workload under a scoped `rayon` pool of N threads; the global pool is
left exactly as it was, and the summary says `threads_source: "flag"`. Without the flag the process's
global pool is used and the source is `"global"`. The frame phase does not use the pool, so its
`threads` cell is absent with `not-parallel`.

This is the flag the rung question needed: the same page, the same rungs, at 2, 6 and 12 threads,
with `joules_per_op` and `ops_per_joule` in the same row. A measurement never reaches into a running
note or changes the app's own pool.

### What the report carries

The report is the same envelope as the other two commands — `command`, `platform`, `tool`, `columns`,
`rows`, `summary`, `verdict`, `exit_code`, `note`, `measured`, `unmeasured` — with two additions to
the value vocabulary: a **text** value (for `phase` and for named summary facts) and a
**joules/ratio** value (for the energy columns). The columns are fixed and in this order:

```
strokes, phase, threads, count, wall, median, worst, cpu, joules_per_op, ops_per_joule
```

A cell the platform cannot fill is absent with its own reason; `unmeasured` names a column only when
no row could fill it, as in the other reports. The column stays in `columns` either way.

Summary fields, named in the JSON when they apply (text unless noted):

| Field | Meaning |
|---|---|
| `threads`, `threads_source` | the pool and why it is that size (`flag`, `global`, `not-parallel`) |
| `repeats`, `warmup`, `frames` | what the run was asked to do |
| `build` | `release` for a measured run |
| `energy_source` | `meter`, `platform` or `none` |
| `energy_scope` | `system` for an external meter, `package` for a platform counter, otherwise `unknown` |
| `basis` | `meter`, `platform` or `cpu-time` |
| `meter_samples`, `meter_span_ms` | Sample count and time span for the first reported meter window |
| `energy_total_j` | Sum of available energy readings when the total is positive |

For the common report structure see [JSON output](#machine-readable-output).
Durations are milliseconds. Energy is in joules. A `null` cell means the reading was unavailable.

### Exit codes and the budget flags

The three words and the three codes are the ones the other measuring commands use — `ok`/`0`,
`failed`/`1`, `skipped`/`2`:

- `0` — every requested phase was measured, and no budget was exceeded;
- `1` — a budget was given and exceeded: `--max-ms`, `--max-joules-per-op`, `--min-ops-per-joule`;
- `2` — the run could not measure: no release build, no surface, an invalid meter, a window too short,
  an unavailable platform counter, **or an energy budget while no energy was measured**.

The last clause is the one a CI gate needs: `--require-energy` and an energy budget both turn "no
joules" into a skip, never a pass. A budget on a quantity that was not measured is not a success.

Each budget applies to every measured row. For `--power-report`, `--max-ms` checks `wall`.
For [`--bench`](#cheap-note---bench), the same flag checks `rebuild_work` and `present`.
The energy flags check `joules_per_op` and `ops_per_joule`.

### Comparing runs

Record the hardware, build, power plan and AC or battery state alongside the report.
An external meter measures the whole machine. Keep the setup fixed when comparing runs.
Use [the renderer benchmark](#cheap-note---bench) for frame timings.

### What implements it

`Command::PowerReport` and the two value kinds — `Value::Text`, and `Value::Joules` for a float with a
joules/ratio unit — are in the shared report (`crates/note-ui/src/report.rs`). The portable workload core
is `crates/note-ui/src/power_report.rs`: the synthetic page, the rung alternation, the scoped pool, the
CSV meter and its integration, the CPU-time and energy windows, and the arithmetic. A platform half per
app lends process CPU time, an optional energy counter (through `SystemStats::energy_uj`), and — for the
`frame` phase — the canvas to draw into. A platform with no energy counter still builds and still reports
`wall` and `cpu`, with the energy columns `null` and named in `unmeasured`.

## Interpreting missing measurements

A measurement is a claim, and a claim has to say what it measured and what it could not. That is why:

- `null` is printed where a platform cannot measure, never `0`;
- the allowance is sized to a known fixed cost and named in the source, so it can be argued with;
- a build that cannot measure does not pass: it exits `2` (`skipped`) or `1` (`failed`), never `0`;
- the fields are the same everywhere, so a script does not need to know the platform to read them;
- `cpu` is never printed as a joule: core-time is a proxy for work and joules are a measurement;
- a meter says how many samples it integrated, and fewer than two inside the window is a skip;
- a budget on energy is skipped when energy was not measured, because an unmeasured quantity cannot
  meet a budget.

## Machine-readable output

`--format json` is the shape a script should read. It prints only the object: no preamble, no timing
chatter, nothing a JSON parser has to be taught to skip. Read rows by field name and use
`columns` for display order. Non-finite measurements appear as `null`. An empty benchmark
or an invalid required duration cannot pass a timing budget.

```json
{
  "command": "memory-report",
  "platform": "macos",
  "tool": "process resident memory",
  "measured": ["rss", "delta", "cache", "gpu", "pages"],
  "unmeasured": [],
  "columns": ["rss", "delta", "cache", "gpu", "pages"],
  "rows": [
    { "label": "baseline", "rss": 11534336, "delta": null, "cache": 0, "gpu": 0, "pages": 0 },
    { "label": "open 화학", "rss": 83886080, "delta": 72351744, "cache": 11534336, "gpu": 0, "pages": 1 },
    { "label": "close 화학", "rss": 66060288, "delta": -17825792, "cache": 0, "gpu": 0, "pages": 0 }
  ],
  "summary": {
    "peak": 83886080,
    "final": 66060288,
    "growth": 54525952,
    "document_growth": 54525952,
    "document_tolerance": 67108864,
    "ink_growth": 14680064,
    "ink_tolerance": 33554432
  },
  "verdict": "ok",
  "exit_code": 0,
  "note": "documents within 64 MiB, ink within 32 MiB"
}
```

- **`columns`** — the field names of every row, in order, including ones a platform cannot fill. A row
  is a list of values under these names, so a consumer can read a memory report and a benchmark report
  with one piece of code.
- **`measured` / `unmeasured`** — which of those columns actually hold readings here. A script that needs
  `gpu` checks this rather than testing for `null`, because *"nothing was measured"* and *"a measured
  zero"* are different facts. `unmeasured` carries the reason, name by name.
- **`delta: null`** — the first row has nothing above it. `null`, not `0`.
- **`verdict` / `exit_code`** — `ok`/`0`, `failed`/`1`, `skipped`/`2`. The code is printed as well as
  returned, so a run captured to a file still says what it decided.
- **`summary`** — the figures the verdict was made from, `tolerance` included, so the number can be
  argued with rather than only obeyed.

The benchmark uses the same shape. This example uses illustrative timings.

```json
{
  "command": "bench",
  "platform": "windows",
  "tool": "Direct2D canvas · 1280×900 at 1.0x",
  "measured": ["strokes", "first", "warm", "worst", "rebuild", "rebuild_work", "pan", "present", "frame"],
  "unmeasured": [],
  "columns": ["strokes", "first", "warm", "worst", "rebuild", "rebuild_work", "pan", "present", "frame"],
  "rows": [
    { "label": "512 strokes", "strokes": 512, "first": 12.4, "warm": 4.1, "worst": 6.8, "rebuild": 11.2, "rebuild_work": 11.2, "pan": 3.9, "present": 2.2, "frame": 6.3 }
  ],
  "summary": {},
  "verdict": "ok",
  "exit_code": 0,
  "note": null
}
```

Durations are **milliseconds as floats** — one unit everywhere — because the human table is free to
choose a unit per row and a script is not.

The [power report](#what-the-report-carries) adds a text column (`phase`) and two
energy columns (`joules_per_op` and `ops_per_joule`). Both energy cells are `null`
when the run has no energy reading.

## What a platform has to provide

Both apps use the [shared process sampler](../apps/shared/process.rs) and the
[report formatter](../crates/note-ui/src/report.rs). The native services supply these readings.

| Service | macOS | Windows |
|---|---|---|
| Resident memory | `sysinfo` | `sysinfo` |
| Graphics memory | IOSurface via `task_vm_info` | Unavailable |
| Report output | Standard output | [Console or fallback file](WINDOWS.md#build-and-run-on-windows) |
| Renderer | [Metal](../apps/macos/src/platform/bench.rs) | [Direct2D](../apps/windows/src/platform/bench.rs) |
| Power report | [CPU time and optional CSV meter](../apps/macos/src/platform/power.rs) | Command unavailable |

### Adding Linux

Linux is not a rewrite; it is five small pieces behind seams that already exist.

1. **Counters.** Implement `platform::SystemStats` in a new `apps/linux/src/platform/vitals.rs`:
   resident memory from `/proc/self/statm`, or `smaps_rollup` for a finer figure. The graphics ledger
   has no portable answer — leave `surface_bytes` at its default `None` and the column reads `—`. This
   alone makes `--memory-report` work.
2. **A console.** Nothing to do: a Linux process already has one.
3. **The benchmark.** Route `cheap-note --bench` to the Linux renderer in
   `apps/linux/src/platform/bench.rs`. Use `note_ui::bench` for options, pages and reports.
4. **The workspace.** `apps/linux` is a workspace member like the other two, so
   `cargo test --workspace` builds and tests it on **every** platform — the same way the Windows stub
   is tested today.
5. **The power report.** CPU time from `getrusage`; energy from RAPL when it is readable, and `null`
   when it is not. No RAPL is not a zero, for the same reason no graphics ledger is not a zero.

Nothing in `note-ui` should change for any of that. If it has to, the seam was in the wrong place.

## Implementation and limitations

The shared [benchmark](../crates/note-ui/src/bench.rs), [memory report](../crates/note-ui/src/memory_report.rs)
and [power report](../crates/note-ui/src/power_report.rs) define the workloads. Keep these limits in mind.

- **The timing boundaries differ by backend.** On macOS, `frame` counts settle twice. Use per-backend observations and the [windowed protocol](LONG-NOTES.md) for delivery.
- **`surface_bytes` on macOS reports zero in a headless run.** The graphics column is therefore
  *measured* (it is a real reading) rather than declared absent — `unmeasured` is derived from the rows,
  so the contract never says a column is unmeasured while its cells hold numbers.
- **macOS has no package-energy counter.** `SystemStats::energy_uj` is `None` there — `powermetrics` needs
  root and reports watts, not joules — so a macOS power run without `--meter` reads `basis: "cpu-time"`.
- **The `frame` phase's energy is on a phase's window, not one operation's.** A rung is milliseconds and a
  meter samples every tenth of a second, so the report integrates the meter (or differences the counter)
  across the whole phase and divides by its count; `meter_samples` and `meter_span_ms` say what the window
  saw, and a window under two samples is a skip.
