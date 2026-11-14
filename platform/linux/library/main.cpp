// SPDX-License-Identifier: AGPL-3.0-only
// Kirisame Library - GTK4 game library front end for the Kirisame player.
#include "AppWindow.hpp"
#include "CoverCache.hpp"
#include "Database.hpp"
#include "Http.hpp"
#include "PlaytimeTracker.hpp"
#include "Settings.hpp"

#include <adwaita.h>
#include <glib/gstdio.h>

#include <cstdio>
#include <stdexcept>

namespace {
kr2lib::AppWindow *g_window = nullptr;

// Debug utility (KR2LIB_DEBUG_TREE=1): dumps the widget tree with visibility,
// mapping, allocations, and window-controls presence, to diagnose layout
// issues like missing CSD buttons.
void dumpTree(GtkWidget *w, int depth) {
  if (!GTK_IS_WIDGET(w)) return;
  GdkRectangle alloc{};
  gtk_widget_get_allocation(w, &alloc);
  std::fprintf(stdout, "%*s%-28s vis=%d mapped=%d %dx%d@%d,%d", depth * 2, "",
               G_OBJECT_TYPE_NAME(w), gtk_widget_get_visible(w),
               gtk_widget_get_mapped(w), alloc.width, alloc.height, alloc.x, alloc.y);
  if (GTK_IS_WINDOW_CONTROLS(w)) std::fprintf(stdout, "  <<<< WINDOW CONTROLS");
  std::fprintf(stdout, "\n");
  for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
    dumpTree(c, depth + 1);
  }
}

void dumpHeaderBars(GtkWidget *w) {
  if (GTK_IS_HEADER_BAR(w) || w && g_type_is_a(G_OBJECT_TYPE(w), g_type_from_name("AdwHeaderBar"))) {
    gboolean endBtns = FALSE, startBtns = FALSE;
    g_object_get(G_OBJECT(w), "show-end-title-buttons", &endBtns, "show-start-title-buttons",
                 &startBtns, nullptr);
    std::fprintf(stdout, "HEADERBAR %p end=%d start=%d mapped=%d vis=%d\n", (void *)w, endBtns,
                 startBtns, gtk_widget_get_mapped(w), gtk_widget_get_visible(w));
  }
  for (GtkWidget *c = gtk_widget_get_first_child(w); c; c = gtk_widget_get_next_sibling(c)) {
    dumpHeaderBars(c);
  }
}

void debugDump() {
  if (!g_window || !g_window->window) return;
  std::fprintf(stdout, "=== window controls debug dump ===\n");
  dumpHeaderBars(g_window->window);
  dumpTree(g_window->window, 0);
  std::fflush(stdout);
}
}

int main(int argc, char **argv) {
  using namespace kr2lib;

  adw_init();

  try {
    const std::string base = std::string(g_get_user_data_dir()) + "/kirisame";
    const std::string dataDir = base + "/library";
    // Rename the pre-rename kirikinux library directory on first run.
    const std::string oldData =
        std::string(g_get_user_data_dir()) + "/kirikinux/library";
    if (g_file_test(oldData.c_str(), G_FILE_TEST_IS_DIR) &&
        !g_file_test(dataDir.c_str(), G_FILE_TEST_EXISTS)) {
      g_mkdir_with_parents(base.c_str(), 0700);
      g_rename(oldData.c_str(), dataDir.c_str());
    }
    g_mkdir_with_parents(dataDir.c_str(), 0700);
    Database::instance().open(dataDir + "/library.db");
    CoverCache::init();
    // Downscale oversized covers left by older builds, off the startup path.
    runAsync([]() { CoverCache::migrateExisting(); });
    // Sessions left open by a previous crash are closed at their heartbeat.
    Database::instance().closeOrphanSessions(g_get_real_time() / G_USEC_PER_SEC);
    applyTheme();
  } catch (const std::exception &e) {
    std::fprintf(stderr, "Kirisame-Library: init failed: %s\n", e.what());
    return 1;
  }

  AdwApplication *app = ADW_APPLICATION(
      g_object_new(ADW_TYPE_APPLICATION, "application-id", "io.github.pigyee.Kirisame",
                   "flags", G_APPLICATION_NON_UNIQUE, nullptr));

  {
    // "View log" toasts open the sync log with the default text editor.
    GSimpleAction *openLog = g_simple_action_new("open-sync-log", nullptr);
    g_signal_connect(openLog, "activate",
                     G_CALLBACK(+[](GSimpleAction *, GVariant *, gpointer) {
                       const std::string path =
                           std::string(g_get_user_data_dir()) + "/kirikinux/sync.log";
                       FILE *f = fopen(path.c_str(), "a");
                       if (f) fclose(f);
                       gchar *uri = g_strdup_printf("file://%s", path.c_str());
                       GError *err = nullptr;
                       g_app_info_launch_default_for_uri(uri, nullptr, &err);
                       if (err) {
                         std::fprintf(stderr, "open sync log: %s\n", err->message);
                         g_error_free(err);
                       }
                       g_free(uri);
                     }),
                     nullptr);
    g_action_map_add_action(G_ACTION_MAP(app), G_ACTION(openLog));
    g_object_unref(openLog);
  }

  g_signal_connect(app, "activate",
                   G_CALLBACK(+[](GtkApplication *app, gpointer) {
                     // CSS: green "running" dot next to a game's name.
                     GtkCssProvider *css = gtk_css_provider_new();
                     gtk_css_provider_load_from_string(css, ".kr2-running-dot { color: #2ec27e; font-size: 9px; }");
                     gtk_style_context_add_provider_for_display(
                         gdk_display_get_default(), GTK_STYLE_PROVIDER(css),
                         GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
                     g_object_unref(css);
                     if (!g_window) {
                       g_window = AppWindow::create();
                       PlaytimeTracker::instance().setCallbacks(
                           {[](int64_t, int64_t) {
                             if (g_window) {
                               g_window->refreshLibrary();
                               g_window->refreshStats();
                             }
                           }});
                     }
                     g_window->show();
                     if (g_getenv("KR2LIB_DEBUG_TREE")) {
                       g_timeout_add_seconds(3, G_SOURCE_FUNC(+[](gpointer) {
                                               debugDump();
                                               return G_SOURCE_REMOVE;
                                             }),
                                             nullptr);
                     }
                   }),
                   nullptr);

  const int ret = g_application_run(G_APPLICATION(app), argc, argv);
  PlaytimeTracker::instance().shutdown();
  g_object_unref(app);
  return ret;
}
