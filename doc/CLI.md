# Benchmarks and diagnostics

[Build and test](../README.md) · [Architecture](ARCHITECTURE.md)

## Frame times

Run from the repository root on macOS. Measure release builds on the same display
with the same stroke counts and frame count.

```sh
cargo build --release --locked -p cheap-note-macos --bin cheap-note
app=./target/release/cheap-note
"$app" --bench --strokes 0,1024,4096,8192 --frames 30 --format json
```

| Field | Milliseconds measured |
|---|---|
| `first`, `pan` | First draw and a small pan, including GPU completion |
| `warm`, `frame` | Mean elapsed time for unchanged frames, including drawable waits |
| `worst` | Slowest unchanged frame |
| `present` | GPU execution from command buffer timestamps |
| `rebuild` | Regenerate outlines and draw through GPU completion |
| `rebuild_work` | Rebuild draw work excluding outline generation, drawable wait and GPU completion |

Estimate FPS as `1000 / mean(frame)`. A warm frame can reuse all finished ink.
It does not measure pen latency. `--max-ms 8.33` checks only `rebuild_work` and
`present` against a 120 Hz budget. Use `CHEAP_NOTE_BENCH_BREAKDOWN=1` for stage timings.

## Memory and power

```sh
"$app" --memory-report --format json
"$app" --power-report --workload both --energy-source none
```

Add note folder paths to the memory command to include document open and close.
Compare resident memory before opening, after closing and at the end. The power
report measures CPU and elapsed time. Joules on macOS require an external meter.
Each command accepts `--help`. An unavailable required measurement can return
exit code 2. Check the diagnostic before treating it as a result.

## Compare large notes

Build the [adapter](../apps/macos/src/bin/adapter/native.rs) in both checkouts.
Point `BASE` at the baseline executable and choose an unused output directory.

```sh
cargo build --release --locked -p cheap-note-macos --bin cheap-note-adapter
BASE=../baseline/target/release/cheap-note-adapter
python3 tests/long_note.py --base "$BASE" --candidate ./target/release/cheap-note-adapter \
  --profile mac4k120 --output ./evidence
```

The [harness](../tests/long_note.py) records individual actions such as writing,
panning and undo. Check skipped rows. The adapter cannot measure `move_selection`.

## Troubleshooting

```sh
tail -20 "$HOME/Library/Application Support/cheap-note/status.log"
CHEAP_NOTE_TRACE=1 "$app"
```

| Symptom | Check |
|---|---|
| Writing stutters | Compare worst `render` and `canvas` times with the refresh budget. The live `present` rate counts submissions, unlike the benchmark's GPU duration. |
| Wrong pen angle or two cursors | Look for `pen:`, `lean` and `no pointer hook` in the trace. Test entry, exit and contact separately. |
| PDF unavailable | Verify [PDFium](../vendor/README.md) is bundled. A blank note can work without it. |
| PDF stays blurry | Check **View → PDF Quality** for Economical or a temporary reduction. Check for cancelled renders. If zoom has no effect, check the zoom lock. |
