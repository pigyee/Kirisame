// SPDX-License-Identifier: AGPL-3.0-only
#include "AppWindow.hpp"

#include "CoverCache.hpp"
#include "GameLauncher.hpp"
#include "I18n.hpp"
#include "PlaytimeTracker.hpp"
#include "Settings.hpp"
#include "SyncService.hpp"
#include "UICommon.hpp"
#include "VndbClient.hpp"
#include "VndbSearchDialog.hpp"
#include "WebDavClient.hpp"

#include <cstdio>

namespace kr2lib {

namespace {

GtkWidget *makeInfoRow(const std::string &key, const std::string &value) {
  GtkWidget *box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
  GtkWidget *k = gtk_label_new(key.c_str());
  gtk_widget_add_css_class(k, "dimmed");
  gtk_widget_set_halign(k, GTK_ALIGN_END);
  gtk_widget_set_hexpand(k, TRUE);
  GtkWidget *v = gtk_label_new(value.c_str());
  gtk_label_set_ellipsize(GTK_LABEL(v), PANGO_ELLIPSIZE_END);
  gtk_label_set_xalign(GTK_LABEL(v), 0.0f);
  gtk_widget_set_hexpand(v, FALSE);
  gtk_box_append(GTK_BOX(box), k);
  gtk_box_append(GTK_BOX(box), v);
  return box;
}

// "state-set" expects a gboolean return; give it its own trampoline.
gboolean onFsStateSet(GtkSwitch *, gboolean state, gpointer data) {
  auto *self = static_cast<DetailPage *>(data);
  auto g = Database::instance().gameById(self->gameId());
  if (g) {
    g->fullscreen = state ? 1 : 0;
    Database::instance().updateGame(*g);
  }
  return FALSE;
}

// Removes the game after the confirm dialog's destructive response.
void onRemoveResponse(AdwDialog *dlg, const char *response, gpointer data) {
  auto *self = static_cast<DetailPage *>(data);
  if (g_strcmp0(response, "remove") == 0) {
    Database::instance().removeGame(self->gameId());
    adw_dialog_close(dlg);
    adw_navigation_view_pop(self->appWindow().nav);
    self->appWindow().refreshLibrary();
    self->appWindow().refreshStats();
  } else {
    adw_dialog_close(dlg);
  }
}

} // namespace

DetailPage::DetailPage(AppWindow &win, const Game &game) : win_(win), gameId_(game.id) {
  root = adw_toolbar_view_new();
  reload(); // builds the header bar + content
}

void DetailPage::reload() {
  const auto gameOpt = Database::instance().gameById(gameId_);
  if (!gameOpt) return;
  const Game game = *gameOpt;

  // The header is rebuilt on each refresh (VNDB link + option popovers), so
  // remove the previous one first.
  if (headerBar_) {
    adw_toolbar_view_remove(ADW_TOOLBAR_VIEW(root), headerBar_);
    headerBar_ = nullptr;
  }
  GtkWidget *header = adw_header_bar_new();
  adw_header_bar_set_show_back_button(ADW_HEADER_BAR(header), TRUE);
  headerBar_ = header;
  adw_toolbar_view_add_top_bar(ADW_TOOLBAR_VIEW(root), header);

  // Window options popover: per-game size + fullscreen passed to the engine.
  {
    GtkWidget *winBtn = gtk_menu_button_new();
    gtk_menu_button_set_label(GTK_MENU_BUTTON(winBtn), tr("window_options"));
    GtkWidget *popBox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_widget_set_margin_top(popBox, 10);
    gtk_widget_set_margin_bottom(popBox, 10);
    gtk_widget_set_margin_start(popBox, 10);
    gtk_widget_set_margin_end(popBox, 10);
    GtkWidget *title = gtk_label_new(tr("window_size"));
    gtk_widget_set_halign(title, GTK_ALIGN_START);
    gtk_box_append(GTK_BOX(popBox), title);
    auto addSpin = [&](GtkWidget *box, int value) {
      GtkSpinButton *spin =
          GTK_SPIN_BUTTON(gtk_spin_button_new_with_range(320, 7680, 10));
      gtk_spin_button_set_value(spin, value);
      gtk_box_append(GTK_BOX(box), GTK_WIDGET(spin));
      g_object_set_data(G_OBJECT(spin), "kr2lib-game-id", (gpointer)(intptr_t)game.id);
      return spin;
    };
    GtkWidget *rowSize = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    GtkSpinButton *wSpin = addSpin(rowSize, game.winW);
    GtkSpinButton *hSpin = addSpin(rowSize, game.winH);
    gtk_box_append(GTK_BOX(popBox), rowSize);
    auto saveSize = [this, wSpin, hSpin]() {
      auto g = Database::instance().gameById(gameId_);
      if (!g) return;
      g->winW = (int)gtk_spin_button_get_value(wSpin);
      g->winH = (int)gtk_spin_button_get_value(hSpin);
      Database::instance().updateGame(*g);
    };
    connect(wSpin, "value-changed", saveSize);
    connect(hSpin, "value-changed", saveSize);

    GtkWidget *rowFs = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    GtkWidget *fsLabel = gtk_label_new(tr("fullscreen"));
    gtk_widget_set_hexpand(fsLabel, TRUE);
    GtkWidget *fsSwitch = gtk_switch_new();
    gtk_switch_set_active(GTK_SWITCH(fsSwitch), game.fullscreen != 0);
    gtk_box_append(GTK_BOX(rowFs), fsLabel);
    gtk_box_append(GTK_BOX(rowFs), fsSwitch);
    gtk_box_append(GTK_BOX(popBox), rowFs);
    g_signal_connect(fsSwitch, "state-set", G_CALLBACK(onFsStateSet), this);

    GtkWidget *pop = gtk_popover_new();
    gtk_popover_set_child(GTK_POPOVER(pop), popBox);
    gtk_menu_button_set_popover(GTK_MENU_BUTTON(winBtn), pop);
    adw_header_bar_pack_end(ADW_HEADER_BAR(header), winBtn);
  }

  // Save-scope popover: one glob per line, applied to top-level entries.
  {
    GtkWidget *patBtn = gtk_menu_button_new();
    gtk_menu_button_set_label(GTK_MENU_BUTTON(patBtn), tr("save_patterns"));
    GtkWidget *popBox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_widget_set_margin_top(popBox, 10);
    gtk_widget_set_margin_bottom(popBox, 10);
    gtk_widget_set_margin_start(popBox, 10);
    gtk_widget_set_margin_end(popBox, 10);
    GtkTextView *tv = GTK_TEXT_VIEW(gtk_text_view_new());
    gtk_text_view_set_wrap_mode(tv, GTK_WRAP_WORD_CHAR);
    gtk_widget_set_size_request(GTK_WIDGET(tv), 320, 120);
    {
      GtkTextBuffer *buf = gtk_text_view_get_buffer(tv);
      gtk_text_buffer_set_text(
          buf, (game.savePatterns.empty() ? SyncService::defaultPatterns()
                                          : game.savePatterns)
                   .c_str(),
          -1);
    }
    gtk_box_append(GTK_BOX(popBox), GTK_WIDGET(tv));
    GtkWidget *apply = gtk_button_new_with_label(tr("apply"));
    gtk_widget_add_css_class(apply, "suggested-action");
    gtk_box_append(GTK_BOX(popBox), apply);
    connect(apply, "clicked", [this, tv]() {
      auto g = Database::instance().gameById(gameId_);
      if (g) {
        GtkTextBuffer *buf = gtk_text_view_get_buffer(tv);
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(buf, &a, &b);
        gchar *text = gtk_text_buffer_get_text(buf, &a, &b, FALSE);
        g->savePatterns = text;
        g_free(text);
        Database::instance().updateGame(*g);
        win_.toast(tr("ok"));
      }
    });
    GtkWidget *pop = gtk_popover_new();
    gtk_popover_set_child(GTK_POPOVER(pop), popBox);
    gtk_menu_button_set_popover(GTK_MENU_BUTTON(patBtn), pop);
    adw_header_bar_pack_end(ADW_HEADER_BAR(header), patBtn);
  }

  // Rebuild the content on each refresh; simple and always consistent.
  GtkWidget *content = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
  gtk_widget_set_margin_top(content, 12);
  gtk_widget_set_margin_bottom(content, 24);
  gtk_widget_set_margin_start(content, 24);
  gtk_widget_set_margin_end(content, 24);

  GtkWidget *top = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 24);

  // Left: cover (with load spinner).
  GtkWidget *coverBox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
  cover_ = coverWidget(game.coverPath, 200);
  gtk_widget_set_size_request(cover_, 200, 300);
  gtk_box_append(GTK_BOX(coverBox), cover_);

  // Play button under the cover.
  playButton_ = GTK_BUTTON(gtk_button_new());
  const bool running = PlaytimeTracker::instance().isRunning(game.id);
  gtk_button_set_child(playButton_,
                       gtk_label_new(running ? tr("playing") : tr("play")));
  gtk_widget_add_css_class(GTK_WIDGET(playButton_), "suggested-action");
  gtk_widget_add_css_class(GTK_WIDGET(playButton_), "pill");
  gtk_box_append(GTK_BOX(coverBox), GTK_WIDGET(playButton_));

  // Save sync buttons.
  GtkWidget *syncRow = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
  GtkWidget *upBtn = gtk_button_new_with_label(tr("upload_saves"));
  GtkWidget *downBtn = gtk_button_new_with_label(tr("download_saves"));
  gtk_box_append(GTK_BOX(syncRow), upBtn);
  gtk_box_append(GTK_BOX(syncRow), downBtn);
  gtk_box_append(GTK_BOX(coverBox), syncRow);
  gtk_widget_set_halign(syncRow, GTK_ALIGN_CENTER);

  connect(upBtn, "clicked", [this]() {
    const auto g = Database::instance().gameById(gameId_);
    if (!g) return;
    win_.toast(tr("sync_running"));
    SyncService::syncAsync(*g, SyncService::Direction::kUpload,
                           [this](bool ok, int n, SyncLog log) {
                             if (!ok || !log.messages.empty()) {
                               // First problem in the toast (with a "view log"
                               // button); everything is in the log file anyway.
                               if (!log.messages.empty())
                                 win_.toastLog(log.messages.front());
                               else
                                 win_.toastLog(tr("sync_failed"));
                             } else {
                               win_.toast(n == 0 ? tr("sync_none")
                                                 : g_strdup_printf(tr("sync_uploaded"), n));
                             }
                             reload();
                           });
  });
  connect(downBtn, "clicked", [this]() {
    const auto g = Database::instance().gameById(gameId_);
    if (!g) return;
    win_.toast(tr("sync_running"));
    SyncService::syncAsync(*g, SyncService::Direction::kDownload,
                           [this](bool ok, int n, SyncLog log) {
                             if (!ok || !log.messages.empty()) {
                               if (!log.messages.empty())
                                 win_.toastLog(log.messages.front());
                               else
                                 win_.toastLog(tr("sync_failed"));
                             } else {
                               win_.toast(n == 0 ? tr("sync_none")
                                                 : g_strdup_printf(tr("sync_downloaded"), n));
                             }
                             reload();
                           });
  });

  connect(playButton_, "clicked", [this]() {
    const auto g = Database::instance().gameById(gameId_);
    if (!g) return;
    const int64_t id = g->id;
    PlaytimeTracker::instance().launch(
        *g, [this, id](bool ok, const std::string &error) {
          if (!ok) {
            win_.toast(error == "player-not-found"     ? tr("player_missing")
                                                  : error == "onsyuri-not-found" ? tr("ons_missing")
                                                   : g_strdup_printf(tr("launch_failed"),
                                                                     error.c_str()));
            return;
          }
          reload();
        });
    // Optimistically show the running state.
    gtk_button_set_child(playButton_, gtk_label_new(tr("playing")));
  });

  // Right: titles + meta + actions.
  GtkWidget *right = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
  gtk_widget_set_hexpand(right, TRUE);

  GtkWidget *titleRow = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
  if (running) {
    GtkWidget *dot = gtk_label_new("●");
    gtk_widget_add_css_class(dot, "kr2-running-dot");
    gtk_widget_set_valign(dot, GTK_ALIGN_CENTER);
    gtk_box_append(GTK_BOX(titleRow), dot);
  }
  titleLabel_ = GTK_LABEL(gtk_label_new(game.name.c_str()));
  gtk_label_set_wrap(titleLabel_, TRUE);
  gtk_label_set_xalign(titleLabel_, 0.0f);
  gtk_widget_add_css_class(GTK_WIDGET(titleLabel_), "title-1");
  gtk_box_append(GTK_BOX(titleRow), GTK_WIDGET(titleLabel_));
  gtk_box_append(GTK_BOX(right), titleRow);

  if (!game.originalName.empty() && game.originalName != game.name) {
    originalLabel_ = GTK_LABEL(gtk_label_new(game.originalName.c_str()));
    gtk_label_set_wrap(originalLabel_, TRUE);
    gtk_label_set_xalign(originalLabel_, 0.0f);
    gtk_widget_add_css_class(GTK_WIDGET(originalLabel_), "dimmed");
    gtk_widget_add_css_class(GTK_WIDGET(originalLabel_), "title-3");
    gtk_box_append(GTK_BOX(right), GTK_WIDGET(originalLabel_));
  }

  // Status dropdown + meta rows.
  GtkStringList *statusList = gtk_string_list_new(nullptr);
  for (const char *k : {"status_0", "status_1", "status_2", "status_3"})
    gtk_string_list_append(statusList, tr(k));
  status_ = GTK_DROP_DOWN(gtk_drop_down_new(G_LIST_MODEL(statusList), nullptr));
  gtk_drop_down_set_selected(status_, game.status >= 0 && game.status <= 3
                                         ? static_cast<unsigned int>(game.status)
                                         : 0);
  connect(status_, "notify::selected", [this]() {
    auto g = Database::instance().gameById(gameId_);
    if (!g) return;
    g->status = static_cast<int>(gtk_drop_down_get_selected(status_));
    Database::instance().updateGame(*g);
  });
  gtk_widget_set_halign(GTK_WIDGET(status_), GTK_ALIGN_START);
  gtk_box_append(GTK_BOX(right), GTK_WIDGET(status_));

  char ratingBuf[64];
  if (game.rating > 0) {
    std::snprintf(ratingBuf, sizeof(ratingBuf), "★ %.2f / 10 (%d)", game.rating, game.votecount);
  } else {
    std::snprintf(ratingBuf, sizeof(ratingBuf), "-");
  }
  gtk_box_append(GTK_BOX(right),
                 makeInfoRow(tr("engine_label"),
                             game.engine == 1 ? tr("engine_ons") : tr("engine_kiri")));
  gtk_box_append(GTK_BOX(right), makeInfoRow(tr("developer"),
                                             game.developer.empty() ? "-" : game.developer));
  gtk_box_append(GTK_BOX(right), makeInfoRow(tr("released"),
                                             game.released.empty() ? "-" : game.released));
  gtk_box_append(GTK_BOX(right), makeInfoRow(tr("rating"), ratingBuf));
  gtk_box_append(
      GTK_BOX(right),
      makeInfoRow(tr("length"), game.lengthMinutes > 0
                                    ? formatPlaytime(int64_t(game.lengthMinutes) * 60)
                                    : "-"));
  timeLabel_ = GTK_LABEL(gtk_label_new(nullptr));
  gchar *total = g_strdup_printf("%s  %s · %s  %s", tr("total_playtime"),
                                 formatPlaytime(game.totalSeconds).c_str(),
                                 tr("last_played"),
                                 game.lastPlayed > 0
                                     ? formatDateTime(game.lastPlayed).c_str()
                                     : tr("never"));
  gtk_label_set_text(timeLabel_, total);
  g_free(total);
  gtk_widget_add_css_class(GTK_WIDGET(timeLabel_), "dimmed");
  gtk_label_set_xalign(timeLabel_, 1.0f);
  gtk_box_append(GTK_BOX(right), GTK_WIDGET(timeLabel_));

  // Tags.
  if (game.tagsJson.size() > 2) {
    tagsBox_ = GTK_FLOW_BOX(gtk_flow_box_new());
    gtk_flow_box_set_selection_mode(tagsBox_, GTK_SELECTION_NONE);
    gtk_flow_box_set_max_children_per_line(tagsBox_, 12);
    // Parse the small JSON array without pulling rapidjson in (plain strings).
    size_t i = 1;
    std::string cur;
    bool inStr = false, esc = false;
    while (i < game.tagsJson.size()) {
      const char c = game.tagsJson[i++];
      if (esc) {
        cur += c;
        esc = false;
        continue;
      }
      if (c == '\\') {
        esc = true;
        continue;
      }
      if (c == '"') {
        if (inStr) {
          GtkWidget *chip = gtk_label_new(cur.c_str());
          gtk_widget_add_css_class(chip, "caption");
          gtk_widget_add_css_class(chip, "card");
          gtk_widget_set_margin_top(chip, 2);
          gtk_widget_set_margin_bottom(chip, 2);
          gtk_widget_set_margin_start(chip, 6);
          gtk_widget_set_margin_end(chip, 6);
          gtk_flow_box_append(tagsBox_, chip);
          cur.clear();
          inStr = false;
        } else {
          inStr = true;
        }
        continue;
      }
      if (inStr) cur += c;
    }
    gtk_box_append(GTK_BOX(right), GTK_WIDGET(tagsBox_));
  }

  // Header actions: match VNDB, remove, VNDB link.
  {
    GtkWidget *matchBtn = gtk_button_new_with_label(tr("match_vndb"));
    gtk_widget_add_css_class(matchBtn, "flat");
    connect(matchBtn, "clicked", [this]() {
      VndbSearchDialog::show(win_, [this](const VndbEntry &e) {
        auto g = Database::instance().gameById(gameId_);
        if (!g) return;
        VndbClient::applyToGame(*g, e, [this](const std::string &) {
          win_.refreshLibrary();
          reload();
        });
        Database::instance().updateGame(*g);
        win_.toast(tr("add_done"));
        reload();
      });
    });
    adw_header_bar_pack_start(ADW_HEADER_BAR(header), matchBtn);
  }
  {
    GtkWidget *rmBtn = gtk_button_new_from_icon_name("user-trash-symbolic");
    gtk_widget_add_css_class(rmBtn, "flat");
    gtk_widget_set_tooltip_text(rmBtn, tr("remove_game"));
    connect(rmBtn, "clicked", [this]() {
      const auto g = Database::instance().gameById(gameId_);
      if (!g) return;
      AdwDialog *dlg = ADW_DIALOG(adw_alert_dialog_new(nullptr, nullptr));
      gchar *msg = g_strdup_printf(tr("confirm_remove"), g->name.c_str());
      adw_alert_dialog_set_body(ADW_ALERT_DIALOG(dlg), msg);
      g_free(msg);
      adw_alert_dialog_add_response(ADW_ALERT_DIALOG(dlg), "cancel", tr("cancel"));
      adw_alert_dialog_add_response(ADW_ALERT_DIALOG(dlg), "remove", tr("remove"));
      adw_alert_dialog_set_response_appearance(ADW_ALERT_DIALOG(dlg), "remove",
                                               ADW_RESPONSE_DESTRUCTIVE);
      g_signal_connect(dlg, "response", G_CALLBACK(onRemoveResponse), this);
      adw_dialog_present(dlg, win_.window);
    });
    adw_header_bar_pack_end(ADW_HEADER_BAR(header), rmBtn);
  }
  if (!game.getVndbId().empty()) {
    const std::string id = game.getVndbId();
    GtkWidget *link;
    if (id.rfind("tg:", 0) == 0) {
      // TouchGal entry: link to its page on the site.
      gchar *turl = g_strdup_printf("https://www.touchgal.ink/galgame/%s",
                                    id.c_str() + 3);
      link = gtk_link_button_new_with_label(turl, tr("open_touchgal"));
      g_free(turl);
    } else {
      gchar *url = g_strdup_printf("https://vndb.org/%s", id.c_str());
      link = gtk_link_button_new_with_label(url, tr("open_vndb"));
      g_free(url);
    }
    adw_header_bar_pack_start(ADW_HEADER_BAR(header), link);
  }

  gtk_box_append(GTK_BOX(top), coverBox);
  gtk_box_append(GTK_BOX(top), right);

  gtk_box_append(GTK_BOX(content), top);

  // Description.
  GtkWidget *descLabel = gtk_label_new(
      game.description.empty() ? tr("description_none") : game.description.c_str());
  gtk_label_set_wrap(GTK_LABEL(descLabel), TRUE);
  gtk_label_set_xalign(GTK_LABEL(descLabel), 0.0f);
  gtk_label_set_selectable(GTK_LABEL(descLabel), TRUE);
  GtkWidget *descFrame = gtk_frame_new(nullptr);
  gtk_widget_add_css_class(descFrame, "card");
  GtkWidget *descScroll = gtk_scrolled_window_new();
  gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(descScroll), GTK_POLICY_NEVER,
                                 GTK_POLICY_AUTOMATIC);
  gtk_widget_set_size_request(descScroll, -1, 160);
  gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(descScroll), descLabel);
  gtk_frame_set_child(GTK_FRAME(descFrame), descScroll);
  gtk_box_append(GTK_BOX(content), descFrame);

  // Recent sessions.
  auto sessions = Database::instance().sessionsForGame(game.id, 10);
  if (!sessions.empty()) {
    GtkWidget *head = gtk_label_new(tr("sessions"));
    gtk_widget_set_halign(head, GTK_ALIGN_START);
    gtk_widget_add_css_class(head, "title-4");
    gtk_box_append(GTK_BOX(content), head);
    for (const auto &s : sessions) {
      gchar *txt = g_strdup_printf("%s → %s   ·   %s", formatDateTime(s.startedAt).c_str(),
                                   s.endedAt > 0 ? formatDateTime(s.endedAt).c_str() : "…",
                                   formatPlaytime(s.seconds).c_str());
      GtkWidget *lb = gtk_label_new(txt);
      g_free(txt);
      gtk_label_set_xalign(GTK_LABEL(lb), 0.0f);
      gtk_widget_add_css_class(lb, "monospace");
      gtk_box_append(GTK_BOX(content), lb);
    }
  }

  GtkWidget *scroll = gtk_scrolled_window_new();
  gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), content);
  gtk_widget_set_vexpand(scroll, TRUE);
  adw_toolbar_view_set_content(ADW_TOOLBAR_VIEW(root), scroll);
}

} // namespace kr2lib
