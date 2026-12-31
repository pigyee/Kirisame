#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Copy the installed engine's shared-library closure into its AppDir.

Also supports the GTK4 library app: pass extra ELF roots with --extra-root and
--gtk-app to bundle the GTK dlopen'd resources (glib schemas, gdk-pixbuf
loaders, gio modules, GTK input modules, icon themes) that a plain
DT_NEEDED closure walk cannot see.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sysconfig

# Use the host's glibc and graphics driver stack. Shipping a particular Mesa or
# GLVND build would prevent the same AppImage from using the user's GPU driver.
# Keep libOpenGL with the host's GLX and GLdispatch; mixing versions can
# return NULL from glGetString even after GLFW has made the context current.
# Vulkan is optional too: GTK falls back to GL when the loader finds no ICD.
HOST_LIBS = re.compile(
    r"^(?:ld-linux.*|lib(?:c|m|pthread|dl|rt|resolv|util|anl|nss_.*)\.so.*|"
    r"lib(?:GL|OpenGL|GLX|GLX_.*|GLdispatch|EGL|GLESv[12]|gbm|vulkan\.[0-9]*|drm|drm_.*)\.so.*)$"
)


def run(*args):
    return subprocess.check_output(args, text=True, stderr=subprocess.STDOUT)


def have(*args):
    return subprocess.call(args, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL) == 0


def rpath_to(binary, libdir):
    """RUNPATH entries leading from a bundled ELF to its library directory.

    Extra roots such as usr/bin/onsyuri are not siblings of the runtime's
    lib/ directory: the install tree keeps the engine in usr/lib/kirisame/.
    Derive the real distance instead of assuming ../lib, which pointed at an
    empty usr/lib and silently left these binaries on the host's libraries.
    """
    entries = []
    for directory in (os.path.relpath(libdir, binary.parent), "lib"):
        entry = "$ORIGIN/" + directory
        if entry not in entries:
            entries.append(entry)
    return ":".join(entries)


def check_bundled(roots, libdir):
    """Fail unless every non-host dependency of the roots loads from libdir.

    ldd without LD_LIBRARY_PATH reproduces what the loader finds on a user's
    machine: rpath first, then the system. A library resolving elsewhere is a
    wrong rpath or a missing bundle entry; on the build machine both are
    masked by the host's copies of the same libraries.
    """
    clean = {k: v for k, v in os.environ.items() if k != "LD_LIBRARY_PATH"}
    libdir = libdir.resolve()
    leaked = []
    for root in roots:
        listing = subprocess.run(["ldd", str(root)], env=clean,
                                 capture_output=True, text=True)
        for line in listing.stdout.splitlines():
            match = re.match(r"\s*(\S+)\s+=>\s+(\S+)", line)
            if not match:
                continue
            name, found = match[1], match[2]
            # Newer ldd lists the interpreter as "/lib64/ld-linux... => ...".
            if name.startswith("/"):
                continue
            # Host libraries may be absent on the build machine; the package
            # declares them and the user's machine provides them.
            if found == "not":
                if not HOST_LIBS.fullmatch(name):
                    leaked.append(f"{root}: {name} not found")
            elif not HOST_LIBS.fullmatch(name) and libdir not in Path(found).resolve().parents:
                leaked.append(f"{root}: {name} -> {found}")
    if leaked:
        raise SystemExit("bundled programs do not load their libraries from the bundle "
                         "(wrong rpath or missing entry):\n  " + "\n  ".join(leaked))


def copy_tree(src, dest):
    dest.mkdir(parents=True, exist_ok=True)
    for item in src.iterdir():
        target = dest / item.name
        if item.is_dir():
            shutil.copytree(item, target, dirs_exist_ok=True)
        else:
            shutil.copy2(item, target)


def bundle_gtk_resources(appdir: Path, libdir: Path, queue_elf):
    """Copies dlopen'd GTK stack pieces next to the other bundled libs."""
    usr = Path("/usr")

    def first_dir(*candidates):
        for c in candidates:
            if c.is_dir():
                return c
        return None

    # Debian/Ubuntu keep these under a multiarch directory, e.g.
    # /usr/lib/x86_64-linux-gnu/ (absent on single-arch distributions).
    libdirs = [usr / "lib", usr / "lib64"]
    triplets = set()
    if sysconfig.get_config_var("MULTIARCH"):
        triplets.add(sysconfig.get_config_var("MULTIARCH"))
    triplets.update(path.name for path in usr.glob("lib/*-linux-*"))
    libdirs += [usr / "lib" / triplet for triplet in sorted(triplets)]

    # gdk-pixbuf loaders (png/jpeg/gif decoders; GTK cannot show covers without).
    loaders = first_dir(*[d / "gdk-pixbuf-2.0" for d in libdirs])
    if loaders:
        dest = libdir / "pixbuf-loaders"
        dest.mkdir(exist_ok=True)
        for so in loaders.rglob("*.so"):
            shutil.copy2(so, dest / so.name)

    # gio modules (gioremount-volume-monitor and friends).
    gio = first_dir(*[d / "gio/modules" for d in libdirs])
    if gio:
        dest = libdir / "gio-modules"
        dest.mkdir(exist_ok=True)
        for so in gio.glob("*.so"):
            shutil.copy2(so, dest / so.name)

    # GTK4 input method modules (ibus/fcitx5 CJK input).
    immod = first_dir(*[d / "gtk-4.0/4.0.0/immodules" for d in libdirs])
    if immod:
        dest = libdir / "gtk4-immodules"
        dest.mkdir(exist_ok=True)
        for so in immod.glob("*.so"):
            shutil.copy2(so, dest / so.name)

    # Their dependencies are dlopen'd, so seed the closure walk with them.
    for sub in ("pixbuf-loaders", "gio-modules", "gtk4-immodules"):
        d = libdir / sub
        if d.is_dir():
            queue_elf.extend(d.glob("*.so"))

    # gdk-pixbuf follows only absolute module paths and the query tool writes
    # the paths it sees now, so no loader cache can be shipped in an AppImage
    # whose mount point changes on every start.  Carry the tool instead:
    # AppRun writes the cache per run, package-deb.sh with the installed paths.
    for candidate in [shutil.which("gdk-pixbuf-query-loaders")] + [
            d / "gdk-pixbuf-2.0/gdk-pixbuf-query-loaders" for d in libdirs]:
        if candidate and Path(candidate).is_file():
            tool = libdir / "gdk-pixbuf-query-loaders"
            shutil.copy2(Path(candidate).resolve(), tool)
            queue_elf.append(tool)
            break

    # GSettings schemas (GTK + libadwaita read them at startup).
    schemas = usr / "share/glib-2.0/schemas"
    if schemas.is_dir():
        copy_tree(schemas, appdir / "usr/share/glib-2.0/schemas")
        if have("glib-compile-schemas"):
            run("glib-compile-schemas", "--force", str(appdir / "usr/share/glib-2.0/schemas"))

    # Icon themes used by GTK/libadwaita widgets.
    icons = appdir / "usr/share/icons"
    for theme in ("Adwaita", "hicolor"):
        src = usr / "share/icons" / theme
        if src.is_dir():
            copy_tree(src, icons / theme)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("runtime", type=Path)
    ap.add_argument("--appdir", type=Path, help="AppDir root (required with --gtk-app)")
    ap.add_argument("--extra-root", type=Path, action="append", default=[],
                    help="additional ELF whose closure is bundled (repeatable)")
    ap.add_argument("--gtk-app", action="store_true",
                    help="bundle GTK dlopen'd resources and schemas/icons")
    ap.add_argument("--patchelf", default="patchelf")
    args = ap.parse_args()
    runtime = args.runtime.resolve()
    engine = runtime / "kirisame"
    libdir = runtime / "lib"
    libdir.mkdir(exist_ok=True)
    if not engine.is_file():
        raise SystemExit("installed engine is missing")
    extra_roots = [p for p in args.extra_root if p.is_file()]
    queued = [engine] + extra_roots + list(libdir.glob("*.so*"))
    if args.gtk_app:
        if not args.appdir:
            ap.error("--gtk-app requires --appdir")
        # Before the walk: the loaders, GIO modules and the query tool are
        # dlopen'd or executed, so only seeding the queue gets their own
        # dependencies bundled.
        bundle_gtk_resources(args.appdir.resolve(), libdir, queued)
    seen = set()
    manifest = {}
    host = set()
    env = os.environ.copy()
    env["LD_LIBRARY_PATH"] = str(libdir) + os.pathsep + env.get("LD_LIBRARY_PATH", "")
    while queued:
        elf = queued.pop()
        if elf.resolve() in seen:
            continue
        seen.add(elf.resolve())
        needed = run(args.patchelf, "--print-needed", str(elf)).splitlines()
        listing = subprocess.check_output(["ldd", str(elf)], env=env, text=True)
        resolved = {}
        for line in listing.splitlines():
            match = re.match(r"\s*(\S+)\s+=>\s+(\S+)", line)
            if match and match[2] != "not":
                resolved[match[1]] = Path(match[2])
        for name in needed:
            if HOST_LIBS.fullmatch(name):
                host.add(name)
                continue
            source = resolved.get(name)
            if source is None or not source.is_file():
                raise RuntimeError(f"unresolved dependency of {elf}: {name}\n{listing}")
            target = libdir / name
            if not target.exists():
                shutil.copy2(source.resolve(), target)
            manifest[name] = {
                "sha256": hashlib.sha256(target.read_bytes()).hexdigest(),
                "source": str(source.resolve()),
            }
            queued.append(target)
    roots = [engine] + [root.resolve() for root in extra_roots]
    run(args.patchelf, "--set-rpath", "$ORIGIN/lib", str(engine))
    for root in roots[1:]:
        run(args.patchelf, "--set-rpath", rpath_to(root, libdir), str(root))
    for elf in libdir.glob("*.so*"):
        if not elf.is_symlink():
            run(args.patchelf, "--set-rpath", "$ORIGIN", str(elf))
    # dlopen'd modules live one level down; give them both lookup directions.
    for sub in ("pixbuf-loaders", "gio-modules", "gtk4-immodules"):
        for elf in (libdir / sub).glob("*.so"):
            run(args.patchelf, "--set-rpath", "$ORIGIN/..:$ORIGIN", str(elf))
    query = libdir / "gdk-pixbuf-query-loaders"
    if query.is_file():
        run(args.patchelf, "--set-rpath", "$ORIGIN", str(query))
        roots.append(query)

    check_bundled(roots, libdir)
    for name, record in manifest.items():
        record["sha256"] = hashlib.sha256((libdir / name).read_bytes()).hexdigest()
    (runtime / "bundled-libraries.json").write_text(
        json.dumps({"bundled": manifest, "host_libraries": sorted(host)}, indent=2) + "\n"
    )
    print(f"Bundled {len(manifest)} shared libraries; host libraries: {', '.join(sorted(host))}")


if __name__ == "__main__":
    main()
