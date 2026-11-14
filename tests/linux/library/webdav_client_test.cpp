// SPDX-License-Identifier: AGPL-3.0-only
#include <utility>
// Headless integration test for WebDavClient + SyncService against a local
// WebDAV server (tests/linux/library/webdav-test-server.py).
//
//   webdav_client_test <base-url> [user] [password]
//
// Exit code 0 = all checks passed.
#include "SyncService.hpp"
#include "WebDavClient.hpp"

#include <cstdio>
#include <fstream>

using namespace kr2lib;

namespace {

int g_failures = 0;

template <typename... Args>
void check(bool ok, const char *what, Args &&...args) {
  std::printf("%s ", ok ? "PASS" : "FAIL");
  std::printf(what, std::forward<Args>(args)...);
  std::printf("\n");
  if (!ok) ++g_failures;
}

std::string slurp(const std::string &path) {
  std::ifstream f(path, std::ios::binary);
  return std::string((std::istreambuf_iterator<char>(f)), std::istreambuf_iterator<char>());
}

void spit(const std::string &path, const std::string &data) {
  std::ofstream f(path, std::ios::binary | std::ios::trunc);
  f << data;
}

} // namespace

int main(int argc, char **argv) {
  if (argc < 2) {
    std::fprintf(stderr, "usage: %s <base-url> [user] [password]\n", argv[0]);
    return 2;
  }
  WebDavClient dav(argv[1], argc > 2 ? argv[2] : "", argc > 3 ? argv[3] : "");

  std::string err;
  const bool connOk = dav.testConnection(&err);
  check(connOk, "testConnection (err: %s)", err.c_str());

  std::vector<WebDavClient::DavItem> items;
  const bool listOk = dav.list("", items, &err);
  check(listOk, "list base (err: %s)", err.c_str());

  spit("/tmp/kr2lib-dav-test-up.txt", "hello webdav");
  const bool upOk = dav.uploadFile("/tmp/kr2lib-dav-test-up.txt", "kr2test/sub/dir/file.txt", &err);
  check(upOk, "uploadFile (err: %s)", err.c_str());

  items.clear();
  const bool listDirOk = dav.list("kr2test/sub/dir", items, &err);
  check(listDirOk, "list created dir (err: %s)", err.c_str());
  bool found = false;
  for (const auto &it : items)
    if (!it.isDir && it.path.find("file.txt") != std::string::npos) found = true;
  check(found, "uploaded file visible in listing");

  const bool dlOk = dav.downloadFile("kr2test/sub/dir/file.txt", "/tmp/kr2lib-dav-test-down.txt", &err);
  check(dlOk, "downloadFile (err: %s)", err.c_str());
  check(slurp("/tmp/kr2lib-dav-test-down.txt") == "hello webdav", "roundtrip content intact");

  const bool rmOk = dav.remove("kr2test", &err);
  check(rmOk, "remove (err: %s)", err.c_str());
  items.clear();
  const bool listAfterOk = dav.list("", items, &err);
  check(listAfterOk, "base after delete (err: %s)", err.c_str());
  found = false;
  for (const auto &it : items)
    if (it.path.find("kr2test") != std::string::npos) found = true;
  check(!found, "removed subtree gone");

  if (g_failures == 0) {
    std::printf("ALL PASS\n");
    return 0;
  }
  std::printf("%d FAILURE(S)\n", g_failures);
  return 1;
}
