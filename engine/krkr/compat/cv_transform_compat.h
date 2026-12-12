// SPDX-License-Identifier: AGPL-3.0-only
// OpenCV 5 moved getAffineTransform/getPerspectiveTransform into the new
// geometry module (opencv2/geometry/2d.hpp) and opencv.hpp no longer pulls it
// in, so the Kirikiroid2 sources stop finding the declarations.  Force-include
// the module up front on OpenCV 5; the __has_include guard keeps OpenCV 4
// (Ubuntu 22.04) unaffected.  Wired from CMakeLists.txt via -include.
#pragma once

#if defined(__has_include)
#if __has_include(<opencv2/geometry/2d.hpp>)
#include <opencv2/geometry/2d.hpp> // kirisame: OpenCV 5 moved the transform helpers here
#endif
#endif
