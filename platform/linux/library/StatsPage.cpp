// SPDX-License-Identifier: AGPL-3.0-only
#include "AppWindow.hpp"

#include "I18n.hpp"
#include "UICommon.hpp"

#include <algorithm>
#include <cmath>
#include <ctime>

namespace kr2lib {

namespace {

// One stat tile: big value on top, dimmed caption below.
GtkWidget *statTile(const char *caption, GtkLabel *value) {
  GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
  gtk_widget_set_halign(GTK_WIDGET(value), GTK_ALIGN_CENTER);
  gtk_widget_add_css_class(GTK_WIDGET(value), "title-1");
  GtkWidget *l = gtk_label_new(caption);
  gtk_widget_add_css_class(l, "dimmed");
  gtk_box_append(GTK_BOX(box), GTK_WIDGET(value));
  gtk_box_append(GTK_BOX(box), l);
  return box;
}

int64_t startOfWeek() {
  const std::time_t now = std::time(nullptr);
  std::tm tm{};
  localtime_r(&now, &tm);
  tm.tm_hour = 0;
  tm.tm_min = 0;
  tm.tm_sec = 0;
  tm.tm_mday -= tm.tm_wday == 0 ? 6 : tm.tm_wday - 1; // Monday
  return static_cast<int64_t>(std::mktime(&tm));
}

int64_t startOfMonth() {
  const std::time_t now = std::time(nullptr);
  std::tm tm{};
  localtime_r(&now, &tm);
  tm.tm_hour = 0;
  tm.tm_min = 0;
  tm.tm_sec = 0;
  tm.tm_mday = 1;
  return static_cast<int64_t>(std::mktime(&tm));
}

// Distinct color for the i-th slice (golden-angle hue rotation).
GdkRGBA sliceColor(int i) {
  const double hue = std::fmod(i * 137.508, 360.0) / 360.0;
  GdkRGBA c;
  // hsl(h, 62%, 55%) -> rgb, simplified conversion
  const double s = 0.62, l = 0.55;
  const double q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const double p = 2 * l - q;
  auto hue2rgb = [&](double t) {
    t = std::fmod(t, 1.0);
    if (t < 0) t += 1;
    if (t < 1.0 / 6) return p + (q - p) * 6 * t;
    if (t < 1.0 / 2) return q;
    if (t < 2.0 / 3) return p + (q - p) * (2.0 / 3 - t) * 6;
    return p;
  };
  c.red = hue2rgb(hue + 1.0 / 3);
  c.green = hue2rgb(hue);
  c.blue = hue2rgb(hue - 1.0 / 3);
  c.alpha = 1.0;
  return c;
}

void drawColorChip(GtkDrawingArea *, cairo_t *cr, int w, int h, gpointer data) {
  const auto *c = static_cast<const GdkRGBA *>(data);
  cairo_set_source_rgba(cr, c->red, c->green, c->blue, c->alpha);
  cairo_rectangle(cr, 2, 2, w - 4, h - 4);
  cairo_fill(cr);
}

// The per-game playtime pie.
void drawPie(GtkDrawingArea *, cairo_t *cr, int w, int h, gpointer data) {
  auto *self = static_cast<StatsPage *>(data);
  if (self->pieSlices_.empty()) return;
  cairo_set_antialias(cr, CAIRO_ANTIALIAS_GOOD);
  const double cx = w / 2.0, cy = h / 2.0;
  const double r = std::min(w, h) / 2.0 - 6;
  double angle = -M_PI / 2;
  int i = 0;
  for (const auto &s : self->pieSlices_) {
    const double span = s.fraction * 2 * M_PI;
    cairo_move_to(cr, cx, cy);
    cairo_arc(cr, cx, cy, r, angle, angle + span);
    cairo_close_path(cr);
    cairo_set_source_rgba(cr, s.color.red, s.color.green, s.color.blue, s.color.alpha);
    cairo_fill_preserve(cr);
    // Thin separation line between slices.
    cairo_set_source_rgba(cr, 0, 0, 0, 0.25);
    cairo_set_line_width(cr, 1.0);
    cairo_stroke(cr);
    angle += span;
    ++i;
  }
}

// Small legend chip bound to a slice color.
GtkWidget *colorChip(const GdkRGBA &color) {
  auto *heap = new GdkRGBA(color);
  GtkWidget *da = gtk_drawing_area_new();
  gtk_widget_set_size_request(da, 14, 14);
  gtk_widget_set_valign(da, GTK_ALIGN_CENTER);
  gtk_drawing_area_set_draw_func(GTK_DRAWING_AREA(da), drawColorChip, heap,
                                 [](gpointer data) { delete static_cast<GdkRGBA *>(data); });
  return da;
}

} // namespace

StatsPage::StatsPage(AppWindow &win) : win_(win) {
  root = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);

  GtkWidget *header = adw_header_bar_new();
  adw_header_bar_set_title_widget(ADW_HEADER_BAR(header),
                                  adw_window_title_new(tr("nav_stats"), nullptr));
  gtk_box_append(GTK_BOX(root), header);

  GtkWidget *scroll = gtk_scrolled_window_new();
  GtkWidget *content = gtk_box_new(GTK_ORIENTATION_VERTICAL, 18);
  gtk_widget_set_margin_top(content, 18);
  gtk_widget_set_margin_bottom(content, 24);
  gtk_widget_set_margin_start(content, 24);
  gtk_widget_set_margin_end(content, 24);

  totalLabel_ = GTK_LABEL(gtk_label_new("-"));
  weekLabel_ = GTK_LABEL(gtk_label_new("-"));
  monthLabel_ = GTK_LABEL(gtk_label_new("-"));
  GtkWidget *statRow = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 32);
  gtk_widget_set_halign(statRow, GTK_ALIGN_CENTER);
  gtk_box_append(GTK_BOX(statRow), statTile(tr("stats_total"), totalLabel_));
  gtk_box_append(GTK_BOX(statRow), statTile(tr("stats_week"), weekLabel_));
  gtk_box_append(GTK_BOX(statRow), statTile(tr("stats_month"), monthLabel_));
  gtk_box_append(GTK_BOX(content), statRow);

  GtkWidget *perHead = gtk_label_new(tr("stats_per_game"));
  gtk_widget_set_halign(perHead, GTK_ALIGN_START);
  gtk_widget_add_css_class(perHead, "title-4");
  gtk_box_append(GTK_BOX(content), perHead);

  // Pie chart (left) + per-game legend list (right).
  GtkWidget *perRow = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 24);
  pie_ = gtk_drawing_area_new();
  gtk_widget_set_size_request(pie_, 240, 240);
  gtk_widget_set_valign(pie_, GTK_ALIGN_START);
  gtk_drawing_area_set_draw_func(GTK_DRAWING_AREA(pie_), drawPie, this, nullptr);
  gtk_box_append(GTK_BOX(perRow), pie_);
  perGame_ = GTK_LIST_BOX(gtk_list_box_new());
  gtk_widget_add_css_class(GTK_WIDGET(perGame_), "boxed-list");
  gtk_widget_set_hexpand(GTK_WIDGET(perGame_), TRUE);
  gtk_widget_set_valign(GTK_WIDGET(perGame_), GTK_ALIGN_START);
  gtk_widget_set_vexpand(GTK_WIDGET(perGame_), TRUE);
  gtk_box_append(GTK_BOX(perRow), GTK_WIDGET(perGame_));
  gtk_box_append(GTK_BOX(content), perRow);

  GtkWidget *sessHead = gtk_label_new(tr("stats_recent_sessions"));
  gtk_widget_set_halign(sessHead, GTK_ALIGN_START);
  gtk_widget_add_css_class(sessHead, "title-4");
  gtk_box_append(GTK_BOX(content), sessHead);
  sessions_ = GTK_LIST_BOX(gtk_list_box_new());
  gtk_widget_add_css_class(GTK_WIDGET(sessions_), "boxed-list");
  gtk_box_append(GTK_BOX(content), GTK_WIDGET(sessions_));

  gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), content);
  gtk_widget_set_vexpand(scroll, TRUE);
  gtk_box_append(GTK_BOX(root), scroll);

  refresh();
}

void StatsPage::refresh() {
  const auto &db = Database::instance();
  int64_t total = 0;
  for (const auto &g : db.listGames("", -1, "time")) total += g.totalSeconds;
  gtk_label_set_text(totalLabel_, formatPlaytime(total).c_str());
  gtk_label_set_text(weekLabel_, formatPlaytime(db.totalSecondsSince(startOfWeek())).c_str());
  gtk_label_set_text(monthLabel_, formatPlaytime(db.totalSecondsSince(startOfMonth())).c_str());

  // Per-game pie + legend.
  GtkWidget *child;
  while ((child = gtk_widget_get_first_child(GTK_WIDGET(perGame_))) != nullptr)
    gtk_list_box_remove(perGame_, child);
  pieSlices_.clear();
  auto games = Database::instance().listGames("", -1, "time");
  int64_t pieTotal = 0;
  for (const auto &g : games)
    if (g.totalSeconds > 0) pieTotal += g.totalSeconds;
  int sliceIdx = 0;
  for (const auto &g : games) {
    if (g.totalSeconds <= 0 || pieTotal <= 0) continue;
    const GdkRGBA color = sliceColor(sliceIdx++);
    pieSlices_.push_back({color, (double)g.totalSeconds / (double)pieTotal, g.name});

    GtkWidget *row = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
    GtkWidget *line = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_box_append(GTK_BOX(line), colorChip(color));
    GtkWidget *name = gtk_label_new(g.name.c_str());
    gtk_label_set_ellipsize(GTK_LABEL(name), PANGO_ELLIPSIZE_END);
    gtk_widget_set_hexpand(name, TRUE);
    gtk_label_set_xalign(GTK_LABEL(name), 0.0f);
    gchar *pct = g_strdup_printf("%s · %.1f%%", formatPlaytime(g.totalSeconds).c_str(),
                                 100.0 * g.totalSeconds / pieTotal);
    GtkWidget *time = gtk_label_new(pct);
    g_free(pct);
    gtk_widget_add_css_class(time, "dimmed");
    gtk_box_append(GTK_BOX(line), name);
    gtk_box_append(GTK_BOX(line), time);
    GtkWidget *bar = gtk_progress_bar_new();
    gtk_progress_bar_set_fraction(GTK_PROGRESS_BAR(bar),
                                  (double)g.totalSeconds / (double)pieTotal);
    gtk_box_append(GTK_BOX(row), line);
    gtk_box_append(GTK_BOX(row), bar);
    gtk_list_box_append(perGame_, row);
  }
  if (pie_) gtk_widget_queue_draw(pie_);

  // Recent sessions.
  while ((child = gtk_widget_get_first_child(GTK_WIDGET(sessions_))) != nullptr)
    gtk_list_box_remove(sessions_, child);
  for (const auto &s : Database::instance().recentSessions(30)) {
    const auto g = Database::instance().gameById(s.gameId);
    const std::string name = g ? g->name : "?";
    gchar *txt = g_strdup_printf("%s · %s · %s", name.c_str(),
                                 formatDateTime(s.startedAt).c_str(),
                                 formatPlaytime(s.seconds).c_str());
    GtkWidget *lb = gtk_label_new(txt);
    g_free(txt);
    gtk_label_set_xalign(GTK_LABEL(lb), 0.0f);
    GtkWidget *row = gtk_list_box_row_new();
    gtk_list_box_row_set_child(GTK_LIST_BOX_ROW(row), lb);
    gtk_list_box_append(sessions_, row);
  }
}

} // namespace kr2lib
