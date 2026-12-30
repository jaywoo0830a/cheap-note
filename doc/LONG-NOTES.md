# Large-note qualification

[Documentation](README.md) · [Renderer benchmark](CLI.md#cheap-note---bench) · [Past measurements](MEASUREMENTS.md)

Use this protocol to compare two builds under interactive workloads. The
[fixture matrix](#fixture-matrix) separates hidden ink, visible ink and long strokes.
The [acceptance criteria](#proposed-acceptance-criteria) are proposed targets.
Check [adapter coverage](#adapter-coverage) before drawing conclusions about a device.

## Run a comparison

Build the [macOS adapter](../apps/macos/src/bin/adapter/native.rs) in each checkout.
Keep the baseline binary at a separate path, then run the [harness](../tests/long_note.py)
from the candidate checkout. Choose a new output directory for each run.

```sh
cargo build --release -p cheap-note-macos --bin cheap-note-adapter
python3 tests/long_note.py --base /path/to/baseline/cheap-note-adapter \
    --candidate ./target/release/cheap-note-adapter --profile mac4k120 --output /tmp/evidence
```

Each adapter process accepts one JSON request on stdin, writes one JSON report on stdout,
and sends logs to stderr. Its exit codes are `0` for a measurement, `1` for an invalid
request and `2` for an unavailable measurement. These codes apply to the adapter only.

## Adapter coverage

| Actions | How | Honest limits |
|---|---|---|
| `append`, `blank_erase` (A) | readings through `InkDocument::consume`, drawn through the same Metal `Surface` the app uses; `uploaded_bytes`/`gpu_ns`/`drawable_wait_ns` read from the surface's own stages | `submitted_vertices` is the surface's count after the frame; `regenerated` for an append is the appended stroke's own vertices |
| `write`, `pan_inside` (C), `extend`, `commit_long` (D) | one batch of readings replayed per operation | a batch is at most a stroke's worth of points |
| `pan_across`, `zoom_rung`, `undo`, `redo` (E) | the model's own `set_zoom`/`undo`/`redo`, then one frame | — |
| `cold_open`, `traverse` (B) | first-usable-ink time; a `min(20, size)`-page tour, twice, with `rusage` sampled | `swap_out_bytes` is `ru_ooblock`; it is a floor, not a swap counter |
| `move_selection` (E) | **not measured** | a reading has no modifier bit, so the app has no pen path for a selection drag; the adapter reports `skipped` (exit 2) rather than invent a figure |

The device is read, not assumed: display pixels and refresh rate from `NSScreen`, RAM from `hw.memsize`,
the GPU from `system_profiler`, the OS from `sw_vers`. The adapter **exits `2` when the machine does not
meet the profile it was asked for** — a 2560×1600 laptop answers neither `mac4k120` nor `igpu8` — which
the harness records as `incomplete`, the truth about that machine. A `synthetic` profile skips the
hardware gate so the measurement path can be exercised where neither release profile applies; it is never
evidence, and the harness's own `validate` rejects it against a real profile.


Specify the support claim as **total note strokes / maximum strokes on one page / strokes inside the viewport / drawable pixels / refresh rate / hardware and RAM**. A million strokes spread over a thousand pages and a million strokes on one page exercise different paths. Publish the largest passing row for each distribution and device.

## Fixture matrix

Use deterministic 24-point strokes, fixed widths, path lengths, colours and seed. Save the generator revision and fixture digest. Place hidden strokes completely outside the renderer's cache margin. Keep page dimensions, viewport, backing scale and the visible stroke coordinates identical within a comparison. Generate fixtures before timing or open a previously generated note.

| Case | Change one variable | Measured action and expected signal |
|---|---|---|
| A. Hidden ink on the active page | Hold 1,000 visible strokes fixed. Add 0, 10k, 100k, then 1M hidden strokes to that page. | Commit one short stroke at the same location. Trace pen-up through the first presented frame containing the edit. Attribute subsequent deferred rebuilds/uploads separately. Separately move the eraser across empty paper. Detect page-wide scans. |
| B. Other pages | Keep the active page identical. Use 1, 100 and 1,000 pages of 1,000 strokes each. | Repeat A's append and erase. Cold-open a specified page, visit 20 distinct pages, then return to the first. Measure first usable ink, resident memory, close/reopen and persistence. |
| C. Visible density | Put 1k, 10k, 100k, then 1M strokes in the viewport. Keep the camera fixed. | Replay active writing and a pan inside the cache margin. Record submitted vertices, GPU time and presented intervals. This is the dense-page ceiling. |
| D. Long open stroke | Keep 1k finished strokes fixed. Extend one stroke through 24, 256, 2,048 and 16,384 points. | Replay equal-sized input batches. Record work per update by prefix length, regenerated vertices and bytes uploaded. Capture the final commit separately. |
| E. Cache and edit boundaries | Reuse A at each size. Fix camera start, zoom thresholds and selection rectangle. | Pan inside and across the cache margin, cross one detail threshold, move a selection, undo and redo. Track the initiating frame, delayed work and return to idle separately. |

For repeated edits, restore the starting state outside the timed interval and mark the resulting caches warm or cold. Keep the edit visible long enough to attribute work from all rotating buffers. Count a missing visible update or lost stroke as a correctness failure. Verify geometry, order and stroke count after undo/redo and save/reopen against the fixture. Run each large fixture in a fresh process and retain the last completed row on timeout or memory exhaustion.

## Proposed acceptance criteria

1. **Two hardware profiles.** Qualify the Mac target in a real 3840×2160 drawable on a verified external 120 Hz display. Qualify an 8 GB integrated-GPU system at its supported, recorded display mode separately. Record commit, release build, device, OS/driver, display mode, power mode, input replay rate and starting memory pressure. Use the same configuration for base and candidate. Record actual pen hardware and driver for device runs.
2. **Time the user action.** Stamp input delivery, model commit, draw submission, GPU completion and actual presentation with a common monotonic timebase or documented clock conversion. Associate the edit ID with the first presented frame containing it. Record coalesced inputs, absent presentations, skipped deadlines and deferred work. Keep CPU work, drawable waits and GPU intervals separate. App-delivery-to-presentation excludes device sampling and panel scanout.
3. **Collect tails.** For interactive rows warm up with 100 operations, then collect at least 1,000 measured operations per case per run, three independent runs. Alternate base and candidate order. Report p50/p95/p99 using sorted sample rank `ceil(p × n)`, maximum and sample count for each run. Publish raw observations. Time cold starts and first-page loads independently across 10 fresh processes; report individual values, median and maximum.
4. **Frame delivery gate.** During continuous active input on the 120 Hz profile, use the actual refresh period (nominally 8.333 ms). Require at most 1% missed target refresh slots and p99 app-delivery-to-first-presented-edit ≤ two refresh periods in each run. Count expected slots across the active interval, including gaps with no presentation; exclude explicitly idle intervals. On slower profiles use their refresh period and label the result with the measured mode. These are proposed targets, pending device baselines.
5. **Locality gate.** In A and B, count finished-stroke records inspected by the edit, hit test and renderer combined, vertices regenerated and upload bytes attributable to the action, including deferred work. Compare each larger fixture with its 1k-visible control per operation. For a fixed edit require p99 inspected records ≤ control + 64, regenerated vertices ≤ control + one appended stroke's vertex count and uploaded bytes ≤ control + one appended stroke's vertex bytes. For blank erase require zero regenerated ink vertices and zero ink uploads. Count index traversal separately. These initial tolerances permit bounded bookkeeping while exposing a scan even on a fast CPU.
6. **Memory and correctness gate.** Record process peak and post-close resident bytes, renderer cache bytes, resident page count and OS memory pressure. For swap, record cumulative swap-out bytes before and after each traversal on an otherwise idle device; growth in both of the last two cycles is sustained growth. Use the shipped `--memory-report` allowances for its own close-cycle workloads. Qualifying an 8 GB configuration additionally requires completing the named fixture without OOM, sustained swap growth over the last two identical traversal cycles, data loss or a frame-gate failure during writing. Publish peak bytes and the OS swap samples. Keep load time and edit time as separate results.
7. **Verdict.** Evaluate each fixture and device independently. Any observed correctness, locality, memory or timing breach fails its applicable gate. Missing required traces, counters, device or samples leave qualification incomplete. An OOM or workload timeout on the target is a failed capacity row; record the predeclared timeout and failure reason. Energy, measured separately under the [power report](CLI.md#power-report), cannot compensate for an interactive failure.

Keep one record per operation with run ID, fixture digest, action, edit/frame IDs, sample index, timestamps, inspected strokes, regenerated and submitted vertices, uploaded bytes, and memory readings with units. Distinguish measured zero from unavailable. Include both the small and large rows in review so a changed fixture or faster device cannot conceal a regression.
