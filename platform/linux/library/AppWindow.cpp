// SPDX-License-Identifier: AGPL-3.0-only
#include "AppWindow.hpp"

#include "I18n.hpp"
#include "PlaytimeTracker.hpp"
#include "Settings.hpp"
#include "UICommon.hpp"

#include <cstring>

namespace kr2lib {

namespace {

// Sidebar selection -> switch the content stack.
void onNavSelected(GtkListBox *list, G_GNUC_UNUSED GtkListBoxRow *row, gpointer data) {
  auto *win = static_cast<AppWindow *>(data);
  GtkListBoxRow *sel = gtk_list_box_get_selected_row(list);
  if (!sel || !win) return;
  const char *nav = static_cast<const char *>(g_object_get_data(G_OBJECT(sel), "kr2lib-nav"));
  if (!nav) return;
  gtk_stack_set_visible_child_name(win->mainStack, nav);
}

} // namespace

AppWindow *AppWindow::create() {
  std::fprintf(stderr, "[kr2lib] AppWindow::create enter\n");
  auto *self = new AppWindow();
  std::fprintf(stderr, "[kr2lib] AppWindow::create self=%p\n", (void *)self);

  self->window = GTK_WIDGET(
      adw_application_window_new(GTK_APPLICATION(g_application_get_default())));
  gtk_window_set_default_size(GTK_WINDOW(self->window), 1080, 720);
  gtk_window_set_title(GTK_WINDOW(self->window), tr("app_title"));

  // --- sidebar -----------------------------------------------------------
  GtkWidget *sidebarBox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
  GtkWidget *sidebarHeader = adw_header_bar_new();
  adw_header_bar_set_title_widget(ADW_HEADER_BAR(sidebarHeader),
                                  gtk_label_new(tr("app_title")));
  gtk_box_append(GTK_BOX(sidebarBox), sidebarHeader);

  GtkListBox *navList = GTK_LIST_BOX(gtk_list_box_new());
  gtk_list_box_set_selection_mode(navList, GTK_SELECTION_SINGLE);
  gtk_widget_set_vexpand(GTK_WIDGET(navList), TRUE);
  gtk_widget_set_margin_top(GTK_WIDGET(navList), 6);
  gtk_widget_set_margin_start(GTK_WIDGET(navList), 6);
  gtk_widget_set_margin_end(GTK_WIDGET(navList), 6);
  gtk_box_append(GTK_BOX(sidebarBox), GTK_WIDGET(navList));

  const char *navNames[] = {"library", "stats", "settings"};
  const char *navLabels[] = {tr("nav_library"), tr("nav_stats"), tr("nav_settings")};
  const char *navIcons[] = {"applications-games-symbolic", "alarm-symbolic",
                            "preferences-system-symbolic"};
  for (size_t i = 0; i < 3; ++i) {
    GtkListBoxRow *row = GTK_LIST_BOX_ROW(gtk_list_box_row_new());
    GtkWidget *rowBox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
    GtkWidget *icon = gtk_image_new_from_icon_name(navIcons[i]);
    gtk_image_set_icon_size(GTK_IMAGE(icon), GTK_ICON_SIZE_NORMAL);
    gtk_box_append(GTK_BOX(rowBox), icon);
    GtkWidget *lb = gtk_label_new(navLabels[i]);
    gtk_widget_set_halign(lb, GTK_ALIGN_START);
    gtk_widget_set_hexpand(lb, TRUE);
    gtk_box_append(GTK_BOX(rowBox), lb);
    gtk_widget_set_margin_top(rowBox, 8);
    gtk_widget_set_margin_bottom(rowBox, 8);
    gtk_widget_set_margin_start(rowBox, 12);
    gtk_widget_set_margin_end(rowBox, 6);
    gtk_list_box_row_set_child(row, rowBox);
    g_object_set_data_full(G_OBJECT(row), "kr2lib-nav", g_strdup(navNames[i]), g_free);
    gtk_list_box_append(navList, GTK_WIDGET(row));
  }
  gtk_list_box_select_row(navList, gtk_list_box_get_row_at_index(navList, 0));
  g_signal_connect(navList, "row-selected", G_CALLBACK(onNavSelected), self);

  // --- content pages ------------------------------------------------------
  self->mainStack = GTK_STACK(gtk_stack_new());
  gtk_stack_set_vhomogeneous(self->mainStack, FALSE);
  gtk_stack_set_hhomogeneous(self->mainStack, FALSE);

  self->libraryPage = new LibraryPage(*self);
  gtk_stack_add_named(self->mainStack, self->libraryPage->root, "library");

  self->statsPage = new StatsPage(*self);
  gtk_stack_add_named(self->mainStack, self->statsPage->root, "stats");

  {
    SettingsPage *settingsPage = new SettingsPage(*self);
    gtk_stack_add_named(self->mainStack, settingsPage->root, "settings");
    g_object_weak_ref(G_OBJECT(self->window), [](gpointer data, GObject *) {
      delete static_cast<SettingsPage *>(data);
    }, settingsPage);
  }

  // --- chrome: navigation view inside a toast overlay ---------------------
  self->nav = ADW_NAVIGATION_VIEW(adw_navigation_view_new());
  AdwNavigationPage *rootPage =
      adw_navigation_page_new(GTK_WIDGET(self->mainStack), "main");
  adw_navigation_view_add(self->nav, rootPage);

  self->toasts = ADW_TOAST_OVERLAY(adw_toast_overlay_new());
  adw_toast_overlay_set_child(self->toasts, GTK_WIDGET(self->nav));

  GtkWidget *split = adw_overlay_split_view_new();
  adw_overlay_split_view_set_sidebar(ADW_OVERLAY_SPLIT_VIEW(split), sidebarBox);
  adw_overlay_split_view_set_content(ADW_OVERLAY_SPLIT_VIEW(split), GTK_WIDGET(self->toasts));
  adw_overlay_split_view_set_min_sidebar_width(ADW_OVERLAY_SPLIT_VIEW(split), 170);
  adw_application_window_set_content(ADW_APPLICATION_WINDOW(self->window), split);

  // Session heartbeat: flushes wall-clock seconds every 10 s.
  g_timeout_add_seconds(10,
                        G_SOURCE_FUNC(+[](gpointer) {
                          PlaytimeTracker::instance().heartbeat();
                          return G_SOURCE_CONTINUE;
                        }),
                        nullptr);
  return self;
}

void AppWindow::show() {
  gtk_widget_set_visible(window, TRUE);
  gtk_window_present(GTK_WINDOW(window));
}

void AppWindow::toast(const std::string &msg) {
  if (!toasts) return;
  AdwToast *t = adw_toast_new(msg.c_str());
  adw_toast_set_timeout(t, 3);
  adw_toast_overlay_add_toast(toasts, t);
}

void AppWindow::toastLog(const std::string &msg) {
  if (!toasts) return;
  AdwToast *t = adw_toast_new(msg.c_str());
  adw_toast_set_timeout(t, 6);
  adw_toast_set_button_label(t, tr("open_log"));
  adw_toast_set_action_name(t, "app.open-sync-log");
  adw_toast_overlay_add_toast(toasts, t);
}

void AppWindow::openDetail(const Game &game) {
  auto *page = new DetailPage(*this, game);
  AdwNavigationPage *np = adw_navigation_page_new(page->root, game.name.c_str());
  // Freed when the popped navigation page is disposed.
  g_object_weak_ref(G_OBJECT(np),
                    [](gpointer data, GObject *) { delete static_cast<DetailPage *>(data); },
                    page);
  adw_navigation_view_push(nav, np);
}

void AppWindow::refreshLibrary() {
  if (libraryPage) libraryPage->refresh();
}

void AppWindow::refreshStats() {
  if (statsPage) statsPage->refresh();
}

} // namespace kr2lib
