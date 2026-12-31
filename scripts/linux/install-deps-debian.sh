#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Build dependencies on Debian/Ubuntu (tested package names: Ubuntu 22.04 and 24.04).
# kirisame-library itself needs GTK 4.12 / libadwaita 1.5, i.e. Ubuntu 24.04+.
set -euo pipefail
privilege=()
if [ "$(id -u)" != 0 ]; then privilege=(sudo); fi
"${privilege[@]}" apt-get update
have() { apt-cache show "$1" >/dev/null 2>&1; }
pick() { for p in "$@"; do if have "$p"; then echo "$p"; return; fi; done; }
pkgs=(build-essential cmake ninja-build pkg-config python3 git curl unzip bzip2 xz-utils nasm
  # cocos2d-x 3.17.2 (its build/install-deps-linux.sh)
  libx11-dev libxmu-dev libglu1-mesa-dev libgl2ps-dev libxi-dev libzip-dev libpng-dev
  libcurl4-gnutls-dev libfontconfig1-dev libsqlite3-dev libglew-dev libssl-dev libgtk-3-dev xorg-dev
  # Kirikiroid2 core (engine/krkr/core/Android.mk)
  libsdl2-dev libopenal-dev libvorbis-dev libogg-dev libopus-dev libopusfile-dev libonig-dev
  libarchive-dev liblz4-dev libopencv-dev libturbojpeg0-dev libwebp-dev zlib1g-dev libbz2-dev
  libavformat-dev libavcodec-dev libavutil-dev libswscale-dev libswresample-dev libavfilter-dev
  # onsyuri (ONS engine, engine/ons/CMakeLists.txt). Debian names its Lua
  # liblua5.4; FindLua finds that name and the CMake file maps it to upstream's `lua`.
  libsdl2-ttf-dev libsdl2-image-dev libsdl2-mixer-dev liblua5.4-dev
  fonts-noto-cjk fonts-droid-fallback xvfb mesa-utils libxtst6
  # kirisame-library (GTK4 game library front end)
  libgtk-4-dev libadwaita-1-dev libxml2-dev rapidjson-dev
  # packaging (bundle-appimage-libs.py / package-appimage.sh)
  patchelf)
pkgs+=("$(pick libjpeg-turbo8-dev libjpeg62-turbo-dev libjpeg-dev)")
pkgs+=("$(pick libfreetype-dev libfreetype6-dev)")
# unrar lives in multiverse/non-free; without it fetch-thirdparty.sh builds unrarsrc
if have libunrar-headers; then pkgs+=(libunrar-headers "$(pick libunrar5t64 libunrar5)"); fi
"${privilege[@]}" apt-get install -y "${pkgs[@]}"
