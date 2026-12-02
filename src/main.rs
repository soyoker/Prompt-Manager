//! Content Manager —— gpui-kit 0.9.0
//!
//! 应用名称统一为 `Content Manager`：crate / 可执行文件名、主视图类型、
//! 以及交给系统的窗口标题（任务栏、Alt-Tab）都用它。
//!
//! 这一版只跑交互：文件夹树、右键命令、移动/删除弹窗都是内存状态，
//! 没有持久化。数据模型见 `folders.rs`。
//!
//! 标题栏重点：`TitleBar` 内部把所有 `child()` 都放进一个标记为
//! `WindowControlArea::Drag` 的容器里，Windows 的 non-client hit-test 会把
//! 这块区域当成 HTCAPTION，鼠标按下直接被系统拿去移动窗口。设置按钮因此
//! 需要 `.occlude()` + 拦截 mouse_down 冒泡，见 `settings_button()`。

#![allow(non_snake_case)]
// 表格视图的列宽 / 表头实现暂时保留（已被卡片式列表取代，且仍被单元测试引用），
// 因此正常构建时相关类型与方法不会被调用——统一放行 dead_code，避免警告刷屏。
#![allow(dead_code)]

use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName as MenuIcon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Theme, Sizable as _, TitleBar, h_resizable, resizable_panel,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

mod batch_add;
mod folders;
mod new_content;
mod picker;
use folders::{FolderId, FolderStore, Row};
use new_content::{FolderChoice, NewContentWindow};

/// 配色：参考浅色三栏知识管理界面的 Notion 风格
/// （浅灰页面底 + 极浅蓝灰侧栏 + 纯白内容区 + 蓝主色，统一 8–10px 圆角，无重边框）。
fn rgba8(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn PAGE_BG() -> Hsla {
    rgba8(0xF0F1F3)
}
fn SIDEBAR_BG() -> Hsla {
    rgba8(0xF7F8FA)
}
fn CONTENT_BG() -> Hsla {
    rgba8(0xFFFFFF)
}
fn SIDEBAR_LINE() -> Hsla {
    rgba8(0xECEDEF)
}
fn PRIMARY() -> Hsla {
    rgba8(0x3B6EF5)
}
fn PRIMARY_DK() -> Hsla {
    rgba8(0x2F5BE0)
}
fn TEXT_DARK() -> Hsla {
    rgba8(0x1F2329)
}
fn TEXT_GRAY() -> Hsla {
    rgba8(0x5A6068)
}
fn TEXT_MUTED() -> Hsla {
    rgba8(0x8A9099)
}
fn SELECT_BG() -> Hsla {
    rgba8(0xE8EEFD)
}
fn SELECT_FG() -> Hsla {
    rgba8(0x3B6EF5)
}
fn HOVER_BG() -> Hsla {
    rgba8(0xEEF0F3)
}
fn ROW_BORDER() -> Hsla {
    rgba8(0xEEEEF1)
}
/// 复选框描边：淡灰紫，未选中时是「白底 + 细边」，不再和白色背景融在一起。
fn CHECK_BORDER() -> Hsla {
    rgba8(0xC9CEDA)
}
fn CHECK_BORDER_HOVER() -> Hsla {
    rgba8(0xA9B0C0)
}
fn SEARCH_BG() -> Hsla {
    rgba8(0xF4F5F7)
}
fn STAR_ON() -> Hsla {
    rgba8(0xF5B72E)
}
fn WHITE() -> Hsla {
    rgba8(0xFFFFFF)
}

/// 标签胶囊配色：浅底深字，按标签名稳定取色，保证同名标签颜色一致。
fn tag_palette(index: usize) -> (Hsla, Hsla) {
    let pairs: [(Hsla, Hsla); 5] = [
        (rgba8(0xFDF3D6), rgba8(0xB77A00)),
        (rgba8(0xE8EEFD), rgba8(0x3B6EF5)),
        (rgba8(0xEFE7FD), rgba8(0x7B5BF5)),
        (rgba8(0xE5F6EC), rgba8(0x2EA36A)),
        (rgba8(0xFDECE0), rgba8(0xE0772E)),
    ];
    pairs[index % pairs.len()]
}

fn tag_index(name: &str) -> usize {
    name.bytes().map(|b| b as usize).sum::<usize>() % pairs_len()
}

/// 标签配色表长度（避免魔法数散落）。
fn pairs_len() -> usize {
    5
}

const APP_NAME: &str = "Content Manager";

const WINDOW_WIDTH: f32 = 1000.;
const WINDOW_HEIGHT: f32 = 900.;
/// 自绘标题栏高度（gpui-component `TITLE_BAR_HEIGHT` = 34px）。
/// 所有弹窗遮罩都从这条线往下铺，标题栏始终保持原样、可点击、可拖动窗口。
pub const TITLEBAR_H: f32 = 34.;
const SETTINGS_BUTTON_WIDTH: f32 = 34.;

const SIDEBAR_DEFAULT_WIDTH: f32 = 200.;
const SIDEBAR_MIN_WIDTH: f32 = 180.;
const SIDEBAR_MAX_WIDTH: f32 = 300.;

/// 列表各列的默认宽度：表头与数据行共用同一份状态，避免两边对不齐。
/// 「内容」列默认自适应，这里只是它被拖过之后的落点参考。
const COL_TITLE_DEFAULT: f32 = 160.;
const COL_BODY_DEFAULT: f32 = 130.;
const COL_FOLDER_DEFAULT: f32 = 88.;
const COL_TAGS_DEFAULT: f32 = 80.;
const COL_NOTE_DEFAULT: f32 = 70.;
const COL_UPDATED_DEFAULT: f32 = 76.;
/// 列宽上下限，拖动时夹紧，避免把列拖没或拖到只剩一列。
const COL_MIN: f32 = 50.;
const COL_MAX: f32 = 600.;
/// 行首星标宽度（未收藏也占位，保证标题起点不跳）。
const STAR_SLOT: f32 = 18.;

/// 表头高度。
const LIST_HEADER_HEIGHT: f32 = 40.;
/// 行尾「⋯」更多按钮预留的宽度（表头与行都留，列才对得齐）。
const ACTIONS_COL_W: f32 = 28.;
/// 列宽拖动热点：4px，和那条竖线一样宽，左右各 2px 骑在列边界上。
const COL_RESIZER_WIDTH: f32 = 4.;
/// 竖线高度不撑满表头，垂直居中。
const COL_RESIZER_HEIGHT: f32 = 18.;
/// 最左侧复选框列的固定宽度（为后面的批量操作预留）。
const CHECKBOX_COL_W: f32 = 28.;
/// 复选框本体：18px 圆角方块，1px 描边。
const CHECK_SIZE: f32 = 18.;
const CHECK_RADIUS: f32 = 5.;

/// 侧栏滚动条：主题默认轨道 16px、滑块 6px，太抢眼；
/// 这里收成 10px 轨道 + 4px 滑块，只露一条细线。
const SB_TRACK_W: f32 = 10.;
const SB_THUMB_W: f32 = 4.;
const SB_THUMB_HOVER_W: f32 = 6.;

/// 行尾「⋯」菜单的尺寸（用于贴边时判断是否要向左/向上展开）。
const ROW_MENU_W: f32 = 202.;
const ROW_MENU_H: f32 = 50.;
/// 文件夹右键菜单的尺寸（5 项 + 分隔线）。
const CONTEXT_MENU_W: f32 = 192.;
const CONTEXT_MENU_H: f32 = 172.;

/// 列表的列，顺序即渲染顺序。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Col {
    Title,
    Body,
    Folder,
    Tags,
    Note,
    Updated,
}

impl Col {
    const ALL: [Col; 6] = [
        Self::Title,
        Self::Body,
        Self::Folder,
        Self::Tags,
        Self::Note,
        Self::Updated,
    ];

    fn index(self) -> usize {
        match self {
            Self::Title => 0,
            Self::Body => 1,
            Self::Folder => 2,
            Self::Tags => 3,
            Self::Note => 4,
            Self::Updated => 5,
        }
    }

    /// 各列自己的下限：窄列（标签 / 备注）允许更小。
    fn min_width(self) -> f32 {
        match self {
            Self::Title | Self::Body => 80.,
            Self::Folder => 56.,
            Self::Tags | Self::Note => COL_MIN,
            Self::Updated => 70.,
        }
    }

    /// 每一列都对应一个排序键，点表头即可排序。
    fn sort_key(self) -> SortKey {
        match self {
            Self::Title => SortKey::Title,
            Self::Body => SortKey::Body,
            Self::Folder => SortKey::Folder,
            Self::Tags => SortKey::Tags,
            Self::Note => SortKey::Note,
            Self::Updated => SortKey::Updated,
        }
    }
}

/// 各列的当前宽度。标题列含行首星标槽在内，宽度即整个标题单元格。
///
/// 「内容」列默认不定宽（`body_flex`），交给 flex 撑满整行剩下的空间；
/// 用户一旦拖过它就转成固定宽，双击分隔条能复位回自适应。
#[derive(Clone, Copy)]
struct ColWidths {
    widths: [f32; 6],
    body_flex: bool,
}

impl ColWidths {
    /// None 表示该列自适应（目前只有「内容」会这样）。
    fn get(self, col: Col) -> Option<f32> {
        if col == Col::Body && self.body_flex {
            None
        } else {
            Some(self.widths[col.index()])
        }
    }

    /// 取固定宽；自适应列返回调用方给的 fallback（一般是实测宽度）。
    fn value_or(self, col: Col, fallback: f32) -> f32 {
        self.get(col).unwrap_or(fallback)
    }

    /// 写入前夹紧，保证不会出现负宽或 0 宽；写过的列立刻转为固定宽。
    fn set(&mut self, col: Col, width: f32) {
        self.widths[col.index()] = width.clamp(col.min_width(), COL_MAX);
        if col == Col::Body {
            self.body_flex = false;
        }
    }

    /// 双击分隔条：内容列回到自适应，其它列回到默认宽度。
    fn reset(&mut self, col: Col) {
        if col == Col::Body {
            self.body_flex = true;
        } else {
            self.widths[col.index()] = ColWidths::default().widths[col.index()];
        }
    }

    /// 已定宽的那些列加起来。「内容」自适应时不计入。
    fn total(self) -> f32 {
        Col::ALL
            .iter()
            .filter_map(|col| self.get(*col))
            .sum()
    }
}

impl Default for ColWidths {
    fn default() -> Self {
        Self {
            widths: [
                COL_TITLE_DEFAULT,
                COL_BODY_DEFAULT,
                COL_FOLDER_DEFAULT,
                COL_TAGS_DEFAULT,
                COL_NOTE_DEFAULT,
                COL_UPDATED_DEFAULT,
            ],
            body_flex: true,
        }
    }
}

/// 把列宽套到一个单元格上：定宽列写死宽度，自适应列吃剩余空间。
fn with_col_width(el: Div, widths: ColWidths, col: Col) -> Div {
    match widths.get(col) {
        Some(w) => el.w(px(w)).flex_shrink_0(),
        None => el.flex_1().min_w(px(0.)),
    }
}

/// 正在拖动的列：记住按下时的指针位置与该列起始宽度，
/// 之后每个 mouse move 用位移重算宽度。
#[derive(Clone, Copy)]
struct ColDrag {
    col: Col,
    start_x: Pixels,
    start_width: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuItem {
    All,
    Favorites,
    Recent,
    Trash,
}

impl MenuItem {
    const ITEMS: [MenuItem; 4] = [Self::All, Self::Favorites, Self::Recent, Self::Trash];

    fn id(self) -> &'static str {
        match self {
            Self::All => "sidebar-menu-all",
            Self::Favorites => "sidebar-menu-favorites",
            Self::Recent => "sidebar-menu-recent",
            Self::Trash => "sidebar-menu-trash",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Favorites => "我的收藏",
            Self::Recent => "最近使用",
            Self::Trash => "回收站",
        }
    }

    fn icon(self) -> MenuIcon {
        match self {
            Self::All => MenuIcon::LayoutGrid,
            Self::Favorites => MenuIcon::Star,
            Self::Recent => MenuIcon::Clock,
            Self::Trash => MenuIcon::Trash,
        }
    }
}

/// 右侧搜索可勾选的字段，对应列表的六列。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SearchField {
    Title,
    Body,
    Folder,
    Tags,
    Note,
    Updated,
}

impl SearchField {
    const ALL: [SearchField; 6] = [
        Self::Title,
        Self::Body,
        Self::Folder,
        Self::Tags,
        Self::Note,
        Self::Updated,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Title => "标题",
            Self::Body => "内容",
            Self::Folder => "文件夹",
            Self::Tags => "标签",
            Self::Note => "备注",
            Self::Updated => "更新时间",
        }
    }

    fn icon(self) -> MenuIcon {
        match self {
            Self::Title => MenuIcon::Type,
            Self::Body => MenuIcon::FileText,
            Self::Folder => MenuIcon::Folder,
            Self::Tags => MenuIcon::Tag,
            Self::Note => MenuIcon::StickyNote,
            Self::Updated => MenuIcon::Clock,
        }
    }

    /// 更新时间更适合排序/日期筛选，默认不参与文本匹配。
    fn default_on(self) -> bool {
        !matches!(self, Self::Updated)
    }

    fn matches(self, c: &folders::Content, store: &FolderStore, q: &str) -> bool {
        match self {
            Self::Title => c.title.to_lowercase().contains(q),
            Self::Body => c.body.to_lowercase().contains(q),
            Self::Folder => c
                .folder
                .is_some_and(|f| store.name(f).to_lowercase().contains(q)),
            Self::Tags => c.tags.iter().any(|t| t.to_lowercase().contains(q)),
            Self::Note => c.note.to_lowercase().contains(q),
            Self::Updated => folders::format_updated(c.updated_at).to_lowercase().contains(q),
        }
    }
}

/// 列表排序键。六列各有一个，点任意表头都能排序。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SortKey {
    Title,
    Body,
    Folder,
    Tags,
    Note,
    Updated,
}

impl SortKey {
    const ALL: [SortKey; 6] = [
        Self::Title,
        Self::Body,
        Self::Folder,
        Self::Tags,
        Self::Note,
        Self::Updated,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Title => "标题",
            Self::Body => "内容",
            Self::Folder => "文件夹",
            Self::Tags => "标签",
            Self::Note => "备注",
            Self::Updated => "更新时间",
        }
    }

    /// 切到这一列时默认的排序方向：时间新→旧，文本 A→Z。
    fn default_desc(self) -> bool {
        matches!(self, Self::Updated)
    }
}

/// 右键菜单：记录右键所在行（与选中行分开）和弹出位置。
struct ContextMenuState {
    folder: FolderId,
    x: Pixels,
    y: Pixels,
}

enum Modal {
    Move { folder: FolderId },
    Delete { folder: FolderId, count: usize },
}

/// 拖拽文件夹时跟随指针的浮层。
struct DragGhost {
    label: String,
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(4.))
            .text_xs()
            .child(self.label.clone())
    }
}

struct ContentManager {
    selected_menu: MenuItem,
    store: FolderStore,
    expanded: HashSet<FolderId>,
    /// 树内的选中行（高亮、右键 / + 的基准、行内编辑目标）。
    /// 这个只管树自己，不代表右侧内容区要切换。
    selected_folder: Option<FolderId>,
    /// 右侧内容区当前展示的文件夹；None 表示跟随顶部菜单。
    /// 只在用户主动单击文件夹行时改变，新建 / 重命名 / 拖拽都不碰它。
    view_folder: Option<FolderId>,
    context_menu: Option<ContextMenuState>,

    search_open: bool,
    search_query: String,
    search_input: Entity<InputState>,

    /// 行内编辑（重命名 / 新建后自动进入编辑态）。
    editing: Option<FolderId>,
    edit_input: Entity<InputState>,
    scroll_handle: UniformListScrollHandle,
    /// 右侧内容列表的滚动位置（虚拟列表）。
    list_scroll: UniformListScrollHandle,
    /// 上一次渲染时的视图签名，用来判断要不要把列表滚回顶部。
    list_sig: Option<(Option<FolderId>, String, u8, bool)>,
    /// 「移动文件夹」弹窗里候选目标列表的滚动位置。
    move_scroll: ScrollHandle,

    // 右侧内容区：搜索框、搜索范围浮层、添加下拉、列表右键菜单。
    right_query: String,
    right_input: Entity<InputState>,
    search_fields: HashSet<SearchField>,
    scope_open: bool,
    add_open: bool,
    list_context: Option<(folders::ContentId, Pixels, Pixels)>,
    /// 列表里被选中的一行（只是高亮，不打开详情）。
    selected_content: Option<folders::ContentId>,
    /// 通过最左侧复选框勾选的多行集合，供后面的批量操作使用。
    selected_rows: HashSet<folders::ContentId>,
    /// 导入多条后的一次性提示，点任意位置即消失。
    import_notice: Option<String>,
    sort_key: SortKey,
    /// true = 降序。默认按更新时间倒序，新内容在最上面。
    sort_desc: bool,
    /// 内容区排序下拉是否打开。
    sort_open: bool,
    /// 六列的当前宽度（可拖表头分隔条调整）。
    col_widths: ColWidths,
    /// 正在拖动的列；None 表示没有拖动。
    col_drag: Option<ColDrag>,
    /// 「内容」列在自适应状态下的实际渲染宽度：拖动它的分隔条时
    /// 要先知道当前有多宽，才能按位移接着算。
    body_measured: Rc<Cell<f32>>,

    modal: Option<Modal>,
    move_query: String,
    move_input: Entity<InputState>,

    /// 「新建内容」弹窗：主窗口画布内的模态层，不再是第二个 OS 窗口。
    /// 作为子视图持有，表单状态在关闭前一直有效。
    new_content: Option<Entity<NewContentWindow>>,
    /// 选择器浮层由主视图渲染，所以弹窗内部一有变化就要带动主视图重绘，
    /// 否则点「完成」只重绘弹窗，浮层还留在屏幕上。
    new_content_sub: Option<Subscription>,
    /// 「批量添加」弹窗：同样是主窗口画布内的模态层。
    batch_add: Option<Entity<batch_add::BatchAddDialog>>,

    _subs: Vec<Subscription>,
}

impl ContentManager {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索文件夹"));
        let move_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索目标文件夹"));
        let edit_input = cx.new(|cx| InputState::new(window, cx));
        let right_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索标题、内容、标签…"));

        let sub_right =
            cx.subscribe_in(&right_input, window, |this, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.right_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            });

        let sub_edit =
            cx.subscribe_in(&edit_input, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_edit(cx);
                }
            });

        let sub_search = cx.subscribe_in(
            &search_input,
            window,
            |this, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let sub_move = cx.subscribe_in(&move_input, window, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.move_query = state.read(cx).value().to_string();
                cx.notify();
            }
        });

        let mut expanded = HashSet::new();
        expanded.insert(1);
        expanded.insert(2);
        let search_fields: HashSet<SearchField> = SearchField::ALL
            .iter()
            .copied()
            .filter(|f| f.default_on())
            .collect();

        let me = Self {
            selected_menu: MenuItem::All,
            store: FolderStore::demo(),
            expanded,
            selected_folder: None,
            view_folder: None,
            context_menu: None,
            search_open: false,
            search_query: String::new(),
            search_input,
            editing: None,
            edit_input,
            scroll_handle: UniformListScrollHandle::default(),
            list_scroll: UniformListScrollHandle::default(),
            list_sig: None,
            move_scroll: ScrollHandle::default(),
            right_query: String::new(),
            right_input,
            search_fields,
            scope_open: false,
            add_open: false,
            list_context: None,
            selected_content: None,
            selected_rows: HashSet::new(),
            import_notice: None,
            sort_key: SortKey::Updated,
            sort_desc: true,
            sort_open: false,
            col_widths: ColWidths::default(),
            col_drag: None,
            body_measured: Rc::new(Cell::new(COL_BODY_DEFAULT)),
            modal: None,
            move_query: String::new(),
            move_input,
            new_content: None,
            new_content_sub: None,
            batch_add: None,
            _subs: vec![sub_search, sub_move, sub_edit, sub_right],
        };

        // 视觉验证用：只打开弹窗并保持，方便截屏检查遮罩范围。
        if std::env::var_os("CM_SMOKE_HOLD").is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.open_new_content(window, cx);
                new_content::smoke_log("hold: dialog opened");
            });
        }
        // 临时自测：CM_SMOKE=1 时自动打开「新建内容」弹窗，随后再关一次，
        // 覆盖「打开子视图 → 弹窗内再开选择器浮层 → 主视图侧收掉弹窗」整条链路。
        else if std::env::var_os("CM_SMOKE").is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.open_new_content(window, cx);
                new_content::smoke_log("dialog opened as embedded view");
            });
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1500))
                    .await;
                this.update(cx, |this, cx| {
                    this.dismiss_new_content(cx);
                    new_content::smoke_log("dialog dismissed from owner OK");
                })
                .ok();
            })
            .detach();
        }
        // 临时自测：CM_SMOKE_BATCH=1 时自动打开批量添加弹窗（弹窗内部会自己填文本并确认）。
        if std::env::var_os("CM_SMOKE_BATCH").is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.open_batch_add(window, cx);
                new_content::smoke_log("batch dialog opened");
            });
        }
        me
    }

    fn toggle(&mut self, id: FolderId) {
        if !self.expanded.insert(id) {
            self.expanded.remove(&id);
        }
    }

    fn clear_selection(&mut self) {
        self.selected_folder = None;
        self.context_menu = None;
    }

    /// 「+」：以当前选中行为基准建同级；树为空或没选中时建在根。
    fn add_folder(&mut self) -> FolderId {
        let base = self.selected_folder;
        let id = self.store.create_sibling(base);
        if let Some(p) = self.store.parent(id) {
            self.expanded.insert(p);
        }
        self.selected_folder = Some(id);
        self.context_menu = None;
        id
    }

    fn add_child(&mut self, parent: FolderId) -> FolderId {
        let id = self.store.create_child(parent);
        self.expanded.insert(parent);
        self.selected_folder = Some(id);
        self.context_menu = None;
        id
    }

    fn add_sibling(&mut self, base: FolderId) -> FolderId {
        let id = self.store.create_sibling(Some(base));
        if let Some(p) = self.store.parent(id) {
            self.expanded.insert(p);
        }
        self.selected_folder = Some(id);
        self.context_menu = None;
        id
    }

    /// 行内编辑：预填名称、选中该行、聚焦输入框。新建和重命名共用。
    fn start_edit(&mut self, id: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.store.name(id).to_string();
        self.edit_input.update(cx, |state, icx| {
            state.set_value(name.as_str(), window, icx);
        });
        self.editing = Some(id);
        self.selected_folder = Some(id);
        self.context_menu = None;
        let handle = self.edit_input.read(cx).focus_handle(cx).clone();
        handle.focus(window, cx);
        cx.notify();
    }

    /// 回车或点别处时提交；空名称保持原名。
    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.editing.take() else {
            return;
        };
        let name = self.edit_input.read(cx).value().trim().to_string();
        if !name.is_empty() {
            self.store.rename(id, name);
        }
        cx.notify();
    }

    fn open_move(&mut self, folder: FolderId) {
        self.move_query.clear();
        // 每次打开都回到列表顶部，避免沿用上次的滚动位置。
        self.move_scroll.set_offset(point(px(0.), px(0.)));
        self.modal = Some(Modal::Move { folder });
        self.context_menu = None;
    }

    /// 「点击即移动」：列表里点到的文件夹就是落点，点完直接关弹窗。
    fn move_now(&mut self, target: Option<FolderId>) {
        let Some(Modal::Move { folder }) = self.modal else {
            return;
        };
        // 点到当前所在位置不算移动，直接关掉即可。
        if self.store.parent(folder) != target {
            self.store.move_to(folder, target);
            // 移动后保证目标链可见。
            for a in self.store.ancestors(folder) {
                self.expanded.insert(a);
            }
        }
        self.modal = None;
    }

    /// 删除前清掉指向被删子树的树内选中与右侧目标，避免右侧停在已删除的文件夹上。
    fn clear_deleted_targets(&mut self, folder: FolderId) {
        let mut removed = self.store.descendants(folder);
        removed.insert(folder);
        if self.selected_folder.is_some_and(|f| removed.contains(&f)) {
            self.selected_folder = None;
        }
        if self.view_folder.is_some_and(|f| removed.contains(&f)) {
            self.view_folder = None;
        }
    }

    fn request_delete(&mut self, folder: FolderId) {
        self.context_menu = None;
        let count = self.store.contents_in_subtree(folder).len();
        if count > 0 {
            self.modal = Some(Modal::Delete { folder, count });
        } else {
            self.clear_deleted_targets(folder);
            self.store.delete(folder, false);
        }
    }

    fn confirm_delete(&mut self, folder: FolderId, with_contents: bool) {
        self.clear_deleted_targets(folder);
        self.store.delete(folder, with_contents);
        self.modal = None;
    }

    fn toggle_search_field(&mut self, field: SearchField) {
        if !self.search_fields.insert(field) {
            self.search_fields.remove(&field);
        }
    }

    /// 点表头：同一列再点一次翻转方向，换列则用该列默认方向。
    fn set_sort(&mut self, key: SortKey) {
        if self.sort_key == key {
            self.sort_desc = !self.sort_desc;
        } else {
            self.sort_key = key;
            self.sort_desc = key.default_desc();
        }
    }

    fn toggle_favorite(&mut self, id: folders::ContentId) {
        if let Some(c) = self.store.contents.get_mut(&id) {
            c.favorite = !c.favorite;
        }
    }

    /// 「文件导入」：调系统原生多选文件框，选完按文件名建内容。
    /// 结果是通过 oneshot 异步回来的，所以必须在 spawn 里 await。
    fn import_files(&mut self, cx: &mut Context<Self>) {
        self.add_open = false;
        let folder = self.view_folder;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("导入文件".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |this, cx| {
                    let mut last = None;
                    let count = paths.len();
                    for path in paths {
                        let name = path
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "导入文件".to_string());
                        last = Some(this.store.add_content(name, folder));
                    }
                    if let Some(id) = last {
                        this.selected_content = Some(id);
                    }
                    // 一次导入多条时给个可见反馈，免得以为没反应。
                    if count > 1 {
                        this.import_notice = Some(format!("已导入 {count} 个文件"));
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// 三个添加入口的占位：造几条内容，方便看到交互效果（未接文件选择）。
    fn add_contents(&mut self, count: usize, label: &str) {
        let folder = self.view_folder;
        let mut last = None;
        for i in 0..count {
            let title = format!("{} {}", label, self.store.contents.len() + 1 + i);
            last = Some(self.store.add_content(title, folder));
        }
        // 新加的立刻选中，配合默认的「更新时间倒序」正好在最上面。
        if let Some(id) = last {
            self.selected_content = Some(id);
        }
        self.add_open = false;
    }

    /// 「添加」主按钮：在主窗口画布里打开「新建内容」模态弹窗。
    /// 不再是第二个 OS 窗口——弹窗是主视图持有的一个子视图，遮罩盖住整个客户区。
    /// 文件夹 / 标签候选仍在打开这一刻从主视图快照过去，弹窗不回头读 store。
    fn open_new_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_open = false;
        self.scope_open = false;
        self.batch_add = None; // 两个弹窗互斥，避免遮罩叠在一起

        let mut folders: Vec<FolderChoice> = vec![(None, "未分类".to_string(), 0)];
        for row in self.store.all_rows() {
            folders.push((Some(row.id), row.path.clone(), row.depth));
        }
        let tags = self.store.all_tags();
        let initial = self
            .view_folder
            .filter(|f| self.store.folders.contains_key(f));

        let owner = cx.entity();
        let view = cx.new(|cx| NewContentWindow::new(owner, folders, tags, initial, window, cx));
        // 弹窗内部 notify 时带动主视图重绘：选择器浮层挂在主视图的 overlays 里。
        self.new_content_sub = Some(cx.observe(&view, |_, _, cx| cx.notify()));
        self.new_content = Some(view);
        cx.notify();
    }

    /// 从主视图侧关闭弹窗（点遮罩空白处）：顺手把可能还开着的选择器浮层一起收掉。
    /// 此时子视图没在被借用，可以安全 update。
    pub(crate) fn dismiss_new_content(&mut self, cx: &mut Context<Self>) {
        self.new_content_sub = None;
        if let Some(view) = self.new_content.take() {
            view.update(cx, |v, cx| v.close_picker(cx));
        }
        cx.notify();
    }

    /// 弹窗自己点「取消 / 保存 / ×」时调用：只丢视图、不回头 update 子视图。
    /// 此刻它正在被 `&mut self` 借用，再 update 会触发 gpui 的
    /// 「cannot read ... while it is already being updated」panic。
    pub(crate) fn clear_new_content(&mut self, cx: &mut Context<Self>) {
        self.new_content = None;
        self.new_content_sub = None;
        cx.notify();
    }

    /// 「批量添加」弹窗：也是主窗口画布上的模态层，只有一个多行输入框。
    fn open_batch_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_open = false;
        self.scope_open = false;
        // 两个弹窗互斥：打开批量时把新建内容收掉，避免两层遮罩叠在一起。
        self.new_content = None;
        self.new_content_sub = None;

        let owner = cx.entity();
        let view = cx.new(|cx| batch_add::BatchAddDialog::new(owner, window, cx));
        self.batch_add = Some(view);
        cx.notify();
    }

    pub(crate) fn clear_batch_add(&mut self, cx: &mut Context<Self>) {
        self.batch_add = None;
        cx.notify();
    }

    /// 把批量文本解析出的原始行写进 store：文件夹名先映射成 id，再复用
    /// `apply_draft`，让选中态和右侧视图跟着最后一条走。
    pub(crate) fn apply_batch(&mut self, rows: Vec<batch_add::RawRow>) {
        let n = rows.len();
        for row in rows {
            let folder = self.resolve_folder(&row.folder);
            self.apply_draft(new_content::Draft {
                title: row.title,
                body: row.body,
                folder,
                tags: row.tags,
                note: row.note,
            });
        }
        if n > 0 {
            self.import_notice = Some(format!("已批量添加 {n} 项"));
        }
    }

    /// 批量文本里的「文件夹」是名字或路径：先按名字精确匹配，再按完整路径，
    /// 最后按路径末段匹配；都找不到就归为「未分类」。
    fn resolve_folder(&self, raw: &str) -> Option<FolderId> {
        let q = raw.trim();
        if q.is_empty() {
            return None;
        }
        let rows = self.store.all_rows();
        if let Some(r) = rows.iter().find(|r| r.name.eq_ignore_ascii_case(q)) {
            return Some(r.id);
        }
        if let Some(r) = rows.iter().find(|r| r.path.eq_ignore_ascii_case(q)) {
            return Some(r.id);
        }
        rows.iter()
            .find(|r| {
                r.path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(r.path.as_str())
                    .trim()
                    .eq_ignore_ascii_case(q)
            })
            .map(|r| r.id)
    }

    /// 新窗口保存后回写：建内容、选中它，并把右侧切到它所在的文件夹，
    /// 否则用户会以为没保存成功（内容跑到别的视图里去了）。
    pub(crate) fn apply_draft(&mut self, draft: new_content::Draft) {
        let id = self.store.add_content_full(
            draft.title,
            draft.body,
            draft.folder,
            draft.tags,
            draft.note,
        );
        self.selected_content = Some(id);
        match draft.folder {
            Some(f) => {
                self.selected_folder = Some(f);
                self.view_folder = Some(f);
            }
            None => {
                self.selected_folder = None;
                self.view_folder = None;
                self.selected_menu = MenuItem::All;
            }
        }
        self.add_open = false;
    }

    /// 右侧当前视图：先按菜单 / 文件夹筛选，再按搜索词与勾选字段过滤。
    /// 当前视图下经过「文件夹/菜单 + 搜索」筛选后的全部内容（未排序）。
    /// 表头全选、批量操作都从这里拿 id 集合，避免重复筛选逻辑。
    fn filtered_contents(&self) -> Vec<folders::Content> {
        let mut items: Vec<folders::Content> = if let Some(fid) = self
            .view_folder
            .filter(|f| self.store.folders.contains_key(f))
        {
            let set = self.store.descendants(fid);
            self.store
                .contents
                .values()
                .filter(|c| c.folder == Some(fid) || c.folder.is_some_and(|f| set.contains(&f)))
                .cloned()
                .collect()
        } else {
            self.store
                .contents
                .values()
                .filter(|c| match self.selected_menu {
                    MenuItem::All => true,
                    MenuItem::Favorites => c.favorite,
                    MenuItem::Recent => c.recent,
                    // 硬删除，不进回收站。
                    MenuItem::Trash => false,
                })
                .cloned()
                .collect()
        };
        let q = self.right_query.trim().to_lowercase();
        if !q.is_empty() {
            items.retain(|c| {
                SearchField::ALL
                    .iter()
                    .any(|f| self.search_fields.contains(f) && f.matches(c, &self.store, &q))
            });
        }
        items
    }

    /// 当前视图下可见内容的 id 集合（供表头全选 / 批量操作）。
    fn current_view_ids(&self) -> Vec<folders::ContentId> {
        self.filtered_contents().into_iter().map(|c| c.id).collect()
    }

    fn view_contents(&self) -> (String, Vec<folders::Content>) {
        let title = if let Some(fid) = self
            .view_folder
            .filter(|f| self.store.folders.contains_key(f))
        {
            self.store.path(fid)
        } else {
            self.selected_menu.label().to_string()
        };
        let mut items = self.filtered_contents();
        // 稳定排序：同值时按 id 兜底，避免每次 render 顺序抖动。
        let owner_of = |c: &folders::Content| {
            c.folder
                .map(|f| self.store.name(f).to_lowercase())
                .unwrap_or_default()
        };
        let tags_of = |c: &folders::Content| c.tags.join("、").to_lowercase();
        items.sort_by(|a, b| {
            let ord = match self.sort_key {
                SortKey::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                SortKey::Body => a.body.to_lowercase().cmp(&b.body.to_lowercase()),
                SortKey::Folder => owner_of(a).cmp(&owner_of(b)),
                SortKey::Tags => tags_of(a).cmp(&tags_of(b)),
                SortKey::Note => a.note.to_lowercase().cmp(&b.note.to_lowercase()),
                SortKey::Updated => a.updated_at.cmp(&b.updated_at),
            }
            .then(a.id.cmp(&b.id));
            if self.sort_desc {
                ord.reverse()
            } else {
                ord
            }
        });
        (title, items)
    }
}

impl Render for ContentManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let primary = PRIMARY();
        let foreground = TEXT_DARK();
        let hover_bg = HOVER_BG();
        let active_bg = PRIMARY_DK();
        let sidebar_bg = SIDEBAR_BG();
        let sidebar_fg = TEXT_GRAY();
        let sidebar_accent = SELECT_BG();
        let sidebar_accent_fg = SELECT_FG();
        let list_hover = HOVER_BG();
        let border = SIDEBAR_LINE();
        let popover = cx.theme().popover;
        let muted = TEXT_MUTED();

        // 遮罩只覆盖标题栏以下的客户区：标题栏保持正常颜色、可点击、可拖动窗口。
        let client_h = window.viewport_size().height - px(TITLEBAR_H);

        let mut overlays: Vec<AnyElement> = Vec::new();
        if let Some(cm) = &self.context_menu {
            // 文件夹菜单宽 190、约 5 项；先夹进窗口，贴边时向左/向上展开。
            let (mx, my) = clamp_popup((cm.x, cm.y), CONTEXT_MENU_W, CONTEXT_MENU_H, window);
            let cm = ContextMenuState {
                folder: cm.folder,
                x: mx,
                y: my,
            };
            overlays.push(
                self.render_context_menu(cx, &cm, popover, border, list_hover)
                    .into_any_element(),
            );
        }
        if let Some(modal) = &self.modal {
            let modal = match modal {
                Modal::Move { folder } => Modal::Move { folder: *folder },
                Modal::Delete { folder, count } => Modal::Delete {
                    folder: *folder,
                    count: *count,
                },
            };
            overlays.push(
                self.render_modal(cx, &modal, foreground, border, popover, muted, client_h)
                    .into_any_element(),
            );
        }
        if let Some((id, x, y)) = self.list_context {
            // 行尾「···」贴着右边缘，靠右时自动向左展开，避免弹出窗口被裁。
            let (mx, my) = clamp_popup((x, y), ROW_MENU_W, ROW_MENU_H, window);
            overlays.push(self.render_list_context(cx, id, mx, my).into_any_element());
        }
        // 「新建内容」弹窗挂在最上层：客户区半透明遮罩 + 居中卡片（不盖标题栏）。
        // 卡片是子视图，点卡片内部由它自己拦住冒泡，点遮罩空白处直接关闭。
        if let Some(view) = self.new_content.clone() {
            overlays.push(
                div()
                    .id("new-content-overlay")
                    .absolute()
                    .top(px(TITLEBAR_H))
                    .left(px(0.))
                    .w_full()
                    .h(client_h)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(0., 0., 0., 0.35))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.dismiss_new_content(cx);
                        }),
                    )
                    .child(view.clone())
                    .into_any_element(),
            );
            // 选择器浮层和遮罩是兄弟节点（不是遮罩的 child），挂在更上层：
            // 既不占表单布局，点它内部也不会冒泡到遮罩把整个弹窗关掉。
            if let Some(el) = view.read(cx).picker_element() {
                overlays.push(el);
            }
        }
        // 「批量添加」弹窗：同样是客户区遮罩 + 居中卡片，点空白处直接关闭。
        if let Some(view) = self.batch_add.clone() {
            overlays.push(
                div()
                    .id("batch-add-overlay")
                    .absolute()
                    .top(px(TITLEBAR_H))
                    .left(px(0.))
                    .w_full()
                    .h(client_h)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(0., 0., 0., 0.35))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.clear_batch_add(cx)),
                    )
                    .child(view)
                    .into_any_element(),
            );
        }

        let menu_items: Vec<AnyElement> = MenuItem::ITEMS
            .iter()
            .map(|item| {
                self.menu_item(
                    *item,
                    cx,
                    self.menu_count(*item),
                    muted,
                    sidebar_accent,
                    sidebar_accent_fg,
                    list_hover,
                )
                .into_any_element()
            })
            .collect();

        // 立即转成 AnyElement：Rust 2024 的 impl Trait 会捕获 cx 的生命周期，
        // 否则 sidebar 会把 cx 的可变借用一直持到使用处，后面就没法再借 cx 了。
        let sidebar = self
            .render_sidebar(cx, menu_items, sidebar_bg, sidebar_fg, muted, list_hover)
            .into_any_element();
        // 换了视图 / 改了搜索词 / 变了排序：列表回到顶部。
        let sig = self.list_view_signature();
        if self.list_sig.as_ref() != Some(&sig) {
            self.list_sig = Some(sig);
            self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }

        let content = self.render_content(cx).into_any_element();

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(PAGE_BG())
            .child(
                TitleBar::new()
                    .child(app_icon_placeholder(primary))
                    .child(settings_button(foreground, hover_bg, active_bg)),
            )
            .child(
                div()
                    .id("client-area")
                    .flex_1()
                    .w_full()
                    .child(client_panels(sidebar, content)),
            )
            .children(overlays)
            // 点击别处收起右键菜单。菜单项在更内层用 mouse_down 先执行命令，
            // 所以这里即便随后冒泡到也无副作用。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let popovers_open = this.context_menu.is_some()
                        || this.list_context.is_some()
                        || this.scope_open
                        || this.add_open
                        || this.sort_open
                        || this.import_notice.is_some();
                    if popovers_open {
                        this.context_menu = None;
                        this.list_context = None;
                        this.scope_open = false;
                        this.add_open = false;
                        this.sort_open = false;
                        this.import_notice = None;
                        cx.notify();
                    }
                    // 点编辑框以外的地方提交；编辑框自身用 stop_propagation 拦住冒泡。
                    if this.editing.is_some() {
                        this.commit_edit(cx);
                    }
                }),
            )
            // 列宽拖动：row 级手柄按下时记了起点，这里按指针位移实时改宽度。
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let Some(drag) = this.col_drag else {
                    return;
                };
                // 在窗口外松开时收不到 mouse_up，靠按键状态兜底收尾。
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.col_drag = None;
                    cx.notify();
                    return;
                }
                let delta = f32::from(ev.position.x) - f32::from(drag.start_x);
                this.col_widths.set(drag.col, drag.start_width + delta);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.col_drag.take().is_some() {
                    cx.notify();
                }
            }))
    }
}

impl ContentManager {
    fn menu_item(
        &self,
        item: MenuItem,
        cx: &Context<Self>,
        count: usize,
        muted: Hsla,
        accent: Hsla,
        accent_fg: Hsla,
        hover_bg: Hsla,
    ) -> impl IntoElement {
        let selected = self.selected_menu == item && self.selected_folder.is_none();
        div()
            .id(item.id())
            .flex()
            .items_center()
            .gap_2()
            .h(px(36.))
            .px_2()
            .rounded(px(8.))
            .flex_shrink_0()
            .cursor_pointer()
            .text_color(if selected { accent_fg } else { TEXT_GRAY() })
            .when(selected, move |this| this.bg(accent))
            .when(!selected, move |this| this.hover(move |style| style.bg(hover_bg)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected_menu = item;
                this.clear_selection();
                this.view_folder = None;
                cx.notify();
            }))
            .child(Icon::new(item.icon()).small())
            .child(div().text_sm().flex_1().child(item.label()))
            .child(
                div()
                    .text_xs()
                    .text_color(if selected { accent_fg } else { muted })
                    .child(format!("{}", count)),
            )
    }

    /// 顶部菜单各项对应的内容计数：全部 / 收藏 / 最近使用 / 回收站（恒为空）。
    fn menu_count(&self, item: MenuItem) -> usize {
        match item {
            MenuItem::All => self.store.contents.len(),
            MenuItem::Favorites => self.store.contents.values().filter(|c| c.favorite).count(),
            MenuItem::Recent => self.store.contents.values().filter(|c| c.recent).count(),
            MenuItem::Trash => 0,
        }
    }

    /// 侧栏品牌区：主色圆角图标 + 应用名，参考图的左上角 logo。
    fn render_brand(&self, _cx: &Context<Self>) -> impl IntoElement {
        div()
            .id("brand")
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(48.))
            .px_2()
            .pr(px(16. + 8.))
            .mb(px(6.))
            .flex_shrink_0()
            .child(
                div()
                    .size(px(26.))
                    .rounded(px(7.))
                    .bg(PRIMARY())
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(Icon::new(MenuIcon::PenLine).small().text_color(WHITE())),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(TEXT_DARK())
                    .child(APP_NAME),
            )
    }

    fn render_sidebar(
        &self,
        cx: &mut Context<Self>,
        menu_items: Vec<AnyElement>,
        sidebar_bg: Hsla,
        sidebar_fg: Hsla,
        muted: Hsla,
        list_hover: Hsla,
    ) -> impl IntoElement {
        div()
            .id("sidebar")
            .size_full()
            .flex()
            .flex_col()
            .bg(sidebar_bg)
            .text_color(sidebar_fg)
            .border_r_1()
            .border_color(SIDEBAR_LINE())
            // 左侧留白 16px 让内容离边缘透气；右侧不留白，
            // 这样文件夹树的滚动条能贴着侧栏右边界，不再悬在中间。
            .pl(px(16.))
            .pt(px(6.))
            .pb(px(8.))
            .child(self.render_brand(cx))
            .child(
                div()
                .id("sidebar-menu")
                .flex()
                .flex_col()
                .gap(px(4.))
                // 菜单组与下方文件夹组之间的分组分隔。
                .pb(px(10.))
                // 侧栏右侧的留白改为各组自己承担，滚动条才能贴边。
                .pr(px(16.))
                .children(menu_items),
            )
            .child(self.render_folder_header(cx, muted, list_hover))
            .child(self.render_folder_tree(cx, muted, list_hover))
    }

    /// 文件夹分组头：不可点击的标题 + 🔍 / +；搜索打开时输入框占满整行。
    fn render_folder_header(
        &self,
        cx: &mut Context<Self>,
        muted: Hsla,
        list_hover: Hsla,
    ) -> impl IntoElement {
        let header = div()
            .id("folder-header")
            .w_full()
            .flex()
            .items_center()
            .h(px(32.))
            .pl(px(8.))
            .pr(px(24.))
            .mb(px(2.))
            .gap_1();

        if self.search_open {
            // 关闭按钮走 Input 自带的 suffix 插槽：右内边距由输入框自己排版，
            // × 才会稳稳落在圆角框里。之前用绝对定位挂在 header 上，而 header
            // 有 24px 右内边距（给滚动条留的），导致 × 骑在输入框右侧圆角边上、
            // 右半还落到侧栏底色上，看起来像两个没对齐的控件。
            header.child(
                Input::new(&self.search_input).w_full().suffix(
                    div()
                        .id("folder-search-close")
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .text_color(muted)
                        .cursor_pointer()
                        .occlude()
                        .hover(move |s| s.bg(list_hover).text_color(TEXT_DARK()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.search_input.update(cx, |state, icx| {
                                state.set_value("", window, icx);
                            });
                            this.search_open = false;
                            this.search_query.clear();
                            cx.notify();
                        }))
                        .child(Icon::new(MenuIcon::X).xsmall()),
                ),
            )
        } else {
            header
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(muted)
                        .child("文件夹"),
                )
                .child(icon_button(
                    "folder-search-open",
                    MenuIcon::Search,
                    list_hover,
                    cx.listener(|this, _, window, cx| {
                        this.search_input.update(cx, |state, icx| {
                            state.set_value("", window, icx);
                        });
                        this.search_query.clear();
                        this.search_open = true;
                        cx.notify();
                    }),
                ))
                .child(icon_button(
                    "folder-add",
                    MenuIcon::Plus,
                    list_hover,
                    cx.listener(|this, _, window, cx| {
                        let id = this.add_folder();
                        this.start_edit(id, window, cx);
                    }),
                ))
        }
    }

    fn render_folder_tree(
        &self,
        cx: &mut Context<Self>,
        muted: Hsla,
        list_hover: Hsla,
    ) -> impl IntoElement {
        let rows = self
            .store
            .visible_rows(&self.expanded, &self.search_query);
        let count = rows.len();
        let hint = if self.search_query.is_empty() {
            "暂无文件夹，点右上角 + 新建"
        } else {
            "没有匹配的文件夹"
        };
        let handle = self.scroll_handle.clone();

        // 只渲染可见区间；cx.processor 让闭包里仍是 &mut Context<Self>，
        // 所以每行照常能用 cx.listener。
        // 尺寸约束照官方 Tree（flex_grow_1 + size_full）：懒渲染列表没有固有高度，
        // 少了它元素高度为 0，行根本画不出来 —— v6 就是缺这一步。
        let list = uniform_list(
            "folder-rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .map(|ix| {
                        this.render_folder_row(cx, rows[ix].clone(), list_hover)
                            .into_any_element()
                    })
                    .collect::<Vec<AnyElement>>()
            }),
        )
        .track_scroll(&handle)
        .flex_1()
        .size_full();

        div()
            .id("folder-tree")
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .relative()
            // 行只占 16px 留白以内的宽度，右侧那条留给滚动条，
            // 高亮块就不会被滚动条压住，也不会通栏贴到边界。
            .child(div().flex_1().w_full().pr(px(16.)).child(list))
            .when(count == 0, move |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .p_2()
                        .pr(px(24.))
                        .text_xs()
                        .text_color(muted)
                        .child(hint),
                )
            })
            // 虚拟列表负责懒渲染；滚动条自己画一条更细的，贴住侧栏右边界。
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(thin_scrollbar(&handle, "folder-scrollbar")),
            )
    }

    fn render_folder_row(
        &self,
        cx: &mut Context<Self>,
        row: Row,
        list_hover: Hsla,
    ) -> impl IntoElement {
        let id = row.id;
        let selected = self.selected_folder == Some(id);
        let right_clicked = self.context_menu.as_ref().is_some_and(|c| c.folder == id);
        let depth_px = 10. + row.depth as f32 * 16.;
        let expanded = row.expanded;
        let has_children = row.has_children;
        let name = row.name.clone();
        let ghost_label = name.clone();
        let editing_here = self.editing == Some(id);

        let chevron = if has_children {
            div()
                .id(("folder-chevron", id))
                .flex()
                .items_center()
                .justify_center()
                .w(px(16.))
                .h(px(20.))
                .flex_shrink_0()
                .rounded(px(3.))
                .cursor_pointer()
                .hover(move |style| style.bg(list_hover))
                // 行 on_click 只做选中，冒泡上来是幂等的，无需 stop_propagation。
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle(id);
                    cx.notify();
                }))
                .child(Icon::new(if expanded {
                    MenuIcon::ChevronDown
                } else {
                    MenuIcon::ChevronRight
                }).small())
                .into_any_element()
        } else {
            div().w(px(16.)).flex_shrink_0().into_any_element()
        };

        let name_element = if editing_here {
            div()
                .id(("folder-edit", id))
                .flex_1()
                // 拦住冒泡，否则 root 的 left mouse_down 会在点击输入框时立刻提交。
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(Input::new(&self.edit_input).small().w_full())
                .into_any_element()
        } else {
            div()
                .flex_1()
                .text_xs()
                .child(name)
                .into_any_element()
        };

        div()
            .id(("folder-row", id))
            .flex()
            .items_center()
            .w_full()
            .h(px(32.))
            .pl(px(depth_px))
            .pr_2()
            .gap_1()
            .rounded(px(4.))
            .flex_shrink_0()
            .cursor_pointer()
            .when(selected || right_clicked || editing_here, move |this| {
                this.bg(list_hover)
            })
            .hover(move |style| style.bg(list_hover))
            // 拖起这一行时带上 id；拖到别的行上由对方的 on_drop 接住。
            .on_drag(id, move |_, _, _, cx: &mut App| {
                cx.new(|_| DragGhost {
                    label: ghost_label.clone(),
                })
            })
            .on_drop::<FolderId>(cx.listener(move |this, dragged: &FolderId, _, cx| {
                let dragged = *dragged;
                if this.store.move_to(dragged, Some(id)) {
                    let chain = this.store.ancestors(dragged);
                    this.expanded.insert(id);
                    this.expanded.extend(chain);
                }
                cx.notify();
            }))
            // 单击只选中，双击（click_count == 2）才展开。
            // 不用 on_double_click：那个扩展内部会覆盖掉 on_click 监听器。
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if !this.editing.is_some() {
                    this.selected_folder = Some(id);
                    // 只有用户主动点行才切换右侧；新建 / 重命名不走这里。
                    this.view_folder = Some(id);
                    this.context_menu = None;
                    if ev.click_count() == 2 {
                        this.toggle(id);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    // 选中与右键所在行不同时，以右键行为准。
                    this.context_menu = Some(ContextMenuState {
                        folder: id,
                        x: ev.position.x,
                        y: ev.position.y,
                    });
                    cx.notify();
                }),
            )
            .child(chevron)
            .child(Icon::new(MenuIcon::Folder).small())
            .child(name_element)
    }

    fn render_context_menu(
        &self,
        cx: &mut Context<Self>,
        cm: &ContextMenuState,
        popover: Hsla,
        border: Hsla,
        list_hover: Hsla,
    ) -> impl IntoElement {
        let folder = cm.folder;
        let x = cm.x;
        let y = cm.y;

        div()
            .absolute()
            .left(x)
            .top(y)
            .w(px(CONTEXT_MENU_W))
            .p_1()
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(popover)
            .border_1()
            .border_color(border)
            .rounded(px(8.))
            .occlude()
            .child(menu_action(
                "ctx-new-sibling",
                "新建文件夹",
                list_hover,
                cx.listener(move |this, _, window, cx| {
                    let id = this.add_sibling(folder);
                    this.start_edit(id, window, cx);
                }),
            ))
            .child(menu_action(
                "ctx-new-child",
                "创建子文件夹",
                list_hover,
                cx.listener(move |this, _, window, cx| {
                    let id = this.add_child(folder);
                    this.start_edit(id, window, cx);
                }),
            ))
            .child(menu_action(
                "ctx-rename",
                "重命名",
                list_hover,
                cx.listener(move |this, _, window, cx| {
                    this.start_edit(folder, window, cx);
                }),
            ))
            .child(div().h(px(1.)).w_full().bg(border))
            .child(menu_action(
                "ctx-move",
                "移动文件夹…",
                list_hover,
                cx.listener(move |this, _, window, cx| {
                    this.move_input.update(cx, |state, icx| {
                        state.set_value("", window, icx);
                    });
                    this.open_move(folder);
                    cx.notify();
                }),
            ))
            .child(menu_action(
                "ctx-delete",
                "删除文件夹",
                list_hover,
                cx.listener(move |this, _, _, cx| {
                    this.request_delete(folder);
                    cx.notify();
                }),
            ))
    }

    fn render_modal(
        &self,
        cx: &mut Context<Self>,
        modal: &Modal,
        foreground: Hsla,
        border: Hsla,
        popover: Hsla,
        muted: Hsla,
        client_h: Pixels,
    ) -> impl IntoElement {
        let card = div()
            .w(px(420.))
            .max_h(px(620.))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .bg(popover)
            .border_1()
            .border_color(border)
            .rounded(px(10.))
            .text_color(foreground)
            // 点卡片内部不要冒泡到遮罩，否则会顺手把弹窗关掉。
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

        let card = match modal {
            Modal::Move { folder } => {
                let moving = *folder;
                let q = self.move_query.trim().to_lowercase();
                let excluded = self.store.descendants(moving);
                // 当前所在位置：在列表里标一个「当前」，避免误点回原地还以为移动失败。
                let current_parent = self.store.parent(moving);
                let entity = cx.entity();

                let mut rows: Vec<AnyElement> = Vec::new();
                // 根目录：整棵树的落点。
                rows.push(move_target_row(
                    entity.clone(),
                    ElementId::Name("move-target-root".into()),
                    "根目录".to_string(),
                    0,
                    current_parent.is_none(),
                    None,
                ));
                for row in self.store.all_rows() {
                    if row.id == moving || excluded.contains(&row.id) {
                        continue;
                    }
                    if !q.is_empty() && !row.path.to_lowercase().contains(&q) {
                        continue;
                    }
                    rows.push(move_target_row(
                        entity.clone(),
                        ElementId::Name(format!("move-target-{}", row.id).into()),
                        row.name.clone(),
                        row.depth,
                        current_parent == Some(row.id),
                        Some(row.id),
                    ));
                }

                let mut head = div().w_full().flex().items_center().gap_2().child(
                    div()
                        .flex_1()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("移动「{}」到…", self.store.name(moving))),
                );
                head = head.child(icon_button(
                    "move-close",
                    MenuIcon::Close,
                    HOVER_BG(),
                    cx.listener(|this, _, _, cx| {
                        this.modal = None;
                        cx.notify();
                    }),
                ));

                card.child(head)
                    .child(Input::new(&self.move_input).w_full())
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("点击目标文件夹即可移入，无需确认"),
                    )
                    .child(
                        // 目标列表：和左侧文件夹树同一套行样式，超出高度就滚动。
                        div()
                            .id("move-targets")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .relative()
                            .rounded(px(6.))
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("move-targets-scroll")
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.move_scroll)
                                    .children(rows),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(thin_scrollbar(&self.move_scroll, "move-scrollbar")),
                            ),
                    )
            }
            Modal::Delete { folder, count } => {
                let deleting = *folder;
                card.child(div().child("删除文件夹"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format!(
                                "「{}」及其 {} 个子文件夹会整棵子树一起硬删除，子树内共有 {} 项内容。不进回收站。",
                                self.store.name(deleting),
                                self.store.subfolder_count(deleting),
                                count
                            )),
                    )
                    .child(dialog_button(
                        "delete-keep",
                        "仅删除文件夹，保留内容（变为未分类）",
                        cx.listener(move |this, _, _, cx| {
                            this.confirm_delete(deleting, false);
                            cx.notify();
                        }),
                    ))
                    .child(dialog_button(
                        "delete-all",
                        "连同内容一起删除",
                        cx.listener(move |this, _, _, cx| {
                            this.confirm_delete(deleting, true);
                            cx.notify();
                        }),
                    ))
                    .child(dialog_button(
                        "delete-cancel",
                        "取消",
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ))
            }
        };

        div()
            .absolute()
            .top(px(TITLEBAR_H))
            .left(px(0.))
            .w_full()
            .h(client_h)
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(0., 0., 0., 0.35))
            .occlude()
            // 点遮罩空白处直接关掉，移动弹窗没有取消按钮也能退出。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.modal = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, items) = self.view_contents();
        let count = items.len();

        let mut overlays: Vec<AnyElement> = Vec::new();
        if self.scope_open {
            overlays.push(self.render_scope(cx).into_any_element());
        }
        if self.add_open {
            overlays.push(self.render_add_menu(cx).into_any_element());
        }

        div()
            .id("main-content")
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .bg(CONTENT_BG())
            // 面包屑的轻量替代：只有当前视图名 + 条目数，没有层级链接。
            .child(
                div()
                    .id("view-heading")
                    .w_full()
                    .flex()
                    .items_center()
                    .h(px(48.))
                    .px_4()
                    .gap_2()
                    .border_b_1()
                    .border_color(SIDEBAR_LINE())
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(TEXT_DARK())
                            .child(title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(TEXT_MUTED())
                            .child(format!("共 {} 项", count)),
                    )
                    .when(self.import_notice.is_some(), |this| {
                        let msg = self.import_notice.clone().unwrap_or_default();
                        this.child(
                            div()
                                .text_sm()
                                .text_color(PRIMARY())
                                .child(msg),
                        )
                    }),
            )
            .child(self.render_toolbar(cx))
            .child(self.render_list(cx, items))
            .children(overlays)
    }

    /// 工具栏：浅灰无边框圆角搜索框（框内放大镜 + 范围箭头 + 清除）与蓝色「添加」拆分按钮。
    fn render_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let muted = TEXT_MUTED();
        div()
            .id("content-toolbar")
            .w_full()
            .flex()
            .items_center()
            .h(px(52.))
            .px_4()
            .gap_3()
            .border_b_1()
            .border_color(SIDEBAR_LINE())
            .child(
                div()
                    .id("content-search")
                    .flex()
                    .items_center()
                    .h(px(36.))
                    .px_3()
                    .gap_2()
                    .flex_1()
                    .bg(SEARCH_BG())
                    .rounded(px(10.))
                    .child(Icon::new(MenuIcon::Search).small().text_color(muted))
                    .child(
                        Input::new(&self.right_input)
                            .appearance(false)
                            .bordered(false)
                            .flex_1(),
                    )
                    .child(
                        div()
                            .id("scope-toggle")
                            .cursor_pointer()
                            // 用 mouse_down 并拦住冒泡：root 的关闭逻辑在
                            // mouse_down 阶段跑，若用 on_click 会先被关掉再翻回来，
                            // 导致箭头永远只能开、不能关。
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.scope_open = !this.scope_open;
                                    this.add_open = false;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(Icon::new(MenuIcon::ChevronDown).small().text_color(muted)),
                    )
                    .when(!self.right_query.is_empty(), |this| {
                        this.child(
                            div()
                                .id("clear-search")
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.right_input.update(cx, |s, icx| {
                                        s.set_value("", window, icx);
                                    });
                                    this.right_query.clear();
                                    cx.notify();
                                }))
                                .child(Icon::new(MenuIcon::X).small().text_color(muted)),
                        )
                    }),
            )
            .child(
                div()
                    .id("add-split")
                    .flex()
                    .items_center()
                    .h(px(36.))
                    .rounded(px(10.))
                    .bg(PRIMARY())
                    .text_color(WHITE())
                    .cursor_pointer()
                    .child(
                        div()
                            .id("add-main")
                            .flex()
                            .items_center()
                            .h_full()
                            .px_3()
                            .gap_1()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_new_content(window, cx);
                            }))
                            .child(Icon::new(MenuIcon::Plus).small())
                            .child(div().text_sm().child("添加")),
                    )
                    .child(div().w(px(1.)).h(px(18.)).bg(WHITE().opacity(0.35)))
                    .child(
                        div()
                            .id("add-arrow")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h_full()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.add_open = !this.add_open;
                                    this.scope_open = false;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .child(Icon::new(MenuIcon::ChevronDown).small()),
                    ),
            )
    }

    /// 搜索范围浮层：六项可勾选；点一项只切换勾选、不关闭（多选）。
    fn render_scope(&self, cx: &Context<Self>) -> impl IntoElement {
        let list_hover = cx.theme().list_hover;
        div()
            .id("search-scope")
            .absolute()
            .left(px(12.))
            .top(px(108.))
            .w(px(240.))
            .p_1()
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(8.))
            .occlude()
            // 浮层内部点击不冒泡到 root，否则勾选一项就被当成「点了别处」而收起。
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("搜索范围:"),
            )
            .children(SearchField::ALL.iter().enumerate().map(|(ix, field)| {
                // 拷出 Copy 值再 move 进 'static 闭包，别借用 const 数组上的临时引用。
                let f = *field;
                let on = self.search_fields.contains(&f);
                div()
                    .id(("scope-field", ix))
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px_2()
                    .gap_2()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_search_field(f);
                        cx.notify();
                    }))
                    .child(Icon::new(f.icon()).small())
                    .child(div().flex_1().text_xs().child(f.label()))
                    .when(on, |this| this.child(Icon::new(MenuIcon::Check).small()))
                    .into_any_element()
            }))
    }

    /// 添加的两个下拉项；加上主按钮一共三个入口。
    fn render_add_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let list_hover = cx.theme().list_hover;
        div()
            .id("add-menu")
            .absolute()
            .right(px(12.))
            .top(px(108.))
            .w(px(160.))
            .p_1()
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(8.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("add-batch")
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px_2()
                    .gap_2()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_batch_add(window, cx);
                    }))
                    .child(Icon::new(MenuIcon::Layers).small())
                    .child(div().text_xs().child("批量添加")),
            )
            .child(
                div()
                    .id("add-import")
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px_2()
                    .gap_2()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.import_files(cx);
                        cx.notify();
                    }))
                    .child(Icon::new(MenuIcon::FileUp).small())
                    .child(div().text_xs().child("文件导入")),
            )
    }

    /// 视图签名（文件夹 / 搜索词 / 排序）。变了就把列表滚回顶部，
    /// 不必在每个切换视图的入口手动重置。
    fn list_view_signature(&self) -> (Option<FolderId>, String, u8, bool) {
        (
            self.view_folder,
            self.right_query.clone(),
            self.sort_key as u8,
            self.sort_desc,
        )
    }

    /// 右侧列表：固定表头 + 虚拟滚动行。
    /// 只给可视区那十几行建元素，条目再多也不会一次性全渲染。
    fn render_list(
        &self,
        cx: &mut Context<Self>,
        items: Vec<folders::Content>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let count = items.len();
        let handle = self.list_scroll.clone();

        // `cx.processor` 让闭包里拿到的是 `&mut Context<Self>`，行内照常能用
        // cx.listener；`items` 被 move 进来，按索引取用即可。
        let list = uniform_list(
            "content-rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .map(|ix| this.render_list_row(cx, &items[ix]).into_any_element())
                    .collect::<Vec<AnyElement>>()
            }),
        )
        .track_scroll(&handle)
        .flex_1()
        .size_full();

        div()
            .id("content-list")
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .px_3()
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.scope_open || this.add_open || this.list_context.is_some() {
                        this.scope_open = false;
                        this.add_open = false;
                        this.list_context = None;
                        cx.notify();
                    }
                }),
            )
            // 表头留在滚动区外面，滚列表时它不跟着走。
            .child(self.render_list_header(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .child(list)
                    .when(count == 0, move |this| {
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .p_3()
                                .text_xs()
                                .text_color(muted)
                                .child("（没有内容）"),
                        )
                    })
                    // 滚动条画在右侧 12px 内距那条空档里（`-SB_TRACK_W`），
                    // 既贴住内容区右边界，也不会压住行尾的「⋯」和选中底色。
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .right(px(-SB_TRACK_W))
                            .child(thin_scrollbar(&handle, "content-scrollbar")),
                    ),
            )
    }

    /// 列表顶部控制条：最左全选框，中间已选计数，右侧排序列按钮。
    fn render_list_control(
        &self,
        cx: &Context<Self>,
        entity: Entity<ContentManager>,
        selected_count: usize,
    ) -> impl IntoElement {
        let muted = TEXT_MUTED();
        let status = if selected_count == 0 {
            "未选择".to_string()
        } else {
            format!("已选择 {} 项", selected_count)
        };
        div()
            .id("list-control")
            .w_full()
            .flex()
            .items_center()
            .h(px(42.))
            .gap_2()
            .border_b_1()
            .border_color(ROW_BORDER())
            .child(
                div()
                    .w(px(CHECKBOX_COL_W))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .occlude()
                    .child(self.select_all_checkbox(entity)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_xs()
                    .text_color(muted)
                    .child(status),
            )
            .child(self.sort_button(cx))
    }

    /// 排序按钮：显示当前排序字段，点开下拉。
    fn sort_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let muted = TEXT_MUTED();
        div()
            .id("sort-toggle")
            .flex()
            .items_center()
            .h(px(28.))
            .px_2()
            .gap_1()
            .rounded(px(8.))
            .flex_shrink_0()
            .cursor_pointer()
            .bg(cx.theme().secondary)
            .hover(|s| s.bg(HOVER_BG()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sort_open = !this.sort_open;
                    this.scope_open = false;
                    this.add_open = false;
                    this.list_context = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("排序：{}", self.sort_key.label())),
            )
            .child(Icon::new(MenuIcon::ChevronDown).small().text_color(muted))
    }

    /// 排序下拉：列出六个字段，当前字段高亮；点当前字段翻转升降序。
    fn render_sort_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let list_hover = cx.theme().list_hover;
        let arrow = if self.sort_desc {
            MenuIcon::ChevronDown
        } else {
            MenuIcon::ChevronUp
        };
        let mut opts: Vec<AnyElement> = Vec::new();
        for (ix, key) in SortKey::ALL.iter().copied().enumerate() {
            let active = self.sort_key == key;
            opts.push(
                div()
                    .id(("sort-key", ix))
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(active, |this| this.bg(SELECT_BG()))
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.sort_key == key {
                            this.sort_desc = !this.sort_desc;
                        } else {
                            this.sort_key = key;
                            this.sort_desc = key.default_desc();
                        }
                        this.sort_open = false;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(if active { TEXT_DARK() } else { TEXT_GRAY() })
                            .child(key.label()),
                    )
                    .when(active, |this| {
                        this.child(Icon::new(arrow).small().text_color(PRIMARY()))
                    })
                    .into_any_element(),
            );
        }
        div()
            .id("sort-menu")
            .absolute()
            .right(px(12.))
            .top(px(42.))
            .w(px(180.))
            .p_1()
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(10.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .children(opts)
    }

    /// 卡片行：复选框 + 彩色缩略块 + 标题/摘要 + 标签 + 相对时间 + 更多菜单。
    fn render_card_row(&self, cx: &Context<Self>, c: &folders::Content) -> impl IntoElement {
        let id = c.id;
        let owner = c
            .folder
            .map(|f| self.store.name(f).to_string())
            .unwrap_or_else(|| "未分类".to_string());
        let muted = TEXT_MUTED();
        let star_on = STAR_ON();
        let row_hover = HOVER_BG();
        let list_active = SELECT_BG();
        let selected = self.selected_content == Some(id);
        let checked = self.selected_rows.contains(&id);
        let star = if c.favorite {
            MenuIcon::StarFill
        } else {
            MenuIcon::Star
        };
        let star_color = if c.favorite { star_on } else { muted };
        let entity = cx.entity();
        let (thumb_bg, thumb_fg) = tag_palette(tag_index(&c.title));
        let first_char = c
            .title
            .chars()
            .next()
            .map(|ch| ch.to_uppercase().collect::<String>())
            .unwrap_or_else(|| "·".to_string());
        let summary = if c.body.is_empty() {
            format!("位于「{}」", owner)
        } else {
            c.body.clone()
        };

        div()
            .id(("content-card", id))
            .w_full()
            .flex()
            .items_center()
            .h(px(74.))
            .px(px(10.))
            .gap(px(12.))
            .overflow_hidden()
            .border_b_1()
            .border_color(ROW_BORDER())
            .when(selected, move |this| this.bg(list_active))
            .hover(move |s| s.bg(row_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected_content = Some(id);
                this.list_context = None;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.selected_content = Some(id);
                    this.list_context = Some((id, ev.position.x, ev.position.y));
                    this.scope_open = false;
                    this.add_open = false;
                    this.sort_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(CHECKBOX_COL_W))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .occlude()
                    .child(check_box(("row-check", id), checked, move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            if this.selected_rows.contains(&id) {
                                this.selected_rows.remove(&id);
                            } else {
                                this.selected_rows.insert(id);
                            }
                            cx.notify();
                        });
                    })),
            )
            .child(
                div()
                    .w(px(40.))
                    .h(px(40.))
                    .rounded(px(9.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .bg(thumb_bg)
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(thumb_fg)
                            .child(first_char),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(TEXT_DARK())
                                    .text_ellipsis()
                                    .child(c.title.clone()),
                            )
                            .when(c.favorite, |this| {
                                this.child(Icon::new(star).small().text_color(star_color))
                            })
                            .child(self.row_more_button(cx, id)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_xs()
                                    .text_color(muted)
                                    .text_ellipsis()
                                    .child(summary),
                            )
                            .children(
                                c.tags
                                    .iter()
                                    .map(|t| {
                                        let (bg, fg) = tag_palette(tag_index(t));
                                        div()
                                            .flex_shrink_0()
                                            .rounded(px(999.))
                                            .px_1()
                                            .bg(bg)
                                            .text_color(fg)
                                            .text_xs()
                                            .child(t.clone())
                                            .into_any_element()
                                    })
                                    .collect::<Vec<AnyElement>>(),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(folders::format_updated(c.updated_at)),
                            ),
                    ),
            )
    }

    /// 卡片右上角的「更多」：点开与右键相同的菜单。
    fn row_more_button(
        &self,
        cx: &Context<Self>,
        id: folders::ContentId,
    ) -> impl IntoElement {
        let muted = TEXT_MUTED();
        div()
            .id(("row-more", id))
            .flex()
            .items_center()
            .justify_center()
            .w(px(22.))
            .h(px(22.))
            .rounded(px(6.))
            .flex_shrink_0()
            .cursor_pointer()
            .occlude()
            .hover(move |s| s.bg(HOVER_BG()))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position();
                this.selected_content = Some(id);
                this.list_context = Some((id, pos.x, pos.y));
                this.sort_open = false;
                cx.notify();
            }))
            .child(div().text_xs().text_color(muted).child("···"))
    }

    /// 表头最左侧的全选框：当前视图全部勾选时为勾选态（部分为选不显示三态）。
    fn select_all_checkbox(&self, entity: Entity<ContentManager>) -> impl IntoElement {
        let ids = self.current_view_ids();
        let total = ids.len();
        let selected = ids.iter().filter(|id| self.selected_rows.contains(id)).count();
        let checked = total > 0 && selected == total;
        check_box("header-select-all", checked, move |_, _, cx| {
            entity.update(cx, |this, cx| {
                let ids = this.current_view_ids();
                // 已全选 → 全不选；否则补齐为全选。
                let all_selected = !ids.is_empty()
                    && ids.iter().all(|id| this.selected_rows.contains(id));
                if all_selected {
                    for id in ids {
                        this.selected_rows.remove(&id);
                    }
                } else {
                    this.selected_rows.extend(ids);
                }
                cx.notify();
            });
        })
    }

    /// 表头：圆角浅灰卡片（仿参考图），整格都是排序命中区，每列右边缘再压一个拖动条。
    fn render_list_header(&self, cx: &Context<Self>) -> impl IntoElement {
        // 圆角浅灰卡片：与纯白正文区明确区分；一周极淡描边定义轮廓，靠内间距透气。
        let head_bg = cx.theme().table_head;
        let head_border = ROW_BORDER();
        let entity = cx.entity();
        div()
            .id("list-header")
            .w_full()
            .flex()
            .items_center()
            .h(px(LIST_HEADER_HEIGHT))
            .px_3()
            .pr(px(ACTIONS_COL_W))
            .gap_1()
            .overflow_hidden()
            .bg(head_bg)
            .rounded(px(10.))
            .border_1()
            .border_color(head_border)
            .mt(px(6.))
            .mb(px(2.))
            // 最左侧复选框列：全选 / 取消全选当前视图所有行。
            .child(
                div()
                    .w(px(CHECKBOX_COL_W))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .occlude()
                    .child(self.select_all_checkbox(entity)),
            )
            .child(self.header_cell(cx, Col::Title, "标题", STAR_SLOT + 4.))
            .child(self.header_cell(cx, Col::Body, "内容", 0.))
            .child(self.header_cell(cx, Col::Folder, "文件夹", 0.))
            .child(self.header_cell(cx, Col::Tags, "标签", 0.))
            .child(self.header_cell(cx, Col::Note, "备注", 0.))
            .child(self.header_cell(cx, Col::Updated, "更新时间", 0.))
    }

    /// 一个表头单元：宽度即整列宽度，**整格**都是排序命中区（点列名、点空白都行）；
    /// 只有右边缘那 4px 的拖动条被 `occlude` 抢走，用来改列宽。
    fn header_cell(
        &self,
        cx: &Context<Self>,
        col: Col,
        label: &'static str,
        pad_left: f32,
    ) -> AnyElement {
        let head_fg = TEXT_GRAY();
        let active = self.sort_key == col.sort_key();
        let arrow = if self.sort_desc {
            MenuIcon::ChevronDown
        } else {
            MenuIcon::ChevronUp
        };
        // 当前排序列：列名加深、箭头用主蓝，明确指示排序状态（参考图风格）。
        let label_color = if active { TEXT_DARK() } else { head_fg };
        let cell = with_col_width(
            div().relative().h_full().flex().items_center().pl(px(pad_left)).gap_1(),
            self.col_widths,
            col,
        )
        // on_click 需要元素有稳定的 id，否则拿不到 element_state。
        .id(("list-header-cell", col.index()))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_sort(col.sort_key());
            cx.notify();
        }))
        .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(label_color).child(label))
        .when(active, |this| {
            this.child(Icon::new(arrow).small().text_color(PRIMARY()))
        })
        .child(self.col_resizer(cx, col));

        // 「内容」列的宽度由 flex 算出来，渲染完才知道；用一帧 canvas 记下来，
        // 等到拖它的分隔条时才知道该从哪里接着算。canvas 没有 hitbox，不挡点击。
        if col == Col::Body {
            let measured = self.body_measured.clone();
            return cell
                .child(
                    canvas(
                        move |bounds, _, _| measured.set(f32::from(bounds.size.width)),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
                .into_any_element();
        }
        cell.into_any_element()
    }

    /// 列宽拖动条：4px 宽的热点骑在列边界上（左右各 2px），和那条竖线同宽；
    /// 高度只占表头中间一段，不撑满。按下后由 root 的 mouse_move 按位移改宽度，双击复位。
    fn col_resizer(&self, cx: &Context<Self>, col: Col) -> impl IntoElement {
        let border = cx.theme().border;
        let primary = cx.theme().primary;
        let dragging = self.col_drag.is_some_and(|d| d.col == col);
        div()
            .id(("col-resizer", col.index()))
            .absolute()
            .top(px((LIST_HEADER_HEIGHT - COL_RESIZER_HEIGHT) / 2.))
            .right(px(-COL_RESIZER_WIDTH / 2.))
            .h(px(COL_RESIZER_HEIGHT))
            .w(px(COL_RESIZER_WIDTH))
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::ResizeColumn)
            .occlude()
            .when(dragging, move |s| s.bg(primary.opacity(0.18)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    // 别让这次按下被当成本行点击，也别冒泡去收起浮层。
                    window.prevent_default();
                    cx.stop_propagation();
                    if ev.click_count == 2 {
                        this.col_widths.reset(col);
                        this.col_drag = None;
                        cx.notify();
                        return;
                    }
                    // 自适应列要先按实测宽度钉住，否则拖动时 flex 会一直把它拉回去。
                    let start_width = this.col_widths.value_or(col, this.body_measured.get());
                    this.col_widths.set(col, start_width);
                    this.col_drag = Some(ColDrag {
                        col,
                        start_x: ev.position.x,
                        start_width,
                    });
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(1.))
                    .h_full()
                    .rounded(px(1.))
                    .bg(border)
                    .when(dragging, move |s| s.bg(primary)),
            )
    }

    fn render_list_row(&self, cx: &Context<Self>, c: &folders::Content) -> impl IntoElement {
        let id = c.id;
        let owner = c
            .folder
            .map(|f| self.store.name(f).to_string())
            .unwrap_or_else(|| "未分类".to_string());
        let muted = TEXT_MUTED();
        let star_on = STAR_ON();
        let row_hover = HOVER_BG();
        let list_active = SELECT_BG();
        let selected = self.selected_content == Some(id);
        let star = if c.favorite {
            MenuIcon::StarFill
        } else {
            MenuIcon::Star
        };
        let star_color = if c.favorite { star_on } else { muted };
        let entity = cx.entity();

        div()
            .id(("content-row", id))
            .relative()
            .w_full()
            .flex()
            .items_center()
            .h(px(58.))
            .px_3()
            .pr(px(ACTIONS_COL_W))
            .gap_1()
            .overflow_hidden()
            .border_b_1()
            .border_color(ROW_BORDER())
            .when(selected, move |this| this.bg(list_active))
            .hover(move |s| s.bg(row_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                // 单击只选中；双击等「打开详情」确定后再接。
                this.selected_content = Some(id);
                this.list_context = None;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    // 右键同时选中该行，菜单与高亮指向同一行。
                    this.selected_content = Some(id);
                    this.list_context = Some((id, ev.position.x, ev.position.y));
                    this.scope_open = false;
                    this.add_open = false;
                    cx.notify();
                }),
            )
            // 最左侧复选框：勾选该行加入批量选择集合。
            .child(
                div()
                    .w(px(CHECKBOX_COL_W))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .occlude()
                    .child(check_box(
                        ("row-check", id),
                        self.selected_rows.contains(&id),
                        move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                if this.selected_rows.contains(&id) {
                                    this.selected_rows.remove(&id);
                                } else {
                                    this.selected_rows.insert(id);
                                }
                                cx.notify();
                            });
                        },
                    )),
            )
            .child(
                with_col_width(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .overflow_hidden(),
                    self.col_widths,
                    Col::Title,
                )
                .child(
                        // 未收藏也占位，保证所有行的标题起点对齐。
                        div()
                            .id(("favorite", id))
                            .w(px(STAR_SLOT))
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_favorite(id);
                                cx.notify();
                            }))
                            .child(Icon::new(star).small().text_color(star_color)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(TEXT_DARK())
                            .text_ellipsis()
                            .child(c.title.clone()),
                    ),
            )
            .child(
                with_col_width(
                    div()
                        .text_sm()
                        .text_ellipsis()
                        .text_color(muted)
                        .child(c.body.clone()),
                    self.col_widths,
                    Col::Body,
                ),
            )
            .child(
                with_col_width(
                    div()
                        .text_sm()
                        .text_ellipsis()
                        .text_color(muted)
                        .child(owner),
                    self.col_widths,
                    Col::Folder,
                ),
            )
            .child(
                with_col_width(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .overflow_hidden(),
                    self.col_widths,
                    Col::Tags,
                )
                .children(
                    c.tags
                        .iter()
                        .map(|t| {
                            let (bg, fg) = tag_palette(tag_index(t));
                            div()
                                .flex_shrink_0()
                                .rounded(px(999.))
                                .px_1()
                                .py_0()
                                .bg(bg)
                                .text_color(fg)
                                .text_xs()
                                .child(t.clone())
                                .into_any_element()
                        })
                        .collect::<Vec<AnyElement>>(),
                ),
            )
            .child(
                with_col_width(
                    div()
                        .text_sm()
                        .text_ellipsis()
                        .text_color(muted)
                        .child(c.note.clone()),
                    self.col_widths,
                    Col::Note,
                ),
            )
            .child(
                with_col_width(
                    div()
                        .text_xs()
                        .text_ellipsis()
                        .text_color(muted)
                        .child(folders::format_updated(c.updated_at)),
                    self.col_widths,
                    Col::Updated,
                ),
            )
            // 行尾「⋯」：与右键同一份菜单；绝对定位在预留的 28px 里，不占列宽。
            .child(
                div()
                    .absolute()
                    .right(px(6.))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(self.row_more_button(cx, id)),
            )
    }

    /// 列表右键菜单：单项切换 + 收藏当前可见项（批量补充）。
    fn render_list_context(
        &self,
        cx: &Context<Self>,
        id: folders::ContentId,
        x: Pixels,
        y: Pixels,
    ) -> impl IntoElement {
        let is_fav = self.store.contents.get(&id).is_some_and(|c| c.favorite);
        let list_hover = cx.theme().list_hover;
        div()
            .absolute()
            .left(x)
            .top(y)
            .w(px(ROW_MENU_W))
            .p_1()
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(8.))
            .occlude()
            .child(
                div()
                    .id("list-fav-toggle")
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(list_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.toggle_favorite(id);
                            this.list_context = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child(if is_fav { "取消收藏" } else { "加入收藏" }),
                    ),
            )
    }
}

/// 把浮层左上角夹进窗口内：右侧放不下就向左展开，底部放不下就向上展开，
/// 最后再夹一次边界，保证菜单任何情况下都不会被窗口裁掉。
/// 统一的细滚动条：轨道透明，只留一条 4px 滑块（悬停 6px），贴容器右边界。
fn thin_scrollbar(handle: &(impl ScrollbarHandle + Clone), id: &'static str) -> Scrollbar {
    Scrollbar::vertical(handle)
        .id(id)
        .viewport_from_layout()
        .styles(|styles| {
            styles
                .track(|t| t.bg(transparent_black()).width(px(SB_TRACK_W)))
                .track_hover(|t| t.bg(transparent_black()).width(px(SB_TRACK_W)))
                .track_active(|t| t.bg(transparent_black()).width(px(SB_TRACK_W)))
                .thumb(|t| {
                    t.width(px(SB_THUMB_W))
                        .inset(px((SB_TRACK_W - SB_THUMB_W) / 2.))
                        .radius(px(SB_THUMB_W / 2.))
                })
                .thumb_hover(|t| {
                    t.width(px(SB_THUMB_HOVER_W))
                        .inset(px((SB_TRACK_W - SB_THUMB_HOVER_W) / 2.))
                        .radius(px(SB_THUMB_HOVER_W / 2.))
                })
                .thumb_active(|t| {
                    t.width(px(SB_THUMB_HOVER_W))
                        .inset(px((SB_TRACK_W - SB_THUMB_HOVER_W) / 2.))
                        .radius(px(SB_THUMB_HOVER_W / 2.))
                })
        })
}

/// 移动弹窗里的一行「目标文件夹」：行样式对齐左侧文件夹树，
/// 点一下就把当前文件夹移进去（没有二次确认）。
fn move_target_row(
    entity: Entity<ContentManager>,
    id: ElementId,
    label: String,
    depth: usize,
    is_current: bool,
    target: Option<FolderId>,
) -> AnyElement {
    let hover_bg = HOVER_BG();
    div()
        .id(id)
        .flex()
        .items_center()
        .w_full()
        .h(px(32.))
        .pl(px(10. + depth as f32 * 16.))
        .pr(px(10.))
        .gap(px(8.))
        .rounded(px(5.))
        .flex_shrink_0()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            entity.update(cx, |this, cx| {
                this.move_now(target);
                // 关掉弹窗后把鼠标落到左树，避免还悬在已消失的弹层上。
                let _ = window;
                cx.notify();
            });
        })
        .child(Icon::new(MenuIcon::Folder).small().text_color(TEXT_GRAY()))
        .child(
            div()
                .flex_1()
                .text_sm()
                .text_color(TEXT_DARK())
                .text_ellipsis()
                .child(label),
        )
        .when(is_current, |this| {
            this.child(div().text_xs().text_color(TEXT_MUTED()).child("当前"))
        })
        .into_any_element()
}

fn clamp_popup(pos: (Pixels, Pixels), w: f32, h: f32, window: &Window) -> (Pixels, Pixels) {
    let size = window.viewport_size();
    let win_w = f32::from(size.width);
    let win_h = f32::from(size.height);
    let mut x = f32::from(pos.0);
    let mut y = f32::from(pos.1);
    if x + w + 8. > win_w {
        x -= w;
    }
    if y + h + 8. > win_h {
        y -= h;
    }
    (
        px(x.clamp(8., (win_w - w - 8.).max(8.))),
        px(y.clamp(TITLEBAR_H + 8., (win_h - h - 8.).max(TITLEBAR_H + 8.))),
    )
}

/// 统一的复选框：18px 圆角方块，白底 + 淡灰紫描边；选中为主蓝底 + 白色对勾。
fn check_box(
    id: impl Into<ElementId>,
    checked: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(CHECK_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(CHECK_RADIUS))
        .border_1()
        .border_color(if checked { PRIMARY() } else { CHECK_BORDER() })
        .when(checked, |this| this.bg(PRIMARY()))
        .when(!checked, |this| {
            this.bg(WHITE())
                .hover(|this| this.border_color(CHECK_BORDER_HOVER()))
        })
        .cursor_pointer()
        .occlude()
        // 点在框上不要连带选中整行 / 触发表头排序。
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |ev: &ClickEvent, window, cx| {
            cx.stop_propagation();
            on_toggle(ev, window, cx);
        })
        .when(checked, |this| {
            this.child(Icon::new(IconName::Check).xsmall().text_color(WHITE()))
        })
}

fn icon_button(
    id: &'static str,
    icon: MenuIcon,
    hover_bg: Hsla,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(24.))
        .h(px(24.))
        .flex_shrink_0()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        .on_click(handler)
        .child(Icon::new(icon).small())
}

fn menu_action(
    id: &'static str,
    label: &'static str,
    hover_bg: Hsla,
    handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(28.))
        .px_2()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg))
        // 用 mouse_down 执行：外层 root 的 left mouse_down 负责收起菜单，
        // 内层先跑完命令，冒泡上去时菜单已是 None，不会互相抢。
        .on_mouse_down(MouseButton::Left, handler)
        .child(div().text_xs().child(label))
}

fn dialog_button(
    id: &'static str,
    label: &'static str,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(30.))
        .px_2()
        .rounded(px(5.))
        .cursor_pointer()
        .on_click(handler)
        .child(div().text_xs().child(label))
}

fn modal_buttons(
    ok_label: &'static str,
    on_ok: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap_2()
        .w_full()
        .child(dialog_button("modal-cancel", "取消", on_cancel))
        .child(dialog_button("modal-ok", ok_label, on_ok))
}

/// 客户端区域：左侧栏 + 右侧内容区，中间是组件库自带的拖拽分隔条。
fn client_panels(sidebar: AnyElement, content: AnyElement) -> impl IntoElement {
    h_resizable("client-panels")
        .child(
            resizable_panel()
                .size(px(SIDEBAR_DEFAULT_WIDTH))
                .size_range(px(SIDEBAR_MIN_WIDTH)..px(SIDEBAR_MAX_WIDTH))
                .fixed()
                .child(sidebar),
        )
        .child(resizable_panel().child(content))
}

fn app_icon_placeholder(color: Hsla) -> impl IntoElement {
    div()
        .id("app-icon-placeholder")
        .size(px(18.))
        .rounded(px(5.))
        .bg(color)
        .flex_shrink_0()
}

fn settings_button(foreground: Hsla, hover_bg: Hsla, active_bg: Hsla) -> impl IntoElement {
    div()
        .id("settings-button")
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .w(px(SETTINGS_BUTTON_WIDTH))
        .h_full()
        .flex_shrink_0()
        .cursor_pointer()
        .text_color(foreground)
        .hover(move |style| style.bg(hover_bg))
        .active(move |style| style.bg(active_bg))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(|_, _, _| {
            println!("settings clicked");
        })
        .child(Icon::new(IconName::Settings))
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);

            // 统一整套设计变量为参考图（浅灰页面 + 极浅蓝灰侧栏 + 纯白内容 + 蓝主色）
            // 的色板。这样标题栏、输入框、滚动条、右键菜单、聚焦环、图标默认色都自动一致，
            // 不再和我局部的硬编码 RGB 各取一套、出现细微色差与接缝。
            Theme::update(cx, |theme| {
                let c = &mut theme.colors;
                // 页面与表面
                c.background = rgb(0xF0F1F3).into(); // 页面底（gutters）
                c.popover = rgb(0xFFFFFF).into(); // 弹窗 / 卡片 / 内容表面
                c.table = rgb(0xFFFFFF).into();
                c.list = rgb(0xFFFFFF).into();
                c.sidebar = rgb(0xF7F8FA).into(); // 侧栏底
                c.sidebar_border = rgb(0xECEDEF).into();
                // 文字
                c.foreground = rgb(0x1F2329).into();
                c.muted_foreground = rgb(0x8A9099).into();
                c.sidebar_foreground = rgb(0x5A6068).into();
                // 主色
                c.primary = rgb(0x3B6EF5).into();
                c.primary_hover = rgb(0x2F5BE0).into();
                c.primary_foreground = rgb(0xFFFFFF).into();
                c.accent = rgb(0x3B6EF5).into();
                c.ring = rgb(0x3B6EF5).into();
                // 选中 / 悬停
                c.sidebar_accent = rgb(0xE8EEFD).into();
                c.sidebar_accent_foreground = rgb(0x3B6EF5).into();
                c.list_hover = rgb(0xEEF0F3).into();
                c.list_active = rgb(0xE8EEFD).into();
                c.table_head = rgb(0xF5F5F5).into();
                c.table_head_foreground = rgb(0x5A6068).into();
                c.table_hover = rgb(0xEEF0F3).into();
                c.table_active = rgb(0xE8EEFD).into();
                c.table_row_border = rgb(0xEEEEF1).into();
                // 边框 / 输入
                c.border = rgb(0xECEDEF).into();
                // 输入框描边：故意比分隔线深一点。之前是 #FFFFFF，白描边配白底
                // 等于没有边框，输入框全靠灰底勉强分辨；换了焦点环才不会突兀。
                c.input = rgb(0xE4E7EC).into();
                c.secondary = rgb(0xF4F5F7).into();
                c.secondary_hover = rgb(0xEDEFF2).into();
                // 标题栏
                c.title_bar = rgb(0xF7F8FA).into();
                c.title_bar_border = rgb(0xECEDEF).into();
                // 警告 / 星标
                c.warning = rgb(0xF5B72E).into();
                // 滚动条（Base 投影由 sync_base 处理）
                c.scrollbar = rgb(0xF0F1F3).into();
                c.scrollbar_thumb = rgb(0xC9CDD4).into();
                c.scrollbar_thumb_hover = rgb(0xB4B9C2).into();
                // 圆角
                theme.radius = px(8.);
                theme.radius_lg = px(12.);
            });

            let bounds = WindowBounds::centered(
                size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)),
                cx,
            );
            let options = WindowOptions {
                window_bounds: Some(bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    ..TitleBar::title_bar_options()
                }),
                ..TitleBar::window_options()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                // 主窗口是应用的根：它一关，整个程序就退出。
                // 「新建内容」和标签 / 文件夹选择器现在都画在主窗口里，
                // 整个应用只剩这一种 OS 窗口，关掉就全部结束。
                let main_handle = window.window_handle();
                cx.on_window_closed(move |cx, closed| {
                    // 只认主窗口这一种 OS 窗口。
                    if closed == main_handle.window_id() {
                        cx.quit();
                    }
                })
                .detach();
                cx.new(|cx| ContentManager::new(window, cx))
            })
            .expect("Failed to open window");
        });
}

#[cfg(test)]
mod tests {
    use gpui_kit::AssetSource;

    #[test]
    fn column_widths_default_and_clamp() {
        let mut widths = super::ColWidths::default();

        // 「内容」默认自适应：不定宽，交给 flex 撑满整行剩下的空间。
        assert_eq!(widths.get(super::Col::Body), None);
        // 其余列 160 + 88 + 80 + 70 + 76 = 474。
        assert_eq!(widths.total(), 474.);
        for col in super::Col::ALL {
            let w = widths.get(col).unwrap_or(super::COL_BODY_DEFAULT);
            assert!(w >= col.min_width(), "{col:?} 的默认宽度不能低于下限");
        }

        // 往左拖过头按该列下限夹紧，往右拖过头按全局上限夹紧。
        widths.set(super::Col::Tags, -50.);
        assert_eq!(
            widths.get(super::Col::Tags),
            Some(super::Col::Tags.min_width())
        );
        widths.set(super::Col::Title, 5000.);
        assert_eq!(widths.get(super::Col::Title), Some(super::COL_MAX));

        // 拖过「内容」列之后它变成固定宽，不再吃剩余空间。
        widths.set(super::Col::Body, 240.);
        assert_eq!(widths.get(super::Col::Body), Some(240.));
        assert_eq!(widths.value_or(super::Col::Body, 999.), 240.);
        widths.set(super::Col::Body, 1.);
        assert_eq!(
            widths.get(super::Col::Body),
            Some(super::Col::Body.min_width())
        );

        // 双击复位：内容列回到自适应，其它列回到默认宽度。
        widths.reset(super::Col::Body);
        assert_eq!(widths.get(super::Col::Body), None);
        widths.reset(super::Col::Title);
        assert_eq!(
            widths.get(super::Col::Title),
            Some(super::COL_TITLE_DEFAULT)
        );
    }

    #[test]
    fn every_column_is_sortable() {
        // 六列各对应一个排序键，且互不相同——点任意表头都能排到同一列的键。
        let keys: Vec<_> = super::Col::ALL.iter().map(|c| c.sort_key()).collect();
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                assert_ne!(a, b, "两列共用了同一个排序键");
            }
        }
        assert_eq!(keys.len(), 6);
        // 时间列默认新→旧，其余文本列默认 A→Z。
        assert!(super::SortKey::Updated.default_desc());
        for col in super::Col::ALL {
            if col != super::Col::Updated {
                assert!(!col.sort_key().default_desc(), "{col:?} 默认应为升序");
            }
        }
    }

    #[test]
    fn new_content_saves_every_field() {
        let mut store = crate::folders::FolderStore::demo();
        let id = store.add_content_full(
            "周报",
            "本周做了三件事",
            Some(1),
            vec!["工作".to_string(), "周报".to_string()],
            "下周一前发出去",
        );
        let c = store.contents.get(&id).expect("新建的内容要能查到");
        assert_eq!(c.title, "周报");
        assert_eq!(c.body, "本周做了三件事");
        assert_eq!(c.folder, Some(1));
        assert_eq!(c.tags, vec!["工作".to_string(), "周报".to_string()]);
        assert_eq!(c.note, "下周一前发出去");
        assert!(!c.favorite);

        // 标签候选：去重、忽略大小写，且按字典序。
        store.add_content_full("另一条", "", None, vec!["周报".into(), "Alpha".into()], "");
        let pool = store.all_tags();
        assert!(pool.iter().any(|t| t == "工作"));
        assert_eq!(
            pool.iter().filter(|t| t.eq_ignore_ascii_case("周报")).count(),
            1,
            "同名标签只出现一次"
        );
        assert_eq!(pool.first().map(|s| s.as_str()), Some("Alpha"));
    }

    #[test]
    fn menu_icons_are_embedded() {
        let assets = gpui_kit::assets::AllAssets;
        for path in [
            "icons/layout-grid.svg",
            "icons/star.svg",
            "icons/clock.svg",
            "icons/trash.svg",
            // 右侧工具栏与搜索范围浮层用到的图标。
            "icons/search.svg",
            "icons/chevron-down.svg",
            "icons/plus.svg",
            "icons/layers.svg",
            "icons/file-up.svg",
            "icons/star-fill.svg",
            "icons/type.svg",
            "icons/file-text.svg",
            "icons/tag.svg",
            "icons/sticky-note.svg",
            "icons/check.svg",
            "icons/x.svg",
        ] {
            assert!(
                assets.load(path).expect("load icon asset").is_some(),
                "icon asset missing: {path}"
            );
        }
    }

    #[test]
    fn search_fields_are_opt_in_per_column() {
        let store = super::folders::FolderStore::demo();
        let c = store.contents.get(&101).expect("demo content");
        // 每列独立匹配：一个词只会在对应的列命中。
        assert!(super::SearchField::Title.matches(c, &store, "季度"));
        assert!(!super::SearchField::Title.matches(c, &store, "营收"));
        assert!(super::SearchField::Body.matches(c, &store, "营收"));
        assert!(super::SearchField::Folder.matches(c, &store, "项目"));
        assert!(super::SearchField::Tags.matches(c, &store, "财务"));
        assert!(super::SearchField::Note.matches(c, &store, "复核"));
        // 更新时间默认不参与文本匹配，其余五项默认开启。
        assert!(!super::SearchField::Updated.default_on());
        assert_eq!(
            super::SearchField::ALL
                .iter()
                .filter(|f| f.default_on())
                .count(),
            5
        );
    }

    #[test]
    fn updated_time_formats_relative_and_absolute() {
        // 固定基准时间，避免测试结果随运行时刻漂移。
        let now = 1_800_000_000i64;
        let fmt = |ts: i64| super::folders::format_updated_at(ts, now);
        assert_eq!(fmt(now - 30), "刚刚");
        assert_eq!(fmt(now - 5 * 60), "5 分钟前");
        assert_eq!(fmt(now - 3 * 3_600), "3 小时前");
        assert_eq!(fmt(now - 86_400), "昨天");
        // 更早的走日期格式；是否带年份取决于跨没跨年，这里不写死具体年份。
        let recent = fmt(now - 40 * 86_400);
        assert!(
            recent.len() == 5 || recent.len() == 10,
            "unexpected date format: {recent}"
        );
        // 400 天前必然跨年，一定带年份。
        assert_eq!(fmt(now - 400 * 86_400).len(), 10);
    }

    #[test]
    fn delete_can_keep_contents_as_unfiled() {
        let mut store = super::folders::FolderStore::demo();
        let count = store.contents_in_subtree(2).len();
        assert!(count > 0);
        store.delete(2, false);
        assert!(!store.folders.contains_key(&2));
        assert!(!store.folders.contains_key(&3));
        assert!(
            store
                .contents
                .values()
                .any(|c| c.title == "季度报告" && c.folder.is_none())
        );
    }

    #[test]
    fn delete_removes_whole_subtree() {
        let mut store = super::folders::FolderStore::demo();
        assert_eq!(store.subfolder_count(1), 3);
        store.delete(1, true);
        // 整棵子树（含所有层级的子文件夹）都不在了。
        for id in [1, 2, 3, 4] {
            assert!(!store.folders.contains_key(&id), "folder {id} should be gone");
        }
        // 其它根及其内容不受影响。
        assert!(store.folders.contains_key(&5));
        assert!(store.contents.contains_key(&104));
        assert!(!store.contents.contains_key(&101));
    }

    #[test]
    fn demo_tree_projects_rows() {
        let store = super::folders::FolderStore::demo();
        let mut expanded = std::collections::HashSet::new();
        expanded.insert(1);
        expanded.insert(2);
        let rows = store.visible_rows(&expanded, "");
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0].name, "工作");
        assert!(rows.iter().any(|r| r.name == "设计稿" && r.depth == 2));
        // 搜索会强制展开命中项的祖先链，即使父节点是折叠的。
        let hits = store.visible_rows(&expanded, "照片");
        assert!(hits.iter().any(|r| r.name == "照片"));
        assert!(hits.iter().any(|r| r.name == "个人"));
    }

    #[test]
    fn rename_ignores_blank_names() {
        let mut store = super::folders::FolderStore::demo();
        store.rename(2, "新名字");
        assert_eq!(store.name(2), "新名字");
        store.rename(2, "   ");
        assert_eq!(store.name(2), "新名字");
    }

    #[test]
    fn move_rejects_own_subtree() {
        let mut store = super::folders::FolderStore::demo();
        assert!(!store.move_to(1, Some(3)));
        assert!(!store.move_to(1, Some(1)));
        assert!(store.move_to(3, None));
        assert_eq!(store.parent(3), None);
    }
}
