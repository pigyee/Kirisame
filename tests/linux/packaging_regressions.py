#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Check packaging dependencies and ownership with isolated fixtures."""
import importlib.util
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
BUNDLE = ROOT / "packaging/bundle-appimage-libs.py"
spec = importlib.util.spec_from_file_location(
    "copy_distro_notices", ROOT / "packaging/copy-distro-notices.py"
)
notices = importlib.util.module_from_spec(spec)
spec.loader.exec_module(notices)

# Packages modelled as installed on the user's system: name -> a file it
# owns.  The .deb must not claim any of these paths.
INSTALLED = {
    "acl": "/usr/share/doc/acl/copyright",
    "bash": "/usr/share/doc/bash/copyright",
    "hicolor-icon-theme": "/usr/share/icons/hicolor/index.theme",
    "libgtk-4-1": "/usr/share/glib-2.0/schemas/org.gtk.gtk4.Settings.FileChooser.gschema.xml",
}


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


class PackagingTests(unittest.TestCase):
    def setUp(self):
        build = ROOT / "build/tests/packaging"
        build.mkdir(parents=True, exist_ok=True)
        self.tmp = tempfile.TemporaryDirectory(dir=build)
        self.addCleanup(self.tmp.cleanup)
        self.work = Path(self.tmp.name)
        # AppImage hosts export LD_LIBRARY_PATH, which would hide a wrong rpath.
        self.env = {k: v for k, v in dict(os.environ, TMPDIR=str(self.work)).items()
                    if k != "LD_LIBRARY_PATH"}

    def run_tool(self, *args, check=True, env=None):
        return subprocess.run(
            [str(arg) for arg in args], env=env or self.env,
            capture_output=True, text=True, check=check,
        )

    def fixture_appdir(self, legacy=False):
        appdir = self.work / "appdir"
        runtime = appdir / "usr/lib/kirisame"
        engine = runtime / "kirisame"
        write(engine, '#!/bin/sh\nprintf "fixture engine: %s\\n" "$*"\n')
        engine.chmod(0o755)
        launcher = appdir / "usr/bin/kirisame"
        write(launcher, (ROOT / "packaging/kirisame-launcher.in").read_text()
              .replace("@KR2_REL_RUNTIME@", "../lib/kirisame"))
        launcher.chmod(0o755)
        # The GTK front end and the ONS engine as the AppDir receives them.
        library = appdir / "usr/bin/kirisame-library"
        write(library, '#!/bin/sh\nprintf "fixture library: %s\\n" "$*"\n'
                       'printf "GDK_PIXBUF_MODULE_FILE=%s\\n" "${GDK_PIXBUF_MODULE_FILE:-}"\n')
        library.chmod(0o755)
        onsyuri = appdir / "usr/bin/onsyuri"
        write(onsyuri, "#!/bin/sh\necho 'fixture onsyuri'\n")
        onsyuri.chmod(0o755)
        write(runtime / "bundled-libraries.json", "{}\n")
        # The bundled loader cache is regenerated per package: gdk-pixbuf only
        # follows absolute paths.  This stand-in prints the path it is given.
        write(runtime / "lib/pixbuf-loaders/libpixbufloader-fixture.so", "")
        query = runtime / "lib/gdk-pixbuf-query-loaders"
        write(query, '#!/bin/sh\n'
                     'for module in "$@"; do printf \'"%s/%s"\\n\' "$(pwd)" "$module"; done\n')
        query.chmod(0o755)
        write(runtime / "lib/gio-modules/fixture.so", "")
        # GTK data bundled for the private AppDir; an installed package must
        # not put any of it under /usr/share.
        write(appdir / "usr/share/icons/hicolor/index.theme", "bundled hicolor theme\n")
        write(appdir / "usr/share/icons/hicolor/16x16/apps/fixture.png", "bundled icon\n")
        write(appdir / "usr/share/icons/hicolor/256x256/apps/kirisame-library.png", "kirisame icon\n")
        write(appdir / "usr/share/icons/Adwaita/index.theme", "bundled adwaita theme\n")
        write(appdir / "usr/share/glib-2.0/schemas/gschemas.compiled", "bundled compiled schemas\n")
        write(appdir / "usr/share/glib-2.0/schemas/org.gtk.gtk4.Settings.FileChooser.gschema.xml",
              "bundled schema\n")
        write(appdir / "usr/share/doc/kirisame/LICENSE", "project license\n")
        for package in ("acl", "bash"):
            parent = "usr/share/doc" if legacy else "usr/share/doc/kirisame/distro"
            write(appdir / parent / package / "copyright", f"bundled {package} notice\n")
        return appdir

    def package(self, appdir, check=True):
        out = self.work / "dist"
        # KR2_APPDIR, never the ambient APPDIR: foreign AppImage hosts (ZCode)
        # export APPDIR into the environment, which must not reach the script.
        # The fixture is packaged as is; do not rebuild a local build tree.
        env = dict(self.env, KR2_APPDIR=str(appdir), KR2_PACKAGE_DIR=str(out),
                   KR2_DEB_VERSION="1.3.9-1", KR2_DEB_SKIP_BUILD="1")
        result = self.run_tool("bash", ROOT / "packaging/package-deb.sh", env=env, check=check)
        return out / "kirisame_1.3.9-1_amd64.deb", result

    def check_payload(self, deb):
        extracted = self.work / "extracted"
        self.run_tool("dpkg-deb", "--extract", deb, extracted)
        self.assertEqual(
            {path.name for path in (extracted / "usr/share/doc").iterdir()},
            {"kirisame"},
        )
        for package in ("acl", "bash"):
            self.assertEqual(
                (extracted / "usr/share/doc/kirisame/distro" / package / "copyright").read_text(),
                f"bundled {package} notice\n",
            )
        self.assertEqual((extracted / "usr/share/doc/kirisame/LICENSE").read_text(), "project license\n")
        self.assertIn("fixture engine: --help", self.run_tool(extracted / "usr/bin/kirisame", "--help").stdout)
        # Under /usr/share only Kirisame's own icon remains: the bundled GTK
        # themes, schemas and the compiled cache move to the runtime directory.
        shipped = sorted(p.relative_to(extracted).as_posix()
                         for p in (extracted / "usr/share").rglob("*") if p.is_file())
        self.assertEqual(shipped, [
            "usr/share/doc/kirisame/LICENSE",
            "usr/share/doc/kirisame/distro/acl/copyright",
            "usr/share/doc/kirisame/distro/bash/copyright",
            "usr/share/icons/hicolor/256x256/apps/kirisame-library.png",
        ])
        self.assertEqual((extracted / "usr/share/icons/hicolor/256x256/apps/kirisame-library.png").read_text(),
                         "kirisame icon\n")
        share = extracted / "usr/lib/kirisame/share"
        self.assertEqual((share / "icons/hicolor/index.theme").read_text(), "bundled hicolor theme\n")
        self.assertEqual((share / "icons/hicolor/16x16/apps/fixture.png").read_text(), "bundled icon\n")
        self.assertFalse((share / "icons/hicolor/256x256/apps/kirisame-library.png").exists())
        self.assertEqual((share / "icons/Adwaita/index.theme").read_text(), "bundled adwaita theme\n")
        self.assertEqual((share / "glib-2.0/schemas/gschemas.compiled").read_text(),
                         "bundled compiled schemas\n")
        self.assertTrue((extracted / "usr/bin/onsyuri").is_file())
        # /usr/bin/kirisame-library is a launcher that runs the front end from
        # the runtime directory with the bundled GTK resources selected.
        launcher = extracted / "usr/bin/kirisame-library"
        self.assertTrue(launcher.read_text().startswith("#!/bin/sh\n"))
        moved = extracted / "usr/lib/kirisame/kirisame-library"
        self.assertIn("fixture library", moved.read_text())
        result = self.run_tool(launcher, "--help").stdout.splitlines()
        self.assertEqual(result, ["fixture library: --help",
                                  f"GDK_PIXBUF_MODULE_FILE={extracted}/usr/lib/kirisame/lib/pixbuf-loaders.cache"])
        self.assertEqual((extracted / "usr/lib/kirisame/lib/pixbuf-loaders.cache").read_text(),
                         '"/usr/lib/kirisame/lib/pixbuf-loaders/libpixbufloader-fixture.so"\n')

    def isolated_root(self):
        root = self.work / "dpkg-root"
        admin = root / "var/lib/dpkg"
        # Model packages already installed on the user's system. Every dpkg
        # operation below explicitly targets this temporary root.
        status = ""
        for package, path in INSTALLED.items():
            write(root / path.lstrip("/"), f"system {package} notice\n")
            write(admin / "info" / f"{package}.list", path + "\n")
            status += (f"Package: {package}\nStatus: install ok installed\n"
                       "Priority: optional\nSection: utils\nArchitecture: amd64\n"
                       "Version: 2.3.2-2\nMaintainer: Fixture <fixture@example.invalid>\n"
                       "Description: installed system package fixture\n\n")
        write(admin / "status", status)
        return root

    def test_copy_notices_uses_own_namespace_and_sysroot(self):
        root, appdir = self.work / "sysroot", self.work / "appdir"
        # This absolute path also exists on typical Debian/Ubuntu hosts.
        write(root / "usr/share/doc/bash/copyright", "sysroot bash notice\n")
        acl = root / "usr/share/doc/acl/copyright"
        acl.parent.mkdir(parents=True)
        acl.symlink_to("/usr/share/doc/bash/copyright")
        relative = root / "usr/share/doc/relative/copyright"
        relative.parent.mkdir(parents=True)
        relative.symlink_to("../acl/copyright")
        missing = root / "usr/share/doc/missing/copyright"
        missing.parent.mkdir(parents=True)
        missing.symlink_to("/nonexistent-copyright")
        write(appdir / "usr/share/doc/kirisame/LICENSE", "project license\n")
        notices.copy_notices(root, appdir)
        for package in ("acl", "bash", "relative"):
            target = appdir / "usr/share/doc/kirisame/distro" / package / "copyright"
            self.assertEqual(target.read_text(), "sysroot bash notice\n")
            self.assertFalse(target.is_symlink())
        self.assertFalse((appdir / "usr/share/doc/kirisame/distro/missing").exists())
        self.assertEqual({p.name for p in (appdir / "usr/share/doc").iterdir()}, {"kirisame"})

    def test_graphics_driver_stack_stays_on_the_host(self):
        host_libs = runpy.run_path(str(BUNDLE))["HOST_LIBS"]
        for name in ("libOpenGL.so.0", "libGL.so.1", "libGLX.so.0", "libGLdispatch.so.0", "libEGL.so.1"):
            with self.subTest(name=name):
                self.assertIsNotNone(host_libs.fullmatch(name))
        self.assertIsNone(host_libs.fullmatch("libGLEW.so.2.2"))

    def test_new_appdir_keeps_namespaced_notices(self):
        deb, _ = self.package(self.fixture_appdir())
        depends = self.run_tool("dpkg-deb", "-f", deb, "Depends").stdout.strip().split(", ")
        for dependency in ("libgl1", "libopengl0", "libegl1", "libgles2"):
            self.assertIn(dependency, depends)
        self.check_payload(deb)

    def test_extra_roots_load_their_libraries_from_the_bundle(self):
        bundle = runpy.run_path(str(BUNDLE))
        rpath_to, check_bundled = bundle["rpath_to"], bundle["check_bundled"]
        libdir = Path("/a/AppDir/usr/lib/kirisame/lib")
        self.assertEqual(rpath_to(Path("/a/AppDir/usr/bin/onsyuri"), libdir),
                         "$ORIGIN/../lib/kirisame/lib:$ORIGIN/lib")
        self.assertEqual(rpath_to(libdir.parent / "kirisame", libdir), "$ORIGIN/lib")
        cc = shutil.which("cc")
        if not cc or not shutil.which("patchelf"):
            self.skipTest("needs a C compiler and patchelf")
        # A tiny install tree: the engine in usr/lib/kirisame/, the ONS engine
        # and the library in usr/bin/, all three needing a library that only
        # exists in the bundle.
        appdir = self.work / "bundle" / "kirisame.AppDir"
        lib = appdir / "usr/lib/kirisame/lib"
        bindir = appdir / "usr/bin"
        programs = [appdir / "usr/lib/kirisame/kirisame", bindir / "kirisame-library", bindir / "onsyuri"]
        source = self.work / "fixture"
        write(source / "lib.c", "int kr2_fixture(void) { return 7; }\n")
        write(source / "main.c", "#include <stdio.h>\nint kr2_fixture(void);\n"
                                 "int main(void) { printf(\"%d\\n\", kr2_fixture()); return 0; }\n")
        lib.mkdir(parents=True)
        bindir.mkdir(parents=True)
        fixture = lib / "libkr2fixture.so.1"
        self.run_tool(cc, "-shared", "-fPIC", "-Wl,-soname,libkr2fixture.so.1", "-o", fixture, source / "lib.c")
        for program in programs:
            self.run_tool(cc, "-o", program, source / "main.c", fixture)
        self.run_tool("python3", "-I", BUNDLE, lib.parent, "--appdir", appdir,
                      "--extra-root", programs[1], "--extra-root", programs[2])
        for program in programs[1:]:
            self.assertEqual(self.run_tool("patchelf", "--print-rpath", program).stdout.strip(),
                             rpath_to(program, lib))
        for program in programs:
            self.assertEqual(self.run_tool(program).stdout, "7\n")
        # The rpath used before (../lib from usr/bin, an empty directory) left
        # the programs on the host's copies and fails wherever those are absent.
        broken = bindir / "onsyuri-old-rpath"
        shutil.copy2(programs[2], broken)
        self.run_tool("patchelf", "--set-rpath", "$ORIGIN/../lib:$ORIGIN/lib", broken)
        result = self.run_tool(broken, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("libkr2fixture.so.1", result.stderr)
        with self.assertRaises(SystemExit) as raised:
            check_bundled([broken.resolve()], lib)
        self.assertIn("libkr2fixture.so.1", str(raised.exception))

    def test_legacy_appdir_reproduces_conflict_then_unpacks_cleanly(self):
        appdir = self.fixture_appdir(legacy=True)
        original = self.work / "original-root"
        shutil.copytree(appdir, original)
        write(original / "DEBIAN/control",
              "Package: kirisame\nVersion: 1.3.9\nArchitecture: amd64\n"
              "Maintainer: Fixture <fixture@example.invalid>\nDescription: legacy fixture\n")
        broken = self.work / "broken.deb"
        self.run_tool("dpkg-deb", "--root-owner-group", "--build", original, broken)
        root = self.isolated_root()
        # Override host/container exclusions so every path below is extracted.
        includes = [f"--path-include={path}" for path in
                    ("/usr/share/doc/*", "/usr/share/icons/*", "/usr/share/glib-2.0/*")]

        def unpack(package):
            return self.run_tool("dpkg", f"--root={root}", "--force-not-root", *includes,
                                 "--unpack", package, check=False)

        # Old AppDirs shipped the distribution notices and the GTK data under
        # /usr/share, where system packages own those files.  dpkg stops at
        # the first collision, so each one is shown with its own archive.
        result = unpack(broken)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("/usr/share/doc/acl/copyright", result.stderr)
        for package in ("hicolor-icon-theme", "libgtk-4-1"):
            path = INSTALLED[package]
            single = self.work / f"legacy-{package}"
            write(single / "DEBIAN/control",
                  "Package: kirisame\nVersion: 1.3.9\nArchitecture: amd64\n"
                  "Maintainer: Fixture <fixture@example.invalid>\nDescription: legacy fixture\n")
            write(single / path.lstrip("/"), "bundled copy\n")
            archive = self.work / f"{package}.deb"
            self.run_tool("dpkg-deb", "--root-owner-group", "--build", single, archive)
            result = unpack(archive)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(f"trying to overwrite '{path}'", result.stderr)
        deb, _ = self.package(appdir)
        self.check_payload(deb)
        self.run_tool("dpkg", f"--root={root}", "--force-not-root", *includes, "--unpack", deb)
        self.assertEqual((root / "usr/share/doc/kirisame/LICENSE").read_text(), "project license\n")
        for package, path in INSTALLED.items():
            self.assertEqual((root / path.lstrip("/")).read_text(), f"system {package} notice\n")
            # Only the staging copy is migrated; the caller's AppDir keeps its layout.
            self.assertTrue((appdir / path.lstrip("/")).exists())
        self.assertEqual((root / "usr/lib/kirisame/kirisame-library").read_text(),
                         (appdir / "usr/bin/kirisame-library").read_text())
        for package in ("acl", "bash"):
            self.assertEqual((appdir / "usr/share/doc" / package / "copyright").read_text(),
                             f"bundled {package} notice\n")
            self.assertEqual((root / "usr/share/doc/kirisame/distro" / package / "copyright").read_text(),
                             f"bundled {package} notice\n")

    def test_conflicting_legacy_and_new_notices_are_rejected(self):
        appdir = self.fixture_appdir(legacy=True)
        write(appdir / "usr/share/doc/kirisame/distro/acl/copyright", "different notice\n")
        deb, result = self.package(appdir, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("conflicting distribution notices", result.stderr)
        self.assertFalse(deb.exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)
