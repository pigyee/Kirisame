// SPDX-License-Identifier: AGPL-3.0-only
//! 统计页：总时长、本周、本月三块数字，一张按游戏分的时长饼图和对应的比例列表，下面是
//! 最近的游玩记录。
//!
//! 模板在 `ui/stats_page.ui`。数据在主窗口切到这一页（或一次游玩结束）时读一次：
//! [`StatsPage::refresh`] 查数据库、填数字、重建两个列表，并让饼图重画。饼图用
//! GtkDrawingArea 自己画，各块的数据存在实例数据里。
//!
//! 周从周一起算，本月从 1 号起算，都按本地时间。时长只算已经记进 `sessions` 表的部分
//! （进行中的那一局按最近一次心跳计）。
//!
//! Stats page: three figures (total, this week, this month), a pie chart of
//! the time per game with the matching list of shares, and the recent
//! sessions.
//!
//! The template is `ui/stats_page.ui`. The data is read once whenever the
//! main window switches to this page (or a game session ends):
//! [`StatsPage::refresh`] queries the database, fills in the figures,
//! rebuilds the two lists and has the pie redrawn. The pie is drawn by hand
//! on a GtkDrawingArea; the slices live in the instance data.
//!
//! Weeks start on Monday and months on the 1st, both in local time. Only the
//! time recorded in the `sessions` table counts (a running session with its
//! latest heartbeat).

use std::collections::HashMap;

use glib::subclass::types::ObjectSubclassIsExt;
use gtk::glib;
use gtk::prelude::*;

use crate::i18n::tr;
use crate::model::{Game, Session, SortKey};
use crate::ui::common::{
    display_name, format_date_time, format_duration, format_playtime, local_time, row_label,
};

/// 统计页最多列出多少条游玩记录。How many sessions the page lists at most.
const SESSION_LIMIT: i32 = 30;

/// 一圈的弧度，画整圆用。Radians of a full circle, for whole-circle arcs.
const TAU: f64 = std::f64::consts::TAU;

/// 第 `index` 块切片的颜色（0 到 1 的 RGB）。色相按黄金角 137.508° 递增：相邻序号在
/// 色环上离得远，挨在一起的两块不会撞色。
///
/// Colour of slice `index` (RGB from 0 to 1). The hue advances by the golden
/// angle of 137.508°, so neighbouring indices sit far apart on the colour
/// wheel and two adjacent slices never look alike.
fn slice_color(index: usize) -> [f64; 3] {
    hsl_to_rgb((index as f64 * 137.508) % 360.0, 0.62, 0.55)
}

/// HSL 转 RGB：色相是角度，饱和度和亮度在 0 到 1 之间。
///
/// HSL to RGB: the hue in degrees, saturation and lightness from 0 to 1.
fn hsl_to_rgb(hue: f64, saturation: f64, lightness: f64) -> [f64; 3] {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = (hue % 360.0 + 360.0) % 360.0 / 60.0;
    let secondary = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (red, green, blue) = match sector as u32 {
        0 => (chroma, secondary, 0.0),
        1 => (secondary, chroma, 0.0),
        2 => (0.0, chroma, secondary),
        3 => (0.0, secondary, chroma),
        4 => (secondary, 0.0, chroma),
        _ => (chroma, 0.0, secondary),
    };
    let lift = lightness - chroma / 2.0;
    [red + lift, green + lift, blue + lift]
}

/// 各切片的起始角和扫过的角度（弧度），从正上方起顺时针排。没有数据时每块都是 0。
///
/// Start angle and sweep of each slice (radians), clockwise from the top.
/// Every slice is 0 without data.
fn slice_angles(seconds: &[f64]) -> Vec<(f64, f64)> {
    let total: f64 = seconds.iter().sum();
    let mut start = -std::f64::consts::FRAC_PI_2;
    seconds
        .iter()
        .map(|&slice| {
            let sweep = if total > 0.0 {
                slice / total * TAU
            } else {
                0.0
            };
            let angle = (start, sweep);
            start += sweep;
            angle
        })
        .collect()
}

/// `time` 所在那一天的本地零点。Local midnight of the day of `time`.
fn local_midnight(time: &glib::DateTime) -> Option<glib::DateTime> {
    local_time(time.year(), time.month(), time.day_of_month(), 0, 0, 0.0)
}

/// `now` 所在那一周的周一零点（Unix 秒）。glib 的 `day_of_week()` 周一是 1、周日是 7。
/// 算不出来时为 0（等于"从头统计"）。
///
/// Midnight (Unix seconds) of the Monday of the week containing `now`. In
/// glib's `day_of_week()` Monday is 1 and Sunday 7. Gives 0 (meaning "count
/// everything") if the date cannot be built.
fn start_of_week(now: &glib::DateTime) -> i64 {
    now.add_days(1 - now.day_of_week())
        .ok()
        .and_then(|day| local_midnight(&day))
        .map_or(0, |monday| monday.to_unix())
}

/// `now` 所在月份 1 号的本地零点（Unix 秒）；算不出来时为 0。
///
/// Local midnight (Unix seconds) of the first day of the month of `now`; 0 if
/// the date cannot be built.
fn start_of_month(now: &glib::DateTime) -> i64 {
    local_time(now.year(), now.month(), 1, 0, 0, 0.0).map_or(0, |first| first.to_unix())
}

/// `game` 在比例列表里的一行：色块、名称、"时长 · 百分比"，下面一条进度条。
///
/// One row of the share list for `game`: the colour chip, the name, "time ·
/// percent", and a progress bar below.
fn share_row(game: &Game, sum: i64, color: [f64; 3]) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
    row.set_margin_top(8);
    row.set_margin_bottom(8);
    row.set_margin_start(12);
    row.set_margin_end(12);

    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);

    // 色块：一个实心圆，颜色与饼图里那一块相同。
    // Colour chip: a filled circle in the colour of the matching slice.
    let chip = gtk::DrawingArea::new();
    chip.set_size_request(14, 14);
    chip.set_valign(gtk::Align::Center);
    chip.set_draw_func(move |_, cr, width, height| {
        let (width, height) = (f64::from(width), f64::from(height));
        cr.set_source_rgba(color[0], color[1], color[2], 1.0);
        cr.arc(
            width / 2.0,
            height / 2.0,
            width.min(height) / 2.0 - 1.0,
            0.0,
            TAU,
        );
        let _ = cr.fill();
    });

    let name = gtk::Label::new(Some(&display_name(game)));
    name.set_hexpand(true);
    name.set_halign(gtk::Align::Start);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let share = if sum > 0 {
        game.total_seconds as f64 / sum as f64
    } else {
        0.0
    };
    let stats = gtk::Label::new(Some(&format!(
        "{} · {:.1}%",
        format_playtime(game.total_seconds),
        share * 100.0
    )));
    stats.add_css_class("caption");
    stats.add_css_class("dim-label");

    let bar = gtk::ProgressBar::new();
    bar.set_fraction(share.clamp(0.0, 1.0));

    line.append(&chip);
    line.append(&name);
    line.append(&stats);
    row.append(&line);
    row.append(&bar);
    row
}

mod imp {
    use std::cell::RefCell;

    use adw::subclass::prelude::*;
    use gtk::{CompositeTemplate, TemplateChild, cairo, glib};

    use super::*;

    /// 统计页的实例数据。带 `#[template_child]` 的字段对应 `ui/stats_page.ui` 里的
    /// 同名 `id`。
    ///
    /// Instance data of the stats page. The `#[template_child]` fields match
    /// the ids of the same name in `ui/stats_page.ui`.
    #[derive(Default, CompositeTemplate)]
    #[template(file = "../../ui/stats_page.ui")]
    pub struct StatsPage {
        #[template_child]
        pub title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub total_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub total_caption: TemplateChild<gtk::Label>,
        #[template_child]
        pub week_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub week_caption: TemplateChild<gtk::Label>,
        #[template_child]
        pub month_value: TemplateChild<gtk::Label>,
        #[template_child]
        pub month_caption: TemplateChild<gtk::Label>,
        #[template_child]
        pub per_game_heading: TemplateChild<gtk::Label>,
        #[template_child]
        pub pie: TemplateChild<gtk::DrawingArea>,
        #[template_child]
        pub per_game_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub sessions_heading: TemplateChild<gtk::Label>,
        #[template_child]
        pub sessions_list: TemplateChild<gtk::ListBox>,
        /// 饼图的各块：秒数和颜色。The slices of the pie: seconds and colour.
        pub slices: RefCell<Vec<(f64, [f64; 3])>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StatsPage {
        // 必须与 ui/stats_page.ui 里 <template class="…"> 相同。
        // Must equal the <template class="…"> in ui/stats_page.ui.
        const NAME: &'static str = "Kr2StatsPage";
        type Type = super::StatsPage;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for StatsPage {
        fn constructed(&self) {
            // 先让父类完成构造，模板里的子控件之后才可用。
            // Let the parent finish constructing first; the template children
            // only exist afterwards.
            self.parent_constructed();
            let obj = self.obj();

            // 需要翻译的文字都在这里设置，模板文件本身不含译文。
            // Every translated string is set here; the template holds none.
            self.title.set_title(&tr("nav_stats"));
            self.total_caption.set_label(&tr("stats_total"));
            self.week_caption.set_label(&tr("stats_week"));
            self.month_caption.set_label(&tr("stats_month"));
            self.per_game_heading.set_label(&tr("stats_per_game"));
            self.sessions_heading
                .set_label(&tr("stats_recent_sessions"));

            self.pie.set_draw_func(glib::clone!(
                #[weak]
                obj,
                move |_, cr, width, height| {
                    obj.imp().draw_pie(cr, width, height);
                }
            ));
        }
    }

    impl StatsPage {
        /// 画饼图：各块按占比从正上方顺时针排，块与块之间一条半透明的细黑线。
        ///
        /// Draws the pie: the slices go clockwise from the top in proportion
        /// to their share, separated by thin translucent black lines.
        fn draw_pie(&self, cr: &cairo::Context, width: i32, height: i32) {
            let slices = self.slices.borrow();
            let angles = slice_angles(
                &slices
                    .iter()
                    .map(|(seconds, _)| *seconds)
                    .collect::<Vec<_>>(),
            );
            let (center_x, center_y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
            // 留 6 像素，描边不会被裁掉。6 pixels of margin keep the outline
            // from being clipped.
            let radius = f64::from(width.min(height)) / 2.0 - 6.0;
            for ((_, color), (start, sweep)) in slices.iter().zip(angles) {
                cr.set_source_rgba(color[0], color[1], color[2], 1.0);
                cr.move_to(center_x, center_y);
                cr.arc(center_x, center_y, radius, start, start + sweep);
                cr.close_path();
                // 填充之后路径还在，接着用它描边。The path survives the fill
                // and is stroked next.
                let _ = cr.fill_preserve();
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.25);
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            }
        }
    }

    impl WidgetImpl for StatsPage {}
    impl BoxImpl for StatsPage {}
}

glib::wrapper! {
    /// 统计页。The stats page.
    pub struct StatsPage(ObjectSubclass<imp::StatsPage>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl StatsPage {
    /// 重新读数据库，更新整页。
    ///
    /// Reads the database again and updates the whole page.
    pub(crate) fn refresh(&self) {
        let imp = self.imp();
        let Some(now) = glib::DateTime::now_local().ok() else {
            return;
        };
        let (total, week, month, games, sessions): (i64, i64, i64, Vec<Game>, Vec<Session>) =
            crate::db::with_shared(|db| {
                (
                    db.total_seconds_since(0).unwrap_or(0),
                    db.total_seconds_since(start_of_week(&now)).unwrap_or(0),
                    db.total_seconds_since(start_of_month(&now)).unwrap_or(0),
                    db.list_games("", None, SortKey::Time).unwrap_or_default(),
                    db.recent_sessions(SESSION_LIMIT).unwrap_or_default(),
                )
            })
            .unwrap_or_default();

        imp.total_value.set_label(&format_playtime(total));
        imp.week_value.set_label(&format_playtime(week));
        imp.month_value.set_label(&format_playtime(month));

        // 按游戏：只列玩过的；饼图和列表共用同一组颜色，序号对得上。
        // Per game: only games that were played; the pie and the list share
        // one set of colours with matching indices.
        let played: Vec<&Game> = games.iter().filter(|game| game.total_seconds > 0).collect();
        let sum: i64 = played.iter().map(|game| game.total_seconds).sum();
        *imp.slices.borrow_mut() = played
            .iter()
            .enumerate()
            .map(|(index, game)| (game.total_seconds as f64, slice_color(index)))
            .collect();
        imp.pie.queue_draw();

        while let Some(row) = imp.per_game_list.first_child() {
            imp.per_game_list.remove(&row);
        }
        if played.is_empty() {
            let empty = row_label(&tr("no_sessions"));
            empty.add_css_class("dim-label");
            imp.per_game_list.append(&empty);
        } else {
            for (index, game) in played.iter().enumerate() {
                imp.per_game_list
                    .append(&share_row(game, sum, slice_color(index)));
            }
        }

        // 最近游玩记录：带上游戏名称，按编号查。
        // Recent sessions: with the game's name, looked up by id.
        let names: HashMap<i64, String> = games
            .iter()
            .map(|game| (game.id, display_name(game)))
            .collect();
        while let Some(row) = imp.sessions_list.first_child() {
            imp.sessions_list.remove(&row);
        }
        if sessions.is_empty() {
            let empty = row_label(&tr("no_sessions"));
            empty.add_css_class("dim-label");
            imp.sessions_list.append(&empty);
        } else {
            for session in &sessions {
                let text = format!(
                    "{} · {} · {}",
                    names
                        .get(&session.game_id)
                        .map(String::as_str)
                        .unwrap_or("-"),
                    format_date_time(session.started_at),
                    format_duration(session.seconds)
                );
                let label = row_label(&text);
                label.set_tooltip_text(Some(&text));
                imp.sessions_list.append(&label);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: [f64; 3], expected: [f64; 3]) -> bool {
        actual
            .iter()
            .zip(expected)
            .all(|(a, e)| (a - e).abs() < 1e-9)
    }

    #[test]
    fn slice_colours_follow_the_hue_wheel() {
        // 同一组饱和度和亮度下，色相 0 / 120 / 240 分别是红、绿、蓝。
        // With one saturation and lightness, hues 0 / 120 / 240 give red,
        // green and blue.
        let (s, l): (f64, f64) = (0.62, 0.55);
        let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let rest = l - chroma / 2.0;
        assert!(close(hsl_to_rgb(0.0, s, l), [chroma + rest, rest, rest]));
        assert!(close(hsl_to_rgb(120.0, s, l), [rest, chroma + rest, rest]));
        assert!(close(hsl_to_rgb(240.0, s, l), [rest, rest, chroma + rest]));
        // 360 度等于 0 度。360 degrees equal 0.
        assert!(close(hsl_to_rgb(360.0, s, l), hsl_to_rgb(0.0, s, l)));
        // 第 0 块就是色相 0。The first slice has hue 0.
        assert!(close(slice_color(0), hsl_to_rgb(0.0, s, l)));
        assert_ne!(slice_color(0), slice_color(1));
    }

    #[test]
    fn slices_add_up_to_a_full_circle() {
        // 没有数据：角度都是 0。No data: every angle is 0.
        assert_eq!(slice_angles(&[]), []);
        assert_eq!(
            slice_angles(&[0.0, 0.0]),
            [(-std::f64::consts::FRAC_PI_2, 0.0); 2]
        );
        // 一个游戏：从正上方转满一圈。One game: a full circle from the top.
        let one = slice_angles(&[90.0]);
        assert_eq!(one[0].0, -std::f64::consts::FRAC_PI_2);
        assert!((one[0].1 - TAU).abs() < 1e-9);
        // 三个游戏 1:2:3：各占 60°、120°、180°，首尾相接。
        // Three games 1:2:3: 60°, 120° and 180°, each starting where the
        // previous one ended.
        let angles = slice_angles(&[1.0, 2.0, 3.0]);
        let (top, third) = (-std::f64::consts::FRAC_PI_2, TAU / 6.0);
        assert!((angles[0].0 - top).abs() < 1e-9);
        assert!((angles[0].1 - third).abs() < 1e-9);
        assert!((angles[1].0 - (top + third)).abs() < 1e-9);
        assert!((angles[1].1 - 2.0 * third).abs() < 1e-9);
        assert!((angles[2].0 - (top + 3.0 * third)).abs() < 1e-9);
        assert!((angles[2].1 - 3.0 * third).abs() < 1e-9);
    }

    #[test]
    fn weeks_start_on_monday_and_months_on_the_first() {
        let wednesday = local_time(2026, 12, 16, 15, 30, 0.0).expect("a date");
        let monday = local_time(2026, 12, 14, 0, 0, 0.0).expect("a date");
        assert_eq!(start_of_week(&wednesday), monday.to_unix());
        // 周日、周一、周二都属于同一周。Sunday, Monday and Tuesday share a week.
        let sunday = local_time(2026, 12, 20, 23, 59, 0.0).expect("a date");
        let next_tuesday = local_time(2026, 12, 22, 0, 0, 1.0).expect("a date");
        assert_eq!(start_of_week(&sunday), monday.to_unix());
        let next_monday = local_time(2026, 12, 21, 0, 0, 0.0).expect("a date");
        assert_eq!(start_of_week(&next_tuesday), next_monday.to_unix());

        let first = local_time(2026, 12, 1, 0, 0, 0.0).expect("a date");
        assert_eq!(start_of_month(&wednesday), first.to_unix());
        // 跨年：1 月 1 日。Across the year: the 1st of January.
        let new_year = local_time(2027, 1, 2, 12, 0, 0.0).expect("a date");
        let january = local_time(2027, 1, 1, 0, 0, 0.0).expect("a date");
        assert_eq!(start_of_month(&new_year), january.to_unix());
        // 周三 12 月 30 日所在的一周从 12 月 28 日开始。
        // The week of Wednesday, December 30 starts on December 28.
        let year_end = local_time(2026, 12, 30, 12, 0, 0.0).expect("a date");
        let december_28 = local_time(2026, 12, 28, 0, 0, 0.0).expect("a date");
        assert_eq!(start_of_week(&year_end), december_28.to_unix());
    }
}
