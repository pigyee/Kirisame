#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Fetches what the public Kirikiroid2 tree does not contain (see docs/linux-port.md):
#   - cocos2d-x 3.17.2 + its prebuilt external/ libraries (what download-deps.py does)
#   - p7zip 16.02 (LZMA SDK C code for "7zip/C/7z.h"), with the older 7z API
#     files Kirikiroid2 was written for (third_party/patches/p7zip, from Kirikiroid2Yuri)
#   - unrarsrc 6.0.7, unless the system has libunrar headers
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TP="${KR2_THIRD_PARTY:-$ROOT/third_party}"
DL="$TP/downloads"
mkdir -p "$DL"

fetch() { # url output expected-sha256
  if [ ! -s "$2" ]; then
    echo "fetch: $1"
    curl -fL --retry 3 -o "$2.part" "$1"
    mv "$2.part" "$2"
  fi
  if ! echo "$3  $2" | sha256sum -c --status; then
    echo "dependency checksum mismatch: $2; remove the cached file and retry" >&2
    return 1
  fi
}

COCOS_TAG=cocos2d-x-3.17.2
if [ ! -f "$TP/cocos2d-x/cocos/cocos2d.h" ]; then
  fetch "https://github.com/cocos2d/cocos2d-x/archive/refs/tags/$COCOS_TAG.tar.gz" "$DL/$COCOS_TAG.tar.gz" "f4be12d1637ffd1b9ee5fe0f8072a7681ec709127e942cfaa8d3f13285bac6de"
  rm -rf "$TP/cocos2d-x" "$TP/cocos2d-x-$COCOS_TAG"
  tar --no-same-owner -xzf "$DL/$COCOS_TAG.tar.gz" -C "$TP"
  mv "$TP/cocos2d-x-$COCOS_TAG" "$TP/cocos2d-x"
fi
if [ ! -f "$TP/cocos2d-x/external/.kr2-deps-done" ]; then
  ver="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$TP/cocos2d-x/external/config.json")"
  [ "$ver" = v3-deps-158 ] || { echo "unexpected Cocos external version: $ver" >&2; exit 1; }
  fetch "https://github.com/cocos2d/cocos2d-x-3rd-party-libs-bin/archive/$ver.zip" "$DL/cocos2d-x-external-$ver.zip" "d591197016ff6f16fb8fff07b13bc7cb381efbe9a177ea9a0c4089c303139757"
  tmp="$(mktemp -d "$DL/.external.XXXXXX")"
  unzip -q "$DL/cocos2d-x-external-$ver.zip" -d "$tmp"
  cp -a "$tmp"/cocos2d-x-3rd-party-libs-bin-*/. "$TP/cocos2d-x/external/"
  rm -rf "$tmp"
  touch "$TP/cocos2d-x/external/.kr2-deps-done"
fi

# blend2d (Zlib licence) for layerExDraw.dll, pinned to the revision the KrKr2
# emulator uses (vcpkg port blend2d 2025-03-08). Built statically, no JIT.
BLEND2D_REF=d2027ebfd6aaf53b190b6b3b497425fc85f14251
if [ "${KR2_WITH_BLEND2D:-1}" = 1 ] && [ ! -f "$TP/blend2d/src/blend2d.h" ]; then
  fetch "https://github.com/blend2d/blend2d/archive/$BLEND2D_REF.tar.gz" "$DL/blend2d-$BLEND2D_REF.tar.gz" "70d8d801b12491d119ed285f95c4ee0d1b6dff4dd41bb846d9fb1e8dcd8412c9"
  rm -rf "$TP/blend2d" "$TP/blend2d-$BLEND2D_REF"
  tar --no-same-owner -xzf "$DL/blend2d-$BLEND2D_REF.tar.gz" -C "$TP"
  mv "$TP/blend2d-$BLEND2D_REF" "$TP/blend2d"
fi
# [kirisame] blend2d pinned revision vs glibc >= 2.42: glibc removed the *64
# LFS64 API names (plain names are always 64-bit there), which leaves
# BL_FILE64_API undefined and filesystem.cpp uncompilable.  Patch it to map to
# the plain names on new glibc, idempotently (also applied to existing trees).
if [ -f "$TP/blend2d/src/blend2d/api-build_p.h" ] && \
   ! grep -q "__GLIBC_PREREQ(2, 42)" "$TP/blend2d/src/blend2d/api-build_p.h"; then
  python3 - "$TP/blend2d/src/blend2d/api-build_p.h" <<'PY'
import sys
path = sys.argv[1]
s = open(path).read()
old = """#if !defined(_WIN32) && !defined(_LARGEFILE64_SOURCE)
  #define _LARGEFILE64_SOURCE 1

  // These OSes use 64-bit offsets by default.
  #if defined(__APPLE__    ) || \\"""
new = """#if !defined(_WIN32)
  #if !defined(_LARGEFILE64_SOURCE)
    #define _LARGEFILE64_SOURCE 1
  #endif

  // These OSes use 64-bit offsets by default.  [kirisame] glibc >= 2.42
  // removed the *64 LFS64 API names entirely (plain names are always 64-bit
  // there), so they map to the plain names too.
  #if (defined(__GLIBC__) && __GLIBC_PREREQ(2, 42)) || \\
      defined(__APPLE__    ) || \\"""
if old not in s:
    raise SystemExit("blend2d api-build_p.h pattern drifted; update fetch-thirdparty.sh")
open(path, "w").write(s.replace(old, new, 1))
PY
fi

# OnscripterYuri (GPL-2.0): ONScripter engine fork used by Kirisame for
# ONS-engine games.  Built as the `onsyuri` executable by the root CMake.
ONSYURI_SHA=c8d053c1af1e80900974ee184d645b1bdf03bc74
if [ ! -f "$TP/onsyuri/CMakeLists.txt" ]; then
  fetch "https://github.com/YuriSizuku/OnscripterYuri/archive/$ONSYURI_SHA.tar.gz" "$DL/onsyuri-$ONSYURI_SHA.tar.gz" "02c0f0afb452a78a033641ebba5f1301126e1440f1f7b04bc62e1e71f9094b04"
  rm -rf "$TP/onsyuri" "$TP/onsyuri-$ONSYURI_SHA"
  tar --no-same-owner -xzf "$DL/onsyuri-$ONSYURI_SHA.tar.gz" -C "$TP"
  mv "$TP/OnscripterYuri-$ONSYURI_SHA" "$TP/onsyuri"
fi

if [ ! -f "$TP/7zip/C/7z.h" ]; then
  fetch "https://downloads.sourceforge.net/project/p7zip/p7zip/16.02/p7zip_16.02_src_all.tar.bz2" "$DL/p7zip_16.02_src_all.tar.bz2" "5eb20ac0e2944f6cb9c2d51dd6c4518941c185347d4089ea89087ffdd6e2341f" \
    || { rm -f "$DL/p7zip_16.02_src_all.tar.bz2.part"; fetch "https://master.dl.sourceforge.net/project/p7zip/p7zip/16.02/p7zip_16.02_src_all.tar.bz2" "$DL/p7zip_16.02_src_all.tar.bz2" "5eb20ac0e2944f6cb9c2d51dd6c4518941c185347d4089ea89087ffdd6e2341f"; }
  rm -rf "$TP/7zip" "$TP/p7zip_16.02"
  tar --no-same-owner -xjf "$DL/p7zip_16.02_src_all.tar.bz2" -C "$TP"
  mv "$TP/p7zip_16.02" "$TP/7zip"
  # Keep the patch files in a source-deliverable path. The historical
  # third_party/ location is excluded from source packages and may be absent
  # in clean CI checkouts made from those packages.
  p7zip_patch_dir="$ROOT/platform/linux/compat/p7zip"
  if [ ! -d "$p7zip_patch_dir" ]; then
    p7zip_patch_dir="$ROOT/third_party/patches/p7zip"
  fi
  compgen -G "$p7zip_patch_dir/*" >/dev/null || {
    echo "missing p7zip compatibility files: $p7zip_patch_dir" >&2
    exit 1
  }
  cp "$p7zip_patch_dir/"* "$TP/7zip/C/"
fi

if [ ! -f /usr/include/unrar/dll.hpp ] && [ ! -f "$TP/unrar/dll.hpp" ]; then
  fetch "https://www.rarlab.com/rar/unrarsrc-6.0.7.tar.gz" "$DL/unrarsrc-6.0.7.tar.gz" "a7029942006cbcced3f3b7322ec197683f8e7be408972ca08099b196c038f518"
  tar --no-same-owner -xzf "$DL/unrarsrc-6.0.7.tar.gz" -C "$TP"   # -> unrar/
fi

echo "third-party sources ready in $TP"
