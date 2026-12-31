#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Build dist/kirisame_<version>_amd64.deb from the AppDir produced by
# package-appimage.sh.  The AppDir's usr/ tree is already self-contained
# (engine, Resources, bundled shared libraries, launcher, desktop file, icon),
# so the .deb installs the same runtime under /usr and only depends on the
# host's glibc and OpenGL driver stack, exactly like the AppImage.  What the
# AppImage leaves to AppRun (the GTK front end's loader and schema variables)
# becomes a small launcher script, and the bundled icon themes and GSettings
# schemas move from usr/share into the runtime directory so that dpkg never
# claims files owned by other packages.
#
#   ./packaging/package-appimage.sh && ./packaging/package-deb.sh
#
# Environment: KR2_PACKAGE_DIR (default dist/), KR2_APPDIR (default
# $KR2_PACKAGE_DIR/kirisame.AppDir; NOT the ambient APPDIR, which foreign
# AppImage hosts like ZCode export into the environment), KR2_DEB_VERSION
# (default: CMake project version), KR2_DEB_MAINTAINER, BUILD_DIR (default
# build/linux, as in build.sh), KR2_DEB_SKIP_BUILD=1 (no incremental build).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${KR2_PACKAGE_DIR:-$ROOT/dist}"
APPDIR="${KR2_APPDIR:-$OUT/kirisame.AppDir}"
BUILD="${BUILD_DIR:-$ROOT/build/linux}"
for tool in dpkg-deb python3; do
  command -v "$tool" >/dev/null || { echo "missing packaging tool: $tool" >&2; exit 1; }
done

# Keep the build tree current (the AppDir was installed from it by
# package-appimage.sh, which runs its own incremental build).
if [ -f "$BUILD/CMakeCache.txt" ] && [ "${KR2_DEB_SKIP_BUILD:-0}" != 1 ]; then
  jobs="${KR2_BUILD_JOBS:-$(nproc 2>/dev/null || echo 4)}"
  echo "incremental build (${jobs} jobs)..."
  cmake --build "$BUILD" --parallel "$jobs"
fi
[ "$(uname -m)" = x86_64 ] || { echo 'this package targets x86_64' >&2; exit 1; }
[ -d "$APPDIR/usr" ] || { echo "AppDir not found: $APPDIR (run package-appimage.sh first)" >&2; exit 1; }

version="${KR2_DEB_VERSION:-$(sed -n 's/^project(kirisame VERSION \([0-9.]*\).*/\1/p' "$ROOT/CMakeLists.txt")}"
[ -n "$version" ] || { echo 'cannot determine package version' >&2; exit 1; }
maintainer="${KR2_DEB_MAINTAINER:-Kirisame maintainers <noreply@users.noreply.github.com>}"

# Minimum glibc: the highest GLIBC_x.y symbol version referenced by the
# engine and the bundled libraries (glibc itself is taken from the host).
glibc="$(python3 - "$APPDIR/usr" <<'PY'
import re, subprocess, sys
from pathlib import Path
best = (2, 17)
for f in Path(sys.argv[1]).rglob('*'):
    if not f.is_file() or f.is_symlink():
        continue
    with open(f, 'rb') as fh:
        if fh.read(4) != b'\x7fELF':
            continue
    try:
        out = subprocess.run(['objdump', '-T', str(f)], capture_output=True, text=True).stdout
    except FileNotFoundError:
        out = open(f, 'rb').read().decode('latin-1')
    for m in re.finditer(r'GLIBC_(\d+)\.(\d+)', out):
        best = max(best, (int(m[1]), int(m[2])))
print(f'{best[0]}.{best[1]}')
PY
)"

stage="$OUT/deb-root"
rm -rf "$stage"
mkdir -p "$stage/DEBIAN"
cp -a "$APPDIR/usr" "$stage/usr"
# Also accept AppDirs produced before distribution notices were namespaced.
# Move only the staging copy, preserving the caller's AppDir and all notices.
python3 - "$stage/usr/share/doc" <<'PY'
from pathlib import Path
import shutil, sys
docs = Path(sys.argv[1])
if docs.is_dir():
    for entry in list(docs.iterdir()):
        if entry.name == 'kirisame':
            continue
        dest = docs / 'kirisame/distro' / entry.name
        if dest.exists() or dest.is_symlink():
            raise SystemExit(f'conflicting distribution notices: {entry} and {dest}')
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.move(str(entry), str(dest))
PY
# The AppDir layout is the install layout: /usr/bin/kirisame launcher ->
# /usr/lib*/kirisame/kirisame with its private lib/ directory.
[ -x "$stage/usr/bin/kirisame" ] || { echo 'launcher usr/bin/kirisame missing in AppDir' >&2; exit 1; }

# The AppDir is private to the AppImage, so it may keep the GTK front end in
# usr/bin and the bundled icon themes and GSettings schemas under usr/share.
# Installed to /usr that layout breaks twice: the front end only finds the
# bundled GTK stack through AppRun's variables, and the themes and schemas
# claim files owned by hicolor-icon-theme, adwaita-icon-theme and libgtk-4-1
# (including the system's compiled gschemas.compiled).  Keep the program and
# its data inside Kirisame's runtime directory and install a launcher that
# sets the same variables as AppRun.
runtime_rel="$(cd "$stage/usr/bin" && echo ../lib*/kirisame)"
[ -f "$stage/usr/bin/$runtime_rel/bundled-libraries.json" ] || {
  echo "bundled libraries missing from AppDir: $runtime_rel" >&2; exit 1;
}
runtime="$stage/usr/bin/$runtime_rel"
[ -x "$stage/usr/bin/kirisame-library" ] || { echo 'kirisame-library missing from the install tree' >&2; exit 1; }
mv "$stage/usr/bin/kirisame-library" "$runtime/kirisame-library"
cat > "$stage/usr/bin/kirisame-library" <<EOF
#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Installed launcher for the GTK4 library front end.  The bundled GTK stack
# finds its image loaders, schemas and icon theme relative to the private
# runtime directory.  GIO modules are deliberately left to the system so that
# gvfs and the other desktop modules stay available to the file chooser.
script_dir=\$(CDPATH= cd -- "\$(dirname -- "\$0")" && pwd) || exit 1
runtime_dir=\$(CDPATH= cd -- "\$script_dir/$runtime_rel" && pwd -P) || exit 1
[ -f "\$runtime_dir/lib/pixbuf-loaders.cache" ] && export GDK_PIXBUF_MODULE_FILE="\$runtime_dir/lib/pixbuf-loaders.cache"
export XDG_DATA_DIRS="\$runtime_dir/share:\${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
exec "\$runtime_dir/kirisame-library" "\$@"
EOF
chmod 0755 "$stage/usr/bin/kirisame-library"
data="$runtime/share"
for theme in Adwaita hicolor; do
  if [ -d "$stage/usr/share/icons/$theme" ]; then
    mkdir -p "$data/icons"
    mv "$stage/usr/share/icons/$theme" "$data/icons/$theme"
  fi
done
# Kirisame's own icons (installed by CMake) stay where desktops look for them.
for icon in kirisame-library.png kirisame.png; do
  if [ -f "$data/icons/hicolor/256x256/apps/$icon" ]; then
    mkdir -p "$stage/usr/share/icons/hicolor/256x256/apps"
    mv "$data/icons/hicolor/256x256/apps/$icon" "$stage/usr/share/icons/hicolor/256x256/apps/"
  fi
done
if [ -d "$stage/usr/share/glib-2.0/schemas" ]; then
  mkdir -p "$data/glib-2.0"
  mv "$stage/usr/share/glib-2.0/schemas" "$data/glib-2.0/schemas"
  rmdir "$stage/usr/share/glib-2.0" 2>/dev/null || true
fi
# gdk-pixbuf follows only absolute module paths.  An installed package has a
# fixed location, so the loader cache is written here with the installed
# paths; the AppImage cannot ship one because its mount point changes.
rm -f "$runtime/lib/pixbuf-loaders.cache"
if [ -x "$runtime/lib/gdk-pixbuf-query-loaders" ]; then
  modules=("$runtime"/lib/pixbuf-loaders/*.so)
  if [ -e "${modules[0]}" ]; then
    install_lib="/usr/$(cd "$stage/usr" && echo lib*/kirisame)/lib"
    names=()
    for module in "${modules[@]}"; do names+=("pixbuf-loaders/${module##*/}"); done
    (cd "$runtime/lib" && env -u LD_LIBRARY_PATH LD_LIBRARY_PATH="$runtime/lib" \
       ./gdk-pixbuf-query-loaders "${names[@]}") \
      | sed -E "s|^\".*/lib/pixbuf-loaders/|\"$install_lib/pixbuf-loaders/|" > "$runtime/lib/pixbuf-loaders.cache"
  fi
fi
find "$stage/usr" -type d -exec chmod 0755 {} +

installed_kb="$(du -sk "$stage/usr" | cut -f1)"
cat > "$stage/DEBIAN/control" <<EOF
Package: kirisame
Version: $version
Section: games
Priority: optional
Architecture: amd64
Maintainer: $maintainer
Installed-Size: $installed_kb
Depends: libc6 (>= $glibc), libgl1, libopengl0, libegl1, libgles2
Recommends: libgtk-3-0, xdg-desktop-portal
Homepage: https://github.com/pigyee/Kirisame
Description: KiriKiri2/KiriKiriZ visual novel player and library for Linux
 Kirisame runs games made with the KiriKiri (T Visual Presenter) engine.
 It reuses the Kirikiroid2 engine, TJS2, Cocos UI, sound, video and plugin
 code, with a GTK4 game library front end (VNDB metadata, playtime stats,
 WebDAV cloud saves), and ships the onsyuri engine for ONScripter (ONS)
 games.  The package carries its own runtime libraries under
 /usr/lib/kirisame and uses the host glibc and graphics driver stack.
EOF
cat > "$stage/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
exit 0
EOF
cp "$stage/DEBIAN/postinst" "$stage/DEBIAN/postrm"
chmod 0755 "$stage/DEBIAN/postinst" "$stage/DEBIAN/postrm"

deb="$OUT/kirisame_${version}_amd64.deb"
rm -f "$deb"
dpkg-deb --root-owner-group -Zxz --build "$stage" "$deb"
rm -rf "$stage"
dpkg-deb --info "$deb" >/dev/null
dpkg-deb --contents "$deb" | grep './usr/bin/kirisame$' >/dev/null || { echo 'deb lacks /usr/bin/kirisame' >&2; exit 1; }
(cd "$OUT" && sha256sum "$(basename "$deb")" >> SHA256SUMS)
printf 'deb: %s\n' "$deb"
