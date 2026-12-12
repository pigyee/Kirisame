# SPDX-License-Identifier: AGPL-3.0-only
# ONS engine support (onsyuri).  See README.md next to this file.
#
# OnscripterYuri: ONScripter fork (GPL-2.0) built as a separate executable;
# the library app launches it for ONS-engine games detected by directory
# contents (nscript.dat / script.nss / arc.nsa).  Requires SDL2_ttf,
# SDL2_image, SDL2_mixer and lua.
#
# The sources are not part of this tree: scripts/linux/fetch-thirdparty.sh
# checks out the pinned revision into ${KR2_THIRD_PARTY}/onsyuri, whose own
# CMakeLists defines the `onsyuri` target.  This file only wires it into the
# Kirisame build (dependency detection, build directory, install).
option(KR2_WITH_ONSYURI "Build the bundled onsyuri (ONScripter-yuri) engine" ON)
if(NOT KR2_WITH_ONSYURI)
  return()
endif()

find_package(PkgConfig QUIET)
# lua via pkg-config (distro lua.pc) or FindLua (static liblua.a, flatpak).
pkg_check_modules(KR2_ONS QUIET SDL2_ttf SDL2_image SDL2_mixer)
pkg_check_modules(KR2_ONS_LUA QUIET lua)
find_package(Lua QUIET)
if(KR2_ONS_FOUND AND (KR2_ONS_LUA_FOUND OR LUA_FOUND) AND
   EXISTS "${KR2_THIRD_PARTY}/onsyuri/CMakeLists.txt")
  # The kirisame target is already defined by the parent scope, so the
  # subdirectory's CMAKE_CXX_STANDARD 11 reset does not affect it.
  add_subdirectory("${KR2_THIRD_PARTY}/onsyuri" "${CMAKE_BINARY_DIR}/onsyuri")
  message(STATUS "onsyuri (ONScripter-yuri) engine enabled")
else()
  message(STATUS "onsyuri disabled: SDL2_ttf/SDL2_image/SDL2_mixer/lua missing")
endif()

include(GNUInstallDirs)
if(TARGET onsyuri)
  install(PROGRAMS "$<TARGET_FILE:onsyuri>" DESTINATION "${CMAKE_INSTALL_BINDIR}" RENAME onsyuri)
endif()
