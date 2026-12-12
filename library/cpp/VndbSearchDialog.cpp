// SPDX-License-Identifier: AGPL-3.0-only
#include "VndbSearchDialog.hpp"

#include "Http.hpp"
#include "I18n.hpp"
#include "MetaSource.hpp"
#include "UICommon.hpp"

namespace kr2lib {

namespace {

struct PickPayload {
  std::function<void(const VndbEntry &)> onPick;
  AdwDialog *dialog = nullptr;
};

// Handler for result-row activation; payload heap-owned via closure destroy.
void onPickRow(GtkListBox *, GtkListBoxRow *row, gpointer data) {
  auto *p = static_cast<PickPayload *>(data);
  auto *entry =
      static_cast<VndbEntry *>(g_object_get_data(G_OBJECT(row), "kr2lib-entry"));
  if (!p || !entry) return;
  p->onPick(*entry);
  adw_dialog_close(p->dialog);
}

GtkWidget *resultRow(const VndbEntry &e) {
  GtkWidget *rowBox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 10);
  GtkWidget *thumb = gtk_picture_new();
  gtk_widget_set_size_request(thumb, 40, 60);
  gtk_widget_add_css_class(thumb, "kr2-cover");
  gtk_box_append(GTK_BOX(rowBox), thumb);

  GtkWidget *textCol = gtk_box_new(GTK_ORIENTATION_VERTICAL, 2);
  GtkWidget *title = gtk_label_new(VndbClient::displayTitle(e).c_str());
  gtk_label_set_xalign(GTK_LABEL(title), 0.0f);
  gtk_widget_set_hexpand(title, TRUE);
  gtk_box_append(GTK_BOX(textCol), title);
  gchar *meta = g_strdup_printf("%s · %s%s%.2f", e.developer.c_str(), e.released.c_str(),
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
  return row;
}

} // namespace

void VndbSearchDialog::show(AppWindow &win,
                            const std::function<void(const VndbEntry &)> &onPick) {
  AdwDialog *dialog = adw_dialog_new();
  adw_dialog_set_title(dialog, tr("match_vndb"));
  adw_dialog_set_content_width(dialog, 560);
  adw_dialog_set_content_height(dialog, 520);

  GtkWidget *header = adw_header_bar_new();
  GtkWidget *closeBtn = gtk_button_new_with_label(tr("close"));
  gtk_widget_add_css_class(closeBtn, "flat");
  adw_header_bar_pack_end(ADW_HEADER_BAR(header), closeBtn);

  GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
  gtk_widget_set_margin_top(box, 12);
  gtk_widget_set_margin_bottom(box, 12);
  gtk_widget_set_margin_start(box, 18);
  gtk_widget_set_margin_end(box, 18);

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

  GtkWidget *page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
  gtk_box_append(GTK_BOX(page), header);
  gtk_box_append(GTK_BOX(page), gtk_separator_new(GTK_ORIENTATION_HORIZONTAL));
  gtk_box_append(GTK_BOX(page), box);
  adw_dialog_set_child(dialog, page);
  adw_dialog_present(dialog, win.window);
  connect(closeBtn, "clicked", [dialog]() { adw_dialog_close(dialog); });

  auto *payload = new PickPayload{onPick, dialog};
  g_signal_connect_data(results, "row-activated", G_CALLBACK(onPickRow), payload,
                        [](gpointer data, GClosure *) { delete static_cast<PickPayload *>(data); },
                        static_cast<GConnectFlags>(0));

  connect(searchBtn, "clicked", [results, status, queryEntry, dialog]() {
    const std::string query = gtk_editable_get_text(GTK_EDITABLE(queryEntry));
    if (query.empty()) return;
    gtk_label_set_text(status, tr("searching"));
    GtkWidget *child;
    while ((child = gtk_widget_get_first_child(GTK_WIDGET(results))) != nullptr)
      gtk_list_box_remove(results, child);

    struct Ctx {
      GtkListBox *results;
      GtkLabel *status;
      std::string query;
    };
    auto *ctx = new Ctx{results, status, query};
    runAsync([ctx]() {
      std::string err;
      auto entries = MetaSource::search(ctx->query, 12, &err);
      onMainThread([ctx, entries, err]() {
        if (entries.empty())
          gtk_label_set_text(ctx->status, err.empty() ? tr("no_results") : err.c_str());
        for (const auto &e : entries)
          gtk_list_box_append(ctx->results, resultRow(e));
        delete ctx;
      });
    });
  });
  connect(queryEntry, "activate", [searchBtn]() {
    g_signal_emit_by_name(G_OBJECT(searchBtn), "clicked");
  });
}

} // namespace kr2lib
