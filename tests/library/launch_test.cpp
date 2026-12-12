// SPDX-License-Identifier: AGPL-3.0-only
// Headless end-to-end test of the launch -> playtime chain:
// spawns the engine on the dummy game via PlaytimeTracker, waits for exit,
// and prints the recorded session. Requires a display (GLFW window).
//
//   kr2lib-launch-test <player-path> <dummy-game-dir> <db-dir>
//
// Exit 0 when a session was recorded with >= 5 seconds of playtime.
#include "Database.hpp"
#include "GameLauncher.hpp"
#include "PlaytimeTracker.hpp"
#include "Settings.hpp"

#include <gio/gio.h>

#include <atomic>
#include <chrono>
#include <cinttypes>
#include <cstdio>
#include <thread>

using namespace kr2lib;

namespace {
std::atomic<bool> g_sessionDone{false};
int64_t g_sessionSeconds = 0;
}

int main(int argc, char **argv) {
  if (argc != 4) {
    std::fprintf(stderr, "usage: %s <player-path> <game-dir> <db-dir>\n", argv[0]);
    return 2;
  }
  g_setenv("KIRISAME_PLAYER", argv[1], TRUE);

  Database::instance().open(std::string(argv[3]) + "/test.db");
  Database::instance().closeOrphanSessions(0);

  Game g;
  g.path = argv[2];
  g.name = "dummy";
  g.addedAt = g_get_real_time() / G_USEC_PER_SEC;
  g.winW = 640;
  g.winH = 480;
  const int64_t id = Database::instance().addGame(g);

  PlaytimeTracker::instance().setCallbacks({[](int64_t, int64_t seconds) {
    g_sessionSeconds = seconds;
    g_sessionDone = true;
  }});

  const auto gameOpt = Database::instance().gameById(id);
  if (!gameOpt) return 2;
  PlaytimeTracker::instance().launch(*gameOpt, [](bool ok, const std::string &error) {
    if (!ok) {
      std::fprintf(stderr, "launch failed: %s\n", error.c_str());
      _exit(3);
    }
    std::printf("launched\n");
  });

  // Stop the dummy game after 8 s (TJS Timer threads are broken on this port,
  // so the script cannot exit by itself); the session finalizes from the
  // exit watcher either way.
  g_timeout_add_seconds(8, G_SOURCE_FUNC(+[](gpointer data) {
                          PlaytimeTracker::instance().stop(reinterpret_cast<int64_t>(data));
                          return G_SOURCE_REMOVE;
                        }), reinterpret_cast<gpointer>(static_cast<intptr_t>(id)));

  // Pump the GLib main context until the session ends or the 90 s guard trips.
  const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(90);
  while (!g_sessionDone && std::chrono::steady_clock::now() < deadline) {
    g_main_context_iteration(g_main_context_default(), TRUE);
  }
  if (!g_sessionDone) {
    std::fprintf(stderr, "session never ended\n");
    return 1;
  }
  std::printf("session seconds: %" PRId64 "\n", g_sessionSeconds);

  const auto sessions = Database::instance().sessionsForGame(id, 1);
  if (sessions.empty()) {
    std::fprintf(stderr, "no session row recorded\n");
    return 1;
  }
  const auto after = Database::instance().gameById(id);
  std::printf("total_seconds: %" PRId64 " sessions rows: %zu\n", after->totalSeconds,
              sessions.size());
  if (g_sessionSeconds < 5 || g_sessionSeconds > 20 || after->totalSeconds != g_sessionSeconds ||
      sessions.size() != 1) {
    std::fprintf(stderr, "UNEXPECTED RESULT\n");
    return 1;
  }
  std::printf("ALL PASS\n");
  return 0;
}
