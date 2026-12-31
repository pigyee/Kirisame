#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Package the engine built by the root CMake project as an AppImage.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUILD="${BUILD_DIR:-$ROOT/build/linux}"
OUT="${KR2_PACKAGE_DIR:-$ROOT/dist}"
APPDIR="$OUT/kirisame.AppDir"
APPIMAGETOOL="${APPIMAGETOOL:-appimagetool}"
for tool in cmake python3 patchelf ldd; do
  command -v "$tool" >/dev/null || { echo "missing packaging tool: $tool" >&2; exit 1; }
done

# Bring the build tree up to date with the current sources — cmake --install
# only packages what has ALREADY been compiled, so skipping this ships stale
# binaries when sources changed since the last build.
if [ -f "$BUILD/CMakeCache.txt" ]; then
  jobs="${KR2_BUILD_JOBS:-$(nproc 2>/dev/null || echo 4)}"
  echo "incremental build (${jobs} jobs)..."
  cmake --build "$BUILD" --parallel "$jobs"
fi
[ "$(uname -m)" = x86_64 ] || { echo 'this package targets x86_64' >&2; exit 1; }
[ -f "$BUILD/libkrkr2core.a" ] && [ -f "$BUILD/libkrkr2plugin.a" ] || {
  echo 'build the engine and plugins with scripts/linux/build.sh first' >&2; exit 1;
}
[ ! -e "$APPDIR" ] || { echo "AppDir already exists: $APPDIR (choose a new KR2_PACKAGE_DIR)" >&2; exit 1; }
mkdir -p "$OUT"
cmake --install "$BUILD" --prefix "$APPDIR/usr"
runtime="$(python3 - "$APPDIR" <<'PY'
from pathlib import Path
import sys
items = list(Path(sys.argv[1]).glob('usr/lib*/**/kirisame/kirisame'))
if len(items) != 1:
    raise SystemExit('expected exactly one installed engine')
print(items[0].parent.resolve())
PY
)"
[ -s "$runtime/Resources/DroidSansFallback.ttf" ] || { echo 'CJK font missing' >&2; exit 1; }
[ -s "$runtime/Resources/default.cur" ] || { echo 'default cursor missing' >&2; exit 1; }
"$BUILD/kr2_check_resources" "$runtime/Resources/DroidSansFallback.ttf" "$runtime/Resources/default.cur"
[ -f "$runtime/Resources/res/ui/MainFileSelector.csb" ] || { echo 'compiled Cocos UI missing' >&2; exit 1; }
library_bin="$APPDIR/usr/bin/kirisame-library"
[ -f "$library_bin" ] || { echo 'kirisame-library missing from the install tree' >&2; exit 1; }
# Bundle the engine closure, the library app's GTK4 closure, the ONS engine
# (when built), and the GTK dlopen'd resources (schemas, pixbuf loaders,
# gio/im modules, icon themes).
ons_roots=()
if [ -x "$APPDIR/usr/bin/onsyuri" ]; then
  ons_roots=(--extra-root "$APPDIR/usr/bin/onsyuri")
else
  echo 'warning: onsyuri was not built; this package cannot run ONS games' >&2
fi
python3 "$ROOT/packaging/bundle-appimage-libs.py" "$runtime" \
  --appdir "$APPDIR" --extra-root "$library_bin" "${ons_roots[@]}" --gtk-app
# The library desktop entry is the primary face of the AppImage; the engine
# desktop file is already inside usr/share/applications via CMake install.
cp "$ROOT/library/kirisame-library.desktop.in" "$APPDIR/kirisame-library.desktop"
cp "$ROOT/resources/icons/kirisame.png" "$APPDIR/kirisame-library.png"
ln -s kirisame-library.png "$APPDIR/.DirIcon"
cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
appdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd) || exit 1
# GTK dlopen'd resources live next to the bundled libraries inside the engine
# runtime dir (the exact multiarch path varies).
runtime_dir=$(dirname "$(find "$appdir/usr/lib" -name bundled-libraries.json 2>/dev/null | head -1)" 2>/dev/null)
if [ -n "$runtime_dir" ]; then
  # Only select what the bundle really carries: a variable naming a missing
  # file would hide the host's own modules.
  [ -d "$runtime_dir/lib/gio-modules" ] && export GIO_MODULE_DIR="$runtime_dir/lib/gio-modules"
  # gdk-pixbuf follows only absolute module paths and the mount point changes
  # on every start, so the loader cache is written here with the bundled tool.
  if [ -x "$runtime_dir/lib/gdk-pixbuf-query-loaders" ]; then
    gdk_cache="${XDG_RUNTIME_DIR:-/tmp}/kirisame-pixbuf-$(id -u).cache"
    if env -u LD_LIBRARY_PATH "$runtime_dir/lib/gdk-pixbuf-query-loaders" "$runtime_dir"/lib/pixbuf-loaders/*.so > "$gdk_cache" 2>/dev/null; then
      export GDK_PIXBUF_MODULE_FILE="$gdk_cache"
    else
      rm -f "$gdk_cache"
    fi
  fi
  if [ -f "$runtime_dir/lib/gtk4-immodules.cache" ]; then
    export GTK_IM_MODULE_FILE="$runtime_dir/lib/gtk4-immodules.cache"
  fi
fi
export XDG_DATA_DIRS="$appdir/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
# Engine passthrough: engine flags and game paths go straight to the player,
# everything else opens the library.
case "$1" in
  --help|--fullscreen|--size=*) exec "$appdir/usr/bin/kirisame" "$@" ;;
esac
if [ -n "$1" ] && [ -e "$1" ]; then
  exec "$appdir/usr/bin/kirisame" "$@"
fi
exec "$appdir/usr/bin/kirisame-library" "$@"
EOF
chmod +x "$APPDIR/AppRun"
mkdir -p "$APPDIR/usr/share/doc/kirisame"
cp "$ROOT/LICENSE" "$APPDIR/usr/share/doc/kirisame/LICENSE"
cp "$ROOT/LICENSE-AGPL-3.0" "$ROOT/LICENSING.md" "$ROOT/README.md" "$APPDIR/usr/share/doc/kirisame/"
cp "$ROOT/engine/krkr/compat/VORBIS-COPYING" "$APPDIR/usr/share/doc/kirisame/VORBIS-COPYING"
mkdir -p "$APPDIR/usr/share/doc/kirisame/docs"
cp "$ROOT"/docs/*.md "$APPDIR/usr/share/doc/kirisame/docs/"
mkdir -p "$APPDIR/usr/share/doc/kirisame/tools"
cp "$ROOT"/tools/xp3-* "$ROOT/tools/README.md" "$APPDIR/usr/share/doc/kirisame/tools/"
# onsyuri (GPL-2.0) ships its own license next to the AGPL ones.
for dir in "$ROOT/third_party/cocos2d-x" "$ROOT/third_party/unrar" "$ROOT/third_party/7zip" "$ROOT/third_party/ffmpeg-4.4.5-git" "${KR2_THIRD_PARTY:-$ROOT/third_party}/onsyuri"; do
  [ -d "$dir" ] || continue
  dest="$APPDIR/usr/share/doc/kirisame/$(basename "$dir")"
  mkdir -p "$dest"
  find "$dir" -maxdepth 1 -type f \( -iname '*license*' -o -iname '*copying*' \) -exec cp -t "$dest" {} +
done
# Keep distribution notices inside our namespace: the same usr/ tree is also
# installed by the .deb and must not claim files owned by other packages.
python3 "$ROOT/packaging/copy-distro-notices.py" "${KR2_SYSROOT:-/}" "$APPDIR"
env -u LD_LIBRARY_PATH "$APPDIR/AppRun" --help > "$OUT/engine-help.txt"
grep -q -- '--size=WIDTHxHEIGHT' "$OUT/engine-help.txt"
args=(--no-appstream --mksquashfs-opt -processors --mksquashfs-opt "${KR2_PACKAGE_JOBS:-2}")
[ -z "${APPIMAGE_RUNTIME_FILE:-}" ] || args+=(--runtime-file "$APPIMAGE_RUNTIME_FILE")
ARCH=x86_64 "$APPIMAGETOOL" "${args[@]}" "$APPDIR" "$OUT/kirisame-x86_64.AppImage"
# appimagetool has emitted mode 0644 in some runner images.  The smoke test
# executes the artifact directly, so make the contract explicit and fail in
# the packaging job if the mode is lost again.
chmod 0755 "$OUT/kirisame-x86_64.AppImage"
[ -x "$OUT/kirisame-x86_64.AppImage" ] || {
  echo 'packaged AppImage is not executable' >&2
  exit 1
}
(cd "$OUT" && sha256sum kirisame-x86_64.AppImage > SHA256SUMS)
printf 'AppImage: %s\n' "$OUT/kirisame-x86_64.AppImage"
