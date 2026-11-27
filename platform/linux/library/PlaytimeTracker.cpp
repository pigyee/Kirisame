// SPDX-License-Identifier: AGPL-3.0-only
#include "PlaytimeTracker.hpp"

#include "Database.hpp"
#include "GameLauncher.hpp"
#include "Http.hpp"
#include "Settings.hpp"
#include "SyncService.hpp"

#include <gio/gio.h>

#include <ctime>
#include <csignal>

namespace kr2lib {

namespace {
int64_t nowEpoch() { return static_cast<int64_t>(g_get_real_time() / G_USEC_PER_SEC); }
} // namespace

PlaytimeTracker &PlaytimeTracker::instance() {
  static PlaytimeTracker t;
  return t;
}

void PlaytimeTracker::setCallbacks(Callbacks cb) { cb_ = std::move(cb); }

void PlaytimeTracker::launch(const Game &game,
                             const std::function<void(bool, const std::string &)> &onResult) {
  if (isRunning(game.id)) {
    onMainThread([onResult]() { onResult(false, "already running"); });
    return;
  }
  const GameEngine engine = game.engine >= 0 ? static_cast<GameEngine>(game.engine)
                                             : GameLauncher::detectEngine(game.path);
  const std::string player =
      engine == GameEngine::kOns ? GameLauncher::findOnsyuri() : GameLauncher::findPlayer();
  if (player.empty()) {
    const char *err = engine == GameEngine::kOns ? "onsyuri-not-found" : "player-not-found";
    onMainThread([onResult, err]() { onResult(false, err); });
    return;
  }
  int w = game.winW, h = game.winH;
  if (w <= 0 || h <= 0) Settings::instance().defaultWindowSize(w, h);
  const bool fullscreen = game.fullscreen != 0;
  const int64_t startedAt = nowEpoch();

  // Session row first: a crash right after spawn still leaves a trace.
  const int64_t rowId = Database::instance().startSession(game.id, startedAt);
  // Mark the game as Playing immediately so the "Playing" filter includes it
  // while it runs (addPlaytime upgrades 0->1 again at exit; harmless).
  Database::instance().markPlaying(game.id);

  // Keep the bookkeeping entry alive across the launch.
  Run run;
  run.sessionRowId = rowId;
  run.startedAt = startedAt;
  run.exitHandler = [this, game, rowId, startedAt](bool) {
    const int64_t seconds = nowEpoch() - startedAt;
    Database::instance().endSession(rowId, seconds, nowEpoch());
    Database::instance().addPlaytime(game.id, seconds, nowEpoch());
    running_.erase(game.id);
    if (cb_.onSessionEnded) cb_.onSessionEnded(game.id, seconds);
    if (Settings::instance().getBool(keys::kAutoUploadOnExit, true) &&
        !Settings::instance().get(keys::kWebdavUrl, "").empty()) {
      SyncService::syncAsync(game, SyncService::Direction::kUpload,
                             [](bool ok, int n, SyncLog log) {
                               // Silent unless it failed; the user sees totals
                               // refresh on the detail page anyway.
                               (void)ok;
                               (void)n;
                               (void)log;
                             });
    }
  };
  auto *exitCtx = new std::function<void(bool)>(run.exitHandler);
  run.proc = GameLauncher::launch(
      player, engine, game.path, w, h, fullscreen,
      [this, exitCtx, gameId = game.id](bool ok) {
        auto handler = *exitCtx;
        delete exitCtx;
        handler(ok);
        (void)gameId;
      },
      nullptr);
  if (!run.proc) {
    Database::instance().endSession(rowId, 0, nowEpoch());
    onMainThread([onResult]() { onResult(false, "spawn-failed"); });
    return;
  }
  running_[game.id] = std::move(run);
  onMainThread([onResult]() { onResult(true, ""); });
}

void PlaytimeTracker::watch(int64_t gameId, int64_t sessionRowId, GSubprocess *proc,
                            int64_t startedAt) {
  Run run;
  run.sessionRowId = sessionRowId;
  run.startedAt = startedAt;
  run.proc = proc;
  running_[gameId] = std::move(run);

  // GameLauncher::launch already wired onExit -> endSession; the map entry is
  // the bookkeeping counterpart.
}

void PlaytimeTracker::endSession(int64_t gameId, int64_t seconds) {
  const auto it = running_.find(gameId);
  if (it == running_.end()) return;
  const int64_t ended = nowEpoch();
  Database::instance().endSession(it->second.sessionRowId, seconds, ended);
  Database::instance().addPlaytime(gameId, seconds, ended);
  running_.erase(it);
  if (cb_.onSessionEnded) cb_.onSessionEnded(gameId, seconds);
}

void PlaytimeTracker::heartbeat() {
  const int64_t now = nowEpoch();
  for (auto &[gameId, run] : running_) {
    if (run.proc && !GameLauncher::isRunning(run.proc)) continue; // exit imminent
    const int64_t seconds = now - run.startedAt;
    if (seconds > 0) Database::instance().updateSession(run.sessionRowId, seconds, 0);
  }
}

void PlaytimeTracker::shutdown() {
  const int64_t now = nowEpoch();
  for (auto &[gameId, run] : running_) {
    const int64_t seconds = now - run.startedAt;
    if (run.proc && GameLauncher::isRunning(run.proc)) {
      // Game still running after the library quit: keep the row open with the
      // last heartbeat; closeOrphanSessions tidies it on next startup.
      if (seconds > 0) Database::instance().updateSession(run.sessionRowId, seconds, 0);
    } else {
      Database::instance().endSession(run.sessionRowId, seconds, now);
      Database::instance().addPlaytime(gameId, seconds, now);
    }
  }
  running_.clear();
}

bool PlaytimeTracker::isRunning(int64_t gameId) const {
  return running_.count(gameId) > 0 &&
         running_.at(gameId).proc && GameLauncher::isRunning(running_.at(gameId).proc);
}

bool PlaytimeTracker::stop(int64_t gameId) {
  const auto it = running_.find(gameId);
  if (it == running_.end() || !it->second.proc ||
      !GameLauncher::isRunning(it->second.proc))
    return false;
  g_subprocess_send_signal(it->second.proc, SIGTERM);
  return true;
}

int64_t PlaytimeTracker::currentSeconds(int64_t gameId) const {
  const auto it = running_.find(gameId);
  if (it == running_.end()) return 0;
  return nowEpoch() - it->second.startedAt;
}

} // namespace kr2lib
