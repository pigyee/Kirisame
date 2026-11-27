// SPDX-License-Identifier: AGPL-3.0-only
// Launches the kirisame engine as a subprocess and reports its exit.
#pragma once

#include <functional>
#include <string>

typedef struct _GSubprocess GSubprocess;

namespace kr2lib {

enum class GameEngine { kKiri, kOns };

class GameLauncher {
public:
  // Locates the player: $KIRISAME_PLAYER, next to this binary, then $PATH.
  // Returns "" when nothing usable was found.
  static std::string findPlayer();

  // Locates the onsyuri binary for ONS-engine games (same search order).
  static std::string findOnsyuri();

  // Detects the engine by the game directory contents: nscript.dat /
  // script.nss / arc.nsa => ONS; otherwise the KiriKiri engine.
  static GameEngine detectEngine(const std::string &gamePath);

  // Spawns the engine on @p gamePath: KiriKiri gets
  // "kirisame <gamePath> [--size=WxH] [--fullscreen]", ONS gets
  // "onsyuri -r <gamePath> [--width W --height H] [--fullscreen]". On success
  // the process handle is returned and @p onExit runs on the main thread when
  // the game quits. On failure returns nullptr and fills @p error.
  static GSubprocess *launch(const std::string &playerPath, GameEngine engine,
                             const std::string &gamePath, int winW, int winH, bool fullscreen,
                             const std::function<void(bool exitedCleanly)> &onExit,
                             std::string *error = nullptr);

  // True while the given game is already running (used to prevent double launch).
  static bool isRunning(GSubprocess *proc);
};

} // namespace kr2lib
