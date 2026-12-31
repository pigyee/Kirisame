#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Build an RPM from the staged CMake install tree.
#
#   ./packaging/package-rpm.sh
#
# Output: dist/kirisame-<version>-<release>.x86_64.rpm
# Requires rpmbuild (Fedora/RHEL: rpm-build; Arch: rpm-tools).
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUILD="${BUILD_DIR:-$ROOT/build/linux}"
OUT="${KR2_PACKAGE_DIR:-$ROOT/dist}"
STAGE="$OUT/pkgroot"
VERSION="${KR2_PKG_VERSION:-$(sed -n 's/^project(kirisame VERSION \([0-9.]*\).*/\1/p' "$ROOT/CMakeLists.txt")}"
RELEASE="${KR2_PKG_RELEASE:-1}"

command -v rpmbuild >/dev/null || {
  echo "missing tool: rpmbuild (install rpm-build / rpm-tools)" >&2; exit 1;
}
[ -f "$BUILD/build.ninja" ] || [ -f "$BUILD/Makefile" ] || {
  echo "build directory not configured: $BUILD (run scripts/linux/build.sh first)" >&2; exit 1;
}

# Stage the canonical install tree.
rm -rf "$STAGE"
mkdir -p "$STAGE"
DESTDIR="$STAGE" cmake --install "$BUILD" --prefix /usr >/dev/null

# Sanity check.
for f in usr/bin/kirisame usr/bin/kirisame-library usr/lib/kirisame/kirisame; do
  [ -e "$STAGE/$f" ] || { echo "staged tree is missing $f" >&2; exit 1; }
done

W="$OUT/pkg-rpm"
rm -rf "$W"
mkdir -p "$W"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
tar -C "$STAGE" -czf "$W/SOURCES/kirisame-$VERSION.tar.gz" .

cat > "$W/SPECS/kirisame.spec" <<EOF
Name:           kirisame
Version:        $VERSION
Release:        $RELEASE%{?dist}
Summary:        KiriKiri2/KiriKiriZ visual novel player and library for Linux
License:        AGPL-3.0-only and BSD-style
URL:            https://github.com/pigyee/Kirisame
Source0:        %{name}-%{version}.tar.gz
BuildArch:      x86_64
Requires:       glibc
Requires:       libglvnd-glx
Requires:       libglvnd-opengl
Requires:       libglvnd-egl
Requires:       libglvnd-gles

%description
Kirisame runs games made with the KiriKiri (T Visual Presenter) engine and
ships the onsyuri engine for ONScripter games and a GTK4 game library front
end with VNDB metadata, playtime statistics and WebDAV cloud saves.  The
package carries its own runtime libraries under /usr/lib/kirisame and uses
the host glibc and graphics stack.

%prep
%setup -c

%install
mkdir -p %{buildroot}
cp -a pkgroot/. %{buildroot}/

%files
%{_bindir}/kirisame
%{_bindir}/kirisame-library
%{_libdir}/kirisame/
%{_datadir}/applications/kirisame.desktop
%{_datadir}/icons/hicolor/256x256/apps/kirisame.png

%changelog
EOF

rpmbuild -bb --define "_topdir $W" --define "_rpmdir $OUT" "$W/SPECS/kirisame.spec"
printf 'rpm: %s\n' "$(find "$OUT" -name 'kirisame-*.x86_64.rpm' -newer "$W/SPECS/kirisame.spec" | head -1)"
