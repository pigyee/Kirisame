// SPDX-License-Identifier: AGPL-3.0-only
#include "AppWindow.hpp"

#include "AddGameDialog.hpp"
#include "BatchImportDialog.hpp"
#include "CoverCache.hpp"
#include "Database.hpp"
#include "I18n.hpp"
#include "PlaytimeTracker.hpp"
#include "SyncService.hpp"
#include "UICommon.hpp"

#include <algorithm>
#include <cstring>

namespace kr2lib {

namespace {

// Double-click on a card launches the game directly.
void onCardActivated(GtkFlowBox *, GtkFlowBoxChild *child, gpointer data) {
  auto *self = static_cast<LibraryPage *>(data);
  if (self->selectionMode()) return; // selection mode: clicks only toggle
  const auto game = widgetGame(GTK_WIDGET(child));
  if (!game) return;
  const int64_t id = game->id;
  PlaytimeTracker::instance().launch(
      *game, [self, id](bool ok, const std::string &error) {
        if (!ok) {
          self->appWindow().toast(error == "player-not-found"     ? tr("player_missing")
                                                  : error == "onsyuri-not-found" ? tr("ons_missing")
                                                              : g_strdup_printf(tr("launch_failed"),
                                                                                error.c_str()));
        }
        // Show/hide the running dot immediately.
        self->appWindow().refreshLibrary();
      });
}

} // namespace

LibraryPage::LibraryPage(AppWindow &win) : win_(win) {
  std::fprintf(stderr, "[kr2lib] LibraryPage ctor this=%p\n", (void *)this);
  root = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);

  GtkWidget *header = adw_header_bar_new();
  GtkWidget *title = adw_window_title_new(tr("nav_library"), nullptr);
  adw_header_bar_set_title_widget(ADW_HEADER_BAR(header), title);

  search_ = GTK_SEARCH_ENTRY(gtk_search_entry_new());
  gtk_search_entry_set_placeholder_text(search_, tr("search_placeholder"));
  gtk_widget_set_size_request(GTK_WIDGET(search_), 220, -1);
  adw_header_bar_pack_start(ADW_HEADER_BAR(header), GTK_WIDGET(search_));
  searchWeak = GTK_WIDGET(search_);
  g_object_add_weak_pointer(G_OBJECT(search_), (gpointer *)&searchWeak);

  // Sort dropdown.
  GtkStringList *sortList = gtk_string_list_new(nullptr);
  for (const char *k : {"sort_recent", "sort_added", "sort_name", "sort_rating", "sort_time"})
    gtk_string_list_append(sortList, tr(k));
  sort_ = GTK_DROP_DOWN(gtk_drop_down_new(G_LIST_MODEL(sortList), nullptr));
  gtk_drop_down_set_selected(sort_, 0);
  adw_header_bar_pack_start(ADW_HEADER_BAR(header), GTK_WIDGET(sort_));

  // Status filter dropdown.
  GtkStringList *filterList = gtk_string_list_new(nullptr);
  for (const char *k : {"filter_all", "status_0", "status_1", "status_2", "status_3"})
    gtk_string_list_append(filterList, tr(k));
  filter_ = GTK_DROP_DOWN(gtk_drop_down_new(G_LIST_MODEL(filterList), nullptr));
  gtk_drop_down_set_selected(filter_, 0);
  adw_header_bar_pack_start(ADW_HEADER_BAR(header), GTK_WIDGET(filter_));

  // Multi-select mode toggle (batch save operations in the action bar).
  selectBtn_ = GTK_TOGGLE_BUTTON(gtk_toggle_button_new());
  GtkWidget *selIcon = gtk_image_new_from_icon_name("object-select-symbolic");
  gtk_button_set_child(GTK_BUTTON(selectBtn_), selIcon);
  gtk_widget_add_css_class(GTK_WIDGET(selectBtn_), "flat");
  gtk_widget_set_tooltip_text(GTK_WIDGET(selectBtn_), tr("batch_select"));
  adw_header_bar_pack_end(ADW_HEADER_BAR(header), GTK_WIDGET(selectBtn_));
  connect(GTK_WIDGET(selectBtn_), "toggled", [this]() {
    setSelectionMode(gtk_toggle_button_get_active(selectBtn_) == TRUE);
  });

  // Batch import (folder scan).
  GtkWidget *batchBtn = gtk_button_new_from_icon_name("view-grid-symbolic");
  gtk_widget_add_css_class(batchBtn, "flat");
  gtk_widget_set_tooltip_text(batchBtn, tr("batch_import"));
  adw_header_bar_pack_end(ADW_HEADER_BAR(header), batchBtn);
  connect(batchBtn, "clicked", [this]() { BatchImportDialog::show(win_); });

  GtkWidget *addBtn = gtk_button_new_from_icon_name("list-add-symbolic");
  gtk_widget_add_css_class(addBtn, "flat");
  gtk_widget_set_tooltip_text(addBtn, tr("add_game"));
  adw_header_bar_pack_end(ADW_HEADER_BAR(header), addBtn);
  connect(addBtn, "clicked", [this]() { AddGameDialog::show(win_); });

  // Grid area: responsive — the FlowBox re-fits columns as the window
  // resizes; cards stretch to fill their cell (covers keep a 2:3 aspect via
  // the .kr2-cover CSS class).
  flow_ = GTK_FLOW_BOX(gtk_flow_box_new());
  gtk_flow_box_set_selection_mode(flow_, GTK_SELECTION_SINGLE);
  g_signal_connect(flow_, "selected-children-changed",
                   G_CALLBACK(+[](GtkFlowBox *, gpointer data) {
                     static_cast<LibraryPage *>(data)->updateSelectionCount();
                   }), this);
  gtk_flow_box_set_min_children_per_line(flow_, 2);
  gtk_flow_box_set_max_children_per_line(flow_, 12);
  gtk_flow_box_set_homogeneous(flow_, TRUE);
  gtk_widget_set_valign(GTK_WIDGET(flow_), GTK_ALIGN_START);
  gtk_widget_set_hexpand(GTK_WIDGET(flow_), TRUE);
  g_signal_connect(flow_, "child-activated", G_CALLBACK(onCardActivated), this);

  empty_ = ADW_STATUS_PAGE(adw_status_page_new());
  adw_status_page_set_icon_name(empty_, "applications-games-symbolic");
  adw_status_page_set_title(empty_, tr("empty_title"));
  adw_status_page_set_description(empty_, tr("empty_body"));
  GtkWidget *addBig = gtk_button_new_with_label(tr("add_game"));
  gtk_widget_add_css_class(addBig, "pill");
  gtk_widget_add_css_class(addBig, "suggested-action");
  gtk_widget_set_halign(addBig, GTK_ALIGN_CENTER);
  connect(addBig, "clicked", [this]() { AddGameDialog::show(win_); });
  adw_status_page_set_child(empty_, addBig);

  scroller_ = gtk_scrolled_window_new();
  gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroller_), GTK_POLICY_NEVER,
                                 GTK_POLICY_AUTOMATIC);
  gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroller_), GTK_WIDGET(flow_));
  gtk_widget_set_vexpand(scroller_, TRUE);
  gtk_box_append(GTK_BOX(root), GTK_WIDGET(empty_));
  gtk_box_append(GTK_BOX(root), scroller_);

  // Batch-selection action bar (hidden until the select toggle is on).
  actionBar_ = gtk_action_bar_new();
  selCount_ = GTK_LABEL(gtk_label_new(tr("batch_none")));
  gtk_widget_add_css_class(GTK_WIDGET(selCount_), "heading");
  gtk_widget_set_hexpand(GTK_WIDGET(selCount_), TRUE);
  gtk_action_bar_pack_start(GTK_ACTION_BAR(actionBar_), GTK_WIDGET(selCount_));

  struct BarBtn {
    const char *label;
    bool destructive;
    void (LibraryPage::*run)();
  };
  const BarBtn barBtns[] = {
      {"batch_select_all", false, &LibraryPage::runBatchSelectAll},
      {"batch_upload", false, &LibraryPage::runBatchUpload},
      {"batch_download", false, &LibraryPage::runBatchDownload},
      {"batch_del_cloud", true, &LibraryPage::runBatchDelCloud},
      {"batch_del_local", true, &LibraryPage::runBatchDelLocal},
      {"batch_remove", true, &LibraryPage::runBatchRemoveLib},
  };
  for (const auto &b : barBtns) {
    GtkWidget *btn = gtk_button_new_with_label(tr(b.label));
    if (b.destructive) gtk_widget_add_css_class(btn, "destructive-action");
    gtk_widget_add_css_class(btn, "flat");
    gtk_action_bar_pack_start(GTK_ACTION_BAR(actionBar_), btn);
    connect(btn, "clicked", [this, b]() { (this->*b.run)(); });
  }
  GtkWidget *doneBtn = gtk_button_new_with_label(tr("batch_exit"));
  gtk_widget_add_css_class(doneBtn, "flat");
  gtk_action_bar_pack_end(GTK_ACTION_BAR(actionBar_), doneBtn);
  connect(doneBtn, "clicked", [this]() {
    gtk_toggle_button_set_active(selectBtn_, FALSE); // triggers setSelectionMode(false)
  });
  gtk_widget_set_visible(actionBar_, FALSE);
  gtk_box_append(GTK_BOX(root), actionBar_);

  // Responsive grid: recompute column count + card sizes when the width
  // changes (the scrolled window's horizontal adjustment tracks it).
  g_signal_connect(gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(scroller_)),
                   "changed", G_CALLBACK(+[](GtkAdjustment *, gpointer data) {
                     static_cast<LibraryPage *>(data)->refitGrid();
                   }),
                   this);

  connect(search_, "search-changed", [this]() { rebuildGrid(); });
  connect(sort_, "notify::selected", [this]() { rebuildGrid(); });
  connect(filter_, "notify::selected", [this]() { rebuildGrid(); });

  // The header must be the FIRST child: the expanding scroller would
  // otherwise push it to the bottom of the window.
  gtk_box_prepend(GTK_BOX(root), header);
  refresh();
}

void LibraryPage::refitGrid() {
  // Target a card width of ~170-260 px: pick a column count that fills the
  // grid width and give every card an explicit 2:3 size request.
  const int width = static_cast<int>(gtk_adjustment_get_upper(
      gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(scroller_))));
  if (width < 100) return;
  int cols = std::clamp(width / 190, 2, 12);
  gtk_flow_box_set_min_children_per_line(flow_, cols);
  gtk_flow_box_set_max_children_per_line(flow_, cols);
  const int cardW = std::max(120, width / cols - 20);
  const int cardH = cardW * 3 / 2;
  GtkWidget *child = gtk_widget_get_first_child(GTK_WIDGET(flow_));
  while (child) {
    GtkWidget *cardBox = gtk_flow_box_child_get_child(GTK_FLOW_BOX_CHILD(child));
    if (cardBox) {
      auto *cover = static_cast<GtkWidget *>(
          g_object_get_data(G_OBJECT(cardBox), "kr2lib-card-cover"));
      if (cover) gtk_widget_set_size_request(cover, cardW, cardH);
    }
    child = gtk_widget_get_next_sibling(child);
  }
}

void LibraryPage::refresh() { rebuildGrid(); }

namespace {

// One cover card: cover (with load spinner), name + info button, meta line.
GtkWidget *buildCard(const Game &game, LibraryPage *page) {
  GtkWidget *card = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
  gtk_widget_set_hexpand(card, TRUE);
  gtk_widget_add_css_class(card, "kr2-card");

  GtkWidget *cover = coverWidget(game.coverPath, 160);
  // The refit pass stores explicit sizes here; remember the widget for it.
  g_object_set_data(G_OBJECT(card), "kr2lib-card-cover", cover);
  gtk_box_append(GTK_BOX(card), cover);
  // Lazy re-download: cache cleared (or file lost) but the source URL is known.
  if (!game.coverUrl.empty() &&
      (game.coverPath.empty() ||
       !g_file_test(game.coverPath.c_str(), G_FILE_TEST_EXISTS))) {
    const int64_t gid = game.id;
    const std::string url = game.coverUrl;
    CoverCache::fetch(url, [gid](const std::string &coverPath) {
      if (coverPath.empty()) return;
      auto g = Database::instance().gameById(gid);
      if (g && g->coverPath != coverPath) {
        g->coverPath = coverPath;
        Database::instance().updateGame(*g);
      }
    });
  }

  GtkWidget *nameRow = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
  if (PlaytimeTracker::instance().isRunning(game.id)) {
    GtkWidget *dot = gtk_label_new("●");
    gtk_widget_add_css_class(dot, "kr2-running-dot");
    gtk_widget_set_valign(dot, GTK_ALIGN_CENTER);
    gtk_box_append(GTK_BOX(nameRow), dot);
  }
  GtkWidget *name = gtk_label_new(game.name.c_str());
  gtk_label_set_ellipsize(GTK_LABEL(name), PANGO_ELLIPSIZE_END);
  gtk_label_set_lines(GTK_LABEL(name), 1);
  gtk_widget_set_hexpand(name, TRUE);
  gtk_widget_set_halign(name, GTK_ALIGN_CENTER);
  gtk_widget_set_margin_start(name, 4);
  gtk_widget_add_css_class(name, "caption-heading");
  gtk_box_append(GTK_BOX(nameRow), name);

  GtkWidget *infoBtn = gtk_button_new_from_icon_name("dialog-information-symbolic");
  gtk_widget_add_css_class(infoBtn, "flat");
  gtk_widget_add_css_class(infoBtn, "dimmed");
  gtk_widget_set_tooltip_text(infoBtn, tr("game_details"));
  // Open the detail page for this game when clicked.
  struct InfoCtx {
    LibraryPage *page;
    int64_t gameId;
  };
  auto *infoCtx = new InfoCtx{page, game.id};
  g_signal_connect_data(infoBtn, "clicked",
                        G_CALLBACK(+[](GtkButton *, gpointer data) {
                          auto *ctx = static_cast<InfoCtx *>(data);
                          const auto g = Database::instance().gameById(ctx->gameId);
                          if (g) ctx->page->appWindow().openDetail(*g);
                        }),
                        infoCtx, [](gpointer data, GClosure *) { delete static_cast<InfoCtx *>(data); },
                        static_cast<GConnectFlags>(0));
  gtk_box_append(GTK_BOX(nameRow), infoBtn);
  gtk_box_append(GTK_BOX(card), nameRow);

  gchar *info;
  if (game.rating > 0) {
    info = g_strdup_printf("★ %.1f · %s", game.rating, formatPlaytime(game.totalSeconds).c_str());
  } else {
    info = g_strdup(formatPlaytime(game.totalSeconds).c_str());
  }
  GtkWidget *meta = gtk_label_new(info);
  g_free(info);
  gtk_widget_add_css_class(meta, "dimmed");
  gtk_widget_add_css_class(meta, "caption");
  gtk_box_append(GTK_BOX(card), meta);

  GtkWidget *flowChild = gtk_flow_box_child_new();
  gtk_widget_set_hexpand(flowChild, TRUE);
  gtk_flow_box_child_set_child(GTK_FLOW_BOX_CHILD(flowChild), card);
  setWidgetGame(flowChild, game);
  return flowChild;
}

} // namespace

void LibraryPage::rebuildGrid() {
  std::fprintf(stderr, "[kr2lib] rebuildGrid this=%p #%d searchWeak=%p mapped=%d\n",
               (void *)this, ++rebuildCount, (void *)searchWeak,
               searchWeak ? (int)gtk_widget_get_mapped(searchWeak) : -1);
  if (!searchWeak) {
    std::fprintf(stderr, "[kr2lib] BUG: search entry finalized before rebuildGrid!\n");
    return;
  }
  const std::string query = gtk_editable_get_text(GTK_EDITABLE(search_));
  const int filter = static_cast<int>(gtk_drop_down_get_selected(filter_)) - 1;
  static const char *sortKeys[] = {"recent", "added", "name", "rating", "time"};
  const unsigned int sortIdx = gtk_drop_down_get_selected(sort_);
  const char *sort = sortKeys[sortIdx < 5 ? sortIdx : 0];

  std::vector<Game> games = Database::instance().listGames(query, filter, sort);

  // Wipe and repopulate the grid.
  GtkWidget *child;
  while ((child = gtk_widget_get_first_child(GTK_WIDGET(flow_))) != nullptr) {
    gtk_flow_box_remove(flow_, child);
  }

  const bool empty = games.empty();
  gtk_widget_set_visible(GTK_WIDGET(empty_), empty);
  gtk_widget_set_visible(scroller_, !empty);
  if (empty) return;

  for (const auto &g : games) gtk_flow_box_append(flow_, buildCard(g, this));
}

// ------------------------------------------------- batch selection mode

std::vector<Game> LibraryPage::selectedGames() {
  std::vector<Game> out;
  gtk_flow_box_selected_foreach(
      flow_,
      +[](GtkFlowBox *, GtkFlowBoxChild *child, gpointer data) {
        auto g = widgetGame(GTK_WIDGET(child));
        if (g) static_cast<std::vector<Game> *>(data)->push_back(*g);
      },
      &out);
  return out;
}

void LibraryPage::setSelectionMode(bool on) {
  selecting_ = on;
  gtk_flow_box_set_selection_mode(flow_, on ? GTK_SELECTION_MULTIPLE : GTK_SELECTION_SINGLE);
  gtk_widget_set_visible(actionBar_, on);
  if (!on) gtk_flow_box_unselect_all(flow_);
  updateSelectionCount();
}

void LibraryPage::updateSelectionCount() {
  if (!selecting_) return;
  gtk_label_set_text(selCount_,
                     g_strdup_printf(tr("batch_selected"), (int)selectedGames().size()));
}

void LibraryPage::runBatchSelectAll() {
  gtk_flow_box_select_all(flow_);
  updateSelectionCount();
}

// Sequential runner over the selected games; @p step holds itself so the
// chain can recurse. Toasts "done" when the queue drains.
void LibraryPage::runBatchChain(
    std::shared_ptr<std::vector<Game>> queue, std::shared_ptr<int> okCount,
    std::shared_ptr<int> failCount,
    const std::function<void(const Game &, const std::function<void(bool)> &)> &step1) {
  auto idx = std::make_shared<size_t>(0);
  auto step = std::make_shared<std::function<void()>>();
  *step = [this, queue, idx, okCount, failCount, step, step1]() {
    if (*idx >= queue->size()) {
      win_.toast(g_strdup_printf(tr("batch_done_fmt"), *okCount, *failCount));
      win_.refreshLibrary();
      gtk_toggle_button_set_active(selectBtn_, FALSE);
      return;
    }
    const Game g = (*queue)[*idx];
    step1(g, [this, okCount, failCount, idx, step](bool o) {
      o ? (*okCount)++ : (*failCount)++;
      (*idx)++;
      if (*step) (*step)();
    });
  };
  (*step)();
}

void LibraryPage::runBatchUpload() { runBatchSync(0); }
void LibraryPage::runBatchDownload() { runBatchSync(1); }

void LibraryPage::runBatchSync(int dir) {
  const auto games = selectedGames();
  if (games.empty()) {
    win_.toast(tr("batch_none"));
    return;
  }
  const auto direction =
      dir == 0 ? SyncService::Direction::kUpload : SyncService::Direction::kDownload;
  auto queue = std::make_shared<std::vector<Game>>(games);
  auto okCount = std::make_shared<int>(0);
  auto failCount = std::make_shared<int>(0);
  runBatchChain(queue, okCount, failCount,
                [direction](const Game &g, const std::function<void(bool)> &next) {
                  SyncService::syncAsync(g, direction,
                                         [next](bool ok, int, SyncLog) { next(ok); });
                });
}

void LibraryPage::runBatchDelCloud() { runBatchDelete(true); }
void LibraryPage::runBatchDelLocal() { runBatchDelete(false); }

void LibraryPage::runBatchDelete(bool cloud) {
  const auto games = selectedGames();
  if (games.empty()) {
    win_.toast(tr("batch_none"));
    return;
  }
  char *body = g_strdup_printf(tr(cloud ? "batch_del_cloud_body" : "batch_del_local_body"),
                               (int)games.size());
  confirmDialog(win_.window, tr("batch_confirm_title"), body,
                [this, games, cloud]() {
                  auto queue = std::make_shared<std::vector<Game>>(games);
                  auto okCount = std::make_shared<int>(0);
                  auto failCount = std::make_shared<int>(0);
                  runBatchChain(queue, okCount, failCount,
                                [cloud](const Game &g, const std::function<void(bool)> &next) {
                                  if (cloud) {
                                    SyncService::deleteRemoteSavesAsync(
                                        g, [next](bool ok, SyncLog) { next(ok); });
                                  } else {
                                    SyncService::deleteLocalSavesAsync(
                                        g, [next](bool ok, int, SyncLog) { next(ok); });
                                  }
                                });
                });
  g_free(body);
}

void LibraryPage::runBatchRemoveLib() {
  const auto games = selectedGames();
  if (games.empty()) {
    win_.toast(tr("batch_none"));
    return;
  }
  char *body = g_strdup_printf(tr("batch_remove_body"), (int)games.size());
  confirmDialog(win_.window, tr("batch_confirm_title"), body, [this, games]() {
    int ok = 0, fail = 0;
    for (const auto &g : games) {
      try {
        Database::instance().removeGame(g.id);
        ok++;
      } catch (const std::exception &) {
        fail++;
      }
    }
    win_.toast(g_strdup_printf(tr("batch_done_fmt"), ok, fail));
    win_.refreshLibrary();
    gtk_toggle_button_set_active(selectBtn_, FALSE);
  });
  g_free(body);
}

} // namespace kr2lib
