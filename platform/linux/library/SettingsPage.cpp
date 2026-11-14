// SPDX-License-Identifier: AGPL-3.0-only
#include "AppWindow.hpp"

#include "CoverCache.hpp"
#include "Http.hpp"
#include "I18n.hpp"
#include "MetaSource.hpp"
#include "Settings.hpp"
#include "UICommon.hpp"
#include "VndbClient.hpp"
#include "WebDavClient.hpp"

namespace kr2lib {

namespace {

// Live-updating entry row helper: writes to a setting on each change.
void bindEntry(AdwPreferencesGroup *group, const char *title, const char *settingKey,
               const char *defaultValue, bool password) {
  AdwEntryRow *row =
      ADW_ENTRY_ROW(password ? adw_password_entry_row_new() : adw_entry_row_new());
  adw_preferences_row_set_title(ADW_PREFERENCES_ROW(row), title);
  gtk_editable_set_text(GTK_EDITABLE(row),
                        Settings::instance().get(settingKey, defaultValue).c_str());
  g_object_set_data_full(G_OBJECT(row), "kr2lib-key", g_strdup(settingKey), g_free);
  g_signal_connect(row, "changed",
                   G_CALLBACK(+[](GtkEditable *editable, gpointer) {
                     // editable is the GtkText inside the row; walk up to the
                     // row itself, which carries the setting key.
                     GtkWidget *w = GTK_WIDGET(editable);
                     while (w && !g_object_get_data(G_OBJECT(w), "kr2lib-key"))
                       w = gtk_widget_get_parent(w);
                     if (w) {
                       const char *key = static_cast<const char *>(
                           g_object_get_data(G_OBJECT(w), "kr2lib-key"));
                       Settings::instance().set(key, gtk_editable_get_text(editable));
                     }
                   }),
                   nullptr);
  adw_preferences_group_add(group, GTK_WIDGET(row));
}

void bindSwitch(AdwPreferencesGroup *group, const char *title, const char *settingKey,
                bool defaultValue) {
  AdwSwitchRow *row = ADW_SWITCH_ROW(adw_switch_row_new());
  adw_preferences_row_set_title(ADW_PREFERENCES_ROW(row), title);
  adw_switch_row_set_active(row, Settings::instance().getBool(settingKey, defaultValue));
  g_object_set_data_full(G_OBJECT(row), "kr2lib-key", g_strdup(settingKey), g_free);
  g_signal_connect(row, "notify::active",
                   G_CALLBACK(+[](GObject *obj, GParamSpec *, gpointer) {
                     const char *key = static_cast<const char *>(
                         g_object_get_data(obj, "kr2lib-key"));
                     if (key)
                       Settings::instance().setBool(key, adw_switch_row_get_active(ADW_SWITCH_ROW(obj)));
                   }),
                   nullptr);
  adw_preferences_group_add(group, GTK_WIDGET(row));
}

// --- VNDB data refresh after a title-language change -----------------------

struct RefreshCtx {
  SettingsPage *page;
  std::vector<int64_t> pending;
  std::function<void()> next;
};

void refreshNext(RefreshCtx *ctx) {
  if (ctx->pending.empty()) {
    ctx->page->appWindow().toast(tr("vndb_refresh_done"));
    ctx->page->appWindow().refreshLibrary();
    delete ctx;
    return;
  }
  const int64_t id = ctx->pending.front();
  ctx->pending.erase(ctx->pending.begin());
  auto g = Database::instance().gameById(id);
  if (!g || g->getVndbId().empty()) {
    ctx->next();
    return;
  }
  const std::string vndbId = g->getVndbId();
  runAsync([ctx, id, vndbId]() {
    std::string err;
    auto entry = VndbClient::byId(vndbId, &err);
    if (entry) {
      auto g = Database::instance().gameById(id);
      if (g) {
        // Re-applies titles/description/rating/tags in the new language and
        // keeps the existing cover (applyToGame only fills an empty one).
        VndbClient::applyToGame(*g, *entry, {});
        Database::instance().updateGame(*g);
      }
    }
    onMainThread([ctx]() {
      ctx->page->appWindow().refreshLibrary();
      ctx->next();
    });
  });
}

void onRefreshResponse(AdwDialog *dlg, const char *response, gpointer data) {
  auto *page = static_cast<SettingsPage *>(data);
  adw_dialog_close(dlg);
  if (g_strcmp0(response, "refresh") != 0) return;
  auto *ctx = new RefreshCtx{page, {}, nullptr};
  for (const auto &g : Database::instance().listGames("", -1, "added")) {
    // VNDB refresh only applies to games matched against VNDB ("v..." ids);
    // TouchGal-sourced entries ("tg:...") are skipped.
    if (g.getVndbId().size() > 1 && g.getVndbId()[0] == 'v')
      ctx->pending.push_back(g.id);
  }
  if (ctx->pending.empty()) {
    delete ctx;
    return;
  }
  page->appWindow().toast(tr("sync_running"));
  ctx->next = [ctx]() { refreshNext(ctx); };
  refreshNext(ctx);
}

// --- full metadata refresh after switching the metadata source -------------

struct MetaRefreshCtx {
  SettingsPage *page;
  std::vector<int64_t> pending;
  std::function<void()> next;
};

void metaRefreshNext(MetaRefreshCtx *ctx) {
  if (ctx->pending.empty()) {
    ctx->page->appWindow().toast(tr("meta_refresh_done"));
    ctx->page->appWindow().refreshLibrary();
    delete ctx;
    return;
  }
  const int64_t id = ctx->pending.front();
  ctx->pending.erase(ctx->pending.begin());
  auto g = Database::instance().gameById(id);
  if (!g) {
    ctx->next();
    return;
  }
  const std::string name = g->name;
  runAsync([ctx, id, name]() {
    std::string err;
    auto results = MetaSource::search(name, 1, &err);
    if (!results.empty()) {
      auto g = Database::instance().gameById(id);
      if (g) {
        // Existing covers are kept (applyToGame only fills empty ones).
        VndbClient::applyToGame(*g, results.front(), {});
        Database::instance().updateGame(*g);
      }
    }
    onMainThread([ctx]() {
      ctx->page->appWindow().refreshLibrary();
      ctx->next();
    });
  });
}

void onMetaRefreshResponse(AdwDialog *dlg, const char *response, gpointer data) {
  auto *page = static_cast<SettingsPage *>(data);
  adw_dialog_close(dlg);
  if (g_strcmp0(response, "refresh") != 0) return;
  auto *ctx = new MetaRefreshCtx{page, {}, nullptr};
  for (const auto &g : Database::instance().listGames("", -1, "added"))
    ctx->pending.push_back(g.id);
  if (ctx->pending.empty()) {
    delete ctx;
    return;
  }
  page->appWindow().toast(tr("sync_running"));
  ctx->next = [ctx]() { metaRefreshNext(ctx); };
  metaRefreshNext(ctx);
}

} // namespace

SettingsPage::SettingsPage(AppWindow &win) : win_(win) {
  root = adw_toolbar_view_new();

  GtkWidget *header = adw_header_bar_new();
  adw_header_bar_set_title_widget(ADW_HEADER_BAR(header),
                                  adw_window_title_new(tr("nav_settings"), nullptr));
  adw_toolbar_view_add_top_bar(ADW_TOOLBAR_VIEW(root), header);

  AdwPreferencesPage *page = ADW_PREFERENCES_PAGE(adw_preferences_page_new());
  adw_preferences_page_set_title(page, tr("nav_settings"));
  adw_preferences_page_set_icon_name(page, "settings-symbolic");

  // --- appearance ---------------------------------------------------------
  AdwPreferencesGroup *gAppear = ADW_PREFERENCES_GROUP(adw_preferences_group_new());
  adw_preferences_group_set_title(gAppear, tr("settings_appearance"));
  AdwComboRow *theme = ADW_COMBO_ROW(adw_combo_row_new());
  adw_preferences_row_set_title(ADW_PREFERENCES_ROW(theme), tr("theme"));
  GtkStringList *themeList = gtk_string_list_new(nullptr);
  for (const char *k : {"theme_system", "theme_light", "theme_dark"})
    gtk_string_list_append(themeList, tr(k));
  adw_combo_row_set_model(theme, G_LIST_MODEL(themeList));
  {
    const std::string cur = Settings::instance().get(keys::kTheme, "system");
    adw_combo_row_set_selected(
        theme, cur == "light" ? 1 : cur == "dark" ? 2 : 0);
  }
  g_object_set_data_full(G_OBJECT(theme), "kr2lib-key", g_strdup(keys::kTheme), g_free);
  g_signal_connect(theme, "notify::selected",
                   G_CALLBACK(+[](GObject *obj, GParamSpec *, gpointer) {
                     const unsigned int sel = adw_combo_row_get_selected(ADW_COMBO_ROW(obj));
                     const char *key =
                         static_cast<const char *>(g_object_get_data(obj, "kr2lib-key"));
                     Settings::instance().set(key, sel == 1 ? "light" : sel == 2 ? "dark" : "system");
                     applyTheme();
                   }),
                   nullptr);
  adw_preferences_group_add(gAppear, GTK_WIDGET(theme));
  adw_preferences_page_add(page, gAppear);

  // --- VNDB ---------------------------------------------------------------
  AdwPreferencesGroup *gVndb = ADW_PREFERENCES_GROUP(adw_preferences_group_new());
  adw_preferences_group_set_title(gVndb, tr("settings_vndb"));
  {
    // Metadata source: VNDB (multi-language, description) or TouchGal
    // (Chinese titles, rating, tags).
    AdwComboRow *src = ADW_COMBO_ROW(adw_combo_row_new());
    adw_preferences_row_set_title(ADW_PREFERENCES_ROW(src), tr("meta_source"));
    GtkStringList *srcList = gtk_string_list_new(nullptr);
    for (const char *k : {"meta_source_vndb", "meta_source_touchgal"})
      gtk_string_list_append(srcList, tr(k));
    adw_combo_row_set_model(src, G_LIST_MODEL(srcList));
    adw_combo_row_set_selected(
        src, Settings::instance().get(keys::kMetaSource, "vndb") == "touchgal" ? 1 : 0);
    g_object_set_data_full(G_OBJECT(src), "kr2lib-key", g_strdup(keys::kMetaSource), g_free);
    g_signal_connect(src, "notify::selected",
                     G_CALLBACK(+[](GObject *obj, GParamSpec *, gpointer data) {
                       auto *page = static_cast<SettingsPage *>(data);
                       const char *key = static_cast<const char *>(
                           g_object_get_data(obj, "kr2lib-key"));
                       const unsigned int selIdx = adw_combo_row_get_selected(ADW_COMBO_ROW(obj));
                       if (selIdx < 2 && key)
                         Settings::instance().set(key, selIdx == 1 ? "touchgal" : "vndb");
                       // Offer to refresh every game's metadata from the new source.
                       AdwDialog *dlg = ADW_DIALOG(
                           adw_alert_dialog_new(tr("meta_refresh_title"),
                                                tr("meta_refresh_body")));
                       adw_alert_dialog_add_response(ADW_ALERT_DIALOG(dlg), "cancel",
                                                     tr("cancel"));
                       adw_alert_dialog_add_response(ADW_ALERT_DIALOG(dlg), "refresh",
                                                     tr("refresh"));
                       adw_alert_dialog_set_response_appearance(
                           ADW_ALERT_DIALOG(dlg), "refresh", ADW_RESPONSE_SUGGESTED);
                       g_signal_connect(dlg, "response", G_CALLBACK(onMetaRefreshResponse),
                                        page);
                       adw_dialog_present(dlg, page->appWindow().window);
                     }),
                     this);
    adw_preferences_group_add(gVndb, GTK_WIDGET(src));
  }
  bindEntry(gVndb, tr("vndb_token"), keys::kVndbToken, "", false);
  {
    AdwComboRow *lang = ADW_COMBO_ROW(adw_combo_row_new());
    adw_preferences_row_set_title(ADW_PREFERENCES_ROW(lang), tr("vndb_lang"));
    GtkStringList *langs = gtk_string_list_new(nullptr);
    const char *langCodes[] = {"auto", "", "zh-Hans", "zh-Hant", "ja", "en"};
    const char *langNames[] = {tr("vndb_lang_auto"), tr("vndb_lang_orig"), "简体中文",
                               "繁體中文", "日本語", "English"};
    for (const char *n : langNames) gtk_string_list_append(langs, n);
    adw_combo_row_set_model(lang, G_LIST_MODEL(langs));
    const std::string cur = Settings::instance().get(keys::kVndbLang, "auto");
    unsigned int sel = 0;
    for (unsigned int i = 0; i < 6; ++i)
      if (cur == langCodes[i]) sel = i;
    adw_combo_row_set_selected(lang, sel);
    g_object_set_data_full(G_OBJECT(lang), "kr2lib-key", g_strdup(keys::kVndbLang), g_free);
    // The code list is static; capture it via static storage.
    static const char *const kCodes[] = {"auto", "", "zh-Hans", "zh-Hant", "ja", "en"};
    g_signal_connect(lang, "notify::selected",
                     G_CALLBACK(+[](GObject *obj, GParamSpec *, gpointer data) {
                       auto *page = static_cast<SettingsPage *>(data);
                       const char *key =
                           static_cast<const char *>(g_object_get_data(obj, "kr2lib-key"));
                       const unsigned int selIdx = adw_combo_row_get_selected(ADW_COMBO_ROW(obj));
                       if (selIdx < 6 && key)
                         Settings::instance().set(key, kCodes[selIdx]);
                       // Ask whether to re-fetch VNDB data so stored titles
                       // switch to the new language.
                       AdwDialog *dlg = ADW_DIALOG(
                           adw_alert_dialog_new(tr("vndb_refresh_title"),
                                                tr("vndb_refresh_body")));
                       adw_alert_dialog_add_response(ADW_ALERT_DIALOG(dlg), "cancel",
                                                     tr("cancel"));
                       adw_alert_dialog_add_response(ADW_ALERT_DIALOG(dlg), "refresh",
                                                     tr("refresh"));
                       adw_alert_dialog_set_response_appearance(
                           ADW_ALERT_DIALOG(dlg), "refresh", ADW_RESPONSE_SUGGESTED);
                       g_signal_connect(dlg, "response", G_CALLBACK(onRefreshResponse), page);
                       adw_dialog_present(dlg, page->appWindow().window);
                     }),
                     this);
    adw_preferences_group_add(gVndb, GTK_WIDGET(lang));
  }
  bindSwitch(gVndb, tr("vndb_nsfw"), keys::kVndbNsfwHide, false);
  adw_preferences_page_add(page, gVndb);

  // --- WebDAV -------------------------------------------------------------
  AdwPreferencesGroup *gDav = ADW_PREFERENCES_GROUP(adw_preferences_group_new());
  adw_preferences_group_set_title(gDav, tr("settings_webdav"));
  bindEntry(gDav, tr("webdav_url"), keys::kWebdavUrl, "", false);
  {
    GtkWidget *tip = gtk_label_new(tr("webdav_url_tip"));
    gtk_label_set_wrap(GTK_LABEL(tip), TRUE);
    gtk_label_set_xalign(GTK_LABEL(tip), 0.0f);
    gtk_widget_add_css_class(tip, "caption");
    gtk_widget_add_css_class(tip, "dimmed");
    adw_preferences_group_add(gDav, tip);
  }
  bindEntry(gDav, tr("webdav_user"), keys::kWebdavUser, "", false);
  bindEntry(gDav, tr("webdav_pass"), keys::kWebdavPass, "", true);
  bindEntry(gDav, tr("webdav_base"), keys::kWebdavBase, "kirisame-saves", false);
  {
    GtkWidget *testBtn = gtk_button_new_with_label(tr("webdav_test"));
    gtk_widget_add_css_class(testBtn, "suggested-action");
    gtk_widget_set_halign(testBtn, GTK_ALIGN_START);
    gtk_widget_set_margin_top(testBtn, 6);
    connect(testBtn, "clicked", [this]() {
      win_.toast(tr("sync_running"));
      const std::string url = Settings::instance().get(keys::kWebdavUrl, "");
      const std::string user = Settings::instance().get(keys::kWebdavUser, "");
      const std::string pass = Settings::instance().get(keys::kWebdavPass, "");
      runAsync([this, url, user, pass]() {
        if (url.empty()) {
          onMainThread([this]() { win_.toast(tr("sync_failed")); });
          return;
        }
        WebDavClient dav(url, user, pass);
        std::string err;
        const bool ok = dav.testConnection(&err);
        onMainThread([this, ok, err]() {
          if (ok) win_.toast(tr("webdav_ok"));
          else win_.toast(std::string(tr("sync_failed")) + " " + err);
        });
      });
    });
    adw_preferences_group_add(gDav, testBtn);
  }
  bindSwitch(gDav, tr("auto_upload_exit"), keys::kAutoUploadOnExit, true);
  adw_preferences_page_add(page, gDav);

  // --- game defaults ------------------------------------------------------
  AdwPreferencesGroup *gGame = ADW_PREFERENCES_GROUP(adw_preferences_group_new());
  adw_preferences_group_set_title(gGame, tr("settings_game"));
  {
    GtkWidget *sizeRow = adw_entry_row_new();
    adw_preferences_row_set_title(ADW_PREFERENCES_ROW(sizeRow), tr("default_size"));
    int w = 1280, h = 720;
    Settings::instance().defaultWindowSize(w, h);
    gchar *cur = g_strdup_printf("%dx%d", w, h);
    gtk_editable_set_text(GTK_EDITABLE(sizeRow), cur);
    g_free(cur);
    g_object_set_data_full(G_OBJECT(sizeRow), "kr2lib-key", g_strdup(keys::kDefaultSize),
                           g_free);
    g_signal_connect(sizeRow, "changed",
                     G_CALLBACK(+[](GtkEditable *editable, gpointer) {
                       Settings::instance().set(keys::kDefaultSize,
                                                gtk_editable_get_text(editable));
                     }),
                     nullptr);
    adw_preferences_group_add(gGame, sizeRow);
  }
  bindSwitch(gGame, tr("fullscreen"), keys::kDefaultFullscreen, false);
  adw_preferences_page_add(page, gGame);

  // --- storage: cover cache ------------------------------------------------
  AdwPreferencesGroup *gStore = ADW_PREFERENCES_GROUP(adw_preferences_group_new());
  adw_preferences_group_set_title(gStore, tr("storage"));
  {
    AdwActionRow *row = ADW_ACTION_ROW(adw_action_row_new());
    adw_preferences_row_set_title(ADW_PREFERENCES_ROW(row), tr("cover_cache"));

    // Async size probe; the subtitle shows a human-readable total.
    auto *sizeLbl = GTK_LABEL(gtk_label_new("…"));
    gtk_widget_add_css_class(GTK_WIDGET(sizeLbl), "dimmed");
    adw_action_row_add_suffix(row, GTK_WIDGET(sizeLbl));
    auto fmtBytes = [](long long b) {
      gchar *t;
      if (b >= 1 << 30) t = g_strdup_printf("%.1f GB", b / 1073741824.0);
      else if (b >= 1 << 20) t = g_strdup_printf("%.1f MB", b / 1048576.0);
      else if (b >= 1024) t = g_strdup_printf("%lld KB", b / 1024);
      else t = g_strdup_printf("%lld B", b);
      std::string r = t;
      g_free(t);
      return r;
    };
    runAsync([sizeLbl, fmtBytes]() {
      const long long bytes = CoverCache::cacheSizeBytes();
      onMainThread([sizeLbl, fmtBytes, bytes]() {
        gtk_label_set_text(sizeLbl, fmtBytes(bytes).c_str());
      });
    });

    GtkWidget *clearBtn = gtk_button_new_with_label(tr("clear_cover_cache"));
    gtk_widget_add_css_class(clearBtn, "flat");
    adw_action_row_add_suffix(row, clearBtn);
    auto onClear = [this, row, sizeLbl, fmtBytes]() {
      CoverCache::clearCache();
      Database::instance().resetCoverPaths();
      gtk_label_set_text(sizeLbl, fmtBytes(0).c_str());
      win_.refreshLibrary();
      win_.toast(tr("cache_cleared"));
    };
    // Keep the lambda alive: heap-owned and freed with the row.
    auto *heap = new std::function<void()>(onClear);
    g_signal_connect_data(clearBtn, "clicked",
                          G_CALLBACK(+[](GtkButton *, gpointer data) {
                            (*static_cast<std::function<void()> *>(data))();
                          }),
                          heap,
                          [](gpointer data, GClosure *) {
                            delete static_cast<std::function<void()> *>(data);
                          },
                          static_cast<GConnectFlags>(0));

    adw_preferences_group_add(gStore, GTK_WIDGET(row));
  }
  adw_preferences_page_add(page, gStore);

  GtkWidget *scroll = gtk_scrolled_window_new();
  gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), GTK_WIDGET(page));
  adw_toolbar_view_set_content(ADW_TOOLBAR_VIEW(root), scroll);
}

} // namespace kr2lib
