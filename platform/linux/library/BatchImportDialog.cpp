// SPDX-License-Identifier: AGPL-3.0-only
#include "BatchImportDialog.hpp"

#include "GameLauncher.hpp"
#include "Http.hpp"
#include "I18n.hpp"
#include "MetaSource.hpp"
#include "Settings.hpp"
#include "UICommon.hpp"
#include "VndbClient.hpp"

#include <glib/gstdio.h>

#include <dirent.h>
#include <sys/stat.h>

#include <algorithm>
#include <memory>
#include <string>
#include <vector>

namespace kr2lib {

namespace {

struct Candidate {
  std::string path;
  std::string name; // default display name (dir/file name)
};

// A game dir: contains startup.tjs or any *.xp3; an XP3 file: candidate itself.
bool dirLooksLikeGame(const std::string &dir) {
  DIR *d = opendir(dir.c_str());
  if (!d) return false;
  struct dirent *ent;
  bool game = false;
  while ((ent = readdir(d)) != nullptr) {
    const std::string name = ent->d_name;
    if (name == "." || name == "..") continue;
    std::string lower = name;
    for (auto &c : lower) c = static_cast<char>(g_ascii_tolower(c));
    if (lower == "startup.tjs") {
      game = true;
      break;
    }
    if (lower.size() > 4 && lower.substr(lower.size() - 4) == ".xp3") {
      game = true;
      break;
    }
  }
  closedir(d);
  return game;
}

std::vector<Candidate> scanForGames(const std::string &root) {
  std::vector<Candidate> out;
  DIR *d = opendir(root.c_str());
  if (!d) return out;
  struct dirent *ent;
  while ((ent = readdir(d)) != nullptr) {
    const std::string name = ent->d_name;
    if (name == "." || name == "..") continue;
    const std::string full = root + "/" + name;
    struct stat st{};
    if (stat(full.c_str(), &st) != 0) continue;
    if (S_ISDIR(st.st_mode)) {
      if (dirLooksLikeGame(full)) out.push_back({full, name});
    } else if (name.size() > 4) {
      std::string lower = name;
      for (auto &c : lower) c = static_cast<char>(g_ascii_tolower(c));
      if (lower.substr(lower.size() - 4) == ".xp3")
        out.push_back({full, name.substr(0, name.size() - 4)});
    }
  }
  closedir(d);
  std::sort(out.begin(), out.end(),
            [](const Candidate &a, const Candidate &b) { return a.name < b.name; });
  return out;
}

} // namespace

void BatchImportDialog::show(AppWindow &win) {
  AdwDialog *dialog = adw_dialog_new();
  adw_dialog_set_title(dialog, tr("batch_import"));
  adw_dialog_set_content_width(dialog, 560);
  adw_dialog_set_content_height(dialog, 560);

  GtkWidget *header = adw_header_bar_new();
  GtkWidget *closeBtn = gtk_button_new_with_label(tr("close"));
  gtk_widget_add_css_class(closeBtn, "flat");
  adw_header_bar_pack_end(ADW_HEADER_BAR(header), closeBtn);

  GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
  gtk_widget_set_margin_top(box, 12);
  gtk_widget_set_margin_bottom(box, 12);
  gtk_widget_set_margin_start(box, 18);
  gtk_widget_set_margin_end(box, 18);

  GtkWidget *pickBtn = gtk_button_new_with_label(tr("batch_pick_folder"));
  gtk_widget_add_css_class(pickBtn, "suggested-action");
  gtk_box_append(GTK_BOX(box), pickBtn);

  GtkLabel *status = GTK_LABEL(gtk_label_new(nullptr));
  gtk_label_set_wrap(status, TRUE);
  gtk_widget_set_halign(GTK_WIDGET(status), GTK_ALIGN_START);
  gtk_box_append(GTK_BOX(box), GTK_WIDGET(status));

  GtkListBox *list = GTK_LIST_BOX(gtk_list_box_new());
  gtk_list_box_set_selection_mode(list, GTK_SELECTION_NONE);
  gtk_widget_add_css_class(GTK_WIDGET(list), "boxed-list");
  GtkWidget *scroll = gtk_scrolled_window_new();
  gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), GTK_WIDGET(list));
  gtk_widget_set_vexpand(scroll, TRUE);
  gtk_box_append(GTK_BOX(box), scroll);

  GtkWidget *importBtn = gtk_button_new_with_label(tr("import_selected"));
  gtk_widget_add_css_class(importBtn, "pill");
  gtk_widget_set_sensitive(importBtn, FALSE);
  gtk_box_append(GTK_BOX(box), importBtn);

  GtkWidget *page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
  gtk_box_append(GTK_BOX(page), header);
  gtk_box_append(GTK_BOX(page), gtk_separator_new(GTK_ORIENTATION_HORIZONTAL));
  gtk_box_append(GTK_BOX(page), box);
  adw_dialog_set_child(dialog, page);
  adw_dialog_present(dialog, win.window);
  connect(closeBtn, "clicked", [dialog]() { adw_dialog_close(dialog); });

  // --- scan ---------------------------------------------------------------
  connect(pickBtn, "clicked", [dialog, list, status, importBtn]() {
    GtkFileDialog *fd = gtk_file_dialog_new();
    gtk_file_dialog_set_title(fd, tr("batch_pick_folder"));
    gtk_file_dialog_open(fd, nullptr, nullptr,
                         +[](GObject *source, GAsyncResult *res, gpointer data) {
                           auto *dlg = static_cast<AdwDialog *>(data);
                           GError *err = nullptr;
                           GFile *file =
                               gtk_file_dialog_open_finish(GTK_FILE_DIALOG(source), res, &err);
                           if (err) g_error_free(err);
                           if (!file) return;
                           gchar *path = g_file_get_path(file);
                           g_object_unref(file);
                           if (!path) return;

                           GtkListBox *listBox = GTK_LIST_BOX(
                               g_object_get_data(G_OBJECT(dlg), "kr2lib-list"));
                           GtkLabel *st = GTK_LABEL(g_object_get_data(G_OBJECT(dlg),
                                                                     "kr2lib-status"));
                           GtkWidget *import = GTK_WIDGET(
                               g_object_get_data(G_OBJECT(dlg), "kr2lib-import"));

                           // Clear old rows.
                           GtkWidget *child;
                           while ((child = gtk_widget_get_first_child(GTK_WIDGET(listBox))) !=
                                  nullptr)
                             gtk_list_box_remove(listBox, child);

                           auto candidates = scanForGames(path);
                           int added = 0;
                           for (const auto &c : candidates) {
                             // Skip games that are already in the library.
                             if (Database::instance().gameByPath(c.path)) continue;
                             GtkWidget *rowBox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
                             GtkCheckButton *check =
                                 GTK_CHECK_BUTTON(gtk_check_button_new());
                             gtk_check_button_set_active(check, TRUE);
                             gtk_box_append(GTK_BOX(rowBox), GTK_WIDGET(check));
                             GtkWidget *col = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
                             GtkWidget *nameL = gtk_label_new(c.name.c_str());
                             gtk_label_set_xalign(GTK_LABEL(nameL), 0.0f);
                             gtk_widget_set_hexpand(nameL, TRUE);
                             gtk_box_append(GTK_BOX(col), nameL);
                             GtkWidget *pathL = gtk_label_new(c.path.c_str());
                             gtk_label_set_xalign(GTK_LABEL(pathL), 0.0f);
                             gtk_widget_add_css_class(pathL, "dimmed");
                             gtk_widget_add_css_class(pathL, "caption");
                             gtk_label_set_ellipsize(GTK_LABEL(pathL), PANGO_ELLIPSIZE_START);
                             gtk_box_append(GTK_BOX(col), pathL);
                             gtk_box_append(GTK_BOX(rowBox), col);
                             // Payload for the import step.
                             auto *cand = new Candidate(c);
                             g_object_set_data_full(G_OBJECT(check), "kr2lib-candidate", cand,
                                                    [](gpointer p) {
                                                      delete static_cast<Candidate *>(p);
                                                    });

                             GtkWidget *row = gtk_list_box_row_new();
                             gtk_list_box_row_set_child(GTK_LIST_BOX_ROW(row), rowBox);
                             gtk_list_box_append(listBox, row);
                             ++added;
                           }

                           gtk_label_set_text(st, added > 0
                                                      ? g_strdup_printf(tr("batch_found"), added)
                                                      : tr("batch_none"));
                           gtk_widget_set_sensitive(import, added > 0);
                           g_free(path);
                         },
                         dialog);
    g_object_unref(fd);
  });
  // Let the scan callback reach the widgets through the dialog object.
  g_object_set_data(G_OBJECT(dialog), "kr2lib-list", list);
  g_object_set_data(G_OBJECT(dialog), "kr2lib-status", status);
  g_object_set_data(G_OBJECT(dialog), "kr2lib-import", importBtn);

  // --- import -------------------------------------------------------------
  connect(importBtn, "clicked", [dialog, list, &win]() {
    std::vector<std::unique_ptr<Candidate>> picked;
    GtkWidget *row = gtk_widget_get_first_child(GTK_WIDGET(list));
    while (row) {
      if (GTK_IS_LIST_BOX_ROW(row)) {
        GtkWidget *rowBox = gtk_list_box_row_get_child(GTK_LIST_BOX_ROW(row));
        GtkWidget *w = gtk_widget_get_first_child(rowBox);
        if (w && GTK_IS_CHECK_BUTTON(w) &&
            gtk_check_button_get_active(GTK_CHECK_BUTTON(w))) {
          auto *cand = static_cast<Candidate *>(
              g_object_get_data(G_OBJECT(w), "kr2lib-candidate"));
          if (cand) picked.push_back(std::make_unique<Candidate>(*cand));
        }
      }
      row = gtk_widget_get_next_sibling(row);
    }
    if (picked.empty()) return;

    // Register every game first (so covers/ids exist), then auto-match in the
    // background against VNDB (rate-limited inside VndbClient).
    std::vector<int64_t> ids;
    int w = 0, h = 0;
    Settings::instance().defaultWindowSize(w, h);
    for (const auto &c : picked) {
      Game g;
      g.path = c->path;
      g.name = c->name;
      g.addedAt = g_get_real_time() / G_USEC_PER_SEC;
      g.engine = static_cast<int>(GameLauncher::detectEngine(c->path));
      g.winW = w;
      g.winH = h;
      g.fullscreen = Settings::instance().getBool(keys::kDefaultFullscreen, false) ? 1 : 0;
      ids.push_back(Database::instance().addGame(g));
    }
    adw_dialog_close(dialog);
    win.refreshLibrary();
    win.toast(g_strdup_printf(tr("batch_imported"), static_cast<int>(ids.size())));

    // Background VNDB auto-match, one game at a time (VndbClient rate-limits).
    struct MatchCtx {
      AppWindow *win;
      std::vector<int64_t> pending;
      std::function<void()> matchNext;
    };
    auto *ctx = new MatchCtx{&win, std::move(ids), nullptr};
    ctx->matchNext = [ctx]() {
      if (ctx->pending.empty()) {
        ctx->win->toast(tr("batch_match_done"));
        ctx->win->refreshLibrary();
        delete ctx;
        return;
      }
      const int64_t id = ctx->pending.front();
      ctx->pending.erase(ctx->pending.begin());
      runAsync([ctx, id]() {
        std::string err;
        auto name = Database::instance().gameById(id);
        if (name) {
          auto results = MetaSource::search(name->name, 1, &err);
          if (!results.empty()) {
            auto g = Database::instance().gameById(id);
            if (g) {
              VndbClient::applyToGame(*g, results.front(), {});
              Database::instance().updateGame(*g);
            }
          }
        }
        onMainThread([ctx]() {
          ctx->win->refreshLibrary();
          ctx->matchNext();
        });
      });
    };
    ctx->matchNext();
  });
}

} // namespace kr2lib
