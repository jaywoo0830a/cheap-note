#!/bin/sh
# Build, check and install Cheap Note on macOS.
set -eu

usage() {
    cat <<'EOF'
Usage: scripts/macos/install-desktop.sh [options]
  --fast             Test only cheap-note-macos and pen-macos before the Metal bench.
  --no-build         Use the existing release binary and still run tests.
  --app-only         Skip tests and the Metal bench.
  --binary PATH      Package a prebuilt executable, skipping build and tests.
  --no-install       Publish only in dist/, leaving the desktop untouched.
  --require-pdfium   Download and verify missing PDFium, then bundle it.
  --dry-run          Show the plan without building or changing files.
  -h, --help         Print this help.

Paths passed to --binary are relative to the invoking directory.
The ad-hoc signature is for local use. This script does not notarize the app.
EOF
}

die() { printf '! %s\n' "$*" >&2; exit 1; }
warn() { printf '! %s\n' "$*" >&2; }
exists() { [ -e "$1" ] || [ -L "$1" ]; }

build=yes tests=workspace install=yes dry=no require_pdf=no
binary=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --fast) [ "$tests" = none ] || tests=fast ;;
        --no-build) build=no ;;
        --app-only) tests=none ;;
        --no-install) install=no ;;
        --require-pdfium) require_pdf=yes ;;
        --dry-run) dry=yes ;;
        --binary)
            [ "$#" -ge 2 ] && [ -n "$2" ] || die "--binary needs a path"
            [ -z "$binary" ] || die "--binary was specified twice"
            case "$2" in
                /*) binary=$2 ;;
                -*) die "--binary needs a path (use ./ for a name starting with -)" ;;
                *) binary=$PWD/$2 ;;
            esac
            build=no tests=none
            shift ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; die "unknown argument: $1" ;;
    esac
    shift
done

CDPATH=
cd "$(dirname "$0")/../.." || die "cannot locate the project"
name='Cheap Note.app'
dist=$PWD/dist
plist=apps/macos/Info.plist
target=${CARGO_TARGET_DIR:-target}
case "$target" in /*) ;; *) target=$PWD/$target ;; esac
profile=
case "$binary" in */aarch64-apple-darwin/*|*/x86_64-apple-darwin/*) profile=-pgo ;; esac
if [ -z "$binary" ]; then
    binary=$target/${CARGO_BUILD_TARGET:+$CARGO_BUILD_TARGET/}release/cheap-note
fi
if [ "$install" = yes ]; then
    case "${HOME:-}" in /*) desktop=$HOME/Desktop ;; *) die "HOME must be an absolute path" ;; esac
fi

check_binary() {
    [ -f "$binary" ] && [ -x "$binary" ] || die "not an executable file: $binary"
}
if [ "$build" = no ]; then check_binary; fi

# Print the same Cargo commands in preview and execution. A preview needs no build products.
build_app() {
    set -- cargo build --release --locked -p cheap-note-macos --bin cheap-note --message-format=json-render-diagnostics
    printf '$ %s\n' "$*"
    if [ "$dry" = no ]; then
        "$@" > "$work/build.jsonl"
        # Cargo configuration can redirect both the target directory and the target triple.
        binary=$(python3 - "$work/build.jsonl" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as stream:
    paths = [event["executable"] for event in map(json.loads, stream)
             if event.get("reason") == "compiler-artifact"
             and event["target"]["name"] == "cheap-note" and event.get("executable")]
if len(paths) != 1:
    sys.exit("expected one cheap-note executable from Cargo")
print(paths[0])
PY
        )
    fi
}

run() {
    printf '$ %s\n' "$*"
    if [ "$dry" = no ]; then "$@"; fi
}

test_app() {
    case "$tests" in
        workspace) run cargo test --locked --workspace ;;
        fast) run cargo test --locked -p cheap-note-macos -p pen-macos ;;
        none) return 0 ;;
    esac
    set -- "$binary" --bench --format json --strokes 0,1,2,4,8,16,32,64,128,256,512,1024,2048,4096,8192 --frames 30
    printf '$ %s  # 3 runs, arithmetic means per stroke count\n' "$*"
    if [ "$dry" = yes ]; then return 0; fi
    python3 - "$@" <<'PY'
import json
import math
import statistics
import subprocess
import sys

command = sys.argv[1:]
counts = list(map(int, command[command.index("--strokes") + 1].split(",")))
fields = "first warm worst rebuild rebuild_work pan present frame".split()
runs = []
for number in range(1, 4):
    print(f"Metal benchmark {number}/3", flush=True)
    result = subprocess.run(command, stdout=subprocess.PIPE, text=True)
    if result.returncode:
        sys.exit(result.stdout or f"benchmark exited with {result.returncode}")
    report = json.loads(result.stdout)
    rows = report["rows"]
    if report["verdict"] != "ok" or [row["strokes"] for row in rows] != counts:
        sys.exit("incomplete Metal benchmark")
    for row in rows:
        if any(not math.isfinite(row[key]) or row[key] < 0 for key in fields):
            sys.exit("invalid Metal timing")
    runs.append(rows)

print("Mean of 3 runs (ms), 30 warm frames per run. FPS = 1000 / mean frame (ms)")
print(f"{'strokes':>8}", *(f"{key:>12}" for key in fields), "     FPS")
for samples in zip(*runs):
    means = [statistics.mean(row[key] for row in samples) for key in fields]
    fps = f"{1000 / means[-1]:.1f}" if means[-1] else "n/a"
    print(f"{samples[0]['strokes']:8}", *(f"{value:12.2f}" for value in means), f"{fps:>8}")
PY
}

if [ "$dry" = yes ]; then
    if [ "$require_pdf" = yes ]; then
        printf '%s\n' 'Reuse local PDFium or download chromium/8179 and verify SHA-256 before extraction'
    fi
    if [ "$build" = yes ]; then build_app; binary='<Cargo executable>'; fi
    test_app
    printf '%s\n' "Validate Info.plist and architectures with plutil, otool and lipo" \
        "Stage $binary and libpdfium.dylib (required: $require_pdf), generate icon with sips and iconutil"
    run codesign --force --sign - "<stage>/$name"
    run codesign --verify --deep --strict "<stage>/$name"
    run ditto -c -k --sequesterRsrc --keepParent "<stage>/$name" "<archive.zip>"
    run ditto -x -k "<archive.zip>" "<check>"
    printf '%s\n' "Verify unpacked app and publish app and ZIP in $dist"
    if [ "$install" = yes ]; then printf 'Install and verify %s/%s\n' "$desktop" "$name"; fi
    exit 0
fi

[ "$(uname -s)" = Darwin ] || die "this installer requires macOS"
for tool in codesign ditto lipo otool plutil; do
    command -v "$tool" >/dev/null || die "missing tool: $tool"
done
if [ "$build" = yes ] || [ "$tests" != none ]; then
    command -v python3 >/dev/null || die "building and benchmarking require python3"
fi
plutil -lint "$plist" >/dev/null
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")
printf '%s\n' "$version" | grep -Eq '^[0-9]+([.][0-9]+){0,2}$' || die "invalid app version"
[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$plist")" = cheap-note ] || die "invalid executable in Info.plist"
identifier=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")
[ -n "$identifier" ] || die "missing bundle identifier"

check_destination() {
    if exists "$1"; then
        [ ! -L "$1" ] && [ -d "$1" ] || die "refusing to replace $1"
        old_id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$1/Contents/Info.plist") || die "unrecognized app: $1"
        [ "$old_id" = "$identifier" ] || die "another app occupies $1"
    fi
}

check_running() {
    if [ "$install" = yes ] && exists "$desktop/$name"; then
        if pgrep -x cheap-note >/dev/null; then
            die "quit Cheap Note before installing, or use --no-install"
        else
            [ "$?" -eq 1 ] || die "cannot check whether Cheap Note is running"
        fi
    fi
}

# Keep each rename on one filesystem. Only private staging directories are ever deleted.
# If a signal arrives between two renames, the presence of the staged item and
# backup tells cleanup exactly which move completed.
work=''
deskwork=''
dist_lock=''
desk_lock=''
publishing=no
restore() {
    if ! exists "$1/new/$3" && exists "$2/$3"; then
        mv "$2/$3" "$1/new/$3" || return 1
    fi
    if exists "$1/old/$3"; then
        if exists "$2/$3"; then return 1; fi
        mv "$1/old/$3" "$2/$3" || return 1
    fi
}

cleanup() {
    status=$?
    trap - EXIT
    trap '' HUP INT TERM
    set +e
    keep=no
    if [ "$publishing" = yes ]; then
        warn "publication interrupted, restoring previous outputs"
        if [ -n "$deskwork" ]; then restore "$deskwork" "$desktop" "$name" || keep=yes; fi
        restore "$work" "$dist" "$zip" || keep=yes
        restore "$work" "$dist" "$name" || keep=yes
    fi
    for dir in "$deskwork" "$work"; do
        [ -n "$dir" ] || continue
        if [ "$keep" = yes ]; then warn "recovery files retained in $dir"
        else rm -rf "$dir" || warn "could not clean $dir"; fi
    done
    for lock in "$desk_lock" "$dist_lock"; do
        [ -z "$lock" ] || rmdir "$lock" || warn "could not release $lock"
    done
    exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

[ ! -L "$dist" ] || die "dist must not be a symbolic link"
mkdir -p "$dist"
mkdir "$dist/.cheap-note-install.lock" || die "cannot lock $dist (another installer may be running)"
dist_lock=$dist/.cheap-note-install.lock
check_destination "$dist/$name"
if [ "$install" = yes ]; then
    mkdir -p "$desktop"
    mkdir "$desktop/.cheap-note-install.lock" || die "cannot lock $desktop (another installer may be running)"
    desk_lock=$desktop/.cheap-note-install.lock
    check_destination "$desktop/$name"
    check_running
fi
work=$(mktemp -d "$dist/.cheap-note.XXXXXXXX")
mkdir "$work/new" "$work/old"
# Keep the archive pins in sync with vendor/README.md. Authenticate before extracting.
fetch_pdfium() {
    case "$1" in
        arm64) asset=arm64; digest=44b7c6f55dd33454d0909728bd0adf6c86a8e141b36f07a6b6f50e228e1dfb46 ;;
        x86_64) asset=x64; digest=b29bbfe37efcad5b443fa3556c0485ec96fc1992d5b19d84df49d48fbed1d0d2 ;;
        *) die "unsupported PDFium architecture: $1" ;;
    esac
    url="https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8179/pdfium-mac-$asset.tgz"
    printf 'Downloading PDFium for %s from %s\n' "$1" "$url"
    curl -q --fail --location --silent --show-error --proto '=https' --retry 2 \
        --connect-timeout 15 --max-time 120 --output "$work/pdfium.tgz" "$url"
    actual=$(shasum -a 256 < "$work/pdfium.tgz")
    [ "${actual%% *}" = "$digest" ] || die "PDFium SHA-256 mismatch for $asset"
    mkdir "$work/$1"
    tar -xzf "$work/pdfium.tgz" -C "$work/$1" lib/libpdfium.dylib include VERSION args.gn LICENSE licenses
    lipo "$work/$1/lib/libpdfium.dylib" -verify_arch "$1" || die "PDFium lacks $1"
}

vendor_pdf=$PWD/vendor/lib/libpdfium.dylib
ensure_pdfium() {
    if [ -f "$vendor_pdf" ] || [ -f "${binary%/*}/libpdfium.dylib" ]; then return; fi
    if [ "$build" = yes ]; then
        case "${CARGO_BUILD_TARGET:-}" in
            aarch64-apple-darwin) needed=arm64 ;;
            x86_64-apple-darwin) needed=x86_64 ;;
            *) needed=$(uname -m) ;;
        esac
    else
        needed=$(lipo -archs "$binary")
    fi
    case "$needed" in
        arm64|x86_64) fetch_pdfium "$needed"; source_dir=$work/$needed ;;
        'arm64 x86_64'|'x86_64 arm64')
            fetch_pdfium arm64
            fetch_pdfium x86_64
            source_dir=$work/arm64
            lipo -create "$work/arm64/lib/libpdfium.dylib" "$work/x86_64/lib/libpdfium.dylib" -output "$work/universal.dylib"
            mv "$work/universal.dylib" "$source_dir/lib/libpdfium.dylib" ;;
        *) die "unsupported PDFium architectures: $needed" ;;
    esac
    # Publish the library last so interrupted downloads never look like a cache hit.
    [ ! -L vendor ] && [ ! -L vendor/lib ] || die "refusing symlinked vendor directory"
    mkdir -p vendor/lib
    for item in include VERSION args.gn LICENSE licenses; do
        if ! exists "vendor/$item"; then mv "$source_dir/$item" vendor/; fi
    done
    mv "$source_dir/lib/libpdfium.dylib" "$vendor_pdf"
}

if [ "$require_pdf" = yes ]; then ensure_pdfium; fi
if [ "$build" = yes ]; then build_app; fi
check_binary

# Inspect the actual executable, including cross-built and universal binaries.
otool -hv "$binary" | grep -qw EXECUTE || die "not a Mach-O executable: $binary"
archs=$(lipo -archs "$binary")
case "$archs" in
    arm64|x86_64) arch=$archs ;;
    'arm64 x86_64'|'x86_64 arm64') arch=universal ;;
    *) die "unsupported architectures: $archs" ;;
esac
zip=CheapNote-$version-macos-$arch$profile.zip
check_archive() {
    if exists "$dist/$zip"; then
        [ -f "$dist/$zip" ] && [ ! -L "$dist/$zip" ] || die "refusing to replace $dist/$zip"
    fi
}
check_archive
pdf=${binary%/*}/libpdfium.dylib
if [ "$require_pdf" = yes ] && [ ! -f "$pdf" ]; then pdf=$vendor_pdf; fi
with_pdf=no
if [ -f "$pdf" ]; then
    otool -hv "$pdf" | grep -qw DYLIB || die "invalid Pdfium library: $pdf"
    for cpu in $archs; do lipo "$pdf" -verify_arch "$cpu" || die "Pdfium lacks $cpu"; done
    with_pdf=yes
elif [ "$require_pdf" = yes ]; then
    die "required library missing: $pdf"
else
    warn "no $pdf, PDF support will be unavailable"
fi
test_app

make_icon() {
    [ -f apps/windows/assets/app.ico ] || return 1
    icons=$work/AppIcon.iconset
    mkdir "$icons" || return 1
    sips -s format png apps/windows/assets/app.ico --out "$work/base.png" >/dev/null || return 1
    [ -s "$work/base.png" ] || return 1
    for size in 16 32 128 256 512; do
        for scale in 1 2; do
            pixels=$((size * scale))
            suffix=
            if [ "$scale" = 2 ]; then suffix=@2x; fi
            sips -z "$pixels" "$pixels" "$work/base.png" \
                --out "$icons/icon_${size}x${size}$suffix.png" >/dev/null || return 1
        done
    done
    iconutil -c icns "$icons" -o "$work/AppIcon.icns" || return 1
    [ -s "$work/AppIcon.icns" ]
}

verify() {
    [ -f "$1/Contents/MacOS/cheap-note" ] && [ -x "$1/Contents/MacOS/cheap-note" ] || die "missing executable in $1"
    if [ "$with_pdf" = yes ]; then
        codesign --verify --strict "$1/Contents/MacOS/libpdfium.dylib"
    fi
    codesign --verify --deep --strict "$1"
}

app=$work/new/$name
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/cheap-note"
cp "$plist" "$app/Contents/Info.plist"
if [ "$with_pdf" = yes ]; then
    cp "$pdf" "$app/Contents/MacOS/libpdfium.dylib"
    if [ -f vendor/LICENSE ] && [ -d vendor/licenses ]; then
        mkdir "$app/Contents/Resources/PDFium"
        cp -R vendor/LICENSE vendor/licenses "$app/Contents/Resources/PDFium/"
    fi
    codesign --force --sign - "$app/Contents/MacOS/libpdfium.dylib"
fi
if make_icon; then
    mv "$work/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
else
    warn "could not generate the app icon, using the default"
fi
codesign --force --sign - "$app"
verify "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$work/new/$zip"
ditto -x -k "$work/new/$zip" "$work/check"
verify "$work/check/$name"
if [ "$install" = yes ]; then
    deskwork=$(mktemp -d "$desktop/.cheap-note.XXXXXXXX")
    mkdir "$deskwork/new" "$deskwork/old"
    ditto "$app" "$deskwork/new/$name"
    verify "$deskwork/new/$name"
    check_destination "$desktop/$name"
    check_running
fi

publish() {
    if exists "$2/$3"; then mv "$2/$3" "$1/old/$3"; fi
    mv "$1/new/$3" "$2/$3"
}

check_destination "$dist/$name"
check_archive
publishing=yes
publish "$work" "$dist" "$name"
publish "$work" "$dist" "$zip"
verify "$dist/$name"
if [ "$install" = yes ]; then
    publish "$deskwork" "$desktop" "$name"
    verify "$desktop/$name"
fi
publishing=no
printf 'Packaged %s/%s and %s/%s\n' "$dist" "$name" "$dist" "$zip"
if [ "$install" = yes ]; then printf 'Installed %s/%s\n' "$desktop" "$name"; fi
