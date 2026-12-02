//! 「批量添加」弹窗：和「新建内容」一样画在主窗口画布上，只有一个多行输入框。
//!
//! 每行一条内容，字段按 `标题，内容，文件夹，标签，备注` 的顺序用逗号分隔。
//! 位置即语义：尾部字段可以整段省略，中间要跳过就留空段（连写两个逗号）。
//! 多个标签在标签字段内用 `/`、`|` 或 `、` 分隔；文件夹写名字或路径，
//! 主视图负责把它映射到已有文件夹，匹配不到就归为「未分类」。

use gpui_kit::assets::IconName as MenuIcon;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::*;

use crate::{
    CONTENT_BG, HOVER_BG, PRIMARY, PRIMARY_DK, SIDEBAR_BG, SIDEBAR_LINE, TEXT_DARK, TEXT_GRAY,
    TEXT_MUTED, WHITE,
};
use crate::ContentManager;

const DIALOG_WIDTH: f32 = 560.;
const DIALOG_HEIGHT: f32 = 440.;
const DIALOG_MIN_HEIGHT: f32 = 360.;

/// 空输入框里直接把格式摆出来：第一行是字段顺序，后面几行演示
/// 「尾部字段可以整段省略」。gpui 的 textarea placeholder 支持换行。
const PLACEHOLDER: &str = concat!(
    "标题，内容，文件夹，标签，备注\n",
    "季度报告，Q3 营收分析，工作，财务、复核，待确认\n",
    "Logo v2，新版标识规范，项目 A，设计\n",
    "旅行清单"
);

fn field_border() -> Hsla {
    crate::rgba8(0xE4E7EC)
}
fn danger_bg() -> Hsla {
    crate::rgba8(0xFDECEC)
}
fn danger_fg() -> Hsla {
    crate::rgba8(0xD93A2F)
}

/// 一行解析出来的原始字段：文件夹还是名字，交给主视图去查 id。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRow {
    pub title: String,
    pub body: String,
    pub folder: String,
    pub tags: Vec<String>,
    pub note: String,
}

/// 按「标题，内容，文件夹，标签，备注」顺序切一行。
///
/// - 中英文逗号都当字段分隔符（英文逗号更方便从表格粘贴）；
/// - 尾部字段缺省即为空，不需要补逗号；
/// - 中间字段跳过就写连续两个逗号；
/// - 第 5 段之后的内容并回备注，允许备注里带逗号；
/// - 标题为空的行直接丢弃。
pub fn parse_line(line: &str) -> Option<RawRow> {
    let parts: Vec<&str> = line.split([',', '，']).collect();
    let get = |i: usize| parts.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
    let title = get(0);
    if title.is_empty() {
        return None;
    }
    let note = if parts.len() > 5 {
        parts[4..]
            .iter()
            .map(|s| s.trim())
            .collect::<Vec<_>>()
            .join("，")
    } else {
        get(4)
    };
    let tags = get(3)
        .split(['、', '/', '|'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    Some(RawRow {
        title,
        body: get(1),
        folder: get(2),
        tags,
        note,
    })
}

pub fn parse_batch(text: &str) -> Vec<RawRow> {
    text.lines().filter_map(parse_line).collect()
}

pub struct BatchAddDialog {
    /// 主视图：确认时把解析结果写回去、并关掉自己。
    owner: Entity<ContentManager>,
    text: Entity<TextareaState>,
    error: Option<String>,
}

impl BatchAddDialog {
    pub fn new(owner: Entity<ContentManager>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(PLACEHOLDER)
        });

        // 临时自测：CM_SMOKE_BATCH=1 时自动填一段文本并确认，覆盖解析 + 批量写入。
        if std::env::var_os("CM_SMOKE_BATCH").is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.text.update(cx, |s, cx| {
                    s.set_value(
                        "冒烟A，内容A，工作，测试、演示，备注A\n冒烟B，内容B，个人\n只有标题",
                        window,
                        cx,
                    );
                });
                this.confirm(cx);
            });
        }

        Self {
            owner,
            text,
            error: None,
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let raw = self.text.read(cx).value().to_string();
        let rows = parse_batch(&raw);
        if rows.is_empty() {
            self.error = Some("没有可添加的内容：每行至少要写一个标题".to_string());
            cx.notify();
            return;
        }
        let n = rows.len();
        let owner = self.owner.clone();
        owner.update(cx, |root, cx| {
            root.apply_batch(rows);
            root.clear_batch_add(cx);
        });
        crate::new_content::smoke_log(&format!("batch add parsed {n} rows"));
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.owner.update(cx, |root, cx| root.clear_batch_add(cx));
    }

    fn field_label(text: &'static str) -> impl IntoElement {
        div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(TEXT_GRAY())
            .child(text)
    }
}

impl Render for BatchAddDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vw = f32::from(window.viewport_size().width);
        // 遮罩只铺客户区，卡片高度也按客户区夹紧，否则会溢出到标题栏上。
        let vh = f32::from(window.viewport_size().height) - crate::TITLEBAR_H;
        let w = DIALOG_WIDTH.min((vw - 32.).max(320.));
        let h = DIALOG_HEIGHT.min((vh - 48.).max(DIALOG_MIN_HEIGHT));

        let header = div()
            .id("batch-add-header")
            .w_full()
            .h(px(52.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(20.))
            .border_b_1()
            .border_color(SIDEBAR_LINE())
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("批量添加"),
            )
            .child(
                div()
                    .id("batch-add-close")
                    .size(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .text_color(TEXT_MUTED())
                    .cursor_pointer()
                    .hover(|s| s.bg(HOVER_BG()).text_color(TEXT_DARK()))
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                    .child(Icon::new(MenuIcon::X).xsmall()),
            );

        let hint = div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .text_xs()
                    .text_color(TEXT_MUTED())
                    .child("每行一条，按上面顺序；后面的字段可以省略，中间跳过请连写两个逗号。"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(TEXT_MUTED())
                    .child("多个标签用 / 或 、 分隔；文件夹写名字，找不到归为未分类。"),
            );

        let error_bar = self.error.as_ref().map(|msg| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(danger_bg())
                .text_xs()
                .text_color(danger_fg())
                .child(Icon::new(MenuIcon::CircleAlert).xsmall().text_color(danger_fg()))
                .child(msg.clone())
        });

        let form = div()
            .id("batch-add-form")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(20.))
            .pt(px(16.))
            .pb(px(18.))
            .overflow_y_scroll()
            .child(Self::field_label("批量文本"))
            .child(
                div()
                    .w_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(field_border())
                    .child(Textarea::new(&self.text).w_full().h(px(200.))),
            )
            .child(hint)
            .children(error_bar);

        let actions = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(20.))
            .py(px(12.))
            .bg(SIDEBAR_BG())
            .border_t_1()
            .border_color(SIDEBAR_LINE())
            .child(
                div()
                    .text_xs()
                    .text_color(TEXT_MUTED())
                    .child("确认后逐行创建内容"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .id("batch-add-cancel")
                            .h(px(34.))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(WHITE())
                            .border_1()
                            .border_color(field_border())
                            .text_sm()
                            .text_color(TEXT_GRAY())
                            .cursor_pointer()
                            .hover(|s| s.bg(HOVER_BG()).text_color(TEXT_DARK()))
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                            .child("取消"),
                    )
                    .child(
                        div()
                            .id("batch-add-confirm")
                            .h(px(34.))
                            .px(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(PRIMARY())
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(WHITE())
                            .cursor_pointer()
                            .hover(|s| s.bg(PRIMARY_DK()))
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
                            .child("确认"),
                    ),
            );

        div()
            .id("batch-add-dialog")
            .w(px(w))
            .h(px(h))
            .flex()
            .flex_col()
            .bg(CONTENT_BG())
            .text_color(TEXT_DARK())
            .border_1()
            .border_color(SIDEBAR_LINE())
            .rounded(px(12.))
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.18),
                offset: point(px(0.), px(10.)),
                blur_radius: px(32.),
                spread_radius: px(-6.),
                inset: false,
            }])
            // 卡片内的点击不能冒泡到遮罩，否则一点输入框弹窗就关了。
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(form)
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    // 不用 `use super::*`：顶层有 `use gpui_kit::*`，会把 gpui 的 `test`
    // 属性宏一起带进来，和标准 #[test] 撞上导致宏展开递归超限。
    use super::{parse_batch, parse_line};

    #[test]
    fn parses_all_five_fields() {
        let row = parse_line("季度报告，Q3 营收，工作，财务、复核，待确认").unwrap();
        assert_eq!(row.title, "季度报告");
        assert_eq!(row.body, "Q3 营收");
        assert_eq!(row.folder, "工作");
        assert_eq!(row.tags, vec!["财务", "复核"]);
        assert_eq!(row.note, "待确认");
    }

    #[test]
    fn trailing_fields_can_be_omitted() {
        let row = parse_line("只有标题，一点内容").unwrap();
        assert_eq!(row.title, "只有标题");
        assert_eq!(row.body, "一点内容");
        assert_eq!(row.folder, "");
        assert!(row.tags.is_empty());
        assert_eq!(row.note, "");
    }

    #[test]
    fn empty_middle_field_is_kept_by_double_comma() {
        let row = parse_line("标题，，工作，设计").unwrap();
        assert_eq!(row.body, "");
        assert_eq!(row.folder, "工作");
        assert_eq!(row.tags, vec!["设计"]);
    }

    #[test]
    fn english_comma_and_note_with_comma() {
        let row = parse_line("A,body,个人,设计/走查,备注一,备注二").unwrap();
        assert_eq!(row.title, "A");
        assert_eq!(row.folder, "个人");
        assert_eq!(row.tags, vec!["设计", "走查"]);
        assert_eq!(row.note, "备注一，备注二");
    }

    #[test]
    fn blank_lines_and_blank_titles_are_skipped() {
        let rows = parse_batch("\n  \n标题甲\n，内容但没标题\n标题乙，内容乙\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "标题甲");
        assert_eq!(rows[1].title, "标题乙");
    }
}
