#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Build dependencies on Arch Linux / CachyOS (pacman package names).
# Engine deps mirror scripts/linux/install-deps-debian.sh; the GTK4 library
# app needs gtk4/libadwaita/libxml2/rapidjson, packaging needs patchelf.
# System FFmpeg is 5+ on Arch, so scripts/linux/build.sh compiles its private
# FFmpeg 4.4.5 automatically (KR2_BUNDLE_FFMPEG=ON); no AUR package needed.
set -euo pipefail
privilege=()
if [ "$(id -u)" != 0 ]; then privilege=(sudo); fi
pkgs=(
  base-devel cmake ninja pkgconf python3 git curl unzip bzip2 xz nasm patchelf
  # cocos2d-x 3.17.2
  libx11 libglu glew libxi libzip libpng curl fontconfig sqlite
  # Kirikiroid2 core
  sdl2 openal libvorbis libogg opus libopusfile oniguruma
  # onsyuri (ONS engine, engine/ons/CMakeLists.txt); Arch's lua package has liblua.so
  sdl2_ttf sdl2_image sdl2_mixer lua
  libarchive lz4 opencv libjpeg-turbo libwebp zlib bzip2 freetype2
  # kirisame-library (GTK4 front end)
  gtk4 libadwaita libxml2 rapidjson
)
"${privilege[@]}" pacman -S --needed "${pkgs[@]}"
