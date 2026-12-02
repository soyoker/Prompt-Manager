//! 「新建内容」弹窗视图。
//!
//! 从主窗口的「添加」按钮打开，**不再是第二个 OS 窗口**：主视图持有一个
//! `Entity<NewContentWindow>`，在自己的画布上盖一层遮罩 + 居中卡片把它渲染出来。
//! 标题 / 内容 / 文件夹 / 标签 / 备注 五个字段，保存后回写主窗口。
//!
//! 标签 / 文件夹选择器（`picker.rs`）也收进了主窗口：它是挂在弹窗上层的
//! 绝对定位浮层，不占表单布局。整个添加流程一个 OS 窗口都不多开。

use gpui_kit::assets::IconName as MenuIcon;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::folders::FolderId;
use crate::picker::{self, PickerMode};
use crate::{
    CONTENT_BG, HOVER_BG, PAGE_BG, PRIMARY, PRIMARY_DK, SELECT_BG, SIDEBAR_BG, SIDEBAR_LINE,
    TEXT_DARK, TEXT_GRAY, TEXT_MUTED, WHITE,
};
use crate::ContentManager;

/// 弹窗尺寸：宽固定；高度只按表单内容自然高度给，不跟着窗口高度撑满。
/// 窗口特别矮时才由 MIN / 可视区上限夹紧，多出来的交给表单内部滚动。
pub const DIALOG_WIDTH: f32 = 520.;
pub const DIALOG_HEIGHT: f32 = 630.;
/// 窗口特别矮时也不让卡片小到放不下操作栏。
pub const DIALOG_MIN_HEIGHT: f32 = 360.;

/// 「＋ 添加 X」按钮的高度。
const ADD_BTN_H: f32 = 36.;

/// 输入框 / 下拉的描边：比页面分隔线略深一点，白底上才看得出来。
fn FIELD_BORDER() -> Hsla {
    crate::rgba8(0xE4E7EC)
}

/// 控件悬停时比填充色再深一档（填充用 PAGE_BG）。
fn FIELD_HOVER() -> Hsla {
    crate::rgba8(0xE6E9ED)
}

/// 错误提示条的底色 / 字色：浅红底 + 深红字，不用纯红以免刺眼。
fn DANGER_BG() -> Hsla {
    crate::rgba8(0xFDECEC)
}
fn DANGER_FG() -> Hsla {
    crate::rgba8(0xD93A2F)
}

/// 保存时回传给主窗口的数据。
pub struct Draft {
    pub title: String,
    pub body: String,
    pub folder: Option<FolderId>,
    pub tags: Vec<String>,
    pub note: String,
}

/// 文件夹下拉里的一项：`None` 表示「未分类」，`depth` 只用来缩进。
pub type FolderChoice = (Option<FolderId>, String, usize);

pub struct NewContentWindow {
    /// 主窗口，保存时把数据写回去。
    owner: Entity<ContentManager>,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    note: Entity<TextareaState>,
    /// 已选标签；选择器浮层直接读写这一份，不另存副本。
    tags: Vec<String>,
    /// 现有标签，浮层里作为候选。
    tag_pool: Vec<String>,
    folders: Vec<FolderChoice>,
    folder: Option<FolderId>,
    /// 当前打开的选择器子视图；同一时刻最多一个。是否渲染由 `picker_mode` 决定，
    /// entity 保留到下次打开再替换，避免在它自己的 update 里被销毁（悬空借用）。
    picker_view: Option<Entity<picker::PickerWindow>>,
    /// 浮层开着时是哪一类，用来做按钮高亮与「再点一次收起」。
    picker_mode: Option<PickerMode>,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

impl NewContentWindow {
    pub fn new(
        owner: Entity<ContentManager>,
        folders: Vec<FolderChoice>,
        tag_pool: Vec<String>,
        initial_folder: Option<FolderId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("标题"));
        let body = cx.new(|cx| TextareaState::new(window, cx).placeholder("写下内容…"));
        let note = cx.new(|cx| TextareaState::new(window, cx).placeholder("可选，给自己留个备注"));

        let me = Self {
            owner,
            title,
            body,
            note,
            tags: Vec::new(),
            tag_pool,
            folders,
            folder: initial_folder,
            picker_view: None,
            picker_mode: None,
            error: None,
            _subs: Vec::new(),
        };

        // 临时自测：CM_SMOKE=1 时自动弹一次标签选择器，方便在没有鼠标的情况下验证。
        if std::env::var_os("CM_SMOKE").is_some()
            && std::env::var_os("CM_SMOKE_HOLD").is_none()
        {
            cx.defer_in(window, |this, window, cx| {
                this.toggle_picker(PickerMode::Tag, point(px(60.), px(330.)), window, cx);
            });
        }
        me
    }

    /// 逗号（中英文）、顿号都当分隔符；返回是否真的加进去了。
    fn push_tags(&mut self, raw: &str) -> bool {
        let mut added = false;
        for part in raw.split([',', '，', '、']) {
            let t = part.trim();
            if t.is_empty() {
                continue;
            }
            if !self.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                self.tags.push(t.to_string());
                added = true;
            }
        }
        added
    }

    fn folder_label(&self) -> String {
        self.folders
            .iter()
            .find(|(id, _, _)| *id == self.folder)
            .map(|(_, path, _)| path.clone())
            .unwrap_or_else(|| "添加文件夹".to_string())
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_string();
        let body = self.body.read(cx).value().to_string();
        let note = self.note.read(cx).value().to_string();
        if title.is_empty() && body.trim().is_empty() {
            self.error = Some("标题和内容至少填一项".to_string());
            cx.notify();
            return;
        }
        // 没写标题就拿正文第一行顶上，避免列表里出现空白行。
        let title = if title.is_empty() {
            body.lines()
                .next()
                .unwrap_or("未命名")
                .trim()
                .chars()
                .take(30)
                .collect::<String>()
        } else {
            title
        };
        let draft = Draft {
            title,
            body,
            folder: self.folder,
            tags: self.tags.clone(),
            note,
        };
        self.close_picker(cx);
        let owner = self.owner.clone();
        owner.update(cx, |root, cx| {
            root.apply_draft(draft);
            root.clear_new_content(cx);
        });
    }

    /// 关闭弹窗：先收起独立选择器浮窗，再让主视图丢掉这个子视图。
    ///
    /// 这里不能让主视图在 `update` 里反过来 `update` 本 entity —— gpui 会判定
    /// 「already being updated」直接 panic，所以主视图侧只做「置 None + notify」。
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.close_picker(cx);
        self.owner.update(cx, |root, cx| root.clear_new_content(cx));
    }

    fn field_label(text: &'static str) -> impl IntoElement {
        div()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(TEXT_GRAY())
            .child(text)
    }

    /// 「标签 + 控件」的竖向组合；标签与控件之间 6px，字段之间由外层 gap 控制。
    fn field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(Self::field_label(label))
            .child(control)
    }

    /// 单个已选标签：中性灰胶囊 + ×，与文件夹胶囊同款。
    fn render_tag_chip(&self, cx: &Context<Self>, ix: usize, tag: String) -> impl IntoElement {
        div()
            .id(("tag-chip", ix))
            .h(px(32.))
            .max_w(px(260.))
            .pl(px(10.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(8.))
            .bg(SIDEBAR_BG())
            .border_1()
            .border_color(FIELD_BORDER())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .min_w(px(0.))
                    .text_ellipsis()
                    .text_sm()
                    .text_color(TEXT_DARK())
                    .child(tag),
            )
            .child(
                div()
                    .id(("tag-chip-x", ix))
                    .size(px(18.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|s| s.bg(FIELD_HOVER()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if ix < this.tags.len() {
                            this.tags.remove(ix);
                        }
                        // 标签清空后没有锚点了，顺手把浮层收起。
                        if this.tags.is_empty() {
                            this.close_picker(cx);
                        }
                        cx.notify();
                    }))
                    .child(Icon::new(MenuIcon::X).xsmall().text_color(TEXT_MUTED())),
            )
    }

    /// 打开 / 收起选择器浮层。同一个按钮再点一次就是收起。
    fn toggle_picker(
        &mut self,
        mode: PickerMode,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker_mode == Some(mode) {
            self.close_picker(cx);
            cx.notify();
            return;
        }
        self.close_picker(cx);

        let rows = match mode {
            PickerMode::Folder => self.folders.len(),
            PickerMode::Tag => self.tag_pool.len(),
        };
        let bounds = picker::picker_bounds(
            window,
            at,
            size(
                px(picker::PICKER_WIDTH),
                px(picker::estimated_height(rows)),
            ),
        );
        smoke_log(&format!(
            "picker open mode={:?} anchor=({},{}) bounds=({},{} {}x{})",
            mode,
            f32::from(at.x),
            f32::from(at.y),
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ));

        // 只是建一个子视图，不再开 OS 窗口：它会在下一帧由主视图挂到 overlays 上层，
        // 所以同步 cx.new 不会撞上「首帧读 parent 时 parent 正在 update」的 panic。
        let parent = cx.entity().downgrade();
        let view = cx.new(|cx| picker::PickerWindow::new(parent, mode, bounds, window, cx));
        self.picker_view = Some(view);
        self.picker_mode = Some(mode);
        cx.notify();
    }

    /// 收起浮层：只清「开着」的状态，主视图下一帧就不再渲染它。
    /// entity 保留到下次打开再替换，避免在自己的 update 里销毁自己。
    pub(crate) fn close_picker(&mut self, _cx: &mut Context<Self>) {
        self.picker_mode = None;
    }

    /// 选择器内部点「完成 / 关闭 / 选中文件夹」时回调，语义同 close_picker。
    pub(crate) fn picker_closed(&mut self) {
        self.picker_mode = None;
    }

    /// 供主视图把浮层挂到 overlays 最上层：不占表单布局，能盖住弹窗卡片。
    pub(crate) fn picker_element(&self) -> Option<AnyElement> {
        if self.picker_mode.is_none() {
            return None;
        }
        self.picker_view.clone().map(|v| v.into_any_element())
    }

    // ── 选择器浮层读写的状态 ───────────────────────────────────────────────

    pub(crate) fn picker_folders(&self) -> &[FolderChoice] {
        &self.folders
    }

    pub(crate) fn picker_folder(&self) -> Option<FolderId> {
        self.folder
    }

    pub(crate) fn picker_tags(&self) -> &[String] {
        &self.tags
    }

    pub(crate) fn picker_tag_pool(&self) -> &[String] {
        &self.tag_pool
    }

    pub(crate) fn set_picker_tags(&mut self, tags: Vec<String>) {
        self.tags = tags;
    }

    pub(crate) fn set_picker_folder(&mut self, folder: Option<FolderId>) {
        self.folder = folder;
    }

    // ── 标签 ─────────────────────────────────────────────────────────────

    fn render_tag_field(&self, cx: &Context<Self>) -> impl IntoElement {
        let open = self.picker_mode == Some(PickerMode::Tag);

        // 未选：全宽的「＋ 添加标签」；已有标签：胶囊 + 裸加号，加号跟着最后一个胶囊走。
        let trigger: AnyElement = if self.tags.is_empty() {
            add_button(
                "new-tag-trigger",
                "添加标签".to_string(),
                false,
                open,
                cx.listener(|this, ev: &ClickEvent, window, cx| {
                    this.toggle_picker(PickerMode::Tag, ev.position(), window, cx)
                }),
            )
            .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .children(
                    self.tags
                        .iter()
                        .enumerate()
                        .map(|(ix, tag)| self.render_tag_chip(cx, ix, tag.clone()).into_any_element()),
                )
                .child(add_icon_button(
                    "new-tag-add",
                    open,
                    cx.listener(|this, ev: &ClickEvent, window, cx| {
                        this.toggle_picker(PickerMode::Tag, ev.position(), window, cx)
                    }),
                ))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Self::field_label("标签"))
                    .child(div().text_xs().text_color(TEXT_MUTED()).child("可搜索 · 回车新建")),
            )
            .child(trigger)
    }

    fn render_folder_field(&self, cx: &Context<Self>) -> impl IntoElement {
        let open = self.picker_mode == Some(PickerMode::Folder);

        // 未选：一条全宽的「＋ 添加文件夹」按钮。
        // 已选：文件夹胶囊（名字 + ×）+ 一个裸的「＋」，和参考图一致。
        let trigger: AnyElement = if self.folder.is_some() {
            div()
                .h(px(ADD_BTN_H))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(self.render_folder_chip(cx, self.folder_label()))
                .child(add_icon_button(
                    "new-folder-add",
                    open,
                    cx.listener(|this, ev: &ClickEvent, window, cx| {
                        this.toggle_picker(PickerMode::Folder, ev.position(), window, cx)
                    }),
                ))
                .into_any_element()
        } else {
            add_button(
                "new-folder-trigger",
                "添加文件夹".to_string(),
                false,
                open,
                cx.listener(|this, ev: &ClickEvent, window, cx| {
                    this.toggle_picker(PickerMode::Folder, ev.position(), window, cx)
                }),
            )
            .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(Self::field_label("文件夹"))
            .child(trigger)
    }

    /// 已选文件夹的胶囊：浅灰底 + 细描边 + 名字 + 右侧 ×（点击即清除）。
    fn render_folder_chip(&self, cx: &Context<Self>, path: String) -> impl IntoElement {
        div()
            .id("new-folder-chip")
            .h(px(32.))
            .max_w(px(300.))
            .pl(px(10.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(8.))
            .bg(SIDEBAR_BG())
            .border_1()
            .border_color(FIELD_BORDER())
            // 点胶囊本身不做事，但别让它冒泡到「点空白收起浮层」。
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .min_w(px(0.))
                    .text_ellipsis()
                    .text_sm()
                    .text_color(TEXT_DARK())
                    .child(path),
            )
            .child(
                div()
                    .id("new-folder-chip-x")
                    .size(px(18.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|s| s.bg(FIELD_HOVER()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.folder = None;
                        cx.notify();
                    }))
                    .child(Icon::new(MenuIcon::X).xsmall().text_color(TEXT_MUTED())),
            )
    }

}

/// 「＋ 添加 X」按钮：淡灰填充 + 圆角。未选时字色浅、选了之后字色深。
fn add_button(
    id: &'static str,
    label: String,
    filled: bool,
    open: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let text = if filled { TEXT_DARK() } else { TEXT_GRAY() };
    div()
        .id(id)
        .w_full()
        .h(px(ADD_BTN_H))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(8.))
        .bg(PAGE_BG())
        .border_1()
        .border_color(if open { PRIMARY() } else { FIELD_BORDER() })
        .overflow_hidden()
        .cursor_pointer()
        .when(!open, |this| this.hover(|s| s.bg(FIELD_HOVER())))
        .occlude()
        // 先拦住 mouse_down，否则外层「点空白关闭浮层」会抢在 on_click 前面执行。
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(Icon::new(MenuIcon::Plus).xsmall().text_color(text))
        .child(
            div()
                .min_w(px(0.))
                .text_ellipsis()
                .text_sm()
                .text_color(text)
                .child(label),
        )
}

/// 按钮后面的裸加号：无底色无描边，只有一个「＋」，点开候选浮层。
fn add_icon_button(
    id: &'static str,
    open: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(ADD_BTN_H))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .cursor_pointer()
        .when(open, |this| this.bg(SELECT_BG()))
        .when(!open, |this| this.hover(|s| s.bg(HOVER_BG())))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(Icon::new(MenuIcon::Plus).text_color(if open { PRIMARY() } else { TEXT_GRAY() }))
}

impl Render for NewContentWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let error_fg = DANGER_FG();
        // 高度按内容给；只把「窗口太矮」当上限，不为了填满窗口而拉高。
        let vw = f32::from(window.viewport_size().width);
        // 遮罩只铺客户区，卡片高度也按客户区夹紧，否则会溢出到标题栏上。
        let vh = f32::from(window.viewport_size().height) - crate::TITLEBAR_H;
        let w = DIALOG_WIDTH.min((vw - 32.).max(320.));
        let h = DIALOG_HEIGHT.min((vh - 48.).max(DIALOG_MIN_HEIGHT));

        let form = div()
            .id("new-content-form")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(20.))
            .pt(px(16.))
            .pb(px(18.))
            .overflow_y_scroll()
            .child(Self::field("标题", Input::new(&self.title).w_full()))
            .child(Self::field(
                "内容",
                Textarea::new(&self.body).w_full().h(px(132.)),
            ))
            .child(self.render_folder_field(cx))
            .child(self.render_tag_field(cx))
            .child(Self::field(
                "备注",
                Textarea::new(&self.note).w_full().h(px(76.)),
            ))
            .when(self.error.is_some(), |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(DANGER_BG())
                        .text_xs()
                        .text_color(error_fg)
                        .child(
                            Icon::new(MenuIcon::CircleAlert)
                                .xsmall()
                                .text_color(error_fg),
                        )
                        .child(self.error.clone().unwrap_or_default()),
                )
            });

        let actions = div()
            .w_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .px(px(20.))
            .py(px(12.))
            .bg(SIDEBAR_BG())
            .border_t_1()
            .border_color(SIDEBAR_LINE())
            .child(
                div()
                    .id("new-content-cancel")
                    .h(px(34.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .bg(WHITE())
                    .border_1()
                    .border_color(FIELD_BORDER())
                    .text_sm()
                    .text_color(TEXT_GRAY())
                    .cursor_pointer()
                    .hover(move |s| s.bg(HOVER_BG()).text_color(TEXT_DARK()))
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                    .child("取消"),
            )
            .child(
                div()
                    .id("new-content-save")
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
                    .hover(move |s| s.bg(PRIMARY_DK()))
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                    .child("保存"),
            );

        // 内容区：表单 + 操作栏。选择器是独立的 OS 窗口，这里不再有内联浮层。
        let content = div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .child(form)
            .child(actions);

        // 自绘标题栏（弹窗没有系统标题栏）+ 右上角关闭按钮。
        let header = div()
            .id("new-content-header")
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
                    .child("新建内容"),
            )
            .child(
                div()
                    .id("new-content-close")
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

        div()
            .id("new-content-dialog")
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
            // 同时：点卡片任意处都视作「点外部」，把选择器浮层收起（延后一帧，
            // 避免和这一下的点击/焦点处理抢同一轮事件循环）。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    if this.picker_mode.is_some() {
                        cx.defer_in(window, |this, _window, cx| {
                            this.close_picker(cx);
                            cx.notify();
                        });
                    }
                }),
            )
            .child(header)
            .child(content)
    }
}


/// 临时诊断输出：只有设置了 `CM_SMOKE` 环境变量时才写文件。
pub(crate) fn smoke_log(msg: &str) {
    if std::env::var_os("CM_SMOKE").is_none()
        && std::env::var_os("CM_SMOKE_BATCH").is_none()
        && std::env::var_os("CM_SMOKE_HOLD").is_none()
    {
        return;
    }
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::temp_dir().join("cm-smoke.log"))
    {
        let _ = writeln!(f, "{msg}");
    }
}
