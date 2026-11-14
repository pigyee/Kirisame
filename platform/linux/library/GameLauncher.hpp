// SPDX-License-Identifier: AGPL-3.0-only
// Launches the kirisame engine as a subprocess and reports its exit.
#pragma once

#include <functional>
#include <string>

typedef struct _GSubprocess GSubprocess;

namespace kr2lib {

class GameLauncher {
public:
  // Locates the player: $KIRISAME_PLAYER, next to this binary, then $PATH.
  // Returns "" when nothing usable was found.
  static std::string findPlayer();

  // Spawns "player <gamePath> [--size=WxH] [--fullscreen]". On success the
  // process handle is returned and @p onExit runs on the main thread when the
  // game quits. On failure returns nullptr and fills @p error.
  static GSubprocess *launch(const std::string &playerPath, const std::string &gamePath, int winW,
                             int winH, bool fullscreen,
                             const std::function<void(bool exitedCleanly)> &onExit,
                             std::string *error = nullptr);

  // True while the given game is already running (used to prevent double launch).
  static bool isRunning(GSubprocess *proc);
};

} // namespace kr2lib
