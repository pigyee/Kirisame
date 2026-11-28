// SPDX-License-Identifier: AGPL-3.0-only
// Small GTK4/GLib conveniences shared by the library UI pages.
#pragma once

#include <adwaita.h>
#include <glib-object.h>
#include <glib.h>
#include <gtk/gtk.h>

#include <functional>
#include <string>
#include <type_traits>

#include "Database.hpp"

namespace kr2lib {

// Connects a signal to a heap-owned std::function<void()>; the closure is
// destroyed when the signal connection dies. Example:
//   connect(btn, "clicked", [this]{ ... });
template <typename F>
void connect(gpointer instance, const char *signal, F &&fn) {
  using Fn = std::decay_t<F>;
  auto *heap = new Fn(std::move(fn));
  g_signal_connect_data(
      instance, signal,
      G_CALLBACK(+[](gpointer, gpointer data) { (*static_cast<Fn *>(data))(); }), heap,
      [](gpointer data, GClosure *) { delete static_cast<Fn *>(data); }, static_cast<GConnectFlags>(0));
}

// Same, for callbacks that want the emitting widget.
template <typename F>
void connectWithWidget(gpointer instance, const char *signal, F &&fn) {
  using Fn = std::decay_t<F>;
  auto *heap = new Fn(std::move(fn));
  g_signal_connect_data(
      instance, signal,
      G_CALLBACK(+[](gpointer sender, gpointer data) {
        (*static_cast<Fn *>(data))(GTK_WIDGET(sender));
      }),
      heap, [](gpointer data, GClosure *) { delete static_cast<Fn *>(data); },
      static_cast<GConnectFlags>(0));
}

// "12.3 小时" / "45 分钟"
std::string formatPlaytime(int64_t seconds);

// "2024-01-02 13:05" in local time; "" when epoch == 0.
std::string formatDateTime(int64_t epoch);

// Loads a GdkPaintable from a local image file; nullptr on failure.
GdkPaintable *paintableFromFile(const std::string &path);

// --- cover widget ---------------------------------------------------------
// A GtkOverlay holding a GtkPicture (CSS class "kr2-cover", 2:3 aspect ratio)
// plus a centered GtkSpinner that spins while the image loads.  Decoding runs
// off-thread and is applied on the main thread; the spinner stops afterwards.
// When @p path is empty the spinner keeps spinning (e.g. while VNDB metadata
// is still being fetched).
GtkWidget *coverWidget(const std::string &path, int minWidth);

// (Re)loads the cover of a widget created by coverWidget().  Empty path keeps
// the spinner going; call again once metadata (and the URL) resolve.
void coverWidgetSet(GtkWidget *cover, const std::string &path);

// Frees any object attached under "kr2lib-detail" and stores @p game there.
void setWidgetGame(GtkWidget *w, const Game &game);
std::optional<Game> widgetGame(GtkWidget *w);

// Destructive-action confirmation (AdwMessageDialog). @p parent is the
// window to present on; @p onConfirm runs on the main thread when the user
// picks the destructive response. Cancel/close dismisses silently.
void confirmDialog(GtkWidget *parent, const char *title, const char *body,
                   const std::function<void()> &onConfirm);

// <alphanumeric-only> slug of a name, for log messages.
std::string shortName(const std::string &name);

} // namespace kr2lib
