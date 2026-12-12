// SPDX-License-Identifier: AGPL-3.0-only
// Reusable VNDB search dialog: query by name, pick one result.
#pragma once

#include <functional>

#include "AppWindow.hpp"
#include "VndbClient.hpp"

namespace kr2lib {

class VndbSearchDialog {
public:
  // Shows the dialog; @p onPick runs on the main thread with the chosen entry.
  static void show(AppWindow &win,
                   const std::function<void(const VndbEntry &)> &onPick);
};

} // namespace kr2lib
