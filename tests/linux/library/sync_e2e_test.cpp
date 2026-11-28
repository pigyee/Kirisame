// SPDX-License-Identifier: AGPL-3.0-only
// End-to-end test of the tar-based save sync against a REAL WebDAV server:
//
//   kr2lib-sync-e2e-test <base-url> <user> <password> <workdir>
//
// Packs a fake game's save scope into saves.tar, uploads it under the VNDB-id
// folder (and the g<id> fallback), deletes the local saves, downloads the
// archive back and verifies byte-identical restoration.  Exit 0 = ALL PASS.
#include "Database.hpp"
#include "Settings.hpp"
#include "SyncService.hpp"
#include "WebDavClient.hpp"

#include <filesystem>
#include <fstream>
#include <iostream>

using namespace kr2lib;

namespace {

bool writeFile(const std::string &path, const std::string &content) {
  std::filesystem::path p(path);
  std::filesystem::create_directories(p.parent_path());
  std::ofstream f(p, std::ios::binary);
  f << content;
  return static_cast<bool>(f);
}

std::string readFile(const std::string &path) {
  std::ifstream f(path, std::ios::binary);
  return std::string(std::istreambuf_iterator<char>(f), std::istreambuf_iterator<char>());
}

bool endsWith(const std::string &s, const std::string &suffix) {
  return s.size() >= suffix.size() &&
         s.compare(s.size() - suffix.size(), suffix.size(), suffix) == 0;
}

void dumpLog(const SyncLog &log) {
  for (const auto &m : log.messages) std::cerr << "  | " << m << "\n";
}

} // namespace

int main(int argc, char **argv) {
  if (argc != 5) {
    std::cerr << "usage: " << argv[0] << " <base-url> <user> <password> <workdir>\n";
    return 2;
  }
  const std::string baseUrl = argv[1], user = argv[2], pass = argv[3], work = argv[4];

  std::filesystem::remove_all(work);
  std::filesystem::create_directories(work);
  Database::instance().open(work + "/test.db");
  Settings::instance().set(keys::kWebdavUrl, baseUrl);
  Settings::instance().set(keys::kWebdavUser, user);
  Settings::instance().set(keys::kWebdavPass, pass);
  Settings::instance().set(keys::kWebdavBase, "kirisame-e2e");

  // Fake game with a save scope: savedata/, a loose .sav, Config/ — plus a
  // readme.txt that must NOT enter the archive.
  const std::string gdir = work + "/game";
  writeFile(gdir + "/savedata/save1.dat", "save-one-payload");
  writeFile(gdir + "/savedata/nested/deep.sav", "nested-save");
  writeFile(gdir + "/save2.sav", "save-two-payload");
  writeFile(gdir + "/Config/config.ini", "[game]\nvolume=7\n");
  writeFile(gdir + "/readme.txt", "not a save");
  // An empty folder inside the scope: must survive the tar round-trip.
  std::filesystem::create_directories(gdir + "/savedata/empty");

  Game g;
  g.path = gdir;
  g.name = "e2e-vndb";
  g.setVndbId("v99999");
  g.id = Database::instance().addGame(g);

  // ---- upload: packs 4 files (readme.txt excluded) -----------------------
  SyncLog upLog;
  const int up = SyncService::sync(g, SyncService::Direction::kUpload, upLog);
  dumpLog(upLog);
  if (up != 4) {
    std::cerr << "FAIL: upload transferred " << up << ", expected 4\n";
    return 1;
  }

  // Remote check: v99999/saves.tar exists, no per-file layout leftovers.
  WebDavClient dav(baseUrl, user, pass);
  std::vector<WebDavClient::DavItem> items;
  std::string err;
  if (!dav.list(Settings::instance().webdavBase() + "/v99999", items, &err)) {
    std::cerr << "FAIL: remote list v99999: " << err << "\n";
    return 1;
  }
  bool sawTar = false;
  for (const auto &it : items)
    if (endsWith(it.path, "v99999/saves.tar") && !it.isDir) sawTar = true;
  if (!sawTar) {
    std::cerr << "FAIL: saves.tar not found under v99999\n";
    return 1;
  }

  // ---- download: wipe the local saves, restore from the archive ----------
  std::filesystem::remove_all(gdir + "/savedata");  // drops the empty dir too
  std::filesystem::remove_all(gdir + "/Config");
  std::filesystem::remove(gdir + "/save2.sav");

  SyncLog dlLog;
  const int dl = SyncService::sync(g, SyncService::Direction::kDownload, dlLog);
  dumpLog(dlLog);
  if (dl != 4) {
    std::cerr << "FAIL: download restored " << dl << ", expected 4\n";
    return 1;
  }
  const struct { std::string path, want; } checks[] = {
      {gdir + "/savedata/save1.dat", "save-one-payload"},
      {gdir + "/savedata/nested/deep.sav", "nested-save"},
      {gdir + "/save2.sav", "save-two-payload"},
      {gdir + "/Config/config.ini", "[game]\nvolume=7\n"},
  };
  for (const auto &c : checks) {
    if (readFile(c.path) != c.want) {
      std::cerr << "FAIL: " << c.path << " content mismatch\n";
      return 1;
    }
  }
  if (!std::filesystem::is_directory(gdir + "/savedata/empty")) {
    std::cerr << "FAIL: empty folder savedata/empty was not restored\n";
    return 1;
  }

  // ---- fallback: a game without a VNDB id lands in g<id> ------------------
  Game g2;
  g2.path = work + "/game2";
  g2.name = "e2e-fallback";
  g2.id = Database::instance().addGame(g2);
  writeFile(g2.path + "/save1.sav", "fallback-save");
  SyncLog up2;
  if (SyncService::sync(g2, SyncService::Direction::kUpload, up2) != 1) {
    std::cerr << "FAIL: fallback upload\n";
    dumpLog(up2);
    return 1;
  }
  items.clear();
  const std::string fallbackDir =
      Settings::instance().webdavBase() + "/g" + std::to_string(g2.id);
  if (!dav.list(fallbackDir, items, &err)) {
    std::cerr << "FAIL: remote list " << fallbackDir << ": " << err << "\n";
    return 1;
  }
  sawTar = false;
  for (const auto &it : items)
    if (endsWith(it.path, "/saves.tar") && !it.isDir) sawTar = true;
  if (!sawTar) {
    std::cerr << "FAIL: saves.tar not found under " << fallbackDir << "\n";
    return 1;
  }

  // tidy the remote test folder (best effort)
  dav.remove(Settings::instance().webdavBase() + "/v99999", nullptr);
  dav.remove(fallbackDir, nullptr);

  std::cout << "ALL PASS\n";
  return 0;
}
