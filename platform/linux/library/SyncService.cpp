// SPDX-License-Identifier: AGPL-3.0-only
#include "SyncService.hpp"

#include "Database.hpp"
#include "Http.hpp"
#include "Settings.hpp"
#include "WebDavClient.hpp"

#include <gio/gio.h>

#include <dirent.h>
#include <fcntl.h>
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

// Game folder path RELATIVE to the WebDAV base URL.
std::string gameRemoteDir(const Game &game) {
  return Settings::instance().webdavBase() + "/" + std::to_string(game.id);
}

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

void walkFiles(const std::string &absDir, const std::string &relPrefix,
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
      walkFiles(abs, rel, out);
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

// Remote listing (recursive), keyed by base-relative path -> DavItem.
bool listRemoteRecursive(WebDavClient &dav, const std::string &dir,
                         std::map<std::string, WebDavClient::DavItem> &out, SyncLog &log) {
  std::vector<WebDavClient::DavItem> items;
  std::string err;
  if (!dav.list(dir, items, &err)) {
    log.messages.push_back("list " + dir + ": " + err);
    return false;
  }
  for (const auto &it : items) {
    if (it.isDir) {
      if (!listRemoteRecursive(dav, it.path, out, log)) return false;
    } else {
      out[it.path] = it;
    }
  }
  return true;
}

std::string relFromRemote(const std::string &gameDir, const std::string &remotePath) {
  // Both are base-relative ("kirisame-saves/1/savedata/x.sav").
  if (remotePath.size() <= gameDir.size()) return "";
  std::string rel = remotePath.substr(gameDir.size());
  while (!rel.empty() && rel.front() == '/') rel.erase(rel.begin());
  return rel;
}

std::string localPathFor(const Game &game, const std::string &rel) {
  return localGameDir(game) + "/" + rel;
}

} // namespace

std::string SyncService::defaultPatterns() {
  return "savedata*,save*,SaveData*,Save*,*.sav,*.rs2,Config*,kirisamePreference.xml";
}

std::vector<std::string> SyncService::collectRelativePaths(const Game &game) {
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
    if (S_ISDIR(st.st_mode)) walkFiles(abs, name, out);
    else if (S_ISREG(st.st_mode)) out.push_back(name);
  }
  closedir(d);
  std::sort(out.begin(), out.end());
  return out;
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

  // Make sure the remote game folder exists for uploads.
  if (dir == Direction::kUpload) {
    std::string mkErr;
    if (!dav.mkdirDeep(gameDir, &mkErr)) {
      log.messages.push_back("cannot create remote folder " + gameDir + ": " + mkErr);
      return -1;
    }
  }
    // AList/OpenList cache directory listings (~30 min); a just-MKCOLed folder
    // is invisible to the next PUT (HTTP 409) until the index refreshes.  Ask
    // the server to refresh it now.
    std::string rfErr;
    dav.refreshListing(gameDir, &rfErr);

  // Remote inventory (only when downloading; uploads need no listing).
  std::map<std::string, WebDavClient::DavItem> remote;
  if (dir == Direction::kDownload) {
    if (!listRemoteRecursive(dav, gameDir, remote, log)) return -1;
  }

  int transferred = 0;
  const auto locals = collectRelativePaths(game);
  if (dir == Direction::kUpload) {
    if (locals.empty()) {
      log.messages.push_back("no save files found in scope");
      return 0;
    }
    std::set<std::string> madeDirs; // parent dirs already MKCOLed
    auto ensureParent = [&](const std::string &rel) -> bool {
      const size_t slash = rel.rfind('/');
      if (slash == std::string::npos) return true; // directly in the game dir
      const std::string parent = rel.substr(0, slash);
      if (madeDirs.count(parent)) return true;
      if (!dav.mkdirDeep(parent, nullptr)) return false;
      madeDirs.insert(parent);
      // Also mark every ancestor as created (mkdirDeep made them all).
      size_t p = 0;
      while ((p = parent.find('/', p)) != std::string::npos) {
        madeDirs.insert(parent.substr(0, p));
        ++p;
      }
      return true;
    };
    for (const auto &rel : locals) {
      struct stat st{};
      const std::string lp = localPathFor(game, rel);
      if (stat(lp.c_str(), &st) != 0) continue;
      const std::string rp = gameDir + "/" + rel;
      if (!ensureParent(rel)) {
        log.messages.push_back("cannot create remote folder for " + rel);
        return transferred;
      }
      std::string err;
      bool uploaded = dav.uploadFile(lp, rp, &err);
      // OpenList/AList caches directory listings; a PUT racing the MKCOL-made
      // parent can 409 for a while — retry with backoff on 409 only.
      for (int attempt = 1; attempt <= 3 && !uploaded && err.find("409") != std::string::npos;
           ++attempt) {
        std::this_thread::sleep_for(std::chrono::seconds(attempt * 2));
        err.clear();
        uploaded = dav.uploadFile(lp, rp, &err);
      }
      if (!uploaded) {
        log.messages.push_back("upload " + rel + ": " + err);
        return transferred;
      }
      // Fetch the server-assigned mtime via a light PROPFIND of the parent? To
      // avoid extra round-trips, remember local mtime as remote reference.
      SyncEntry e;
      e.relPath = rel;
      e.localMtime = st.st_mtime;
      e.remoteMtime = st.st_mtime; // best-effort server mirror
      e.size = st.st_size;
      Database::instance().putSyncEntry(game.id, e);
      ++transferred;
    }
  } else {
    for (const auto &[rp, item] : remote) {
      const std::string rel = relFromRemote(gameDir, rp);
      if (rel.empty()) continue;
      // Only accept files that are (or would be) inside our save scope.
      const std::string top = rel.substr(0, rel.find('/'));
      const std::string scope = game.savePatterns.empty() ? defaultPatterns() : game.savePatterns;
      if (!matchesAny(top, splitPatterns(scope))) continue;

      const std::string lp = localPathFor(game, rel);
      struct stat st{};
      const bool exists = stat(lp.c_str(), &st) == 0;
      if (exists && st.st_mtime >= item.mtime) continue; // local is up to date
      if (exists) {
        // Local changed since the last sync while remote is newer: newer wins
        // (remote), but say so instead of silently overwriting.
        for (const auto &prev : Database::instance().syncEntries(game.id)) {
          if (prev.relPath == rel && st.st_mtime > prev.localMtime) {
            log.messages.push_back("conflict: " + rel +
                                   " (remote newer; overwrites local changes)");
            break;
          }
        }
      }
      std::string err;
      if (!dav.downloadFile(rp, lp, &err)) {
        log.messages.push_back("download " + rel + ": " + err);
        return transferred;
      }
      // Align local mtime with the remote stamp so future comparisons work.
      struct timespec ts[2];
      ts[0].tv_sec = item.mtime;
      ts[0].tv_nsec = 0;
      ts[1] = ts[0];
      utimensat(AT_FDCWD, lp.c_str(), ts, 0);
      SyncEntry e;
      e.relPath = rel;
      e.localMtime = item.mtime;
      e.remoteMtime = item.mtime;
      e.size = item.size;
      Database::instance().putSyncEntry(game.id, e);
      ++transferred;
    }
  }
  return transferred;
}

// Every sync (success or failure) appends its messages to a log file the
// user can open from the failure toast — toasts themselves cannot be copied.
static void appendSyncLog(const Game &game, SyncService::Direction dir, bool ok, int transferred,
                          const SyncLog &log) {
  const char *xdg = g_get_user_data_dir();
  std::ofstream f(std::string(xdg) + "/kirikinux/sync.log", std::ios::app);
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

} // namespace kr2lib
