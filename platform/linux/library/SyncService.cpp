// SPDX-License-Identifier: AGPL-3.0-only
#include "SyncService.hpp"

#include "Database.hpp"
#include "Http.hpp"
#include "Settings.hpp"
#include "WebDavClient.hpp"

#include <gio/gio.h>
#include <glib/gstdio.h>

#include <dirent.h>
#include <fcntl.h>
#include <filesystem>
#include <fnmatch.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>

#include <algorithm>
#include <chrono>
#include <ctime>
#include <fstream>
#include <thread>
#include <set>

namespace kr2lib {

namespace {

std::string remoteBase() {
  std::string base = Settings::instance().get(keys::kWebdavUrl, "");
  if (base.empty()) return "";
  while (base.size() > 1 && base.back() == '/') base.pop_back();
  return base; // base URL, e.g. https://dav.jianguoyun.com/dav
}

// Game folder path RELATIVE to the WebDAV base URL: the VNDB id ("v123")
// when the game is matched, else the internal id with a "g" prefix so it
// never collides with legacy numeric folders from the per-file layout.
std::string gameRemoteDir(const Game &game) {
  const std::string vid = game.getVndbId();
  const std::string leaf = !vid.empty() ? vid : "g" + std::to_string(game.id);
  return Settings::instance().webdavBase() + "/" + leaf;
}

// Name of the archive inside the remote game folder.
constexpr const char *kArchiveName = "saves.tar";

std::vector<std::string> splitPatterns(const std::string &patterns) {
  std::vector<std::string> out;
  std::string cur;
  for (char c : patterns) {
    if (c == ',' || c == '\n') {
      if (!cur.empty()) out.push_back(cur);
      cur.clear();
    } else if (c != ' ') {
      cur += c;
    }
  }
  if (!cur.empty()) out.push_back(cur);
  return out;
}

bool matchesAny(const std::string &name, const std::vector<std::string> &patterns) {
  for (const auto &p : patterns) {
    if (fnmatch(p.c_str(), name.c_str(), FNM_CASEFOLD) == 0) return true;
  }
  return false;
}

void walkFiles(const std::string &absDir, const std::string &relPrefix, bool includeDirs,
               std::vector<std::string> &out) {
  DIR *d = opendir(absDir.c_str());
  if (!d) return;
  struct dirent *ent;
  while ((ent = readdir(d)) != nullptr) {
    const std::string name = ent->d_name;
    if (name == "." || name == "..") continue;
    const std::string abs = absDir + "/" + name;
    const std::string rel = relPrefix.empty() ? name : relPrefix + "/" + name;
    struct stat st{};
    if (lstat(abs.c_str(), &st) != 0) continue;
    if (S_ISDIR(st.st_mode)) {
      if (includeDirs) out.push_back(rel);
      walkFiles(abs, rel, includeDirs, out);
    } else if (S_ISREG(st.st_mode)) {
      out.push_back(rel);
    }
  }
  closedir(d);
}

std::string localGameDir(const Game &game) {
  // For XP3 files the game "dir" is the parent folder (engine convention).
  if (!g_file_test(game.path.c_str(), G_FILE_TEST_IS_DIR)) {
    const size_t slash = game.path.rfind('/');
    return slash == std::string::npos ? std::string() : game.path.substr(0, slash);
  }
  return game.path;
}

// Remote listing (recursive) is no longer needed: the archive is a single
// file at a known path.

} // namespace

std::string SyncService::defaultPatterns() {
  return "savedata*,save*,SaveData*,Save*,*.sav,*.rs2,Config*,kirisamePreference.xml";
}

std::vector<std::string> SyncService::collectPaths(const Game &game, bool includeDirs) {
  const std::string dir = localGameDir(game);
  if (dir.empty()) return {};
  const std::string scope = game.savePatterns.empty() ? defaultPatterns() : game.savePatterns;
  const auto patterns = splitPatterns(scope);
  std::vector<std::string> out;
  DIR *d = opendir(dir.c_str());
  if (!d) return {};
  struct dirent *ent;
  while ((ent = readdir(d)) != nullptr) {
    const std::string name = ent->d_name;
    if (name == "." || name == "..") continue;
    if (!matchesAny(name, patterns)) continue;
    struct stat st{};
    const std::string abs = dir + "/" + name;
    if (stat(abs.c_str(), &st) != 0) continue;
    if (S_ISDIR(st.st_mode)) {
      if (includeDirs) out.push_back(name);
      walkFiles(abs, name, includeDirs, out);
    } else if (S_ISREG(st.st_mode)) {
      out.push_back(name);
    }
  }
  closedir(d);
  std::sort(out.begin(), out.end());
  return out;
}

std::vector<std::string> SyncService::collectRelativePaths(const Game &game) {
  return collectPaths(game, false);
}

// Runs "tar" with @p args in @p cwd; @p stdinData (optional) is fed to the
// child before its stdin closes.  Stderr is surfaced in @p error on failure.
static bool runTar(const std::vector<std::string> &args, const std::string *stdinData,
                   const std::string &cwd, std::string *error) {
  GPtrArray *argv = g_ptr_array_new_with_free_func(g_free);
  g_ptr_array_add(argv, g_strdup("tar"));
  for (const auto &a : args) g_ptr_array_add(argv, g_strdup(a.c_str()));
  g_ptr_array_add(argv, nullptr);

  GSubprocessFlags flags = G_SUBPROCESS_FLAGS_STDERR_PIPE;
  if (stdinData) flags = (GSubprocessFlags)(flags | G_SUBPROCESS_FLAGS_STDIN_PIPE);
  GSubprocessLauncher *launcher = g_subprocess_launcher_new(flags);
  g_subprocess_launcher_set_cwd(launcher, cwd.c_str());
  GError *ge = nullptr;
  GSubprocess *proc = g_subprocess_launcher_spawnv(
      launcher, reinterpret_cast<const gchar *const *>(argv->pdata), &ge);
  g_ptr_array_unref(argv);
  if (!proc) {
    if (error) *error = ge ? ge->message : "spawn tar failed";
    if (ge) g_error_free(ge);
    g_object_unref(launcher);
    return false;
  }
  GBytes *in = stdinData ? g_bytes_new(stdinData->data(), stdinData->size()) : nullptr;
  GBytes *out = nullptr;
  GBytes *errOut = nullptr;
  const gboolean ok = g_subprocess_communicate(proc, in, nullptr, &out, &errOut, &ge);
  if (in) g_bytes_unref(in);
  if (out) g_bytes_unref(out);
  std::string tarErr;
  if (errOut) {
    gsize len = 0;
    const void *data = g_bytes_get_data(errOut, &len);
    tarErr.assign(reinterpret_cast<const char *>(data), len);
    g_bytes_unref(errOut);
  }
  const bool successful = ok && ge == nullptr && g_subprocess_get_successful(proc);
  g_object_unref(proc);
  g_object_unref(launcher);
  if (!successful) {
    if (error) {
      std::string msg = ge ? ge->message : "tar exited with an error";
      if (!tarErr.empty()) {
        while (!tarErr.empty() && (tarErr.back() == '\n' || tarErr.back() == '\r'))
          tarErr.pop_back();
        msg += ": " + tarErr;
      }
      *error = msg;
    }
    if (ge) g_error_free(ge);
    return false;
  }
  return true;
}

bool SyncService::tarCreate(const std::string &gameDir, const std::vector<std::string> &relPaths,
                            const std::string &tarPath, std::string *error) {
  // The file list goes in on stdin so names keep spaces safe; the paths are
  // relative and the child runs with the game folder as cwd, so the archive
  // stores plain relative names and unpacks back into the destination root.
  std::string list;
  for (const auto &rel : relPaths) list += rel + "\n";
  return runTar({"-cf", tarPath, "--no-recursion", "--files-from=-"}, &list, gameDir, error);
}

bool SyncService::tarExtract(const std::string &tarPath, const std::string &destDir,
                             std::string *error) {
  return runTar({"-xf", tarPath}, nullptr, destDir, error);
}

int SyncService::sync(const Game &game, Direction dir, SyncLog &log) {
  const std::string base = remoteBase();
  if (base.empty()) {
    log.messages.push_back("WebDAV is not configured");
    return -1;
  }
  WebDavClient dav(base, Settings::instance().get(keys::kWebdavUser, ""),
                   Settings::instance().get(keys::kWebdavPass, ""));
  const std::string gameDir = gameRemoteDir(game);
  const std::string remoteTar = gameDir + "/" + kArchiveName;

  // Scratch space for the archive (outside the game folder, so the tar
  // never packs itself or lands inside the synced scope).
  const std::string tmpDir =
      std::string(g_get_user_data_dir()) + "/kirisame/sync-tmp";
  g_mkdir_with_parents(tmpDir.c_str(), 0700);
  const std::string tmpTar = tmpDir + "/game-" + std::to_string(game.id) + ".tar";

  int transferred = 0;
  if (dir == Direction::kUpload) {
    const auto locals = collectRelativePaths(game);
    const auto entries = collectPaths(game, true); // files + dirs (empty included)
    if (locals.empty()) {
      log.messages.push_back("no save files found in scope");
      return 0;
    }
    std::string packErr;
    if (!tarCreate(localGameDir(game), entries, tmpTar, &packErr)) {
      log.messages.push_back("pack saves.tar: " + packErr);
      return -1;
    }
    struct stat ts{};
    if (stat(tmpTar.c_str(), &ts) != 0) {
      log.messages.push_back("packed archive is missing");
      return -1;
    }

    // Make sure the remote game folder exists (OpenList/AList cache their
    // listings; ask for a refresh right after MKCOL so the PUT below does
    // not race a stale index and 409).
    std::string mkErr;
    if (!dav.mkdirDeep(gameDir, &mkErr)) {
      log.messages.push_back("cannot create remote folder " + gameDir + ": " + mkErr);
      return -1;
    }
    std::string rfErr;
    dav.refreshListing(gameDir, &rfErr);

    std::string err;
    bool uploaded = dav.uploadFile(tmpTar, remoteTar, &err);
    // A PUT racing the MKCOL-made parent can still 409 for a while — retry
    // with backoff on 409 only.
    for (int attempt = 1; attempt <= 3 && !uploaded && err.find("409") != std::string::npos;
         ++attempt) {
      std::this_thread::sleep_for(std::chrono::seconds(attempt * 2));
      err.clear();
      uploaded = dav.uploadFile(tmpTar, remoteTar, &err);
    }
    if (!uploaded) {
      log.messages.push_back("upload saves.tar: " + err);
      g_unlink(tmpTar.c_str());
      return -1;
    }

    // Bookkeeping: the archive replaces the legacy per-file entries.
    int64_t newest = 0;
    for (const auto &rel : locals) {
      struct stat st{};
      if (stat((localGameDir(game) + "/" + rel).c_str(), &st) == 0)
        newest = std::max<int64_t>(newest, st.st_mtime);
    }
    Database::instance().removeSyncEntries(game.id);
    SyncEntry e;
    e.relPath = kArchiveName;
    e.localMtime = newest;
    e.remoteMtime = newest; // best-effort server mirror
    e.size = ts.st_size;
    Database::instance().putSyncEntry(game.id, e);
    transferred = static_cast<int>(locals.size());
    log.messages.push_back("packed " + std::to_string(transferred) + " file(s) and " +
                           std::to_string(entries.size() - locals.size()) + " folder(s) into " +
                           kArchiveName + " (" + std::to_string(ts.st_size / 1024) + " KiB)");
    g_unlink(tmpTar.c_str());
  } else {
    std::string err;
    if (!dav.downloadFile(remoteTar, tmpTar, &err)) {
      log.messages.push_back("download saves.tar: " + err + " (nothing uploaded yet?)");
      return -1;
    }
    struct stat rs{};
    if (stat(tmpTar.c_str(), &rs) != 0) {
      log.messages.push_back("downloaded archive is missing");
      return -1;
    }
    // Conflict notice: local save files changed since this game last synced.
    for (const auto &prev : Database::instance().syncEntries(game.id)) {
      if (prev.relPath != kArchiveName) continue;
      int64_t newest = 0;
      for (const auto &rel : collectRelativePaths(game)) {
        struct stat st{};
        if (stat((localGameDir(game) + "/" + rel).c_str(), &st) == 0)
          newest = std::max<int64_t>(newest, st.st_mtime);
      }
      if (newest > prev.localMtime)
        log.messages.push_back(
            "conflict: local save changes are newer than the last sync; the remote "
            "archive overwrites them");
      break;
    }
    if (!tarExtract(tmpTar, localGameDir(game), &err)) {
      log.messages.push_back("unpack saves.tar: " + err);
      g_unlink(tmpTar.c_str());
      return -1;
    }
    Database::instance().removeSyncEntries(game.id);
    SyncEntry e;
    e.relPath = kArchiveName;
    e.localMtime = rs.st_mtime;
    e.remoteMtime = rs.st_mtime;
    e.size = rs.st_size;
    Database::instance().putSyncEntry(game.id, e);
    transferred = static_cast<int>(collectRelativePaths(game).size());
    g_unlink(tmpTar.c_str());
  }
  return transferred;
}

// Every sync (success or failure) appends its messages to a log file the
// user can open from the failure toast — toasts themselves cannot be copied.
static void appendSyncLog(const Game &game, SyncService::Direction dir, bool ok, int transferred,
                          const SyncLog &log) {
  const char *xdg = g_get_user_data_dir();
  std::ofstream f(std::string(xdg) + "/kirisame/sync.log", std::ios::app);
  if (!f) return;
  std::time_t now = std::time(nullptr);
  char ts[32];
  std::strftime(ts, sizeof(ts), "%Y-%m-%d %H:%M:%S", std::localtime(&now));
  f << "[" << ts << "] "
    << (dir == SyncService::Direction::kUpload ? "upload" : "download") << " game #" << game.id
    << " (" << game.name << ") -> " << (ok ? std::string("ok, ") + std::to_string(transferred) + " file(s)" : std::string("FAILED"))
    << "\n";
  for (const auto &m : log.messages) f << "  " << m << "\n";
}

void SyncService::syncAsync(const Game &game, Direction dir,
                            const std::function<void(bool, int, SyncLog)> &done) {
  const Game copy = game;
  runAsync([copy, dir, done]() {
    SyncLog log;
    const int n = sync(copy, dir, log);
    const bool ok = n >= 0;
    appendSyncLog(copy, dir, ok, n, log);
    onMainThread([copy, dir, done, ok, n, log]() { done(ok, n, log); });
  });
}

// ------------------------------------------------- batch save operations

int SyncService::deleteLocalSaves(const Game &game, SyncLog &log) {
  const std::string dir = localGameDir(game);
  if (dir.empty()) {
    log.messages.push_back("game folder not found");
    return -1;
  }
  const auto rels = collectRelativePaths(game);
  if (rels.empty()) {
    log.messages.push_back("no save files in scope");
    return 0;
  }
  namespace fs = std::filesystem;
  int removed = 0;
  for (const auto &rel : rels) {
    std::error_code ec;
    const fs::path p = fs::path(dir) / rel;
    if (!fs::exists(p, ec)) continue;
    const auto n = fs::remove_all(p, ec);
    if (ec) {
      log.messages.push_back("delete " + rel + ": " + ec.message());
      continue;
    }
    removed += 1; // one count per scope entry (directories count once)
    log.messages.push_back("deleted " + rel +
                           (n > 1 ? " (" + std::to_string(n) + " files)" : ""));
  }
  return removed;
}

bool SyncService::deleteRemoteSaves(const Game &game, SyncLog &log) {
  const std::string base = remoteBase();
  if (base.empty()) {
    log.messages.push_back("WebDAV is not configured");
    return false;
  }
  WebDavClient dav(base, Settings::instance().get(keys::kWebdavUser, ""),
                   Settings::instance().get(keys::kWebdavPass, ""));
  const std::string remoteTar = gameRemoteDir(game) + "/" + kArchiveName;
  std::string err;
  if (!dav.remove(remoteTar, &err)) {
    log.messages.push_back(err);
    return false;
  }
  log.messages.push_back("deleted " + remoteTar);
  return true;
}

void SyncService::deleteLocalSavesAsync(
    const Game &game, const std::function<void(bool, int, SyncLog)> &done) {
  const Game copy = game;
  runAsync([copy, done]() {
    SyncLog log;
    const int n = deleteLocalSaves(copy, log);
    onMainThread([copy, done, n, log]() { done(n >= 0, n, log); });
  });
}

void SyncService::deleteRemoteSavesAsync(
    const Game &game, const std::function<void(bool, SyncLog)> &done) {
  const Game copy = game;
  runAsync([copy, done]() {
    SyncLog log;
    const bool ok = deleteRemoteSaves(copy, log);
    onMainThread([copy, done, ok, log]() { done(ok, log); });
  });
}

} // namespace kr2lib
