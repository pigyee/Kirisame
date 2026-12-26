// SPDX-License-Identifier: AGPL-3.0-only
//! 封面控件：一张按"裁满"方式显示的封面图，加载期间在中间转一个圈。
//!
//! 图片在后台线程解码，回到界面线程后才变成 `GdkTexture` 显示出来（`GdkTexture` 只能
//! 在主线程创建）。每次加载带一个"代数"：连续设置两次路径时只有最后一次的结果会
//! 显示，较早的结果晚到也盖不掉它。
//!
//! 控件不决定自己的尺寸，由使用方决定：
//! - 游戏卡片里它横向撑满，高度随宽度按图片的宽高比变化（没有图片时落到最小尺寸
//!   160×240 上）；
//! - 详情页用 [`Cover::set_target_size`] 让图片在加载时先缩放并裁剪成固定的尺寸，
//!   控件的自然尺寸就正好是这个数。
//!
//! The cover widget: a cover image drawn "cover" style, with a spinner in the
//! middle while it loads.
//!
//! The image is decoded on a background thread and becomes a `GdkTexture` back
//! on the UI thread (a `GdkTexture` can only be created on the main thread).
//! Every load carries a generation: when the path is set twice in a row, only
//! the result of the last load is shown; an earlier result arriving late
//! cannot overwrite it.
//!
//! The widget does not decide its own size; the user of it does:
//! - in a game card it fills the width and its height follows the image's
//!   aspect ratio (falling back on the minimum size of 160×240 without an
//!   image);
//! - the detail page calls [`Cover::set_target_size`], so the image is scaled
//!   and cropped to a fixed size while loading and the widget's natural size
//!   is exactly that.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use glib::subclass::types::ObjectSubclassIsExt;
use gtk::{gdk, glib, prelude::*};

use crate::ui::common::{CoverPixels, load_cover_async, send_weak};

mod imp {
    use super::*;
    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild};

    /// 封面控件的实例数据。`picture` 和 `spinner` 对应 `ui/cover.ui` 里的同名 `id`。
    ///
    /// Instance data of the cover widget. `picture` and `spinner` match the
    /// ids of the same name in `ui/cover.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/cover.ui")]
    pub struct Cover {
        #[template_child]
        pub overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub spinner: TemplateChild<gtk::Spinner>,
        /// 当前显示（或正在加载）的文件；重复设置同一路径时不重新加载。
        /// The file currently shown (or being loaded); setting the same path
        /// again does not reload it.
        pub path: RefCell<Option<PathBuf>>,
        /// 加载时要把图片裁成的尺寸，(0, 0) 表示不裁。
        /// Size the image is cropped to while loading; (0, 0) leaves it alone.
        pub target: Cell<(i32, i32)>,
        /// 加载的"代数"，每开始一次加载加一。
        /// Generation of the load; increased every time a load starts.
        pub generation: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Cover {
        // 必须与 ui/cover.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/cover.ui.
        const NAME: &'static str = "Kr2Cover";
        type Type = super::Cover;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Cover {}
    impl WidgetImpl for Cover {}
    impl BoxImpl for Cover {}
}

glib::wrapper! {
    /// 封面图。A cover image.
    pub struct Cover(ObjectSubclass<imp::Cover>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Cover {
    fn default() -> Self {
        Self::new()
    }
}

impl Cover {
    /// 创建一个空的封面控件。Creates an empty cover widget.
    pub fn new() -> Self {
        glib::Object::builder().build()
    }

    /// 让图片加载成恰好 `width` × `height`：先等比缩放到能盖住这个尺寸，再从中间裁剪
    /// （见 [`crate::ui::common::fit_cover`]）。要先于 [`Cover::set_path`] 调用；传入 0
    /// 则不裁。
    ///
    /// Has the image loaded at exactly `width` × `height`: scaled
    /// proportionally until it covers that size, then cut out of the middle
    /// (see [`crate::ui::common::fit_cover`]). Call it before
    /// [`Cover::set_path`]; 0 disables the crop.
    pub fn set_target_size(&self, width: i32, height: i32) {
        self.imp().target.set((width.max(0), height.max(0)));
    }

    /// 把封面占的最小尺寸设成 `width` × `height`。模板里给的是卡片用的大小；当缩略图
    /// 用（比如搜索结果的旁边）时改小它，否则一行会被撑到 240 像素高。
    ///
    /// Sets the minimum size the cover takes to `width` × `height`. The
    /// template gives the size for cards; make it smaller to use the widget
    /// as a thumbnail (next to a search result, say), or a row gets stretched
    /// to 240 pixels high.
    pub fn set_request_size(&self, width: i32, height: i32) {
        let imp = self.imp();
        imp.picture.set_width_request(width.max(1));
        imp.picture.set_height_request(height.max(1));
    }

    /// 显示 `path` 处的图片，后台加载；`None` 或空串则清空。
    ///
    /// Shows the image at `path`, loading it in the background; `None` or an
    /// empty string clears it.
    pub fn set_path(&self, path: Option<&str>) {
        let imp = self.imp();
        let path = path.filter(|path| !path.is_empty()).map(PathBuf::from);
        if *imp.path.borrow() == path {
            return;
        }
        *imp.path.borrow_mut() = path.clone();
        // 新的一次加载：代数加一，还在路上的旧结果就不会被采用。
        // A new load: the generation moves on, so an older result still in
        // flight is no longer adopted.
        let generation = imp.generation.get().wrapping_add(1);
        imp.generation.set(generation);
        imp.picture.set_paintable(None::<&gdk::Paintable>);
        let Some(path) = path else {
            imp.spinner.set_visible(false);
            return;
        };
        imp.spinner.set_visible(true);
        let (width, height) = imp.target.get();
        let this = send_weak(self);
        load_cover_async(path, width, height, move |pixbuf| {
            // 回调要求能跨线程，所以拿到的是弱引用，回到界面线程后再升级。
            // The callback has to cross threads, hence the weak reference;
            // it is upgraded now that we are back on the UI thread.
            let Some(this) = this.upgrade() else {
                return;
            };
            let imp = this.imp();
            if imp.generation.get() != generation {
                return;
            }
            imp.spinner.set_visible(false);
            let texture = pixbuf.as_ref().map(CoverPixels::texture);
            imp.picture.set_paintable(texture.as_ref());
        });
    }

    /// 当前显示（或正在加载）的文件。The file currently shown or being loaded.
    pub fn path(&self) -> Option<String> {
        self.imp()
            .path
            .borrow()
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
    }
}
