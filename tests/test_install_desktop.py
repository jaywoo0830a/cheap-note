"""Exercise the macOS installer against a disposable project and desktop."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile


ROOT = Path(__file__).resolve().parents[1]
APP = "Cheap Note.app"
SCRIPT = Path("scripts/macos/install-desktop.sh")
ICON = Path("apps/macos/assets/AppIcon.icns")


@unittest.skipUnless(sys.platform == "darwin", "requires macOS bundle tools")
class InstallDesktop(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="cheap note ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.home = self.root / "test home"
        self.desktop = self.home / "Desktop"
        self.dist = self.root / "dist"
        self.tools = self.root / "tools"
        self.tools.mkdir()
        for rel in (SCRIPT, Path("apps/macos/Info.plist"), ICON):
            (self.root / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / rel, self.root / rel)

        self.binary = self.root / "external build" / "cheap-note"
        self.binary.parent.mkdir()
        subprocess.run(
            ["cc", "-x", "c", "-", "-o", self.binary],
            input="int main(void) { return 0; }", text=True, check=True,
        )
        # Avoid inspecting running apps or accessing the actual desktop.
        self.stub("pgrep", "exit 1")
        # Installer tests never reach the network.
        self.stub("curl", "exit 22")

    def stub(self, tool, body):
        path = self.tools / tool
        path.write_text("#!/bin/sh\nset -eu\n" + body + "\n")
        path.chmod(0o755)

    def invoke(self, *args, success=True, **env):
        result = subprocess.run(
            ["./install-desktop.sh", *args],
            cwd=(self.root / SCRIPT).parent,
            env={**os.environ, "HOME": str(self.home),
                 "PATH": f"{self.tools}:/usr/bin:/bin:/usr/sbin:/sbin", **env},
            capture_output=True, text=True, timeout=45,
        )
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def install(self, *args, **kwargs):
        return self.invoke("--binary", "../../external build/cheap-note", *args, **kwargs)

    def test_help_preview_and_invalid_inputs_do_not_publish(self):
        self.assertIn("Usage:", self.invoke("--help"))
        plan = self.invoke("--fast", "--dry-run", "--no-install")
        for text in ("cargo build", "--locked", "pen-macos", "--bench", "codesign", "ditto"):
            self.assertIn(text, plan)
        counts = [0] + [2**n for n in range(14)]
        self.assertIn("--strokes " + ",".join(map(str, counts)) + " --frames 30", plan)
        self.assertIn("3 runs", plan)
        self.assertNotIn("Desktop", plan)
        for args in (("--binary", "."), ("--binary",), ("--binary", "--fast"), ("--bad",)):
            self.invoke(*args, success=False)
        self.assertFalse(self.dist.exists())
        self.assertFalse(self.home.exists())

    def test_build_uses_cargo_artifact_even_when_target_directory_differs(self):
        event = {"reason": "compiler-artifact", "target": {"name": "cheap-note"},
                 "executable": str(self.binary)}
        self.stub("cargo", """
case "$*" in
  "build --release --locked "*) printf '%s\\n' "$EVENT" ;;
  *) exit 33 ;;
esac""")
        self.invoke("--app-only", "--no-install", EVENT=json.dumps(event))
        self.assertTrue((self.dist / APP).is_dir())
        self.assertFalse(self.desktop.exists())

    def test_benchmark_averages_each_page_and_rejects_missing_rows(self):
        self.stub("cargo", "exit 0")
        target = self.root / "target"
        binary = target / "release/cheap-note"
        binary.parent.mkdir(parents=True)
        # Use a real executable so the installer's Mach-O checks still run.
        subprocess.run(["cc", "-x", "c", "-", "-o", binary], check=True, text=True,
                       input=r"""
#include <stdio.h>
#include <stdlib.h>
int main(void) {
    for (int i = 1; i <= 3; i++) {
        char path[32];
        snprintf(path, sizeof path, "run%d.json", i);
        FILE *f = fopen(path, "r");
        if (!f) continue;
        int c;
        while ((c = fgetc(f)) != EOF) putchar(c);
        fclose(f);
        return remove(path);
    }
    return 1;
}
""")
        for i, value in enumerate([1, 2, 9], 1):
            fields = "first warm worst rebuild rebuild_work pan present frame".split()
            rows = [dict.fromkeys(fields, value + n) | {"strokes": n}
                    for n in [0] + [2**k for k in range(14)]]
            (self.root / f"run{i}.json").write_text(json.dumps({"verdict": "ok", "rows": rows}))
        args = ("--no-build", "--no-install")
        output = self.invoke(*args, CARGO_TARGET_DIR=str(target))
        self.assertRegex(output, r"(?m)^ +0 +(?:4\.00 +){8}250\.0$")
        self.assertRegex(output, r"(?m)^ +1 +(?:5\.00 +){8}200\.0$")
        (self.root / "run1.json").write_text(json.dumps({"verdict": "ok", "rows": rows[:-1]}))
        error = self.invoke(*args, success=False, CARGO_TARGET_DIR=str(target))
        self.assertIn("incomplete Metal benchmark", error)

    def test_prebuilt_and_existing_release_modes(self):
        self.install()
        archive, = self.dist.glob("*.zip")
        with zipfile.ZipFile(archive) as bundle:
            self.assertIn(f"{APP}/Contents/MacOS/cheap-note", bundle.namelist())
            self.assertEqual(bundle.read(f"{APP}/Contents/Resources/AppIcon.icns"),
                             (ROOT / ICON).read_bytes())
        self.assertTrue((self.desktop / APP).is_dir())
        self.binary.parent.rename(self.root / "release")
        self.invoke("--no-build", "--app-only", CARGO_TARGET_DIR=str(self.root))
        for parent in (self.dist, self.desktop):
            self.assertEqual(list(parent.glob(".cheap-note*")), [])

    def test_required_pdfium_download_and_offline_reuse(self):
        plan = self.invoke("--require-pdfium", "--dry-run")
        self.assertIn("SHA-256", plan)
        self.assertFalse((self.root / "vendor").exists())
        fixture = self.root / "fixture"
        for folder in ("lib", "include", "licenses"):
            (fixture / folder).mkdir(parents=True)
        for item in ("VERSION", "args.gn", "LICENSE", "licenses/notice", "include/test.h"):
            (fixture / item).write_text("fixture")
        subprocess.run(
            ["cc", "-dynamiclib", "-x", "c", "-", "-o", fixture / "lib/libpdfium.dylib"],
            input="int test(void) { return 1; }", text=True, check=True,
        )
        archive = self.root / "fixture.tgz"
        with tarfile.open(archive, "w:gz") as bundle:
            for item in fixture.iterdir():
                bundle.add(item, arcname=item.name)
        script = self.root / SCRIPT
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        script.write_text(re.sub(r"digest=[0-9a-f]{64}", "digest=" + digest, script.read_text()))
        self.stub("curl", 'while [ "$1" != --output ]; do shift; done; cp fixture.tgz "$2"')
        self.install("--require-pdfium")
        self.assertTrue((self.root / "vendor/include/test.h").is_file())
        self.assertFalse(self.binary.with_name("libpdfium.dylib").exists())
        self.stub("curl", "exit 22")
        self.install("--require-pdfium")
        contents = self.desktop / APP / "Contents"
        self.assertTrue((contents / "MacOS/libpdfium.dylib").is_file())
        self.assertTrue((contents / "Resources/PDFium/licenses/notice").is_file())

    def test_bad_pdfium_hash_preserves_existing_install(self):
        self.install()
        original = (self.desktop / APP).stat().st_ino
        self.stub("curl", 'while [ "$1" != --output ]; do shift; done; echo broken > "$2"')
        self.assertIn("SHA-256 mismatch", self.install("--require-pdfium", success=False))
        self.assertFalse((self.root / "vendor").exists())
        self.assertEqual((self.desktop / APP).stat().st_ino, original)

    def test_bad_inputs_and_locks_leave_existing_files_alone(self):
        self.install("--require-pdfium", success=False)
        self.binary.with_name("libpdfium.dylib").write_text("not a library")
        self.install(success=False)
        lock = self.dist / ".cheap-note-install.lock"
        lock.mkdir()
        self.install(success=False)
        self.assertTrue(lock.exists())
        lock.rmdir()
        self.binary.with_name("libpdfium.dylib").unlink()
        (self.desktop / APP).symlink_to(self.tools)
        self.assertIn("refusing to replace", self.install(success=False))
        self.assertTrue((self.desktop / APP).is_symlink())
        self.assertTrue(self.binary.exists())

    def test_failed_initial_verification_does_not_leave_a_partial_install(self):
        self.stub("codesign", """
case "$*" in
  "--verify --deep --strict $HOME/Desktop/Cheap Note.app") exit 42 ;;
esac
exec /usr/bin/codesign "$@" """)
        self.install(success=False)
        self.assertEqual(list(self.desktop.iterdir()), [])
        self.assertEqual(list(self.dist.iterdir()), [])

    def test_failed_restore_retains_the_previous_bundle_for_recovery(self):
        self.install()
        previous = (self.desktop / APP).stat().st_ino
        self.stub("mv", """
if [ "$2" = "$HOME/Desktop/Cheap Note.app" ]; then exit 15; fi
exec /bin/mv "$@" """)
        log = self.install(success=False)
        self.assertIn("recovery files retained", log)
        backup, = self.desktop.glob(".cheap-note.*/old/" + APP)
        self.assertEqual(backup.stat().st_ino, previous)

    def test_failures_preserve_all_three_previous_outputs(self):
        self.install()
        archive, = self.dist.glob("*.zip")
        outputs = [self.dist / APP, self.desktop / APP, archive]
        original = [p.stat().st_ino for p in outputs]
        # Exercise the real signing and copying tools except at one selected failure point.
        self.stub("codesign", """
case "$FAIL:$*" in
  "sign:--force"*|"verify:--verify --deep --strict $HOME/Desktop/Cheap Note.app") exit 12 ;;
esac
exec /usr/bin/codesign "$@" """)
        self.stub("ditto", """
case "$FAIL:$1" in
  "pack:-c"|"extract:-x"|"copy:"*"/new/Cheap Note.app") exit 13 ;;
esac
exec /usr/bin/ditto "$@" """)
        self.stub("mv", """
if [ "$FAIL" = move ] && [ "$2" = "$HOME/Desktop/Cheap Note.app" ]; then
    case "$1" in */new/*) exit 14 ;; esac
fi
/bin/mv "$@"
if [ "$FAIL" = interrupt ] && [ "$2" = "$HOME/Desktop/Cheap Note.app" ]; then
    case "$1" in */new/*) kill -TERM "$PPID" ;; esac
fi""")
        for stage in ("sign", "pack", "extract", "copy", "move", "verify", "interrupt"):
            with self.subTest(stage=stage):
                log = self.install(success=False, FAIL=stage)
                if stage in ("move", "verify", "interrupt"):
                    self.assertIn("restoring previous outputs", log)
                self.assertEqual([p.stat().st_ino for p in outputs], original)
                for parent in (self.dist, self.desktop):
                    self.assertEqual(list(parent.glob(".cheap-note*")), [])
        self.stub("pgrep", "exit 0")
        self.install(success=False, FAIL="running")
        self.assertEqual([p.stat().st_ino for p in outputs], original)


if __name__ == "__main__":
    unittest.main()
