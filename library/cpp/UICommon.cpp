// SPDX-License-Identifier: AGPL-3.0-only
#include "UICommon.hpp"

#include "Http.hpp"
#include "I18n.hpp"

#include <gdk-pixbuf/gdk-pixbuf.h>

#include <algorithm>
#include <cinttypes>
#include <cmath>
#include <ctime>

namespace kr2lib {

std::string formatPlaytime(int64_t seconds) {
  if (seconds <= 0) return "0";
  char buf[64];
  if (seconds < 3600) {
    std::snprintf(buf, sizeof(buf), tr("minutes_short"), static_cast<int>(seconds / 60));
  } else {
    const double hours = seconds / 3600.0;
    std::snprintf(buf, sizeof(buf), tr("hours_short"), hours);
  }
  return buf;
}

std::string formatDateTime(int64_t epoch) {
  if (epoch <= 0) return "";
  std::time_t t = static_cast<std::time_t>(epoch);
  std::tm tm{};
  localtime_r(&t, &tm);
  char buf[32];
  std::strftime(buf, sizeof(buf), "%Y-%m-%d %H:%M", &tm);
  return buf;
}

GdkPaintable *paintableFromFile(const std::string &path) {
  if (path.empty()) return nullptr;
  GError *err = nullptr;
  GdkTexture *texture = gdk_texture_new_from_file(g_file_new_for_path(path.c_str()), &err);
  if (err) g_error_free(err);
  return texture ? GDK_PAINTABLE(texture) : nullptr;
}

// ---------------------------------------------------------------------------
// Cover widget: picture + spinner with off-thread decoding.

namespace {

constexpr const char *kCoverPic = "kr2lib-cover-picture";
constexpr const char *kCoverSpin = "kr2lib-cover-spinner";

// Worker: decode the image, wrap it in a texture, hand it to the main thread.
// Both widgets are kept ALIVE with our own refs until the callback runs: the
// grid rebuilds its cards constantly, so by callback time a picture/spinner
// may have been removed from the tree — updating such a detached widget is
// harmless, but touching a finalized one is not (weak copies of the pointers
// would go stale exactly there).
void coverLoadAsync(GtkPicture *picture, GtkSpinner *spinner, const std::string &path) {
  g_object_ref(picture);
  g_object_ref(spinner);
  runAsync([picture, spinner, path]() {
    GError *err = nullptr;
    GdkPixbuf *pb = gdk_pixbuf_new_from_file(path.c_str(), &err);
    if (err) g_error_free(err);
    GdkTexture *tex = pb ? gdk_texture_new_for_pixbuf(pb) : nullptr;
    if (pb) g_object_unref(pb);
    onMainThread([picture, spinner, tex]() {
      if (tex) gtk_picture_set_paintable(picture, GDK_PAINTABLE(tex));
      if (tex) g_object_unref(tex);
      gtk_spinner_stop(spinner);
      gtk_widget_set_visible(GTK_WIDGET(spinner), FALSE);
      g_object_unref(picture);
      g_object_unref(spinner);
    });
  });
}

} // namespace

GtkWidget *coverWidget(const std::string &path, int minWidth) {
  GtkWidget *overlay = gtk_overlay_new();
  GtkPicture *pic = GTK_PICTURE(gtk_picture_new());
  gtk_widget_add_css_class(GTK_WIDGET(pic), "kr2-cover");
  gtk_widget_set_hexpand(GTK_WIDGET(pic), TRUE);
  gtk_widget_set_size_request(GTK_WIDGET(pic), minWidth, static_cast<int>(minWidth * 1.5));
  gtk_picture_set_content_fit(pic, GTK_CONTENT_FIT_COVER);
  gtk_overlay_set_child(GTK_OVERLAY(overlay), GTK_WIDGET(pic));

  GtkSpinner *spin = GTK_SPINNER(gtk_spinner_new());
  gtk_widget_set_halign(GTK_WIDGET(spin), GTK_ALIGN_CENTER);
  gtk_widget_set_valign(GTK_WIDGET(spin), GTK_ALIGN_CENTER);
  gtk_widget_set_visible(GTK_WIDGET(spin), TRUE);
  gtk_spinner_start(spin);
  gtk_overlay_add_overlay(GTK_OVERLAY(overlay), GTK_WIDGET(spin));

  g_object_set_data(G_OBJECT(overlay), kCoverPic, pic);
  g_object_set_data(G_OBJECT(overlay), kCoverSpin, spin);

  if (!path.empty()) coverLoadAsync(pic, spin, path);
  return overlay;
}

void coverWidgetSet(GtkWidget *cover, const std::string &path) {
  auto *pic = static_cast<GtkPicture *>(g_object_get_data(G_OBJECT(cover), kCoverPic));
  auto *spin = static_cast<GtkSpinner *>(g_object_get_data(G_OBJECT(cover), kCoverSpin));
  if (!pic || !spin) return;
  gtk_spinner_start(spin);
  gtk_widget_set_visible(GTK_WIDGET(spin), TRUE);
  if (path.empty()) return; // keep spinning (metadata still pending)
  coverLoadAsync(pic, spin, path);
}

namespace {
const char *kGameKey = "kr2lib-game";
} // namespace

void setWidgetGame(GtkWidget *w, const Game &game) {
  auto *heap = new Game(game);
  g_object_set_data_full(G_OBJECT(w), kGameKey, heap,
                         [](gpointer data) { delete static_cast<Game *>(data); });
}

void confirmDialog(GtkWidget *parent, const char *title, const char *body,
                   const std::function<void()> &onConfirm) {
  // libadwaita >= 1.6 returns GtkWidget* here; keep the cast for older
  // headers that still return AdwMessageDialog*.
  AdwMessageDialog *dlg = ADW_MESSAGE_DIALOG(
      adw_message_dialog_new(parent ? GTK_WINDOW(parent) : nullptr, title, body));
  adw_message_dialog_add_response(dlg, "cancel", tr("cancel"));
  adw_message_dialog_add_response(dlg, "do", tr("confirm"));
  adw_message_dialog_set_response_appearance(dlg, "do", ADW_RESPONSE_DESTRUCTIVE);
  adw_message_dialog_set_default_response(dlg, "cancel");
  adw_message_dialog_set_close_response(dlg, "cancel");
  auto *fn = new std::function<void()>(onConfirm);
  g_signal_connect_data(dlg, "response",
                        G_CALLBACK(+[](AdwMessageDialog *, const char *resp, gpointer data) {
                          auto *f = static_cast<std::function<void()> *>(data);
                          if (g_strcmp0(resp, "do") == 0) (*f)();
                          delete f;
                        }), fn, nullptr, static_cast<GConnectFlags>(0));
  adw_dialog_present(ADW_DIALOG(dlg), parent);
}

std::optional<Game> widgetGame(GtkWidget *w) {
  const auto *g = static_cast<const Game *>(g_object_get_data(G_OBJECT(w), kGameKey));
  if (!g) return std::nullopt;
  return *g;
}

std::string shortName(const std::string &name) {
  std::string out;
  for (char c : name) {
    if (g_ascii_isalnum(c)) out += c;
    if (out.size() >= 24) break;
  }
  return out;
}

} // namespace kr2lib
