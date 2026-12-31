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
# CI passes ON so that a missing dependency fails the build instead of
# silently shipping a package that cannot run ONS games.
option(KR2_ONSYURI_REQUIRED "Fail configure instead of skipping when onsyuri cannot be built" OFF)
if(NOT KR2_WITH_ONSYURI)
  return()
endif()

find_package(PkgConfig QUIET)
# lua via pkg-config (distro lua.pc) or FindLua (static liblua.a, flatpak).
pkg_check_modules(KR2_ONS QUIET SDL2_ttf SDL2_image SDL2_mixer)
pkg_check_modules(KR2_ONS_LUA QUIET lua)
find_package(Lua QUIET)
set(KR2_ONSYURI_HINT
    "Debian/Ubuntu: libsdl2-ttf-dev libsdl2-image-dev libsdl2-mixer-dev liblua5.4-dev; "
    "Arch: sdl2_ttf sdl2_image sdl2_mixer lua")
set(KR2_ONSYURI_MISSING "")
if(NOT KR2_ONS_FOUND)
  string(APPEND KR2_ONSYURI_MISSING " SDL2_ttf/SDL2_image/SDL2_mixer")
endif()
if(NOT KR2_ONS_LUA_FOUND AND NOT LUA_FOUND)
  string(APPEND KR2_ONSYURI_MISSING " lua")
endif()
if(NOT EXISTS "${KR2_THIRD_PARTY}/onsyuri/CMakeLists.txt")
  string(APPEND KR2_ONSYURI_MISSING
         " ${KR2_THIRD_PARTY}/onsyuri (run scripts/linux/fetch-thirdparty.sh)")
endif()

if(NOT KR2_ONSYURI_MISSING)
  # 上游 Linux 链接行把 Lua 写成裸库名 `lua`（即 -llua），而 Debian/Ubuntu 只提供带
  # 版本号的 liblua5.4.so 和 lua5.4.pc，没有 liblua.so。FindLua 认得这些带版本的
  # 名字；这里把它找到的库登记成名为 `lua` 的导入目标：target_link_libraries()
  # 会先解析同名目标，找不到才退回 -l<名字>，于是上游那一行在两类发行版上都能用，
  # 不必修改 third_party 里的源码。
  #
  # Upstream's Linux link line names Lua as the bare library `lua` (-llua),
  # but Debian/Ubuntu ship only the versioned liblua5.4.so and lua5.4.pc.
  # FindLua knows those names; register what it found as an imported target
  # called `lua`: target_link_libraries() resolves targets before falling
  # back to -l<name>, so upstream's line works on both kinds of distributions
  # without touching the third-party tree.
  if(NOT TARGET lua)
    add_library(lua SHARED IMPORTED)
    set_target_properties(lua PROPERTIES
      IMPORTED_LOCATION "${LUA_LIBRARY}"
      INTERFACE_INCLUDE_DIRECTORIES "${LUA_INCLUDE_DIR}")
  endif()
  # The kirisame target is already defined by the parent scope, so the
  # subdirectory's CMAKE_CXX_STANDARD 11 reset does not affect it.
  add_subdirectory("${KR2_THIRD_PARTY}/onsyuri" "${CMAKE_BINARY_DIR}/onsyuri")
  message(STATUS "onsyuri (ONScripter-yuri) engine enabled")
elseif(KR2_ONSYURI_REQUIRED)
  message(FATAL_ERROR
    "onsyuri (ONS engine) is required but cannot be built; missing:${KR2_ONSYURI_MISSING}. "
    "Install ${KR2_ONSYURI_HINT}, "
    "or configure with -DKR2_ONSYURI_REQUIRED=OFF to package without the ONS engine.")
else()
  message(WARNING
    "onsyuri (ONS engine) skipped; missing:${KR2_ONSYURI_MISSING}. "
    "The package will not be able to run ONS games. "
    "Install ${KR2_ONSYURI_HINT}.")
endif()

include(GNUInstallDirs)
if(TARGET onsyuri)
  install(PROGRAMS "$<TARGET_FILE:onsyuri>" DESTINATION "${CMAKE_INSTALL_BINDIR}" RENAME onsyuri)
endif()
