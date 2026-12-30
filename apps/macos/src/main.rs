//! `cheap-note` on macOS.
//!
//! The *platform* half of the application, and nothing else. Everything a note-taking program does —
//! the bar, the home screen, the sheet, the gestures, the page cache, the ink model, the frame loop —
//! is `crates/note-ui`, written once and portable. What is here is the things that crate cannot
//! write for another machine:
//!
//! | Module | What it lends the view |
//! |---|---|
//! | [`cheap_note_macos::platform::pen`] | `pen-macos`: the digitizer's position, pressure and tilt |
//! | [`cheap_note_macos::platform::pointer`] | `NSCursor`, so the system pointer can be put away while a ghost is up |
//! | [`cheap_note_macos::platform::canvas`] | the desk, the paper and the ink: Metal geometry, drawn by the platform |
//!
//! Plus `main`, which assembles them and installs the one hook the release profile needs.
//!
//! The modules themselves live in the crate's library ([`cheap_note_macos::platform`]), because the
//! measurement adapter (`src/bin/adapter/main.rs`) draws through the same surface and reads the same counters;
//! a binary cannot see another binary's modules.

#[cfg(target_os = "macos")]
fn main() {
    use cheap_note_macos::platform;

    // The release profile is `panic = "abort"`, and the pen's readings arrive inside an AppKit callback,
    // where a panic cannot unwind: the process then dies with "panic in a function that cannot unwind" and
    // whatever actually went wrong is never printed. This hook is what prints it — the message, the place
    // in the source, and where the code was — so a crash in a release build is a sentence rather than a
    // mystery. It costs nothing when nothing panics.
    std::panic::set_hook(Box::new(|panic| {
        let mut report = String::new();
        report.push_str("cheap-note panicked: ");
        report.push_str(&panic.to_string());

        if std::env::var_os("RUST_BACKTRACE").is_some() {
            report.push('\n');
            report.push_str(&std::backtrace::Backtrace::force_capture().to_string());
        }

        eprintln!("{report}");
    }));

    // `--memory-report <note> ...`: measure what opening and closing documents costs, print it, exit.
    // Handled here rather than inside the view because the report needs the platform's own counters and
    // no window at all — see `note_ui::memory_report`, which owns the arithmetic and the verdict.
    //
    // `--format` is read here rather than in the view for the same reason: only this file knows which
    // platform it is, and the contract's JSON names it.
    //
    // A build with no counters can still run: the report says so and exits `1`, which is the answer a CI
    // job should see rather than a pass it did not earn.
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Measure the Metal renderer with the flags in doc/CLI.md.
    if args.first().map(String::as_str) == Some("--bench") {
        // The shared flags are taken off here, so the benchmark is handed only what it owns — the same
        // split `--memory-report` makes, and the reason `--format` means one thing on both.
        let options = match note_ui::report::Options::parse(&args[1..]) {
            Ok(options) => options,
            Err(error) => {
                eprintln!("cheap-note: {error}");
                std::process::exit(2);
            }
        };

        if options.help {
            print!("{}", note_ui::bench::USAGE);
            std::process::exit(0);
        }

        std::process::exit(platform::bench::run(&options.rest, options.format));
    }

    if args.first().map(String::as_str) == Some(note_ui::memory_report::FLAG) {
        use note_ui::memory_report::Command;
        let (paths, format) = match Command::parse(&args[1..]) {
            Ok(Command::Help) => {
                use std::io::Write;
                let mut out = std::io::stdout().lock();
                let result = out
                    .write_all(note_ui::memory_report::usage().as_bytes())
                    .and_then(|()| out.flush());
                std::process::exit(if result.is_ok() { 0 } else { 2 });
            }
            Ok(Command::Measure { paths, format }) => (paths, format),
            Err(error) => {
                eprintln!("cheap-note: {error}");
                std::process::exit(2);
            }
        };
        let code = match platform::vitals::ProcessStats::install() {
            Some(mut stats) => note_ui::memory_report::run_in(
                &paths,
                &mut stats,
                &mut std::io::stdout(),
                format,
                "macos",
            ),
            None => {
                println!("this build cannot measure memory: no process counters");
                1
            }
        };

        std::process::exit(code);
    }

    // `--power-report`: what a rebuild costs, in joules. The workload core is `note_ui::power_report`;
    // this half lends the process's CPU time and, for the `frame` phase, the Metal surface — see
    // `platform::power`.
    if args.first().map(String::as_str) == Some(note_ui::power_report::FLAG) {
        let options = match note_ui::report::Options::parse(&args[1..]) {
            Ok(options) => options,
            Err(error) => {
                eprintln!("cheap-note: {error}");
                std::process::exit(2);
            }
        };

        if options.help {
            print!("{}", note_ui::power_report::usage());
            std::process::exit(0);
        }

        let plan = match note_ui::power_report::plan(&options.rest, options.format) {
            Ok(plan) => plan,
            // `--help` is the one "error" that is not a mistake.
            Err(error) if error == "help" => {
                print!("{}", note_ui::power_report::usage());
                std::process::exit(0);
            }
            Err(error) => {
                eprintln!("cheap-note: {error}");
                eprint!("{}", note_ui::power_report::usage());
                std::process::exit(2);
            }
        };

        let code = platform::power::run(&plan, &mut std::io::stdout());
        std::process::exit(code);
    }

    // The usage line below has always offered `-h | --help`, so it has to answer them: a flag an app
    // advertises and then refuses is worse than one it never mentions, because the reader has been told it
    // would work. Asked before the unknown-flag check, because these two *are* known flags.
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        print!("{}", usage());
        std::process::exit(0);
    }

    // A flag this build does not know is a mistake, not a request to open a window. Saying so is the
    // difference between a typo and an app that seems to ignore what it was asked.
    if let Some(unknown) = args.iter().find(|arg| arg.starts_with('-')) {
        eprintln!("cheap-note: unknown flag: {unknown}");
        eprint!("{}", usage());
        std::process::exit(2);
    }

    note_ui::run(platform::INSTALLER);
}

/// What this build accepts on the command line, for `-h`, `--help` and a mistaken flag.
///
/// One line, listing only what *this* build implements: `--power-report` is macOS-only (it reads the
/// process's CPU time and the Metal surface), so a line that carried it on every platform would advertise a
/// flag that answers "unknown" — the exact mismatch `-h` exists to avoid. Each flag's own `--help` has the
/// detail (see `note_ui::memory_report::usage` and `note_ui::bench::USAGE`).
#[cfg(target_os = "macos")]
fn usage() -> String {
    String::from(
        "usage: cheap-note [--memory-report <note> ... | --bench | --power-report] [-h | --help]\n\n\
         no flag            open a window\n\
         --memory-report    what opening, closing and drawing costs, in bytes\n\
         --bench            what a rebuild, a pan and a frame cost, in milliseconds\n\
         --power-report     what a rebuild costs, in CPU time and joules\n\n\
         Each report prints its own usage when given `--help`.\n",
    )
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("{} requires macOS", env!("CARGO_BIN_NAME"));
    std::process::ExitCode::from(2)
}
