#!/bin/sh
#
# The macOS release, from source to the desktop, in one command: build, test, bundle, install.
#
# This script replaces `apps/macos/bundle.sh`. That file did the packaging half — the `.app`, its icon, an
# ad-hoc signature and a zip to carry; this one does the same steps and the build and the tests in front of
# them, so there is one place to read for the whole release.
#
#     scripts/macos/install-desktop.sh              # release build → tests → dist/ → ~/Desktop
#     scripts/macos/install-desktop.sh --fast       # the mac crates' tests only
#     scripts/macos/install-desktop.sh --no-build   # package the executable already built
#     scripts/macos/install-desktop.sh --app-only   # build and install, skip the tests
#     scripts/macos/install-desktop.sh --no-install # build, test, package into dist/; no desktop copy
#     scripts/macos/install-desktop.sh --binary target/aarch64-apple-darwin/release/cheap-note
#                                                   # pack a prebuilt executable — the PGO build (COMPILE.md
#                                                   # §2/§4), packed as …-pgo.zip — and skip the build
#     scripts/macos/install-desktop.sh --dry-run    # print the commands, run none of them
#     scripts/macos/install-desktop.sh check-launcher
#                                                   # launch a window through the installed launcher and
#                                                   # say whether a new `cheap-note` process appeared
#
# The default is the *plain* release profile (`[profile.release]` in the root Cargo.toml), never PGO:
# `cargo pgo` leaves its binary in `target/aarch64-apple-darwin/release/` and a plain build writes
# `target/release/`, so the two do not overwrite each other, and `--binary` is how the PGO one is packed.
#
# What comes out of a run: the app to open on this machine (`dist/Cheap Note.app`), the launcher beside it
# (`dist/Open New Cheap Note.app` — a second double-click on the app would only bring the first window
# forward, so a new window is asked for through this), and zips to carry to another one
# (`dist/CheapNote-<version>-macos-<arch>[-pgo][-both].zip`; the `-both` one carries the pair).
#
# The signature is ad-hoc (`-`): enough for this machine to run what it built, and not a claim about
# distribution. A build that is handed to somebody else needs a Developer ID and a notarisation step, which
# is a decision about an Apple account rather than about this repository.

set -eu

cd "$(dirname "$0")/../.."

# The package is `cheap-note-macos` and the binary is `cheap-note` (apps/macos/Cargo.toml).
PACKAGE="cheap-note-macos"
BINARY="target/release/cheap-note"

# What comes out: the bundle, and a copy of it where it can be opened without going through `dist/`.
APP="dist/Cheap Note.app"
DESKTOP="$HOME/Desktop/Cheap Note.app"

# The launcher: a second, tiny bundle installed beside the app (step 4). Its own folder name carries the
# space and the Korean the Desktop shows, so it is quoted everywhere.
LAUNCHER_APP="dist/Open New Cheap Note.app"
DESKTOP_LAUNCHER="$HOME/Desktop/Open New Cheap Note.app"
LAUNCHER_SOURCE="apps/macos/launcher/main.swift"

RUN_BUILD="yes"
RUN_TESTS="yes"
TESTS_WIDE="yes"
INSTALL_DESKTOP="yes"
DRY_RUN=""

while [ "$#" -gt 0 ]; do
    case "$1" in
        --fast)
            TESTS_WIDE=""
            shift
            ;;
        --no-build)
            RUN_BUILD=""
            shift
            ;;
        --app-only)
            RUN_TESTS=""
            shift
            ;;
        --no-install)
            INSTALL_DESKTOP=""
            shift
            ;;
        --binary)
            # A prebuilt executable: no compile, and no tests of it either (the tests would test a different
            # artifact). `bundle.sh` took this flag for the PGO build, and COMPILE.md names it in the PGO
            # recipe, so it is kept.
            BINARY="${2:?--binary needs a path}"
            if [ ! -x "$BINARY" ]; then
                echo "! $BINARY is not an executable"
                exit 1
            fi
            RUN_BUILD=""
            RUN_TESTS=""
            shift 2
            ;;
        --dry-run)
            DRY_RUN="yes"
            shift
            ;;
        check-launcher)
            # A launch through the installed launcher, and nothing else: the check that runs without a
            # person watching (step 4 of NEXT-STEP.md). It is answered after the loop, because it reads what
            # was installed rather than building anything.
            CHECK_LAUNCHER="yes"
            shift
            ;;
        -h|--help)
            # The header, from the `#!/bin/sh` to the last line of prose.
            sed -n '3,/^$/p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "! unknown argument: $1"
            echo "  usage: scripts/macos/install-desktop.sh [--fast] [--no-build] [--app-only] [--no-install]"
            echo "                                      [--binary <path>] [--dry-run] [check-launcher]"
            exit 1
            ;;
    esac
done

# The launcher check: did a click on `Open New Cheap Note` put a *new* `cheap-note` process on the machine?
#
# Before and after, by process: the app may already be running (a person's window), and the question is not
# "is cheap-note running" but "is there one more of it". The launcher is run from its installed copy with
# `--check`, which launches the app and then quits what it started — so the count goes up and comes back
# down, and a PID that was never seen before is the proof that it went up. The launcher prints its own
# answer (`launched <pid>` / `failed: …`), which is repeated here because an exit status has no room for a
# sentence.
if [ -n "${CHECK_LAUNCHER:-}" ]; then
    WHERE="$HOME/Desktop"
    if [ ! -d "$WHERE/Open New Cheap Note.app" ] || [ ! -x "$WHERE/Open New Cheap Note.app/Contents/MacOS/cheap-note-launcher" ]; then
        WHERE="dist"
    fi
    LAUNCHER="$WHERE/Open New Cheap Note.app/Contents/MacOS/cheap-note-launcher"
    HOST="$WHERE/Cheap Note.app"

    echo "— checking the launcher in $WHERE"
    if [ ! -x "$LAUNCHER" ]; then
        echo "! no launcher at $LAUNCHER — run scripts/macos/install-desktop.sh first"
        exit 1
    fi
    if [ ! -d "$HOST" ]; then
        echo "! no app at $HOST — the launcher has nothing to launch"
        exit 1
    fi

    BEFORE=$(pgrep -x cheap-note | sort || true)
    ANSWER=$("$LAUNCHER" --check 2>&1 || true)
    echo "  the launcher said: $ANSWER"

    # A launcher that could not do its job says why, and that is the whole answer: there is nothing to look
    # for afterwards, and its exit status is the check's.
    case "$ANSWER" in
        *launched*)
            ;;
        *)
            echo "! the launcher could not launch the app"
            exit 1
            ;;
    esac

    # Launch Services answers on its own schedule: the window is there by the time the launcher says
    # `launched`, but this process's `pgrep` can be a frame behind it.
    TRIES=0
    SEEN=""
    while [ "$TRIES" -lt 50 ]; do
        for pid in $(pgrep -x cheap-note || true); do
            if ! printf '%s\n' "$BEFORE" | grep -qx "$pid"; then
                SEEN="$pid"
            fi
        done
        [ -n "$SEEN" ] && break
        sleep 0.1
        TRIES=$((TRIES + 1))
    done

    # The one the check started is put away again, so a check leaves the machine as it found it.
    if [ -n "$SEEN" ]; then
        kill "$SEEN" 2>/dev/null || true
        echo "  a new process appeared: $SEEN (now closed)"
        exit 0
    fi

    echo "! the launcher reported a launch, but no new cheap-note process appeared"
    exit 1
fi

# One place that runs a command, so `--dry-run` cannot miss one.
run() {
    echo "\$ $*"
    if [ -z "$DRY_RUN" ]; then
        "$@"
    fi
}

# 1. The build. The plain release profile — `[profile.release]` in the root Cargo.toml, which is the
#    profile COMPILE.md §1 measured as the optimum for this workspace (no PGO, no RUSTFLAGS).
if [ -n "$RUN_BUILD" ]; then
    echo "— building (release, no PGO)"
    run cargo build --release -p "$PACKAGE"
elif [ -x "$BINARY" ]; then
    echo "— --no-build: using $BINARY"
else
    echo "! --no-build was given but $BINARY does not exist"
    echo "  run without --no-build first"
    exit 1
fi

# A dry run has not built anything, so there is nothing to package or install yet.
if [ -n "$DRY_RUN" ]; then
    echo "— (dry run) done: nothing was built, packed or installed"
    exit 0
fi

# 2. The tests. The wide run is the one doc/MACOS.md §2 gives (`cargo test --workspace`: the Windows app
#    compiles to a stub off Windows, so the same command is green on both platforms). `--fast` is the
#    mac crates alone, for a loop that has already seen the rest pass.
#
#    The bench is run on the release binary as well: it draws through the same Metal device the window
#    uses, so it is the one test of the canvas that does not need a person and a pen. The pdf tests that
#    need a real Pdfium skip themselves when none is on the machine (doc/MACOS.md §2's caution), so a
#    green run here is not a claim that a page renders.
if [ -n "$RUN_TESTS" ]; then
    echo "— testing"
    if [ -n "$TESTS_WIDE" ]; then
        run cargo test --workspace
    else
        run cargo test -p "$PACKAGE" -p pen-macos
    fi

    echo "— bench (release binary, Metal device)"
    run "$BINARY" --bench --strokes 0,29,316,1000,8182 --frames 30
fi

# 3. The bundle: the `.app` Finder, the Dock and Gatekeeper want.
#
#    A bundle is not a build product — `apps/macos/build.rs` already puts `libpdfium.dylib` beside the
#    executable, which is what a terminal launch needs. This is the packaging step on top of it: the
#    `Contents/MacOS` directory, an `Info.plist`, an icon, and a signature.
echo "— assembling $APP"
mkdir -p dist
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BINARY" "$APP/Contents/MacOS/cheap-note"

# Pdfium is loaded at run time and looked for beside the executable, so it has to be copied from beside the
# one this build made — `target/release/` for a plain build and `target/<target>/release/` for a
# `--binary` one. A build without it is still a valid app: it starts, draws, writes ink, and says that a PDF
# cannot be opened.
PDFIUM="$(dirname "$BINARY")/libpdfium.dylib"
if [ -f "$PDFIUM" ]; then
    cp "$PDFIUM" "$APP/Contents/MacOS/libpdfium.dylib"
else
    echo "! no libpdfium.dylib beside $BINARY — this app will not open PDFs (see vendor/README.md)"
fi

cp apps/macos/Info.plist "$APP/Contents/Info.plist"

# An icon, from the Windows build's own artwork: the `.ico` already carries a 256-pixel image, and an
# `.icns` is that image at the sizes the Finder asks for.
#
# Both bundles get this same icon. The launcher is the app's second window, and wearing the app's own face says
# that better than a mark on top of it would.
#
# `make_icon <out.icns>`
make_icon() {
    local out="$1" set base
    set=$(mktemp -d)/AppIcon.iconset
    mkdir -p "$set"
    sips -s format png apps/windows/assets/app.ico --out "$set/base.png" >/dev/null 2>&1 || return 1
    [ -f "$set/base.png" ] || return 1
    base="$set/base.png"

    for size in 16 32 64 128 256 512; do
        sips -z "$size" "$size" "$base" \
            --out "$set/icon_${size}x${size}.png" >/dev/null 2>&1 || true
    done
    # The @2x variants are the next size up, which is how Apple's naming works.
    cp "$set/icon_32x32.png" "$set/icon_16x16@2x.png" 2>/dev/null || true
    cp "$set/icon_64x64.png" "$set/icon_32x32@2x.png" 2>/dev/null || true
    cp "$set/icon_256x256.png" "$set/icon_128x128@2x.png" 2>/dev/null || true
    cp "$set/icon_512x512.png" "$set/icon_256x256@2x.png" 2>/dev/null || true
    iconutil -c icns "$set" -o "$out" 2>/dev/null
}

ICON_SOURCE="apps/windows/assets/app.ico"

if [ -f "$ICON_SOURCE" ]; then
    make_icon "$APP/Contents/Resources/AppIcon.icns" || \
        echo "! could not make an icon; the app will use the generic one"
fi

echo "— signing (ad-hoc)"
codesign --force --sign - "$APP" >/dev/null 2>&1 || echo "! codesign refused; the app may need it to run"

# The file that is handed to somebody else: a zip, because that is what goes on a download page or into a
# chat, and made by `ditto` rather than by `zip` because an app bundle is not a folder of files — the
# extended attributes and the executable's permission bits are part of whether it runs. `-c -k
# --sequesterRsrc` keeps what Apple's Archive Utility would, in the layout it expects. The name is the one
# the releases have always used: `<name>-<version>-macos-<arch>[-pgo].zip`, and `-pgo` is decided by the
# executable's own path (`cargo pgo` builds into `target/<target>/release/`).
VERSION=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$APP/Contents/Info.plist" 2>/dev/null || echo 0.0.0)
ARCH=$(uname -m)
PROFILE=""
case "$BINARY" in
    *aarch64-apple-darwin*|*x86_64-apple-darwin*) PROFILE="-pgo" ;;
esac
ZIP="dist/CheapNote-$VERSION-macos-$ARCH$PROFILE.zip"
# The same zip, with the launcher inside it as well as the app: what somebody else unpacks to get the pair.
BOTH_ZIP="dist/CheapNote-$VERSION-macos-$ARCH$PROFILE-both.zip"

echo "— packing $ZIP"
rm -f "$ZIP"
ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"

# 4. The launcher: `Open New Cheap Note.app`, which asks for a *new instance* of the app beside it.
#
#    A second double-click on `Cheap Note.app` is a request to activate the copy already running, so the
#    second window is asked for through a second, tiny bundle (apps/macos/launcher/main.swift). It is built
#    here, packaged beside the app, and signed — and it is what goes into the zip too, because a zip that
#    carried only the app would unpack without the button that makes a second window.
#
#    Its icon is the app's, unchanged (see `make_icon` above): it is the app's second window, and the icon
#    says so.
echo "— assembling $LAUNCHER_APP (swiftc)"
rm -rf "$LAUNCHER_APP"
mkdir -p "$LAUNCHER_APP/Contents/MacOS" "$LAUNCHER_APP/Contents/Resources"
run swiftc -typecheck -swift-version 5 "$LAUNCHER_SOURCE"
run swiftc -O -swift-version 5 -o "$LAUNCHER_APP/Contents/MacOS/cheap-note-launcher" "$LAUNCHER_SOURCE"
cp apps/macos/Launcher-Info.plist "$LAUNCHER_APP/Contents/Info.plist"
if [ -f "$ICON_SOURCE" ]; then
    make_icon "$LAUNCHER_APP/Contents/Resources/AppIcon.icns" || \
        echo "! could not make the launcher's icon; it will use the generic one"
fi
run codesign --force --sign - "$LAUNCHER_APP"

# Both bundles, so that the zip carries the pair and the checks below look at what is installed.
#
# Packed from a staging folder rather than as `ditto -c -k --sequesterRsrc "$APP" "$LAUNCHER_APP" "$BOTH_ZIP"`:
# `ditto` does not take several sources with one archive destination — asked to, it stops without writing
# anything — and one folder is also what a person wants to unpack, since the launcher looks for the app
# beside itself and nowhere else (see its source).
#
# The staging folder's name is the one the archive unpacks into, so it is the name of the thing being carried
# (`CheapNote-0.1.0-macos-arm64/`), and not a dot folder: what unpacks out of a zip is all somebody sees.
PAIR_STAGE="dist/CheapNote-$VERSION-macos-$ARCH"
rm -rf "$PAIR_STAGE"
mkdir -p "$PAIR_STAGE"
ditto "$APP" "$PAIR_STAGE/$(basename "$APP")"
ditto "$LAUNCHER_APP" "$PAIR_STAGE/$(basename "$LAUNCHER_APP")"
echo "— packing $BOTH_ZIP"
rm -f "$BOTH_ZIP"
ditto -c -k --sequesterRsrc --keepParent "$PAIR_STAGE" "$BOTH_ZIP"
rm -rf "$PAIR_STAGE"

echo "— done: $APP"
du -sh "$APP" | cut -f1 | xargs -I{} echo "  {} on disk"
echo "  launch it with: open \"$APP\""
echo "— done: $ZIP"
du -sh "$ZIP" | cut -f1 | xargs -I{} echo "  {} to carry"
echo "  check it with: ditto -x -k \"$ZIP\" /tmp/cheap-note-check && open \"/tmp/cheap-note-check/Cheap Note.app\""
echo "— done: $BOTH_ZIP"
du -sh "$BOTH_ZIP" | cut -f1 | xargs -I{} echo "  {} to carry, app and launcher"
echo "  unpack it with: ditto -x -k \"$BOTH_ZIP\" /tmp/cheap-note-pair && open \"/tmp/cheap-note-pair/CheapNote-$VERSION-macos-$ARCH/Open New Cheap Note.app\""

# 5. The copies to open from the desktop — the app and the launcher beside it.
#
#    A copy and not a link, because `dist/` is rebuilt from scratch on every run (`rm -rf` above), so a link
#    into it would point at a directory that stops existing. `ditto` and not `cp -R`, for the reason the zip
#    uses it. The old copy is removed first, so a second run replaces the app instead of merging the new
#    bundle into the old one (which would leave a stale `libpdfium.dylib` behind). It goes after the zip so
#    that a failed pack does not leave a half-installed app on the desktop. The signature travels with the
#    copy — `ditto` keeps the bundle's `_CodeSignature` — so the copy is still valid on this machine.
#
#    The launcher goes beside it and *into the same folder*, which is the whole of its contract: it looks
#    for `Cheap Note.app` in its own folder and nowhere else (see the launcher's source).
if [ -n "$INSTALL_DESKTOP" ]; then
    echo "— installing $DESKTOP"
    mkdir -p "$HOME/Desktop"
    rm -rf "$DESKTOP"
    ditto "$APP" "$DESKTOP"

    echo "— installing $DESKTOP_LAUNCHER"
    rm -rf "$DESKTOP_LAUNCHER"
    ditto "$LAUNCHER_APP" "$DESKTOP_LAUNCHER"
fi

# 6. The checks. `codesign` above is allowed to refuse without failing the script, so the bundles that are
#    about to be opened are verified here: they exist, and they are still what was signed.
TARGET="$APP"
LAUNCHER_TARGET="$LAUNCHER_APP"
if [ -n "$INSTALL_DESKTOP" ]; then
    TARGET="$DESKTOP"
    LAUNCHER_TARGET="$DESKTOP_LAUNCHER"
fi

for bundle in "$TARGET" "$LAUNCHER_TARGET"; do
    echo "— verifying $bundle"
    if [ ! -d "$bundle" ]; then
        echo "! $bundle was not installed"
        exit 1
    fi

    if ! codesign --verify --deep --strict "$bundle" 2>/dev/null; then
        echo "! $bundle failed signature verification"
        echo "  open it anyway with Right-click → Open, or re-run this script"
        exit 1
    fi
done

# The pair is one installation: a launcher without the app beside it is a button that can only complain,
# and the place a person will look is this script's output.
if [ "$(dirname "$TARGET")" != "$(dirname "$LAUNCHER_TARGET")" ]; then
    echo "! the launcher and the app are not in the same folder — the launcher will not find the app"
    exit 1
fi

# The build.rs pair travels with the bundle (doc/MACOS.md §2): an app without it starts but cannot open a
# PDF. Worth saying out loud rather than discovering when the first textbook fails to open.
if [ ! -f "$TARGET/Contents/MacOS/libpdfium.dylib" ]; then
    echo "! no libpdfium.dylib inside the app — PDFs will not open (see vendor/README.md)"
fi

echo
echo "— done"
if [ -n "$INSTALL_DESKTOP" ]; then
    echo "  installed: $DESKTOP"
    du -sh "$DESKTOP" | cut -f1 | xargs -I{} echo "  {} on disk"
    echo "  launch it with: open \"$DESKTOP\""
    echo "  a new window:   open \"$DESKTOP_LAUNCHER\""
else
    echo "  packaged: $APP"
    echo "  launch it with: open \"$APP\""
    echo "  a new window:   open \"$LAUNCHER_APP\""
fi
