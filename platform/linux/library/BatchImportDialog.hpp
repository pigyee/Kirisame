// SPDX-License-Identifier: AGPL-3.0-only
// Batch import: scan a parent folder for game directories / XP3 files and add
// all selected entries, then auto-match each against VNDB in the background.
#pragma once

#include "AppWindow.hpp"

namespace kr2lib {

class BatchImportDialog {
public:
  static void show(AppWindow &win);
};

} // namespace kr2lib
