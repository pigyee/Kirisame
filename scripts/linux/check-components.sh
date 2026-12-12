#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Exercises fixes that need no Cocos/FFmpeg development installation.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUT="${KR2_COMPONENT_BUILD_DIR:-$ROOT/build/tests/port-components}"
mkdir -p "$OUT"
for script in "$ROOT"/scripts/linux/*.sh; do bash -n "$script"; done
python3 -m py_compile "$ROOT/scripts/linux/patch-cocos2dx.py"
"${CXX:-g++}" -std=c++14 -g -O1 -fsanitize=address,undefined -fno-omit-frame-pointer \
  -I "$ROOT/engine/krkr/core/environ" -I "$ROOT/engine/krkr/core/tjs2" -I "$ROOT/engine/krkr/compat" \
  "$ROOT/tests/linux/port_components.cpp" -o "$OUT/port_components"
"$OUT/port_components"
echo 'allocator and tVectorList regressions passed (ASan/UBSan)'
"${CXX:-g++}" -std=c++14 -O2 \
  -I "$ROOT/engine/krkr/compat" -I "$ROOT/engine/krkr/core/tjs2" \
  -I "$ROOT/engine/krkr/core/visual" -I "$ROOT/engine/krkr/core/visual/gl" \
  "$ROOT/engine/krkr/core/visual/tvpgl.cpp" "$ROOT/engine/krkr/core/visual/gl/blend_function.cpp" \
  "$ROOT/tests/linux/tvpgl_components.cpp" -o "$OUT/tvpgl_components"
"$OUT/tvpgl_components"

python3 "$ROOT/tests/linux/tool_regressions.py"
