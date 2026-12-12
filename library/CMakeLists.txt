# SPDX-License-Identifier: AGPL-3.0-only
# 用 cargo 构建 Rust 版的游戏库前端 kirisame-library。
#
# 默认构建的仍是 cpp/ 里的 C++ 版（见根 CMakeLists.txt 的 KR2_LIBRARY_IMPL）。
# 加上 -DKR2_LIBRARY_IMPL=rust 后由本文件顶替它，产物放在与 C++ 版相同的位置
# （<构建目录>/bin/kirisame-library），安装规则也相同，所以打包脚本不需要知道
# 用的是哪个实现。
#
# Builds the Rust implementation of the kirisame-library front end with cargo.
#
# The C++ implementation in cpp/ is still the default (see KR2_LIBRARY_IMPL in
# the root CMakeLists.txt). With -DKR2_LIBRARY_IMPL=rust this file takes its
# place and puts the binary where the C++ one would go
# (<build dir>/bin/kirisame-library) with the same install rules, so the
# packaging scripts do not need to know which implementation was built.

find_program(KR2_CARGO cargo)
if(NOT KR2_CARGO)
  message(FATAL_ERROR "cargo not found: it is required for KR2_LIBRARY_IMPL=rust (https://rustup.rs)")
endif()

# cargo 的构建目录。与 CMake 的构建目录分开，换 CMake 配置时缓存不会丢。
# cargo's own build directory. Kept apart from the CMake build tree so that
# reconfiguring CMake does not throw the cache away.
set(KR2_CARGO_TARGET_DIR "${CMAKE_BINARY_DIR}/library-rust" CACHE PATH "Target directory of cargo")

# Release 和 RelWithDebInfo 都用 cargo 的 release profile，其余用 debug。
# Both Release and RelWithDebInfo map to cargo's release profile; everything
# else uses debug.
if(CMAKE_BUILD_TYPE STREQUAL "Release" OR CMAKE_BUILD_TYPE STREQUAL "RelWithDebInfo")
  set(KR2_CARGO_PROFILE release)
  set(KR2_CARGO_PROFILE_FLAG --release)
else()
  set(KR2_CARGO_PROFILE debug)
  set(KR2_CARGO_PROFILE_FLAG)
endif()

set(KR2_CARGO_FLAGS "" CACHE STRING "Extra flags passed to every cargo invocation")

# 源码变化时才调用 cargo；cargo 自己还会再按内容判断要不要重新编译。
# cargo is only run when a source file changes; it then decides by content
# whether anything needs recompiling.
file(GLOB_RECURSE KR2_LIBRARY_SOURCES CONFIGURE_DEPENDS
  "${KR2_ROOT}/library/src/*.rs" "${KR2_ROOT}/library/ui/*.ui")
set(KR2_LIBRARY_OUTPUT "${CMAKE_BINARY_DIR}/bin/kirisame-library")
add_custom_command(
  OUTPUT "${KR2_LIBRARY_OUTPUT}"
  COMMAND ${CMAKE_COMMAND} -E env "CARGO_TARGET_DIR=${KR2_CARGO_TARGET_DIR}"
          "${KR2_CARGO}" build --locked ${KR2_CARGO_PROFILE_FLAG} ${KR2_CARGO_FLAGS}
          --manifest-path "${KR2_ROOT}/library/Cargo.toml"
  # copy_if_different：内容没变就不动输出文件，后续步骤不会白跑一遍。
  # copy_if_different: an unchanged binary is left alone, so later steps do not
  # rerun for nothing.
  COMMAND ${CMAKE_COMMAND} -E copy_if_different
          "${KR2_CARGO_TARGET_DIR}/${KR2_CARGO_PROFILE}/kirisame-library" "${KR2_LIBRARY_OUTPUT}"
  WORKING_DIRECTORY "${KR2_ROOT}/library"
  DEPENDS ${KR2_LIBRARY_SOURCES} "${KR2_ROOT}/library/Cargo.toml" "${KR2_ROOT}/library/Cargo.lock"
  COMMENT "Building kirisame-library (Rust) with cargo"
  VERBATIM)
add_custom_target(kirisame-library ALL DEPENDS "${KR2_LIBRARY_OUTPUT}")

# 单元测试与静态检查：默认不构建，按需运行
#   cmake --build <build-dir> --target kirisame-library-check
# Unit tests and static checks: not built by default; run on demand with
#   cmake --build <build-dir> --target kirisame-library-check
add_custom_target(kirisame-library-check
  COMMAND ${CMAKE_COMMAND} -E env "CARGO_TARGET_DIR=${KR2_CARGO_TARGET_DIR}"
          "${KR2_CARGO}" fmt --manifest-path "${KR2_ROOT}/library/Cargo.toml" --check
  COMMAND ${CMAKE_COMMAND} -E env "CARGO_TARGET_DIR=${KR2_CARGO_TARGET_DIR}"
          "${KR2_CARGO}" clippy --locked --manifest-path "${KR2_ROOT}/library/Cargo.toml"
          --all-targets -- -D warnings
  COMMAND ${CMAKE_COMMAND} -E env "CARGO_TARGET_DIR=${KR2_CARGO_TARGET_DIR}"
          "${KR2_CARGO}" test --locked --manifest-path "${KR2_ROOT}/library/Cargo.toml"
  WORKING_DIRECTORY "${KR2_ROOT}/library"
  COMMENT "Running cargo fmt --check, clippy and test for kirisame-library"
  VERBATIM)

# 与 cpp/CMakeLists.txt 相同的安装布局：程序、桌面入口和图标。
# Same install layout as cpp/CMakeLists.txt: binary, desktop entry and icon.
include(GNUInstallDirs)
install(PROGRAMS "${KR2_LIBRARY_OUTPUT}" DESTINATION "${CMAKE_INSTALL_BINDIR}")
configure_file("${KR2_ROOT}/library/kirisame-library.desktop.in"
               "${CMAKE_CURRENT_BINARY_DIR}/kirisame-library.desktop" @ONLY)
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/kirisame-library.desktop"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/applications")
install(FILES "${KR2_ROOT}/resources/icons/kirisame.png"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/256x256/apps"
        RENAME kirisame-library.png)
