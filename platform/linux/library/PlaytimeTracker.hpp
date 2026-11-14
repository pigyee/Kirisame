// SPDX-License-Identifier: AGPL-3.0-only
// Wall-clock playtime tracking: one session row per game run, heartbeated so a
// crash loses at most a few seconds, finalized when the process exits.
#pragma once

#include <cstdint>
#include <functional>
#include <map>

#include "Database.hpp"

typedef struct _GSubprocess GSubprocess;

namespace kr2lib {

class PlaytimeTracker {
public:
  struct Callbacks {
    // Fired on the main thread after a session closes (seconds = wall time).
    std::function<void(int64_t gameId, int64_t seconds)> onSessionEnded;
  };

  static PlaytimeTracker &instance();

  void setCallbacks(Callbacks cb);

  // Full launch flow: find player, spawn subprocess, open a session row, and
  // auto-upload saves on exit when enabled. onResult runs on the main thread;
  // ok=false carries the failure reason.
  void launch(const Game &game,
              const std::function<void(bool ok, const std::string &error)> &onResult);

  // Registers a freshly launched game. sessionRowId comes from
  // Database::startSession. Takes ownership of watching the process.
  void watch(int64_t gameId, int64_t sessionRowId, GSubprocess *proc, int64_t startedAt);

  // Ends the session for a game that exited (invoked by GameLauncher callback).
  void endSession(int64_t gameId, int64_t seconds);

  // Called on library shutdown: close any still-open sessions at last heartbeat.
  void shutdown();

  // Heartbeat every game's open session (call from a periodic timer).
  void heartbeat();

  bool isRunning(int64_t gameId) const;
  int64_t currentSeconds(int64_t gameId) const;

  // Sends SIGTERM to a running game (the session finalizes from the exit
  // watcher). Returns false when the game is not running.
  bool stop(int64_t gameId);

private:
  PlaytimeTracker() = default;

  struct Run {
    int64_t sessionRowId = 0;
    int64_t startedAt = 0;
    GSubprocess *proc = nullptr;
    std::function<void(bool)> exitHandler;
  };
  std::map<int64_t, Run> running_; // gameId -> run
  Callbacks cb_;
};

} // namespace kr2lib
