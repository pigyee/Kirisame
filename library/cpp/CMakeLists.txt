# SPDX-License-Identifier: AGPL-3.0-only
# The GTK4 game library front end (kirisame-library).  Independent from the
# engine: it launches build/linux/bin/kirisame as a subprocess.

find_package(PkgConfig REQUIRED)
# The floor is AdwDialog (libadwaita 1.5) and gtk_css_provider_load_from_string
# (GTK 4.12): state it here so older distributions such as Ubuntu 22.04 fail at
# configure time instead of deep inside the compile.
pkg_check_modules(KR2LIB REQUIRED IMPORTED_TARGET
  gtk4>=4.12
  libadwaita-1>=1.5
  libcurl
  sqlite3
  libxml-2.0)

find_package(Threads REQUIRED)

# rapidjson: prefer the copy fetched for cocos2d-x, fall back to system.
# cocos vendors it flat under external/json, so re-locate it under a "rapidjson"
# directory name for conventional #include paths.
set(KR2LIB_RAPIDJSON_INC "${CMAKE_CURRENT_BINARY_DIR}/rapidjson-inc")
if(EXISTS "${KR2_THIRD_PARTY}/cocos2d-x/external/json/document.h")
  file(MAKE_DIRECTORY "${KR2LIB_RAPIDJSON_INC}")
  execute_process(
    COMMAND ${CMAKE_COMMAND} -E copy_directory
            "${KR2_THIRD_PARTY}/cocos2d-x/external/json"
            "${KR2LIB_RAPIDJSON_INC}/rapidjson")
else()
  find_path(KR2LIB_SYSTEM_RAPIDJSON rapidjson/document.h)
  if(NOT KR2LIB_SYSTEM_RAPIDJSON)
    message(FATAL_ERROR "rapidjson not found: run scripts/linux/fetch-thirdparty.sh or install rapidjson")
  endif()
  file(MAKE_DIRECTORY "${KR2LIB_RAPIDJSON_INC}")
  execute_process(
    COMMAND ${CMAKE_COMMAND} -E copy_directory
            "${KR2LIB_SYSTEM_RAPIDJSON}/rapidjson"
            "${KR2LIB_RAPIDJSON_INC}/rapidjson")
endif()

set(KR2LIB_SOURCES
  main.cpp
  I18n.cpp
  Settings.cpp
  Database.cpp
  Http.cpp
  VndbClient.cpp
  WebDavClient.cpp
  CoverCache.cpp
  GameLauncher.cpp
  PlaytimeTracker.cpp
  SyncService.cpp
  UICommon.cpp
  AppWindow.cpp
  LibraryPage.cpp
  DetailPage.cpp
  StatsPage.cpp
  SettingsPage.cpp
  AddGameDialog.cpp
  VndbSearchDialog.cpp
  BatchImportDialog.cpp
  MetaSource.cpp
  TouchGalClient.cpp)

add_executable(kirisame-library ${KR2LIB_SOURCES})

# Headless WebDAV client integration test (pairs with
# tests/library/webdav-test-server.py).
add_executable(kr2lib-webdav-test
  ${KR2_ROOT}/tests/library/webdav_client_test.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/WebDavClient.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/Http.cpp)
set_target_properties(kr2lib-webdav-test PROPERTIES
  CXX_STANDARD 17 CXX_EXTENSIONS OFF
  RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")
target_compile_options(kr2lib-webdav-test PRIVATE -Wall)
target_include_directories(kr2lib-webdav-test PRIVATE ${CMAKE_CURRENT_SOURCE_DIR})
target_link_libraries(kr2lib-webdav-test PRIVATE PkgConfig::KR2LIB Threads::Threads)

# Headless launch/playtime test (needs a display; uses the dummy game).
add_executable(kr2lib-launch-test
  ${KR2_ROOT}/tests/library/launch_test.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/Database.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/GameLauncher.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/PlaytimeTracker.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/Settings.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/SyncService.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/Http.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/WebDavClient.cpp)
set_target_properties(kr2lib-launch-test PROPERTIES
  CXX_STANDARD 17 CXX_EXTENSIONS OFF
  RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")
target_compile_options(kr2lib-launch-test PRIVATE -Wall)
target_include_directories(kr2lib-launch-test PRIVATE
  ${CMAKE_CURRENT_SOURCE_DIR} ${KR2LIB_RAPIDJSON_INC})
target_link_libraries(kr2lib-launch-test PRIVATE PkgConfig::KR2LIB Threads::Threads)

# End-to-end tar sync test against a real WebDAV server:
#   kr2lib-sync-e2e-test <base-url> <user> <password> <workdir>
add_executable(kr2lib-sync-e2e-test
  ${KR2_ROOT}/tests/library/sync_e2e_test.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/Database.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/Settings.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/SyncService.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/Http.cpp
  ${CMAKE_CURRENT_SOURCE_DIR}/WebDavClient.cpp)
set_target_properties(kr2lib-sync-e2e-test PROPERTIES
  CXX_STANDARD 17 CXX_EXTENSIONS OFF
  RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")
target_compile_options(kr2lib-sync-e2e-test PRIVATE -Wall)
target_include_directories(kr2lib-sync-e2e-test PRIVATE
  ${CMAKE_CURRENT_SOURCE_DIR} ${KR2LIB_RAPIDJSON_INC})
target_link_libraries(kr2lib-sync-e2e-test PRIVATE PkgConfig::KR2LIB Threads::Threads)
set_target_properties(kirisame-library PROPERTIES
  CXX_STANDARD 17 CXX_EXTENSIONS OFF
  RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")
target_compile_options(kirisame-library PRIVATE -Wall -Wextra)
target_include_directories(kirisame-library PRIVATE
  ${CMAKE_CURRENT_SOURCE_DIR}
  ${KR2LIB_RAPIDJSON_INC})
target_link_libraries(kirisame-library PRIVATE
  PkgConfig::KR2LIB
  Threads::Threads)

# Desktop entry for the library (the engine keeps kirisame.desktop).
include(GNUInstallDirs)
install(TARGETS kirisame-library RUNTIME DESTINATION "${CMAKE_INSTALL_BINDIR}")
configure_file("${KR2_ROOT}/library/kirisame-library.desktop.in"
               "${CMAKE_CURRENT_BINARY_DIR}/kirisame-library.desktop" @ONLY)
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/kirisame-library.desktop"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/applications")
install(FILES "${KR2_ROOT}/resources/icons/kirisame.png"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/256x256/apps"
        RENAME kirisame-library.png)
