// SPDX-License-Identifier: AGPL-3.0-only
// Window + page classes for the GTK4 library app.
#pragma once

#include <adwaita.h>
#include <gtk/gtk.h>

#include <functional>
#include <memory>
#include <string>
#include <vector>

#include "Database.hpp"

namespace kr2lib {

class AppWindow {
public:
  GtkWidget *window = nullptr; // AdwApplicationWindow
  AdwToastOverlay *toasts = nullptr;
  AdwNavigationView *nav = nullptr;
  GtkStack *mainStack = nullptr;

  static AppWindow *create();
  void show();
  void toast(const std::string &msg);
  // Toast with a "view log" button that opens ~/.local/share/kirisame/sync.log.
  void toastLog(const std::string &msg);
  void openDetail(const Game &game);
  void refreshLibrary();
  void refreshStats();

  class LibraryPage *libraryPage = nullptr;
  class StatsPage *statsPage = nullptr;
};

class LibraryPage {
public:
  LibraryPage(const LibraryPage &) = delete;
  LibraryPage &operator=(const LibraryPage &) = delete;
  GtkWidget *root = nullptr; // GtkBox (toolbar + scrolled flowbox)
  explicit LibraryPage(AppWindow &win);
  void refresh();
  void refitGrid();
  AppWindow &appWindow() { return win_; }
  // True while the multi-select toolbar is active (card activation ignored).
  bool selectionMode() const { return selecting_; }

private:
  // --- batch selection mode ------------------------------------------------
  std::vector<Game> selectedGames();
  void setSelectionMode(bool on);
  void updateSelectionCount();
  void runBatchSelectAll();
  void runBatchUpload();
  void runBatchDownload();
  void runBatchDelCloud();
  void runBatchDelLocal();
  void runBatchRemoveLib();
  void runBatchSync(int dir); // 0 = upload, 1 = download (SyncService::Direction)
  void runBatchDelete(bool cloud);
  // Sequential runner: pops games off @p queue, calls @p step1 per game, and
  // toasts "done" when the chain drains.
  void runBatchChain(std::shared_ptr<std::vector<Game>> queue,
                     std::shared_ptr<int> okCount, std::shared_ptr<int> failCount,
                     const std::function<void(const Game &, const std::function<void(bool)> &)> &step1);
  void rebuildGrid();
  AppWindow &win_;
  GtkSearchEntry *search_ = nullptr;
  GtkDropDown *sort_ = nullptr;
  GtkDropDown *filter_ = nullptr;
  GtkFlowBox *flow_ = nullptr;
  AdwStatusPage *empty_ = nullptr;
  GtkWidget *scroller_ = nullptr;
  GtkWidget *searchWeak = nullptr;
  int rebuildCount = 0;

  GtkToggleButton *selectBtn_ = nullptr;
  GtkWidget *actionBar_ = nullptr;
  GtkLabel *selCount_ = nullptr;
  bool selecting_ = false;
};

class DetailPage {
public:
  DetailPage(const DetailPage &) = delete;
  DetailPage &operator=(const DetailPage &) = delete;
  GtkWidget *root = nullptr; // AdwToolbarView
  DetailPage(AppWindow &win, const Game &game);
  void reload();

  int64_t gameId() const { return gameId_; }
  AppWindow &appWindow() { return win_; }

private:
  AppWindow &win_;
  int64_t gameId_;
  GtkWidget *headerBar_ = nullptr;
  GtkWidget *cover_ = nullptr; // overlay from coverWidget()
  GtkLabel *titleLabel_ = nullptr;
  GtkLabel *originalLabel_ = nullptr;
  GtkLabel *metaLabel_ = nullptr;
  GtkLabel *descLabel_ = nullptr;
  GtkFlowBox *tagsBox_ = nullptr;
  GtkButton *playButton_ = nullptr;
  GtkLabel *timeLabel_ = nullptr;
  GtkDropDown *status_ = nullptr;
  GtkListBox *sessions_ = nullptr;
};

class StatsPage {
public:
  StatsPage(const StatsPage &) = delete;
  StatsPage &operator=(const StatsPage &) = delete;
  GtkWidget *root = nullptr; // GtkBox
  explicit StatsPage(AppWindow &win);
  void refresh();

  // Pie slices for the per-game playtime share (colors match the legend);
  // public so the cairo draw callback (file-local) can read them.
  struct PieSlice {
    GdkRGBA color;
    double fraction;
    std::string name;
  };
  std::vector<PieSlice> pieSlices_;

private:
  AppWindow &win_;
  GtkLabel *totalLabel_ = nullptr;
  GtkLabel *weekLabel_ = nullptr;
  GtkLabel *monthLabel_ = nullptr;
  GtkListBox *perGame_ = nullptr;
  GtkListBox *sessions_ = nullptr;
  GtkWidget *pie_ = nullptr;
};

class SettingsPage {
public:
  SettingsPage(const SettingsPage &) = delete;
  SettingsPage &operator=(const SettingsPage &) = delete;
  GtkWidget *root = nullptr; // AdwToolbarView wrapping AdwPreferencesPage
  explicit SettingsPage(AppWindow &win);
  AppWindow &appWindow() { return win_; }

private:
  AppWindow &win_;
};

} // namespace kr2lib
