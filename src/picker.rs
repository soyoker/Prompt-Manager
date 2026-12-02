#![allow(refining_impl_trait)]

//! 「选择文件夹 / 选择标签」的浮层面板。
//!
//! 现在整个添加流程只有主窗口：新建内容是主视图画布上的模态弹窗，这个选择器
//! 是挂在弹窗**上层**的绝对定位浮层（不占布局、不内联进表单），不再新建 OS 窗口。
//! 好处是不再有透明背景/圆角裁剪那些平台差异，圆角外天然透出下面的内容。
//!
//! 位置按「按钮点击点的窗口坐标」算：默认贴在按钮下方，下方放不下就往上翻，
//! 最后按窗口可视区夹紧，保证不会越出主窗口。
//!
//! 数据不回存一份：标签 / 文件夹的候选与已选状态永远从父视图（`NewContentWindow`）
//! 读，改动直接写回父视图并 `notify`，胶囊会立刻更新。

use gpui_kit::assets::IconName as MenuIcon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::folders::FolderId;
use crate::new_content::{FolderChoice, NewContentWindow};
use crate::{
    CHECK_BORDER, HOVER_BG, PAGE_BG, PRIMARY, PRIMARY_DK, SELECT_BG, SIDEBAR_BG, TEXT_DARK,
    TEXT_GRAY, TEXT_MUTED, WHITE,
};

/// 浮层面板宽度。
pub const PICKER_WIDTH: f32 = 430.;
/// 顶部搜索区 / 底部操作条 / 每行候选的高度。
const HEADER_H: f32 = 50.;
const FOOTER_H: f32 = 42.;
const ROW_H: f32 = 34.;
/// 最多撑几行，再多就在面板内部滚动。
const MAX_ROWS: usize = 11;
const MIN_PANEL_H: f32 = 180.;
const MAX_PANEL_H: f32 = 560.;
const CARD_RADIUS: f32 = 12.;
/// 面板描边：比侧栏分割线稍重一点，浮窗贴着白色父窗口时边界才看得出来。
fn edge() -> gpui::Hsla {
    gpui::rgb(0xDFE2E8).into()
}

/// 这次打开的是哪一类选择器。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickerMode {
    Folder,
    Tag,
}

impl PickerMode {
    fn placeholder(self) -> &'static str {
        match self {
            PickerMode::Folder => "搜索文件夹",
            PickerMode::Tag => "搜索标签，回车新建",
        }
    }
}

/// 按候选行数估算面板高度：行少时矮，行多时封顶后内部滚动。
pub fn estimated_height(rows: usize) -> f32 {
    let body = HEADER_H + FOOTER_H + 16. + rows.min(MAX_ROWS) as f32 * ROW_H;
    body.clamp(MIN_PANEL_H, MAX_PANEL_H)
}

/// 由「按钮点击点的窗口坐标」算出浮层在主窗口内的矩形。
///
/// 坐标是窗口内坐标：浮层和主视图的 overlays 挂在同一个 `relative` 根节点上，
/// 而 `ClickEvent::position()` 本身也是窗口坐标，两边直接对齐，无需再加窗口原点。
/// 水平左退 16 再按右边夹紧；垂直优先下方，下方放不下且上方更大就翻到上方。
pub fn picker_bounds(
    window: &Window,
    anchor: Point<Pixels>,
    panel_size: Size<Pixels>,
) -> Bounds<Pixels> {
    let viewport = window.viewport_size();
    let vw = viewport.width;
    let vh = viewport.height;
    // 标题栏要一直可点、可拖动，浮层最低不能越过这条线。
    let area_top = px(crate::TITLEBAR_H);
    let w = panel_size.width.min(vw - px(16.));
    let h = panel_size.height.min(vh - area_top - px(16.));

    let mut x = anchor.x - px(16.);
    if x + w > vw - px(8.) {
        x = vw - w - px(8.);
    }
    if x < px(8.) {
        x = px(8.);
    }

    let below = vh - anchor.y - px(6.);
    let above = anchor.y - area_top - px(6.);
    let mut y = if below >= h + px(6.) || below >= above {
        anchor.y + px(6.)
    } else {
        anchor.y - h - px(6.)
    };
    if y + h > vh - px(8.) {
        y = vh - h - px(8.);
    }
    if y < area_top + px(8.) {
        y = area_top + px(8.);
    }

    Bounds::new(point(x, y), size(w, h))
}

pub struct PickerWindow {
    /// 父视图（新建内容弹窗）。弱引用，避免和父视图互相持有。
    parent: WeakEntity<NewContentWindow>,
    mode: PickerMode,
    /// 浮层在主窗口内的绝对位置，打开时按按钮点击点算好。
    bounds: Bounds<Pixels>,
    search: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl PickerWindow {
    pub fn new(
        parent: WeakEntity<NewContentWindow>,
        mode: PickerMode,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(mode.placeholder()));

        let sub = cx.subscribe_in(&search, window, |this, state, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let value = state.read(cx).value().trim().to_string();
                this.submit(value, window, cx);
                cx.notify();
            }
        });

        // 打开就把焦点交给搜索框，直接可打字。
        let focus = search.read(cx).focus_handle(cx);
        window.focus(&focus, cx);

        // 不再有 OS 窗口需要裁剪：浮层就是主窗口画布上的一个圆角卡片，
        // 圆角外不画任何东西，下面的内容自然透出来。

        // 临时自测：验证「从选择器内部点完成/Esc」这条关闭链路不会 panic
        // （它会 parent.update -> 触发主视图的 observe -> 主视图重绘并撤掉浮层）。
        if std::env::var_os("CM_SMOKE").is_some() {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(600))
                    .await;
                this.update(cx, |this, cx| {
                    this.close(cx);
                    crate::new_content::smoke_log("picker closed from inside OK");
                })
                .ok();
            })
            .detach();
        }

        Self {
            parent,
            mode,
            bounds,
            search,
            _subs: vec![sub],
        }
    }

    /// 回车：文件夹选中第一条；标签则新建 / 切换同名标签。
    fn submit(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(parent) = self.parent.upgrade() else {
            return;
        };
        match self.mode {
            PickerMode::Folder => {
                let q = value.to_lowercase();
                let first = parent.read(cx).picker_folders().iter().find_map(|(id, path, _)| {
                    (q.is_empty() || path.to_lowercase().contains(&q)).then_some(*id)
                });
                if let Some(id) = first {
                    self.apply_folder(id, window, cx);
                }
            }
            PickerMode::Tag => {
                if value.is_empty() {
                    return;
                }
                // 回车 = 新建并选中；已经有同名标签就什么都不做。
                let mut tags = parent.read(cx).picker_tags().to_vec();
                if !tags.iter().any(|t| t.eq_ignore_ascii_case(&value)) {
                    tags.push(value);
                    self.set_tags(tags, cx);
                }
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
    }

    fn set_tags(&mut self, tags: Vec<String>, cx: &mut Context<Self>) {
        if let Some(parent) = self.parent.upgrade() {
            parent.update(cx, |p, cx| {
                p.set_picker_tags(tags);
                cx.notify();
            });
        }
    }

    fn apply_folder(&mut self, id: Option<FolderId>, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.parent.upgrade() {
            parent.update(cx, |p, cx| {
                p.set_picker_folder(id);
                p.picker_closed();
                cx.notify();
            });
        }
    }

    /// 关闭浮层：让父视图清掉「浮层还开着」的状态，下一帧它就不会再渲染这块面板。
    /// 不直接销毁 entity（此刻它正在被 update），避免出现悬空借用。
    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(parent) = self.parent.upgrade() {
            parent.update(cx, |p, cx| {
                p.picker_closed();
                cx.notify();
            });
        }
    }

    fn render_folder_body(
        &self,
        cx: &Context<Self>,
        folders: &[FolderChoice],
        current: Option<FolderId>,
    ) -> AnyElement {
        let q = self.search.read(cx).value().trim().to_lowercase();
        let rows: Vec<FolderChoice> = folders
            .iter()
            .filter(|(_, path, _)| q.is_empty() || path.to_lowercase().contains(&q))
            .cloned()
            .collect();
        let empty = rows.is_empty();

        div()
            .id("picker-folder-list")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .children(rows.into_iter().enumerate().map(|(ix, (id, path, depth))| {
                let selected = current == id;
                div()
                    .id(("picker-folder", ix))
                    .h(px(ROW_H - 4.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .pl(px(8. + depth as f32 * 14.))
                    .pr_2()
                    .cursor_pointer()
                    .when(selected, |this| this.bg(SELECT_BG()))
                    .when(!selected, |this| this.hover(|s| s.bg(HOVER_BG())))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_folder(id, window, cx);
                    }))
                    .child(pick_mark(selected))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_ellipsis()
                            .text_sm()
                            .text_color(TEXT_DARK())
                            .child(path),
                    )
                    .into_any_element()
            }))
            .when(empty, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .text_xs()
                        .text_color(TEXT_MUTED())
                        .child("没有匹配的文件夹"),
                )
            })
            .into_any_element()
    }

    fn render_tag_body(
        &self,
        cx: &Context<Self>,
        tags: &[String],
        pool: &[String],
    ) -> AnyElement {
        let raw = self.search.read(cx).value().trim().to_string();
        let q = raw.to_lowercase();

        let mut names: Vec<String> = pool.to_vec();
        for t in tags {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(t)) {
                names.push(t.clone());
            }
        }
        let rows: Vec<String> = names
            .into_iter()
            .filter(|n| q.is_empty() || n.to_lowercase().contains(&q))
            .collect();
        let creating = !raw.is_empty() && !rows.iter().any(|n| n.eq_ignore_ascii_case(&raw));

        div()
            .id("picker-tag-list")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .when(creating, |this| {
                let label = format!("新增 \"{}\"", raw);
                let raw = raw.clone();
                this.child(
                    div()
                        .id("picker-tag-create")
                        .h(px(ROW_H - 2.))
                        .mb(px(2.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px_2()
                        .rounded(px(6.))
                        .bg(PAGE_BG())
                        .border_1()
                        .border_color(crate::rgba8(0xE4E7EC))
                        .cursor_pointer()
                        .hover(|s| s.bg(HOVER_BG()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let mut tags = match this.parent.upgrade() {
                                Some(p) => p.read(cx).picker_tags().to_vec(),
                                None => return,
                            };
                            if !tags.iter().any(|t| t.eq_ignore_ascii_case(&raw)) {
                                tags.push(raw.clone());
                            }
                            this.set_tags(tags, cx);
                            this.search.update(cx, |s, cx| s.set_value("", window, cx));
                            cx.notify();
                        }))
                        .child(Icon::new(MenuIcon::Plus).xsmall().text_color(TEXT_GRAY()))
                        .child(
                            div()
                                .min_w(px(0.))
                                .text_ellipsis()
                                .text_sm()
                                .text_color(TEXT_DARK())
                                .child(label),
                        ),
                )
            })
            .children(rows.into_iter().enumerate().map(|(ix, name)| {
                let selected = tags.iter().any(|x| x == &name);
                let label = name.clone();
                div()
                    .id(("picker-tag", ix))
                    .h(px(ROW_H - 2.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected, |this| this.bg(SELECT_BG()))
                    .when(!selected, |this| this.hover(|s| s.bg(HOVER_BG())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let Some(parent) = this.parent.upgrade() else {
                            return;
                        };
                        let mut tags = parent.read(cx).picker_tags().to_vec();
                        if let Some(pos) = tags.iter().position(|t| t == &name) {
                            tags.remove(pos);
                        } else {
                            tags.push(name.clone());
                        }
                        this.set_tags(tags, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(14.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |this| {
                                this.child(
                                    Icon::new(MenuIcon::Check).xsmall().text_color(PRIMARY()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_ellipsis()
                            .text_sm()
                            .text_color(TEXT_DARK())
                            .child(label),
                    )
                    .into_any_element()
            }))
            .when(pool.is_empty() && !creating, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .text_xs()
                        .text_color(TEXT_MUTED())
                        .child("还没有标签，输入后回车即可新建"),
                )
            })
            .into_any_element()
    }
}

impl Render for PickerWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // 父窗口已经不在了：自己收拾干净。
        let Some(parent) = self.parent.upgrade() else {
            return div().into_any_element();
        };

        // 诊断探针：只在 CM_SMOKE 进程的第一次渲染写一条，证明浮层真的被画出来了。
        static RENDER_LOGGED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !RENDER_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            crate::new_content::smoke_log(&format!(
                "picker rendered at ({},{}) {}x{}",
                f32::from(self.bounds.origin.x),
                f32::from(self.bounds.origin.y),
                f32::from(self.bounds.size.width),
                f32::from(self.bounds.size.height),
            ));
        }

        let mode = self.mode;
        let (folders, current, tags, pool) = {
            let p = parent.read(cx);
            (
                p.picker_folders().to_vec(),
                p.picker_folder(),
                p.picker_tags().to_vec(),
                p.picker_tag_pool().to_vec(),
            )
        };

        let body = match mode {
            PickerMode::Folder => self.render_folder_body(cx, &folders, current),
            PickerMode::Tag => self.render_tag_body(cx, &tags, &pool),
        };

        let hint = match mode {
            PickerMode::Folder => "回车选中第一项".to_string(),
            PickerMode::Tag if tags.is_empty() => "回车新建标签".to_string(),
            PickerMode::Tag => format!("已选 {} 个标签", tags.len()),
        };

        let footer = div()
            .flex_shrink_0()
            .h(px(FOOTER_H - 8.))
            .mx(px(4.))
            .mb(px(4.))
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .rounded(px(8.))
            .bg(SIDEBAR_BG())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Icon::new(MenuIcon::CornerDownLeft)
                            .xsmall()
                            .text_color(TEXT_MUTED()),
                    )
                    .child(div().text_xs().text_color(TEXT_MUTED()).child(hint)),
            )
            .child(
                div()
                    .id("picker-done")
                    .h(px(26.))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .bg(PRIMARY())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(WHITE())
                    .cursor_pointer()
                    .hover(|s| s.bg(PRIMARY_DK()))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .child(match mode {
                        PickerMode::Folder => "关闭",
                        PickerMode::Tag => "完成",
                    }),
            );

        // 卡片就是浮层本体：外层只负责绝对定位、不画背景，
        // 圆角之外自然透出下面的弹窗 / 页面，不会有白角或黑边。
        let card = div()
            .id("picker-card")
            .size_full()
            .flex()
            .flex_col()
            .bg(WHITE())
            .border_1()
            .border_color(edge())
            .rounded(px(CARD_RADIUS))
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.16),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(-4.),
                inset: false,
            }])
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(HEADER_H))
                    .px(px(8.))
                    .pt(px(8.))
                    .child(Input::new(&self.search).w_full()),
            )
            .child(body)
            .child(footer);

        let b = self.bounds;
        div()
            .id("picker-root")
            .absolute()
            .left(b.origin.x)
            .top(b.origin.y)
            .w(b.size.width)
            .h(b.size.height)
            .occlude()
            .child(card)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                if event.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .into_any_element()
    }
}

/// 候选行的选中标记：方框 + 勾，和主窗口列表里的复选框同一套观感。
fn pick_mark(selected: bool) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(4.))
        .border_1()
        .border_color(if selected { PRIMARY() } else { CHECK_BORDER() })
        .bg(if selected { PRIMARY() } else { WHITE() })
        .when(selected, |this| {
            this.child(Icon::new(MenuIcon::Check).xsmall().text_color(WHITE()))
        })
}
