// SPDX-License-Identifier: AGPL-3.0-only
//! 各页面共用的小工具：时长、日期和大小的格式化，封面图的加载，确认对话框，以及
//! 从页面找到主窗口的办法。
//!
//! 这里的函数都不持有状态，哪个页面需要就调用。有一条规则贯穿整个 `ui` 目录：
//! 控件只能在界面线程上使用，所以后台线程的回调不能直接捕获控件或窗口。
//! [`send_weak`] 给出一个可以跨线程传递的弱引用，回到界面线程后再用 `upgrade`
//! 换回真正的对象；回调里先做这一步，再碰界面。
//!
//! Small helpers shared by the pages: formatting of durations, dates and sizes,
//! cover loading, the confirmation dialog, and the way from a page to the main
//! window.
//!
//! Nothing here holds state; whichever page needs a function calls it. One rule
//! runs through the whole `ui` directory: widgets may only be used on the UI
//! thread, so a callback coming back from a background thread must not capture
//! a widget or the window directly. [`send_weak`] hands out a weak reference
//! that can cross threads; call `upgrade` on it back on the UI thread to get
//! the real object, and only then touch the interface.

use std::cell::RefCell;
use std::path::Path;

use adw::prelude::*;
use gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gtk::{gdk, glib};

use crate::cover::CoverCache;
use crate::http::run_async;
use crate::i18n::{tr, trf};
use crate::model::Game;
use crate::ui::window::AppWindow;

/// 确认对话框里"确认"按钮的响应名。"取消"用的是 libadwaita 约定的 `cancel`。
/// Response name of the "confirm" button of the dialog; "cancel" is the
/// conventional name used by libadwaita for the other one.
const CONFIRM: &str = "confirm";
/// 确认对话框和其它对话框里"取消"按钮的响应名（libadwaita 约定的名字）。
/// Response name of the "cancel" button of the confirmation dialog and of the
/// other dialogs (the name libadwaita expects).
pub(crate) const CANCEL: &str = "cancel";

/// 时长文字的三种形态。The three shapes of the duration text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Playtime {
    /// 不足一分钟。Under a minute.
    Zero,
    /// 整分钟数。Whole minutes.
    Minutes(i64),
    /// 小时数。Hours.
    Hours(f64),
}

/// 决定一段秒数该用哪种形态显示。
/// Decides in which shape a number of seconds is shown.
fn split_playtime(seconds: i64) -> Playtime {
    if seconds < 60 {
        Playtime::Zero
    } else if seconds < 3600 {
        Playtime::Minutes(seconds / 60)
    } else {
        Playtime::Hours(seconds as f64 / 3600.0)
    }
}

/// 把秒数写成界面上的简短时长。
///
/// 不足一分钟记作 `"0"`，一小时内按分钟，再往上按小时并保留一位小数；单位文字取自
/// `minutes_short` / `hours_short` 两条译文。
///
/// Writes a number of seconds as the short duration shown in the UI.
///
/// Under a minute it is `"0"`, under an hour whole minutes, above that hours
/// with one decimal; the unit text comes from the `minutes_short` /
/// `hours_short` translations.
pub(crate) fn format_playtime(seconds: i64) -> String {
    match split_playtime(seconds) {
        Playtime::Zero => "0".to_owned(),
        Playtime::Minutes(minutes) => trf("minutes_short", &[&minutes]),
        // 译文里的占位符是 %g，这里直接给出一位小数的写法。
        // The placeholder in the translation is %g; one decimal is passed in.
        Playtime::Hours(hours) => trf("hours_short", &[&format!("{hours:.1}")]),
    }
}

/// 一次游玩记录折合的（小时，分钟），不足一分钟的零头舍去。
/// A session length as (hours, minutes); the seconds are dropped.
fn hours_and_minutes(seconds: i64) -> (i64, i64) {
    (seconds / 3600, (seconds % 3600) / 60)
}

/// 一次游玩记录的时长：满一小时写"X 小时 Y 分钟"，不足一小时只写分钟，不足一分钟
/// 另有一条译文（`lt_minute`）。
///
/// The length of one play session: "X h Y min" from an hour up, only minutes
/// under an hour, and a separate translation (`lt_minute`) under a minute.
pub(crate) fn format_duration(seconds: i64) -> String {
    if seconds < 60 {
        return tr("lt_minute");
    }
    let (hours, minutes) = hours_and_minutes(seconds);
    if hours == 0 {
        return trf("minutes_short", &[&minutes]);
    }
    format!(
        "{} {}",
        trf("hours_short", &[&hours]),
        trf("minutes_short", &[&minutes])
    )
}

/// 按本地时区造一个时间；数值不合法时为 `None`。
///
/// Builds a time in the local time zone; `None` when the values are invalid.
pub(crate) fn local_time(
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: f64,
) -> Option<glib::DateTime> {
    glib::DateTime::new(
        &glib::TimeZone::local(),
        year,
        month,
        day,
        hour,
        minute,
        second,
    )
    .ok()
}

/// 把 Unix 时间写成 `"2004-04-28 14:30"` 这样的本地时间。`epoch` 不大于 0 时为空串：
/// "从没玩过"没有时间可显示。
///
/// Formats a Unix time as local time, like `"2004-04-28 14:30"`. An `epoch`
/// of 0 or less gives an empty string: "never played" has no time to show.
pub(crate) fn format_date_time(epoch: i64) -> String {
    if epoch <= 0 {
        return String::new();
    }
    glib::DateTime::from_unix_local(epoch)
        .ok()
        .and_then(|time| time.format("%Y-%m-%d %H:%M").ok())
        .map(|text| text.to_string())
        .unwrap_or_default()
}

/// 把字节数写成带单位的大小：`"3.5 GB"`、`"20 MB"`、`"512 KB"`、`"800 B"`。满十以后
/// 不带小数。单位不翻译。
///
/// Writes a number of bytes with a unit: `"3.5 GB"`, `"20 MB"`, `"512 KB"`,
/// `"800 B"`. No decimal from ten up. The unit is not translated.
pub(crate) fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    let (value, unit) = if bytes >= GB {
        (bytes as f64 / GB as f64, "GB")
    } else if bytes >= MB {
        (bytes as f64 / MB as f64, "MB")
    } else if bytes >= KB {
        (bytes as f64 / KB as f64, "KB")
    } else {
        (bytes as f64, "B")
    };
    if unit == "B" || value >= 10.0 {
        format!("{value:.0} {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}

/// 路径的最后一段（文件名或目录名），用作游戏没有名称时的兜底显示。结尾的斜杠
/// 不算在内。
///
/// The last component of a path (file or folder name), shown when a game has
/// no name of its own. A trailing slash is not part of it.
pub(crate) fn short_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

/// 把一组译文做成下拉框用的字符串列表。下拉框的选项都要翻译，所以不能写在模板里。
///
/// Turns a list of translation keys into the string list of a drop-down. The
/// options of a drop-down all need translating, so they cannot live in a
/// template.
pub(crate) fn string_list(keys: &[&str]) -> gtk::StringList {
    let texts: Vec<String> = keys.iter().map(|key| tr(key)).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    gtk::StringList::new(&texts)
}

/// 做一个可以跨线程传递的弱引用。
///
/// 自定义控件的实例数据里带着模板子控件的裸指针，所以控件类型不是 `Send`，普通的
/// 弱引用（`WeakRef`）也就跟着不能跨线程；`SendWeakRef` 可以，前提是只许在界面
/// 线程上升级和使用。
///
/// Creates a weak reference that can be sent to another thread.
///
/// The instance data of a custom widget holds raw pointers to its template
/// children, which makes widget types `Send`-less, and the ordinary weak
/// reference (`WeakRef`) along with them. A `SendWeakRef` can be sent, on the
/// understanding that it is only upgraded and used on the UI thread.
pub(crate) fn send_weak<T: glib::object::ObjectType>(object: &T) -> glib::SendWeakRef<T> {
    let weak = glib::WeakRef::new();
    weak.set(Some(object));
    glib::SendWeakRef::from(weak)
}

/// 一个只登记一个函数的回调位。控件不另外定义 GObject 信号时，用它把"用户选定了一条"
/// 这类事件交给使用方；使用方在函数里用 `glib::clone!` 的弱引用捕获对话框和窗口，
/// 不会形成循环引用。
///
/// A slot for exactly one callback. A widget that defines no GObject signal of
/// its own uses it to hand events such as "the user picked one" to whoever
/// uses it; that side captures dialogs and windows weakly with
/// `glib::clone!`, so no reference cycle forms.
pub struct Handler<F: ?Sized>(RefCell<Option<std::rc::Rc<F>>>);

/// "选中的路径变了"的回调位：参数是新的路径，取消选择时是 `None`。
///
/// The callback slot for "the chosen path changed": the new path, or `None`
/// when the choice was cancelled.
pub type PickHandler = Handler<dyn Fn(Option<&Path>)>;

impl<F: ?Sized> Default for Handler<F> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<F: ?Sized> Clone for Handler<F> {
    fn clone(&self) -> Self {
        Self(RefCell::new(self.0.borrow().clone()))
    }
}

impl<F: ?Sized> Handler<F> {
    /// 登记或替换函数。Registers or replaces the function.
    pub fn set(&self, handler: std::rc::Rc<F>) {
        *self.0.borrow_mut() = Some(handler);
    }

    /// 取出函数的一份引用。调用方先取出再调用，函数里再登记别的函数也不会撞上借用。
    ///
    /// Takes a reference to the function. The caller takes it out before
    /// calling it, so that registering another function from inside it does
    /// not hit the borrow.
    pub fn get(&self) -> Option<std::rc::Rc<F>> {
        self.0.borrow().clone()
    }
}

/// 游戏显示用的名称：没有名称时退回路径的最后一段。
///
/// The name to display for a game: the last path component without a name.
pub(crate) fn display_name(game: &Game) -> String {
    if game.name.is_empty() {
        short_name(&game.path).to_owned()
    } else {
        game.name.clone()
    }
}

/// boxed-list（`GtkListBox`）里一行用的文字标签：带这种列表的边距，太长时结尾省略。
///
/// A text label for a row of a boxed list (`GtkListBox`): with the margins of
/// that style, ellipsized at the end when too long.
pub(crate) fn row_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_halign(gtk::Align::Start);
    label.set_margin_top(8);
    label.set_margin_bottom(8);
    label.set_margin_start(12);
    label.set_margin_end(12);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label
}

/// 找到控件所在的主窗口；控件还不在窗口的控件树里时为 `None`。
///
/// 页面不保存窗口的引用（那会形成循环引用），需要的时候顺着控件树往上找。
///
/// Finds the main window the widget lives in; `None` while the widget is not
/// (yet) inside a window's widget tree.
///
/// Pages do not keep a reference to the window (that would be a reference
/// cycle); they look for it up the widget tree when they need it.
pub(crate) fn ancestor_window<W: glib::object::IsA<gtk::Widget>>(widget: &W) -> Option<AppWindow> {
    widget
        .ancestor(AppWindow::static_type())
        .and_then(|found| found.downcast::<AppWindow>().ok())
}

/// 按要求缩放并居中裁剪，得到恰好 `width` × `height` 的图片。
///
/// 先等比放大或缩小到正好盖住整个目标尺寸，再从中间裁下目标大小。尺寸不合法时原样
/// 返回一份；解码不出像素尺寸时为 `None`。
///
/// Scales and centre-crops the image to exactly `width` × `height`.
///
/// The image is first scaled proportionally until it covers the whole target,
/// then the target size is cut out of the middle. An invalid target returns an
/// unchanged copy; `None` when the pixel size of the image cannot be read.
pub(crate) fn fit_cover(pixbuf: &Pixbuf, width: i32, height: i32) -> Option<Pixbuf> {
    if width <= 0 || height <= 0 {
        return Some(pixbuf.clone());
    }
    let (source_width, source_height) = (pixbuf.width(), pixbuf.height());
    if source_width <= 0 || source_height <= 0 {
        return None;
    }
    // 两个方向各算一个倍率，取大的那个才能盖住。
    // One scale per direction; the larger one is what covers the target.
    let scale = (width as f64 / source_width as f64).max(height as f64 / source_height as f64);
    let scaled_width = (source_width as f64 * scale).round() as i32;
    let scaled_height = (source_height as f64 * scale).round() as i32;
    let scaled = pixbuf.scale_simple(scaled_width, scaled_height, InterpType::Bilinear)?;
    let fitted = Pixbuf::new(
        pixbuf.colorspace(),
        pixbuf.has_alpha(),
        pixbuf.bits_per_sample(),
        width,
        height,
    )?;
    // 四舍五入之后可能刚好比目标小一两个像素，裁剪起点因此不能是负数。
    // Rounding may leave the result a pixel or two short of the target, so
    // the crop origin must not go negative.
    let x = ((scaled_width - width) / 2).max(0);
    let y = ((scaled_height - height) / 2).max(0);
    scaled.copy_area(x, y, width, height, &fitted, 0, 0);
    Some(fitted)
}

/// 从文件里读出来的一张封面，只有像素数据，可以放心地跨线程交给界面线程。
///
/// gdk-pixbuf 的 `Pixbuf` 不是 `Send`，所以后台线程解码完就把像素拷进 `glib::Bytes`
/// （它是 `Send`）；界面线程再用 [`CoverPixels::texture`] 把它变成能显示的纹理。
///
/// A cover read from a file, as pixel data only, so that it can be handed to
/// the UI thread without worries.
///
/// gdk-pixbuf's `Pixbuf` is not `Send`, so the background thread copies the
/// pixels into `glib::Bytes` (which is `Send`) after decoding; the UI thread
/// turns them into a displayable texture with [`CoverPixels::texture`].
pub(crate) struct CoverPixels {
    /// 宽度（像素）。Width in pixels.
    width: i32,
    /// 高度（像素）。Height in pixels.
    height: i32,
    /// 有没有透明通道。Whether there is an alpha channel.
    has_alpha: bool,
    /// 一行有多少字节。Bytes per row.
    stride: i32,
    /// 像素本身，按行存放。The pixels, row by row.
    bytes: glib::Bytes,
}

impl CoverPixels {
    /// 在界面线程上把它变成可以显示的纹理。
    ///
    /// Turns it into a displayable texture; call on the UI thread.
    pub(crate) fn texture(&self) -> gdk::MemoryTexture {
        let format = if self.has_alpha {
            gdk::MemoryFormat::R8g8b8a8
        } else {
            gdk::MemoryFormat::R8g8b8
        };
        gdk::MemoryTexture::new(
            self.width,
            self.height,
            format,
            &self.bytes,
            self.stride as usize,
        )
    }
}

/// 把一张图片的像素拷出来。只支持 8 位的 RGB / RGBA（封面缓存里都是这种），别的返回
/// `None`。
///
/// Copies the pixels out of an image. Only 8-bit RGB / RGBA is supported
/// (what the cover cache holds); anything else gives `None`.
fn cover_pixels(pixbuf: &Pixbuf) -> Option<CoverPixels> {
    if pixbuf.colorspace() != Colorspace::Rgb || pixbuf.bits_per_sample() != 8 {
        return None;
    }
    Some(CoverPixels {
        width: pixbuf.width(),
        height: pixbuf.height(),
        has_alpha: pixbuf.has_alpha(),
        stride: pixbuf.rowstride(),
        bytes: pixbuf.pixel_bytes()?,
    })
}

/// 在后台线程读出并解码一张封面，回到界面线程后调用 `done`。
///
/// `width` 和 `height` 都大于 0 时先裁成这个尺寸（见 [`fit_cover`]）。纹理只能在主
/// 线程创建，所以这里只交回像素，由调用方用 [`CoverPixels::texture`] 完成。
///
/// Reads and decodes a cover on a background thread, then calls `done` back
/// on the UI thread.
///
/// When both `width` and `height` are positive the image is cropped to that
/// size first (see [`fit_cover`]). A texture can only be created on the main
/// thread, so only the pixels are handed back and the caller finishes with
/// [`CoverPixels::texture`].
pub(crate) fn load_cover_async(
    path: impl AsRef<Path>,
    width: i32,
    height: i32,
    done: impl FnOnce(Option<CoverPixels>) + Send + 'static,
) {
    let path = path.as_ref().to_path_buf();
    run_async(
        move || {
            Pixbuf::from_file(path)
                .ok()
                .and_then(|pixbuf| fit_cover(&pixbuf, width, height))
                .and_then(|pixbuf| cover_pixels(&pixbuf))
        },
        done,
    );
}

/// 弹出确认对话框，用户点了确认按钮之后执行 `on_confirm`，返回弹出的那个对话框。
///
/// 对话框挂在 `parent` 所在的窗口上。取消、按 Esc、点窗口外的关闭按钮都算取消。
/// 确认按钮按"危险操作"的样式显示，默认响应是取消，所以直接回车不会触发它。
///
/// Shows a confirmation dialog and runs `on_confirm` once the confirm button
/// is clicked; returns the dialog it showed.
///
/// The dialog is attached to the window of `parent`. Cancel, Escape and the
/// close button all count as cancelling. The confirm button uses the
/// "destructive" appearance and the default response is cancel, so pressing
/// Enter on its own does not trigger it.
pub(crate) fn confirm(
    parent: &gtk::Widget,
    heading: &str,
    body: &str,
    confirm_label: &str,
    on_confirm: impl FnOnce() + 'static,
) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    dialog.add_response(CANCEL, &tr("cancel"));
    dialog.add_response(CONFIRM, confirm_label);
    dialog.set_default_response(Some(CANCEL));
    dialog.set_close_response(CANCEL);
    dialog.set_response_appearance(CONFIRM, adw::ResponseAppearance::Destructive);
    let parent = parent.clone();
    // 异步块拿对话框的一份引用，本函数还要把原对象交给调用方。
    // The async block gets its own reference to the dialog; this function
    // still hands the object to its caller.
    let shown = dialog.clone();
    glib::spawn_future_local(async move {
        if shown.choose_future(Some(&parent)).await == CONFIRM {
            on_confirm();
        }
    });
    dialog
}

// -------------------------------------------------------------------- games

/// 游戏封面的来源。Where the cover of a game comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CoverSource {
    /// 没有封面可用。There is no cover.
    None,
    /// 本地缓存文件还在，直接显示。The cached file is still there; show it.
    File(String),
    /// 本地文件丢了，但还记得下载地址，要重新下载。
    /// The file is gone but the URL is known; download it again.
    Download(String),
}

/// 优先使用本地封面；旧 TouchGal 条目只使用本地缓存，不再回源下载。
///
/// Prefers the local cover; legacy TouchGal entries use the cache only and
/// never download their old covers again.
pub(crate) fn cover_source(game: &Game, covers: &CoverCache) -> CoverSource {
    if !game.cover_path.is_empty() && Path::new(&game.cover_path).is_file() {
        return CoverSource::File(game.cover_path.clone());
    }
    if game.vndb_id.starts_with("tg:") {
        return covers
            .path_for(&game.cover_url)
            .filter(|path| path.is_file())
            .map_or(CoverSource::None, |path| {
                CoverSource::File(path.to_string_lossy().into_owned())
            });
    }
    if game.cover_url.is_empty() {
        CoverSource::None
    } else {
        CoverSource::Download(game.cover_url.clone())
    }
}

/// 读出一个游戏、改几处字段、写回数据库，返回改完的游戏。
///
/// 游戏已经不在库里，或者数据库出错时返回 `None`。界面上的小修改（状态、窗口尺寸、
/// 封面路径）都走这里，省得每处各写一遍读写。
///
/// Reads a game, changes some fields and writes it back, returning the
/// changed game.
///
/// Returns `None` when the game is no longer in the library or the database
/// fails. Small edits from the UI (status, window size, cover path) all go
/// through here instead of repeating the read-modify-write everywhere.
pub(crate) fn update_game(game_id: i64, change: impl FnOnce(&mut Game)) -> Option<Game> {
    crate::db::with_shared(|db| {
        let mut game = db.game_by_id(game_id).ok().flatten()?;
        change(&mut game);
        db.update_game(&game).ok()?;
        Some(game)
    })
    .flatten()
}

/// 封面重新下载成功后，把新的文件路径写回数据库，返回改完的游戏。
///
/// 游戏已经不在库里，或者它的封面地址在下载期间换成了别的（元数据被刷新过），就
/// 什么都不写，返回 `None`：缓存的文件是按地址命名的，写进去会和地址对不上。
///
/// Stores the path of a re-downloaded cover in the database and returns the
/// changed game.
///
/// Nothing is written, and `None` is returned, when the game is no longer in
/// the library or its cover URL changed while the download was running (its
/// metadata was refreshed): cached files are named after the URL, so the
/// path would not match it any more.
pub(crate) fn store_cover_path(game_id: i64, url: &str, path: &Path) -> Option<Game> {
    crate::db::with_shared(|db| {
        let mut game = db.game_by_id(game_id).ok().flatten()?;
        if game.cover_url != url {
            return None;
        }
        game.cover_path = path.to_string_lossy().into_owned();
        db.update_game(&game).ok()?;
        Some(game)
    })
    .flatten()
}

// ---------------------------------------------------------- missing games

/// "找不到游戏"对话框里最多逐个列出多少个，其余的只报个数。
///
/// How many missing games the dialog lists one by one; the rest are counted.
const MISSING_LIST_LIMIT: usize = 10;

/// 从游戏列表里挑出路径已经不存在的那些，保持原来的顺序。
///
/// 这里要访问文件系统，所以调用方把它放到后台线程去跑：游戏的路径可能在没挂载的
/// 网络盘上，一次查询就能卡上很久。
///
/// Picks the games whose path no longer exists, keeping the order.
///
/// This touches the file system, so callers run it on a background thread: a
/// game path may sit on a network drive that is not mounted, and one lookup
/// can hang for a long time.
pub(crate) fn missing_games(games: Vec<Game>) -> Vec<Game> {
    games
        .into_iter()
        .filter(|game| !Path::new(&game.path).exists())
        .collect()
}

/// 转义 Pango 标记里的特殊字符，游戏名称和路径要原样显示出来。
///
/// Escapes the characters that are special to Pango markup, so that game
/// names and paths show up as they are.
pub(crate) fn escape_markup(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\'' => escaped.push_str("&#39;"),
            '"' => escaped.push_str("&quot;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// "找不到游戏"对话框的正文（Pango 标记）：每个游戏一行名称、一行路径，超过
/// [`MISSING_LIST_LIMIT`] 个时其余的只报个数。
///
/// The body (Pango markup) of the "games not found" dialog: a line with the
/// name and one with the path per game; beyond [`MISSING_LIST_LIMIT`] the
/// rest are only counted.
pub(crate) fn missing_games_body(games: &[Game]) -> String {
    let mut list = String::new();
    for game in games.iter().take(MISSING_LIST_LIMIT) {
        if !list.is_empty() {
            list.push('\n');
        }
        let name = if game.name.is_empty() {
            short_name(&game.path)
        } else {
            game.name.as_str()
        };
        list.push_str(&format!(
            "<b>{}</b>\n{}",
            escape_markup(name),
            escape_markup(&game.path)
        ));
    }
    let hidden = games.len().saturating_sub(MISSING_LIST_LIMIT);
    if hidden > 0 {
        list.push_str(&format!("\n{}", trf("missing_games_more", &[&hidden])));
    }
    trf("missing_games_body", &[&list])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playtime_switches_shape_at_the_minute_and_the_hour() {
        // 形态的选择在这里测，文字本身取决于当时的语言，不在并行测试里碰。
        // The choice of shape is tested here; the text depends on the current
        // language, which parallel tests must not touch.
        assert_eq!(split_playtime(0), Playtime::Zero);
        assert_eq!(split_playtime(-5), Playtime::Zero);
        assert_eq!(split_playtime(59), Playtime::Zero);
        assert_eq!(split_playtime(60), Playtime::Minutes(1));
        assert_eq!(split_playtime(3599), Playtime::Minutes(59));
        assert_eq!(split_playtime(3600), Playtime::Hours(1.0));
        assert_eq!(split_playtime(4500), Playtime::Hours(1.25));
    }

    #[test]
    fn durations_drop_the_seconds() {
        assert_eq!(hours_and_minutes(59), (0, 0));
        assert_eq!(hours_and_minutes(60), (0, 1));
        assert_eq!(hours_and_minutes(3599), (0, 59));
        assert_eq!(hours_and_minutes(3600), (1, 0));
        assert_eq!(hours_and_minutes(3600 * 2 + 60 * 5 + 9), (2, 5));
    }

    #[test]
    fn the_epoch_is_not_a_date() {
        // 0 表示"从没玩过"，不能显示成 1970 年。
        // 0 means "never played" and must not show up as 1970.
        assert_eq!(format_date_time(0), "");
        assert_eq!(format_date_time(-1), "");
    }

    #[test]
    fn dates_round_trip_through_the_local_timezone() {
        let time = local_time(2026, 12, 16, 15, 30, 0.0).expect("a local time");
        assert_eq!(format_date_time(time.to_unix()), "2026-12-16 15:30");
    }

    #[test]
    fn sizes_pick_the_unit_that_fits() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(10 * 1024), "10 KB");
        assert_eq!(format_size(20 * 1024 * 1024), "20 MB");
        assert_eq!(format_size(7 * 1024 * 1024 + 512 * 1024), "7.5 MB");
        assert_eq!(
            format_size(3 * 1024 * 1024 * 1024 + 512 * 1024 * 1024),
            "3.5 GB"
        );
    }

    #[test]
    fn short_names_are_the_last_path_component() {
        assert_eq!(short_name("/home/Player/games/Saya no Uta"), "Saya no Uta");
        assert_eq!(short_name("/home/Player/games/start.xp3"), "start.xp3");
        assert_eq!(short_name("/home/Player/games/trailing/"), "trailing");
        assert_eq!(short_name("relative"), "relative");
        assert_eq!(short_name(""), "");
    }

    #[test]
    fn games_without_a_name_show_the_folder_name() {
        let mut game = Game {
            path: "/home/Player/games/start.xp3".to_owned(),
            ..Default::default()
        };
        assert_eq!(display_name(&game), "start.xp3");
        game.name = "Saya no Uta".to_owned();
        assert_eq!(display_name(&game), "Saya no Uta");
    }

    #[test]
    fn covers_are_scaled_to_cover_then_cropped_in_the_middle() {
        let square = Pixbuf::new(Colorspace::Rgb, false, 8, 100, 100).expect("a pixbuf");
        // 盖住 50×100 要先放大到 100×100，再从左右各裁掉 25。
        // Covering 50×100 means scaling up to 100×100 first, then cropping
        // 25 off the left and the right.
        let tall = fit_cover(&square, 50, 100).expect("a fitted pixbuf");
        assert_eq!((tall.width(), tall.height()), (50, 100));
        // 盖住 200×100 要放大到 200×200，再从上下各裁掉 50。
        // Covering 200×100 means scaling up to 200×200, then cropping 50 off
        // the top and the bottom.
        let wide = fit_cover(&square, 200, 100).expect("a fitted pixbuf");
        assert_eq!((wide.width(), wide.height()), (200, 100));
        // 尺寸不合法时原样返回。An invalid target returns the image as is.
        let same = fit_cover(&square, 0, 0).expect("an unchanged pixbuf");
        assert_eq!((same.width(), same.height()), (100, 100));
    }

    #[test]
    fn covers_come_from_the_cached_file_then_the_download_address() {
        let root = crate::testsupport::ScratchDir::new("cover-source");
        let covers = CoverCache::in_dir(root.join("cache"));
        let cached = root.join("cover.jpg");
        std::fs::write(&cached, b"not really a jpeg").expect("write a placeholder cover");
        let cached = cached.to_string_lossy().into_owned();
        let missing = root.join("gone.jpg").to_string_lossy().into_owned();

        let mut game = Game::default();
        assert_eq!(cover_source(&game, &covers), CoverSource::None);
        game.cover_path = missing.clone();
        assert_eq!(cover_source(&game, &covers), CoverSource::None);
        game.cover_url = "https://example.invalid/cover.jpg".to_owned();
        assert_eq!(
            cover_source(&game, &covers),
            CoverSource::Download("https://example.invalid/cover.jpg".to_owned())
        );
        // 文件在就以文件为准，不看地址。An existing file wins over the URL.
        game.cover_path = cached.clone();
        assert_eq!(cover_source(&game, &covers), CoverSource::File(cached));
    }

    #[test]
    fn legacy_covers_are_only_read_from_local_files() {
        let root = crate::testsupport::ScratchDir::new("legacy-cover");
        let covers = CoverCache::in_dir(root.join("cache"));
        covers.init().expect("create the cover cache");
        let mut game = Game {
            vndb_id: "tg:legacy".into(),
            cover_url: "https://example.invalid/legacy-cover.jpg".into(),
            cover_path: root.join("missing.jpg").to_string_lossy().into_owned(),
            ..Default::default()
        };
        // 缓存未命中应为空，而不是尝试联网。
        // A cache miss leaves an empty cover rather than starting a download.
        assert_eq!(cover_source(&game, &covers), CoverSource::None);
        let hashed = covers.path_for(&game.cover_url).expect("legacy cache path");
        std::fs::write(&hashed, b"cached cover").expect("write the cached cover");
        assert_eq!(
            cover_source(&game, &covers),
            CoverSource::File(hashed.to_string_lossy().into_owned())
        );
        let recorded = root.join("recorded.jpg");
        std::fs::write(&recorded, b"recorded cover").expect("write the recorded cover");
        game.cover_path = recorded.to_string_lossy().into_owned();
        assert_eq!(
            cover_source(&game, &covers),
            CoverSource::File(game.cover_path)
        );
    }

    #[test]
    fn only_games_whose_path_is_gone_are_missing() {
        let root = crate::testsupport::ScratchDir::new("missing-games");
        let present = root.join("present");
        std::fs::create_dir_all(&present).expect("create a folder");
        let games = vec![
            Game {
                id: 1,
                path: present.to_string_lossy().into_owned(),
                ..Default::default()
            },
            Game {
                id: 2,
                path: root.join("gone").to_string_lossy().into_owned(),
                ..Default::default()
            },
            // 空路径也当作不存在。An empty path counts as missing too.
            Game {
                id: 3,
                ..Default::default()
            },
        ];
        let missing: Vec<i64> = missing_games(games)
            .into_iter()
            .map(|game| game.id)
            .collect();
        assert_eq!(missing, [2, 3]);
    }

    #[test]
    fn markup_in_names_and_paths_is_escaped_and_the_list_is_capped() {
        assert_eq!(escape_markup("<b>&\"'"), "&lt;b&gt;&amp;&quot;&#39;");
        assert_eq!(escape_markup("Saya no Uta"), "Saya no Uta");

        let root = crate::testsupport::ScratchDir::new("missing-body");
        let mut games: Vec<Game> = (0..MISSING_LIST_LIMIT + 2)
            .map(|index| {
                let index = index as i64;
                Game {
                    id: index,
                    name: format!("<Game {index}>"),
                    path: root
                        .join(&format!("gone/{index}"))
                        .to_string_lossy()
                        .into_owned(),
                    ..Default::default()
                }
            })
            .collect();
        let present = root.join("present");
        std::fs::create_dir_all(&present).expect("create a folder");
        games.push(Game {
            id: 99,
            name: "Still here".to_owned(),
            path: present.to_string_lossy().into_owned(),
            ..Default::default()
        });

        let body = missing_games_body(&missing_games(games));
        // 名称和路径里的尖括号被转义，不会当成标记。
        // The angle brackets of names and paths are escaped, not taken as
        // markup.
        assert!(body.contains("<b>&lt;Game 0&gt;</b>\n"), "{body}");
        assert!(!body.contains("<Game 0>"), "{body}");
        assert!(!body.contains("Still here"), "{body}");
        // 只有前 MISSING_LIST_LIMIT 个逐个列出，第 11 个开始只报个数。
        // Only the first MISSING_LIST_LIMIT are listed one by one; from the
        // eleventh on only the count is given.
        assert_eq!(body.matches("</b>").count(), MISSING_LIST_LIMIT);
        assert!(body.contains(&trf("missing_games_more", &[&2])), "{body}");
    }
}
