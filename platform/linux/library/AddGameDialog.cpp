// SPDX-License-Identifier: AGPL-3.0-only
#include "AddGameDialog.hpp"

#include "AppWindow.hpp"
#include "CoverCache.hpp"
#include "GameLauncher.hpp"
#include "Http.hpp"
#include "I18n.hpp"
#include "MetaSource.hpp"
#include "Settings.hpp"
#include "UICommon.hpp"
#include "VndbClient.hpp"

#include <glib/gstdio.h>

#include <cmath>

namespace kr2lib {

namespace {

// Derives a friendly default name from the chosen path (folder or .xp3 file).
std::string defaultNameFor(const std::string &path) {
  std::string name = path;
  while (!name.empty() && name.back() == '/') name.pop_back();
  const size_t slash = name.rfind('/');
  name = slash == std::string::npos ? name : name.substr(slash + 1);
  const size_t dot = name.rfind('.');
  if (dot != std::string::npos) {
    std::string lower = name.substr(dot);
    for (auto &c : lower) c = static_cast<char>(g_ascii_tolower(c));
    if (lower == ".xp3") name = name.substr(0, dot);
  }
  return name.empty() ? path : name;
}

// Callback bundle shared by the async VNDB search.
struct SearchCtx {
  AppWindow *win;
  AdwDialog *dialog;
  GtkListBox *results;
  GtkLabel *status;
  std::string query;
};

// State for the VNDB result-list selection handler.
struct RowPayload {
  AppWindow *win;
  AdwDialog *dialog;
  std::function<void(const std::string &, std::optional<VndbEntry>)> add;
};

void onRowActivated(GtkListBox *, GtkListBoxRow *row, gpointer data) {
  auto *p = static_cast<RowPayload *>(data);
  auto *entry =
      static_cast<VndbEntry *>(g_object_get_data(G_OBJECT(row), "kr2lib-entry"));
  if (!p || !entry) return;
  const char *path = static_cast<const char *>(
      g_object_get_data(G_OBJECT(p->dialog), "kr2lib-path"));
  if (!path || !*path) {
    p->win->toast(tr("error"));
    return;
  }
  p->add(path, *entry);
}

} // namespace

void AddGameDialog::show(AppWindow &win) {
  AdwDialog *dialog = adw_dialog_new();
  adw_dialog_set_title(dialog, tr("add_game_title"));
  adw_dialog_set_content_width(dialog, 560);
  adw_dialog_set_content_height(dialog, 560);

  GtkWidget *header = adw_header_bar_new();
  adw_header_bar_set_show_back_button(ADW_HEADER_BAR(header), FALSE);
  GtkWidget *closeBtn = gtk_button_new_with_label(tr("close"));
  gtk_widget_add_css_class(closeBtn, "flat");
  adw_header_bar_pack_end(ADW_HEADER_BAR(header), closeBtn);

  GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
  gtk_widget_set_margin_top(box, 12);
  gtk_widget_set_margin_bottom(box, 12);
  gtk_widget_set_margin_start(box, 18);
  gtk_widget_set_margin_end(box, 18);

  // Path picking.
  GtkWidget *pickRow = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
  GtkWidget *folderBtn = gtk_button_new_with_label(tr("add_pick_folder"));
  GtkWidget *xp3Btn = gtk_button_new_with_label(tr("add_pick_xp3"));
  gtk_box_append(GTK_BOX(pickRow), folderBtn);
  gtk_box_append(GTK_BOX(pickRow), xp3Btn);
  gtk_box_append(GTK_BOX(box), pickRow);

  // Shows the currently selected path.
  GtkLabel *picked = GTK_LABEL(gtk_label_new(tr("add_none_selected")));
  gtk_label_set_ellipsize(picked, PANGO_ELLIPSIZE_MIDDLE);
  gtk_label_set_xalign(picked, 0.0f);
  gtk_widget_add_css_class(GTK_WIDGET(picked), "dimmed");
  gtk_widget_add_css_class(GTK_WIDGET(picked), "caption");
  gtk_label_set_selectable(picked, TRUE);
  gtk_box_append(GTK_BOX(box), GTK_WIDGET(picked));

  // Auto-detected engine for the picked path (KiriKiri for XP3 files, ONS for
  // directories with nscript.dat & co).
  GtkLabel *engineLbl = GTK_LABEL(gtk_label_new(nullptr));
  gtk_label_set_xalign(engineLbl, 0.0f);
  gtk_widget_add_css_class(GTK_WIDGET(engineLbl), "caption");
  gtk_box_append(GTK_BOX(box), GTK_WIDGET(engineLbl));

  // The dialog remembers the picked path in its object data.
  g_object_set_data(G_OBJECT(dialog), "kr2lib-path", (gpointer) "");
  g_object_set_data(G_OBJECT(dialog), "kr2lib-picked", picked);

  // Shared by both file-picker callbacks (they run as static trampolines, so
  // the setter lives in the dialog's object data).
  auto *setPathFn = new std::function<void(gchar *)>([dialog](gchar *path) {
    g_object_set_data_full(G_OBJECT(dialog), "kr2lib-path",
                           g_strdup(path ? path : ""), g_free);
    auto *lbl = static_cast<GtkLabel *>(
        g_object_get_data(G_OBJECT(dialog), "kr2lib-picked"));
    if (lbl) gtk_label_set_text(lbl, path && *path ? path : tr("add_none_selected"));
    // Auto-detect the engine for the picked path and show it.
    auto *eng = static_cast<GtkLabel *>(
        g_object_get_data(G_OBJECT(dialog), "kr2lib-engine"));
    if (eng) {
      if (path && *path) {
        gchar *txt = g_strdup_printf("%s: %s", tr("engine_label"),
                                     GameLauncher::detectEngine(path) == GameEngine::kOns
                                         ? tr("engine_ons")
                                         : tr("engine_kiri"));
        gtk_label_set_text(eng, txt);
        g_free(txt);
      } else {
        gtk_label_set_text(eng, nullptr);
      }
    }
    g_free(path);
  });
  g_object_set_data_full(G_OBJECT(dialog), "kr2lib-set-path", setPathFn,
                         [](gpointer p) {
                           delete static_cast<std::function<void(gchar *)> *>(p);
                         });
  g_object_set_data(G_OBJECT(dialog), "kr2lib-engine", engineLbl);

  connect(folderBtn, "clicked", [dialog]() {
    GtkFileDialog *fd = gtk_file_dialog_new();
    gtk_file_dialog_set_title(fd, tr("add_pick_folder"));
    // select_folder: gtk_file_dialog_open cannot return directories at all.
    gtk_file_dialog_select_folder(fd, nullptr, nullptr,
                                  +[](GObject *source, GAsyncResult *res, gpointer data) {
                           auto *dlg = static_cast<AdwDialog *>(data);
                           GError *err = nullptr;
                           GFile *file = gtk_file_dialog_select_folder_finish(
                               GTK_FILE_DIALOG(source), res, &err);
                           if (err) g_error_free(err);
                           if (!file) return;
                           gchar *path = g_file_get_path(file);
                           g_object_unref(file);
                           auto *setPicked = static_cast<std::function<void(gchar *)> *>(
                               g_object_get_data(G_OBJECT(dlg), "kr2lib-set-path"));
                           if (setPicked) (*setPicked)(path);
                           else g_free(path);
                         },
                         dialog);
    g_object_unref(fd);
  });
  connect(xp3Btn, "clicked", [dialog]() {
    GtkFileDialog *fd = gtk_file_dialog_new();
    gtk_file_dialog_set_title(fd, tr("add_pick_xp3"));
    GtkFileFilter *filter = gtk_file_filter_new();
    gtk_file_filter_set_name(filter, "XP3 (*.xp3)");
    gtk_file_filter_add_pattern(filter, "*.xp3");
    GListStore *store = g_list_store_new(GTK_TYPE_FILE_FILTER);
    g_list_store_append(store, filter);
    g_object_unref(filter);
    gtk_file_dialog_set_filters(fd, G_LIST_MODEL(store));
    g_object_unref(store);
    gtk_file_dialog_open(fd, nullptr, nullptr,
                         +[](GObject *source, GAsyncResult *res, gpointer data) {
                           auto *dlg = static_cast<AdwDialog *>(data);
                           GError *err = nullptr;
                           GFile *file = gtk_file_dialog_open_finish(GTK_FILE_DIALOG(source),
                                                                     res, &err);
                           if (err) g_error_free(err);
                           if (!file) return;
                           gchar *path = g_file_get_path(file);
                           g_object_unref(file);
                           auto *setPicked = static_cast<std::function<void(gchar *)> *>(
                               g_object_get_data(G_OBJECT(dlg), "kr2lib-set-path"));
                           if (setPicked) (*setPicked)(path);
                           else g_free(path);
                         },
                         dialog);
    g_object_unref(fd);
  });

  // VNDB search row.
  GtkWidget *searchRow = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
  GtkEntry *queryEntry = GTK_ENTRY(gtk_entry_new());
  gtk_entry_set_placeholder_text(queryEntry, tr("add_search_hint"));
  gtk_widget_set_hexpand(GTK_WIDGET(queryEntry), TRUE);
  GtkWidget *searchBtn = gtk_button_new_with_label(tr("add_search"));
  gtk_box_append(GTK_BOX(searchRow), GTK_WIDGET(queryEntry));
  gtk_box_append(GTK_BOX(searchRow), searchBtn);
  gtk_box_append(GTK_BOX(box), searchRow);

  GtkLabel *status = GTK_LABEL(gtk_label_new(nullptr));
  gtk_widget_set_halign(GTK_WIDGET(status), GTK_ALIGN_START);
  gtk_box_append(GTK_BOX(box), GTK_WIDGET(status));

  GtkListBox *results = GTK_LIST_BOX(gtk_list_box_new());
  gtk_widget_add_css_class(GTK_WIDGET(results), "boxed-list");
  GtkWidget *resultsScroll = gtk_scrolled_window_new();
  gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(resultsScroll), GTK_WIDGET(results));
  gtk_widget_set_vexpand(resultsScroll, TRUE);
  gtk_box_append(GTK_BOX(box), resultsScroll);

  GtkWidget *skipBtn = gtk_button_new_with_label(tr("add_skip"));
  gtk_widget_set_halign(skipBtn, GTK_ALIGN_END);
  gtk_box_append(GTK_BOX(box), skipBtn);

  GtkWidget *page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
  gtk_box_append(GTK_BOX(page), header);
  gtk_box_append(GTK_BOX(page), gtk_separator_new(GTK_ORIENTATION_HORIZONTAL));
  gtk_box_append(GTK_BOX(page), box);
  adw_dialog_set_child(dialog, page);
  adw_dialog_present(dialog, win.window);
  connect(closeBtn, "clicked", [dialog]() { adw_dialog_close(dialog); });

  // --- actions -------------------------------------------------------------

  auto addGameWithMetadata = [dialog, &win](const std::string &path,
                                            std::optional<VndbEntry> entry) {
    if (path.empty()) {
      win.toast(tr("error"));
      return;
    }
    if (Database::instance().gameByPath(path)) {
      win.toast(tr("add_exists"));
      return;
    }
    Game g;
    g.path = path;
    g.name = defaultNameFor(path);
    g.addedAt = g_get_real_time() / G_USEC_PER_SEC;
    g.engine = static_cast<int>(GameLauncher::detectEngine(path));
    int w = 0, h = 0;
    Settings::instance().defaultWindowSize(w, h);
    g.winW = w;
    g.winH = h;
    g.fullscreen = Settings::instance().getBool(keys::kDefaultFullscreen, false) ? 1 : 0;
    try {
      const int64_t id = Database::instance().addGame(g);
      auto gg = Database::instance().gameById(id);
      if (gg && entry) {
        // Fills titles/description/rating/tags and kicks off the cover download
        // (the callback persists the cover path and refreshes the grid).
        VndbClient::applyToGame(*gg, *entry, [&win](const std::string &) {
          win.refreshLibrary();
        });
        Database::instance().updateGame(*gg);
      }
    } catch (const std::exception &e) {
      win.toast(e.what());
      return;
    }
    win.refreshLibrary();
    win.toast(tr("add_done"));
    adw_dialog_close(dialog);
  };

  // Folder/XP3 chosen then "add without metadata".
  connect(skipBtn, "clicked", [dialog, addGameWithMetadata]() {
    const char *path =
        static_cast<const char *>(g_object_get_data(G_OBJECT(dialog), "kr2lib-path"));
    if (!path || !*path) {
      // No path picked yet: open the folder chooser inline.
      return;
    }
    addGameWithMetadata(path, std::nullopt);
  });

  connect(searchBtn, "clicked", [dialog, queryEntry, results, status, &win]() {
    const std::string query = gtk_editable_get_text(GTK_EDITABLE(queryEntry));
    if (query.empty()) return;
    gtk_label_set_text(status, tr("searching"));

    // Clear old result rows.
    GtkWidget *child;
    while ((child = gtk_widget_get_first_child(GTK_WIDGET(results))) != nullptr)
      gtk_list_box_remove(results, child);

    auto *ctx = new SearchCtx{&win, dialog, results, status, query};
    runAsync([ctx]() {
      std::string err;
      auto entries = MetaSource::search(ctx->query, 12, &err);
      onMainThread([ctx, entries, err]() {
        gtk_label_set_text(ctx->status, entries.empty() ? (err.empty() ? tr("no_results")
                                                                       : err.c_str())
                                                        : nullptr);
        for (const auto &e : entries) {
          GtkWidget *rowBox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
          GtkWidget *thumb = gtk_picture_new();
          gtk_widget_set_size_request(thumb, 40, 60);
          if (!e.coverUrl.empty()) {
            // Synchronous small fetch is avoided; show the placeholder until a
            // selection is made. Just leave the icon area empty here.
          }
          gtk_box_append(GTK_BOX(rowBox), thumb);
          GtkWidget *textCol = gtk_box_new(GTK_ORIENTATION_VERTICAL, 2);
          GtkWidget *title = gtk_label_new(VndbClient::displayTitle(e).c_str());
          gtk_label_set_xalign(GTK_LABEL(title), 0.0f);
          gtk_widget_set_hexpand(title, TRUE);
          gtk_box_append(GTK_BOX(textCol), title);
          gchar *meta = g_strdup_printf("%s · %s%s%.2f", e.developer.c_str(),
                                        e.released.c_str(),
                                        e.rating > 0 ? " ★" : "", e.rating);
          GtkWidget *metaL = gtk_label_new(meta);
          g_free(meta);
          gtk_label_set_xalign(GTK_LABEL(metaL), 0.0f);
          gtk_widget_add_css_class(metaL, "dimmed");
          gtk_widget_add_css_class(metaL, "caption");
          gtk_box_append(GTK_BOX(textCol), metaL);
          gtk_box_append(GTK_BOX(rowBox), textCol);

          GtkWidget *row = gtk_list_box_row_new();
          gtk_list_box_row_set_child(GTK_LIST_BOX_ROW(row), rowBox);
          auto *heap = new VndbEntry(e);
          g_object_set_data_full(G_OBJECT(row), "kr2lib-entry", heap,
                                 [](gpointer data) { delete static_cast<VndbEntry *>(data); });
          gtk_list_box_append(ctx->results, row);
        }
        delete ctx;
      });
    });
  });

  // Selecting a VNDB candidate applies its metadata to the picked path.
  auto *payload = new RowPayload{&win, dialog, addGameWithMetadata};
  g_signal_connect_data(results, "row-activated", G_CALLBACK(onRowActivated), payload,
                        [](gpointer data, GClosure *) { delete static_cast<RowPayload *>(data); },
                        static_cast<GConnectFlags>(0));
}

} // namespace kr2lib
