// SPDX-License-Identifier: AGPL-3.0-only
#include "GameLauncher.hpp"

#include <gio/gio.h>
#include <glib/gstdio.h>

#include <cstdio>
#include <dirent.h>
#include <sys/stat.h>
#include <unistd.h>
#include <utility>

namespace kr2lib {

namespace {

std::string exeDir() {
  char buf[4096];
  const ssize_t n = readlink("/proc/self/exe", buf, sizeof(buf) - 1);
  if (n <= 0) return "";
  buf[n] = '\0';
  const std::string path = buf;
  const size_t slash = path.rfind('/');
  return slash == std::string::npos ? "" : path.substr(0, slash);
}

// Callback context for g_subprocess_wait_async.
struct WaitCtx {
  std::function<void(bool)> onExit;
};

void waitDone(GObject *source, GAsyncResult *res, gpointer data) {
  auto *ctx = static_cast<WaitCtx *>(data);
  GSubprocess *proc = G_SUBPROCESS(source);
  GError *err = nullptr;
  gboolean ok = g_subprocess_wait_finish(proc, res, &err);
  if (err) {
    g_error_free(err);
    ok = FALSE;
  }
  // g_subprocess_wait_finish does not report the exit status; ask for it.
  const gboolean clean = g_subprocess_get_successful(proc);
  g_object_unref(proc); // from g_subprocess_new with G_SUBPROCESS_FLAGS_NONE we own a ref
  if (ctx->onExit) ctx->onExit(clean == TRUE && ok == TRUE);
  delete ctx;
}

} // namespace

std::string GameLauncher::findPlayer() {
  if (const char *env = g_getenv("KIRISAME_PLAYER")) {
    if (*env && g_file_test(env, G_FILE_TEST_IS_EXECUTABLE)) return env;
  }
  // The renamed binaries come first; fall back to the kirikinux names of
  // older builds so a mixed install still works.
  const std::string dir = exeDir();
  for (const char *name :
       {"kirisame2", "kirisame", "kirikinux2", "kirikinux"}) {
    if (dir.empty()) break;
    const std::string candidate = dir + "/" + name;
    if (g_file_test(candidate.c_str(), G_FILE_TEST_IS_EXECUTABLE)) return candidate;
  }
  for (const char *name :
       {"kirisame2", "kirisame", "kirikinux2", "kirikinux"}) {
    const gchar *path = g_find_program_in_path(name);
    if (path) {
      const std::string found = path;
      g_free((gpointer)path);
      return found;
    }
  }
  return "";
}

std::string GameLauncher::findOnsyuri() {
  if (const char *env = g_getenv("KIRISAME_ONSYURI")) {
    if (*env && g_file_test(env, G_FILE_TEST_IS_EXECUTABLE)) return env;
  }
  const std::string dir = exeDir();
  if (!dir.empty()) {
    const std::string candidate = dir + "/onsyuri";
    if (g_file_test(candidate.c_str(), G_FILE_TEST_IS_EXECUTABLE)) return candidate;
  }
  if (const gchar *path = g_find_program_in_path("onsyuri")) {
    const std::string found = path;
    g_free((gpointer)path);
    return found;
  }
  return "";
}

GameEngine GameLauncher::detectEngine(const std::string &gamePath) {
  // ONS games are directories containing nscript.dat / script.nss / arc.nsa
  struct stat st{};
  if (::stat(gamePath.c_str(), &st) == 0 && !S_ISDIR(st.st_mode))
    return GameEngine::kKiri; // .xp3 and friends always run on the kiri engine
  const std::string dir = gamePath;
  DIR *d = opendir(dir.c_str());
  if (!d) return GameEngine::kKiri;
  struct dirent *ent;
  bool ons = false;
  while ((ent = readdir(d)) != nullptr) {
    const std::string name = ent->d_name;
    if (name == "nscript.dat" || name == "script.nss" || name == "arc.nsa" ||
        name == "arc.sa" || name == "arc.sar" || name == "nscript.tjs") {
      ons = true;
      break;
    }
  }
  closedir(d);
  return ons ? GameEngine::kOns : GameEngine::kKiri;
}

bool GameLauncher::isRunning(GSubprocess *proc) {
  return proc && !g_subprocess_get_if_exited(proc) && !g_subprocess_get_if_signaled(proc);
}

GSubprocess *GameLauncher::launch(const std::string &playerPath, GameEngine engine,
                                  const std::string &gamePath, int winW, int winH,
                                  bool fullscreen, const std::function<void(bool)> &onExit,
                                  std::string *error) {
  GPtrArray *argv = g_ptr_array_new_with_free_func(g_free);
  g_ptr_array_add(argv, g_strdup(playerPath.c_str()));
  if (engine == GameEngine::kOns) {
    g_ptr_array_add(argv, g_strdup("-r"));
    g_ptr_array_add(argv, g_strdup(gamePath.c_str()));
    if (winW > 0) {
      g_ptr_array_add(argv, g_strdup("--width"));
      g_ptr_array_add(argv, g_strdup_printf("%d", winW));
    }
    if (winH > 0) {
      g_ptr_array_add(argv, g_strdup("--height"));
      g_ptr_array_add(argv, g_strdup_printf("%d", winH));
    }
    if (fullscreen) g_ptr_array_add(argv, g_strdup("--fullscreen"));
  } else {
    g_ptr_array_add(argv, g_strdup(gamePath.c_str()));
    if (winW > 0 && winH > 0)
      g_ptr_array_add(argv, g_strdup_printf("--size=%dx%d", winW, winH));
    if (fullscreen) g_ptr_array_add(argv, g_strdup("--fullscreen"));
  }
  g_ptr_array_add(argv, nullptr);

  GError *err = nullptr;
  // ONS games run with the game directory as the working directory: onsyuri
  // resolves default.ttf and the save files relative to the CWD, not to the
  // -r root (init() exits 255 when the font is not found).
  GSubprocess *proc = nullptr;
  if (engine == GameEngine::kOns) {
    GSubprocessLauncher *launcher = g_subprocess_launcher_new(G_SUBPROCESS_FLAGS_NONE);
    g_subprocess_launcher_set_cwd(launcher, gamePath.c_str());
    proc = g_subprocess_launcher_spawnv(
        launcher, reinterpret_cast<const gchar *const *>(argv->pdata), &err);
    g_object_unref(launcher);
  } else {
    proc = g_subprocess_newv(reinterpret_cast<const gchar *const *>(argv->pdata),
                             G_SUBPROCESS_FLAGS_NONE, &err);
  }
  g_ptr_array_unref(argv);
  if (!proc) {
    if (error) *error = err ? err->message : "g_subprocess_new failed";
    if (err) g_error_free(err);
    return nullptr;
  }

  auto *ctx = new WaitCtx();
  ctx->onExit = onExit;
  g_subprocess_wait_async(proc, nullptr, waitDone, ctx);
  return proc;
}

} // namespace kr2lib
