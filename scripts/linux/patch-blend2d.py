#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# Idempotent blend2d patch for glibc >= 2.42: the *64 LFS64 API names were
# removed there, which leaves BL_FILE64_API undefined and filesystem.cpp
# uncompilable.  Maps the guard to the plain names on new glibc.
#
# Used by fetch-thirdparty.sh for local builds and by the Flathub manifest
# build-commands (the Flathub build sandbox has no network, so
# fetch-thirdparty.sh cannot run there and fetches nothing).
import sys

path = sys.argv[1]
s = open(path).read()
if "__GLIBC_PREREQ(2, 42)" in s:
    raise SystemExit(0)  # already patched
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
    raise SystemExit("blend2d api-build_p.h pattern drifted; update patch-blend2d.py")
open(path, "w").write(s.replace(old, new, 1))
