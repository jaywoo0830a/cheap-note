# Documentation

[Run cheap-note](../README.md#run-the-app) · [Workspace packages](../README.md#workspace-members) · [Set up Pdfium](../vendor/README.md)

## Find an answer

| I want to… | Start here | Next step |
|---|---|---|
| Learn the controls | [Keyboard shortcuts](VIEW.md#6-the-keyboard) | [Pen tools](VIEW.md#5-the-pens-rules) or [gestures](VIEW.md#9-gestures) |
| Move a note to another machine | [Export a note](STORE.md#8-moving-a-note-to-another-machine) | [Compatibility checks](STORE.md#9-versioning-integrity-and-old-notes) |
| Diagnose a slow page or missing ink | [Look up a symptom](STATUS.md#11-what-to-look-at-when-something-feels-wrong) | [Read the log](STATUS.md#10-reading-statuslog) |
| Measure memory or rendering cost | [Choose a command](CLI.md) | [Read JSON output](CLI.md#machine-readable-output) |
| Change the size of a control | [Choose a design token](DESIGN.md#4-the-tokens) | [Apply the scale](DESIGN.md#7-the-rules-for-wiring-it-in) |
| Change how a stroke reaches the screen | [Follow a pen reading](ARCHITECTURE.md#3-a-reading-from-the-digitizer-to-the-screen) | [Canvas drawing](VIEW.md#11-painting-the-canvas) |
| Compare two builds on a large note | [Run the harness](LONG-NOTES.md#run-a-comparison) | [Understand coverage](LONG-NOTES.md#adapter-coverage) |
| Debug macOS behavior | [Native services](MACOS.md#4-the-platform-services-one-each) | [Acceptance checks](MACOS.md#7-acceptance-checklist-for-the-mac) |
| Debug Windows behavior | [Input and display issues](WINDOWS.md#3-what-was-broken-on-windows) | [Direct2D costs](WINDOWS.md#5-where-windows-cost-model-differs) |

## Where to document a change

Keep each rule in the guide that owns it. Link to that section when another guide needs context.

| Guide | What belongs here |
|---|---|
| [Architecture](ARCHITECTURE.md) | Threads, data flow, module boundaries and invariants shared by features |
| [View](VIEW.md) | What an action does, how controls behave and when the screen updates |
| [Design](DESIGN.md) | Layout units, scale steps, spacing, typography and rounding rules |
| [Storage](STORE.md) | The working folder, on-disk format, writes, recovery and export |
| [Status](STATUS.md) | Live indicators, trace fields, logs and symptoms in the running app |
| [CLI](CLI.md) | Supported commands, measurement boundaries, output fields and exit codes |
| [macOS](MACOS.md) · [Windows](WINDOWS.md) | Native setup, input, rendering, packaging and platform-specific limitations |

For example, when a PDF page looks blurry, [Status](STATUS.md#4-the-page-cache) explains what
`placeholder` counts. [View](VIEW.md#8-the-document) explains when the app asks for a new bitmap.
[Architecture](ARCHITECTURE.md#5-the-document-path) explains where that work runs.

## Tests and historical results

[Large-note qualification](LONG-NOTES.md) defines the test procedure and proposed release criteria.
See [Past measurements](MEASUREMENTS.md) for results from earlier macOS runs.
Use the [CLI guide](CLI.md) to repeat a measurement with your own build and workload.
