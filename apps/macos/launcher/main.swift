// `Open New Cheap Note` — the desktop's "another window" button.
//
// Opening `Cheap Note.app` twice is not two windows. The first launch asks Launch Services for the app,
// Launch Services starts it, and every later request finds a running copy and *reuses* it: double-clicking
// again brings the existing window forward, which is the right answer for most apps and the wrong one for
// this one, because two notes are edited in two windows and the second window has to be its own process
// (a note's edit lock is held by a process, see `crates/note-format/src/lock.rs`).
//
// So this is a second, tiny app bundle, installed beside `Cheap Note.app`, whose only job is to ask
// Launch Services for a *new instance* of it — `NSWorkspace.OpenConfiguration.createsNewApplicationInstance`
// — and then to go away. It is `LSUIElement` (apps/macos/Launcher-Info.plist): a launcher that appeared in
// the Dock would be a second icon for something you clicked once.
//
// ## Where the app is
//
// Beside this bundle, by name: `<same folder>/Cheap Note.app`. Nothing is hard-coded, so the pair can be
// moved together — onto the Desktop, into a folder, into `/Applications` — and the launcher still finds
// the copy it was installed next to.
//
// ## What is printed, and why it is a contract
//
// The launcher writes one line to standard output and then exits:
//
//     launched <pid>
//     failed: <reason>
//
// `scripts/macos/install-desktop.sh check-launcher` reads that line to prove the launcher works without a
// person watching a window: it runs the launcher with `--check`, which does the same launch and then
// leaves the app it started running (that is the thing being proved; the script closes it). The line, not
// the dialog: a person is still shown a dialog when the app could not be launched (see `report`), and
// never when it worked — the window is the answer then.

import AppKit
import Foundation

/// The app this bundle launches: the one installed beside it.
let hostName = "Cheap Note"

/// The folder this executable is in: `<bundle>/Contents/MacOS/`.
let executable = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()

/// `--check`: launch the app, say what happened, and report a failure instead of showing one.
///
/// It is the same launch as a click, so what it proves is the thing that breaks — the path, the bundle
/// identifier, and whether Launch Services will start a second instance of it — without a dialog, because
/// a dialog in a script is a hang.
let checking = CommandLine.arguments.contains("--check")

/// One line, on standard output: the launcher's answer to "did it work?".
func say(_ line: String) {
    FileHandle.standardOutput.write(Data((line + "\n").utf8))
}

/// Tells a person, and nobody else, that the app could not be launched.
///
/// Modal, because the launcher is about to exit and a non-modal alert would be taken away with it. It runs
/// on the main thread because AppKit insists on it, and in `--check` it is skipped entirely: `say` is the
/// report there, and the script reading it must not be waiting for a click.
func report(_ reason: String) {
    guard !checking else {
        return
    }

    let alert = NSAlert()
    alert.messageText = "\(hostName) could not be opened"
    alert.informativeText = reason
    alert.alertStyle = .warning
    alert.addButton(withTitle: "OK")
    alert.runModal()
}

/// Why the launcher could not do its one job, in the words the person (or the script) is shown.
enum LauncherError: Error, CustomStringConvertible {
    /// The app is not beside this bundle.
    case missing(target: String, beside: String)
    /// Launch Services said no.
    case refused(String)
    /// Launch Services answered, and named no app.
    case startedNothing

    var description: String {
        switch self {
        case let .missing(target, beside):
            return "there is no \(hostName).app in \(beside) (looked for \(target)) — install both apps "
                + "in one folder with scripts/macos/install-desktop.sh"
        case let .refused(reason):
            return "the system refused to start it: \(reason) — open \(hostName).app directly to see what "
                + "it says"
        case .startedNothing:
            return "the system started nothing"
        }
    }
}

/// Finds the app beside this bundle, or says why it is not there.
func host() throws -> URL {
    // .../Open New Cheap Note.app/Contents/MacOS/cheap-note-launcher → .../Open New Cheap Note.app
    let bundle = executable
        .deletingLastPathComponent() // MacOS
        .deletingLastPathComponent() // Contents
        .deletingLastPathComponent() // Open New Cheap Note.app

    let folder = bundle.deletingLastPathComponent()
    let target = folder.appendingPathComponent(hostName + ".app", isDirectory: true)

    guard FileManager.default.fileExists(atPath: target.path) else {
        throw LauncherError.missing(target: target.path, beside: folder.path)
    }

    return target
}

/// Asks Launch Services for a new instance of the app, and calls back when it has started it.
///
/// `createsNewApplicationInstance` is the whole point: without it a launch of an app that is already
/// running is a request to *activate* it, and two clicks would open one window twice.
///
/// The callback runs on the main thread, but not by dispatching to it: a dispatch to the main queue is only
/// drained while that thread's run loop spins, and this program's run loop is one it spins itself (below).
/// The handler is posted with `perform` on the main thread's run loop instead, which is drained by the same
/// loop and does not depend on the completion arriving on any particular queue.
func launch(_ target: URL, then done: @escaping (Result<pid_t, Error>) -> Void) {
    let configuration = NSWorkspace.OpenConfiguration()
    configuration.createsNewApplicationInstance = true

    // The launcher's answer, on the main run loop, whichever thread answered.
    let answer = { (result: Result<pid_t, Error>) in
        let send = { done(result) }
        if Thread.isMainThread {
            send()
        } else {
            RunLoop.main.perform(send)
        }
    }

    NSWorkspace.shared.openApplication(at: target, configuration: configuration) { app, error in
        if let error {
            answer(.failure(LauncherError.refused(error.localizedDescription)))
            return
        }

        guard let app else {
            answer(.failure(LauncherError.startedNothing))
            return
        }

        // Reported only once the app has actually started: the point of the handshake is that the window
        // exists by the time the launcher says it does.
        say("launched \(app.processIdentifier)")
        answer(.success(app.processIdentifier))
    }
}

/// The launcher's application object.
///
/// A real `NSApplication` rather than a plain `main` with a run loop: Launch Services delivers a Finder
/// open (`applicationShouldHandleReopen`) to the application object, and a launcher that is still starting
/// the app must answer each of those requests — *each one is another window asked for*. A second
/// double-click while the first launch is in flight is not a duplicate to ignore; it is a second window.
///
/// The first launch is started from `main` rather than from `applicationDidFinishLaunching`: a click on a
/// button must not wait for AppKit to finish deciding the program is an application. The delegate's job is
/// the *second* click, which arrives as a reopen while the first launch is in flight.
final class Launcher: NSObject, NSApplicationDelegate {
    /// Whether a launch is still on its way: set when one starts, cleared when it has answered.
    ///
    /// `main` spins the run loop while this is true (see the end of this file), so this one value says
    /// whether the launcher still has something to wait for.
    var isLaunching = true

    /// Starts the app, says what happened, and gives the application back when it is done.
    func launchAndFinish() {
        let target: URL
        do {
            target = try host()
        } catch {
            let reason = (error as? LauncherError)?.description ?? error.localizedDescription
            say("failed: \(reason)")
            report(reason)
            isLaunching = false
            return
        }

        launch(target) { [weak self] result in
            switch result {
            case .success:
                // The app is up. In a check it is left running — it is the thing being proved — and the
                // `launched` line is the script's answer. For a person, this is the launcher going away
                // after the window has appeared.
                self?.isLaunching = false
            case let .failure(error):
                let reason = (error as? LauncherError)?.description ?? error.localizedDescription
                say("failed: \(reason)")
                report(reason)
                self?.isLaunching = false
            }
        }
    }

    /// A Finder open that arrives while this launcher is alive: another window, not a nudge.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        launchAndFinish()
        // Handled: the launcher is not an app that a reopen should bring forward.
        return false
    }

    /// Closing the launcher's (invisible) window, or the last of them: there is nothing to keep alive.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let launcher = Launcher()
app.delegate = launcher

// The launch, now — not when AppKit gets round to calling the delegate. `applicationDidFinishLaunching`
// does not arrive at all to an `.accessory` app started by a script in some situations (there is no window
// to finish), and a launcher waiting for a callback that will not come is a click that does nothing. Every
// question this needs an answer to — the path, the bundle, Launch Services — is answerable here.
launcher.launchAndFinish()

// Not `app.run()`: that waits for a termination request, and the launcher has none to wait for. The run
// loop is spun until the launch has answered, which drains the main queue and the completions posted to it,
// and then the process ends — like a button.
//
// A launch that has not answered after a while is a failure rather than a hang: Launch Services answers in
// milliseconds, and a launcher that is still on screen after a minute is a bug report waiting to happen.
let deadline = Date(timeIntervalSinceNow: 60)
while launcher.isLaunching && Date() < deadline {
    RunLoop.main.run(mode: .default, before: Date(timeIntervalSinceNow: 0.05))
}

if launcher.isLaunching {
    let reason = "Launch Services did not answer within a minute"
    say("failed: \(reason)")
    report(reason)
}

