// SPDX-License-Identifier: AGPL-3.0-only
//! 可执行文件的入口。实际逻辑在库的 `app::run` 里，这样测试可以链接库而不经过这里。
//!
//! Entry point of the executable. The real logic lives in `app::run` of the
//! library, so that tests can link the library without going through here.

fn main() -> gtk::glib::ExitCode {
    kirisame_library::app::run()
}
