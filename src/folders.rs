//! 文件夹树的领域模型：扁平表 + 命令，纯内存，不含 UI。
//!
//! 用 `id / parent` 扁平表而不是嵌套结构，是为了让「移动」「硬删除子树」
//! 都只改动几条记录，也避免不限层级时递归序列化栈溢出。

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub type FolderId = u64;
pub type ContentId = u64;

/// 当前 Unix 时间戳（秒）。存时间戳而不是格式化字符串，
/// 这样排序、筛选、改显示格式都不用动数据。
pub fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 把时间戳显示成人类可读的样子：刚刚 / N 分钟前 / N 小时前 / 昨天 / MM-DD / YYYY-MM-DD。
/// 按**本地日历日**判断「昨天」，而不是按 24 小时差，否则凌晨会把前晚看成昨天。
pub fn format_updated_at(ts: i64, now: i64) -> String {
    let diff = (now - ts).max(0);
    if diff < 60 {
        return "刚刚".to_string();
    }
    let today = now.div_euclid(86_400);
    let day = ts.div_euclid(86_400);
    if today == day {
        return if diff < 3_600 {
            format!("{} 分钟前", diff / 60)
        } else {
            format!("{} 小时前", diff / 3_600)
        };
    }
    if today - day == 1 {
        return "昨天".to_string();
    }
    let (y, m, d) = civil_from_days(day);
    let (this_year, _, _) = civil_from_days(today);
    if y == this_year {
        format!("{m:02}-{d:02}")
    } else {
        format!("{y}-{m:02}-{d:02}")
    }
}

pub fn format_updated(ts: i64) -> String {
    format_updated_at(ts, now_ts())
}

/// 纪元天数 → (年, 月, 日)，Howard Hinnant 的 civil_from_days。
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 }.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[derive(Clone)]
pub struct Folder {
    pub id: FolderId,
    pub parent: Option<FolderId>,
    pub name: String,
    pub order: usize,
}

#[derive(Clone)]
pub struct Content {
    pub id: ContentId,
    pub title: String,
    pub body: String,
    pub folder: Option<FolderId>,
    pub tags: Vec<String>,
    pub note: String,
    /// Unix 秒。显示用 `format_updated`。
    pub updated_at: i64,
    pub favorite: bool,
    pub recent: bool,
}

/// 投影出来的一行（树展平后的结果），供虚拟/普通列表渲染。
#[derive(Clone)]
pub struct Row {
    pub id: FolderId,
    pub name: String,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
    pub path: String,
}

pub struct FolderStore {
    pub folders: HashMap<FolderId, Folder>,
    pub contents: HashMap<ContentId, Content>,
    next_folder: FolderId,
    next_content: ContentId,
    name_seq: usize,
}

impl FolderStore {
    /// 演示数据：有嵌套、有空文件夹、有未分类内容。
    pub fn demo() -> Self {
        let mut s = Self {
            folders: HashMap::new(),
            contents: HashMap::new(),
            next_folder: 1,
            next_content: 1,
            name_seq: 1,
        };
        for (id, parent, name, order) in [
            (1, None, "工作", 0),
            (2, Some(1), "项目 A", 0),
            (3, Some(2), "设计稿", 0),
            (4, Some(1), "项目 B", 1),
            (5, None, "个人", 1),
            (6, Some(5), "照片", 0),
            (7, None, "归档", 2),
        ] {
            s.folders.insert(
                id,
                Folder {
                    id,
                    parent,
                    name: name.to_string(),
                    order,
                },
            );
        }
        s.next_folder = 8;

        let now = now_ts();
        let demo_contents = [
            Content {
                id: 101,
                title: "季度报告".into(),
                body: "Q3 营收与渠道分析".into(),
                folder: Some(2),
                tags: vec!["财务".into()],
                note: "待复核".into(),
                updated_at: now - 2 * 3_600,
                favorite: true,
                recent: true,
            },
            Content {
                id: 102,
                title: "Logo v2".into(),
                body: "新版标识与用色规范".into(),
                folder: Some(3),
                tags: vec!["设计".into()],
                note: String::new(),
                updated_at: now - 86_400,
                favorite: false,
                recent: true,
            },
            Content {
                id: 103,
                title: "会议纪要".into(),
                body: "周会决议与待办".into(),
                folder: Some(4),
                tags: vec!["会议".into()],
                note: "已同步".into(),
                updated_at: now - 2 * 86_400,
                favorite: false,
                recent: false,
            },
            Content {
                id: 104,
                title: "旅行清单".into(),
                body: "证件、行程与预订".into(),
                folder: Some(6),
                tags: vec!["生活".into()],
                note: String::new(),
                updated_at: now - 9 * 86_400,
                favorite: true,
                recent: false,
            },
            Content {
                id: 105,
                title: "未归档笔记".into(),
                body: "随手记的想法".into(),
                folder: None,
                tags: vec![],
                note: "待整理".into(),
                updated_at: now - 17 * 86_400,
                favorite: false,
                recent: false,
            },
            Content {
                id: 106,
                title: "截图 2026".into(),
                body: "界面走查截图".into(),
                folder: Some(3),
                tags: vec!["设计".into(), "走查".into()],
                note: String::new(),
                updated_at: now - 25 * 86_400,
                favorite: false,
                recent: true,
            },
            Content {
                id: 107,
                title: "报销单".into(),
                body: "差旅费用明细".into(),
                folder: Some(2),
                tags: vec!["财务".into()],
                note: "已提交".into(),
                updated_at: now - 37 * 86_400,
                favorite: false,
                recent: false,
            },
        ];
        for c in demo_contents {
            s.contents.insert(c.id, c);
        }
        s.next_content = 108;
        s
    }

    /// 添加入口的占位实现：造一条新内容，方便看到交互效果。
    pub fn add_content(&mut self, title: impl Into<String>, folder: Option<FolderId>) -> ContentId {
        self.add_content_full(title, "", folder, Vec::new(), "")
    }

    /// 新建内容窗口保存时用：五个字段都给全。
    pub fn add_content_full(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        folder: Option<FolderId>,
        tags: Vec<String>,
        note: impl Into<String>,
    ) -> ContentId {
        let id = self.next_content;
        self.next_content += 1;
        self.contents.insert(
            id,
            Content {
                id,
                title: title.into(),
                body: body.into(),
                folder,
                tags,
                note: note.into(),
                updated_at: now_ts(),
                favorite: false,
                recent: true,
            },
        );
        id
    }

    /// 现有全部标签（去重、按字典序），给「标签创建/选择」当候选项。
    pub fn all_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = self
            .contents
            .values()
            .flat_map(|c| c.tags.iter().cloned())
            .collect();
        tags.sort_by_key(|t| t.to_lowercase());
        tags.dedup_by_key(|t| t.to_lowercase());
        tags
    }

    pub fn children(&self, parent: Option<FolderId>) -> Vec<FolderId> {
        let mut v: Vec<(usize, FolderId)> = self
            .folders
            .values()
            .filter(|f| f.parent == parent)
            .map(|f| (f.order, f.id))
            .collect();
        v.sort();
        v.into_iter().map(|(_, id)| id).collect()
    }

    pub fn has_children(&self, id: FolderId) -> bool {
        self.folders
            .values()
            .any(|f| f.parent == Some(id))
    }

    pub fn name(&self, id: FolderId) -> &str {
        self.folders.get(&id).map(|f| f.name.as_str()).unwrap_or("?")
    }

    pub fn parent(&self, id: FolderId) -> Option<FolderId> {
        self.folders.get(&id).and_then(|f| f.parent)
    }

    /// 从父到根的祖先链。
    pub fn ancestors(&self, id: FolderId) -> Vec<FolderId> {
        let mut out = Vec::new();
        let mut cur = self.parent(id);
        let mut guard = 0;
        while let Some(p) = cur {
            out.push(p);
            cur = self.parent(p);
            guard += 1;
            if guard > 10_000 {
                break;
            }
        }
        out
    }

    /// 所有后代（不含自身）。
    pub fn descendants(&self, id: FolderId) -> HashSet<FolderId> {
        let mut out = HashSet::new();
        let mut stack = self.children(Some(id));
        while let Some(c) = stack.pop() {
            if out.insert(c) {
                stack.extend(self.children(Some(c)));
            }
        }
        out
    }

    pub fn is_descendant(&self, id: FolderId, ancestor: FolderId) -> bool {
        self.descendants(ancestor).contains(&id)
    }

    pub fn path(&self, id: FolderId) -> String {
        let mut parts = vec![self.name(id).to_string()];
        for a in self.ancestors(id) {
            parts.push(self.name(a).to_string());
        }
        parts.reverse();
        parts.join(" / ")
    }

    fn subtree(&self, id: FolderId) -> HashSet<FolderId> {
        let mut set = self.descendants(id);
        set.insert(id);
        set
    }

    /// 该文件夹整棵子树里的内容数量（删除时用来决定是否弹二选一）。
    pub fn contents_in_subtree(&self, id: FolderId) -> Vec<ContentId> {
        let set = self.subtree(id);
        self.contents
            .values()
            .filter(|c| c.folder.is_some_and(|f| set.contains(&f)))
            .map(|c| c.id)
            .collect()
    }

    /// 按当前展开态展平成可见行；搜索时强制展开所有命中项的祖先链。
    pub fn visible_rows(&self, expanded: &HashSet<FolderId>, query: &str) -> Vec<Row> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            let mut rows = Vec::new();
            self.walk(None, 0, expanded, None, &mut rows);
            return rows;
        }

        let matches: HashSet<FolderId> = self
            .folders
            .values()
            .filter(|f| f.name.to_lowercase().contains(&q))
            .map(|f| f.id)
            .collect();

        let mut keep = matches;
        let ids: Vec<FolderId> = keep.iter().copied().collect();
        for m in ids {
            for a in self.ancestors(m) {
                keep.insert(a);
            }
        }

        let mut rows = Vec::new();
        self.walk(None, 0, &keep, Some(&keep), &mut rows);
        rows
    }

    /// 全量展平，用于移动弹窗的目标列表（不看折叠态）。
    pub fn all_rows(&self) -> Vec<Row> {
        let all: HashSet<FolderId> = self.folders.keys().copied().collect();
        let mut rows = Vec::new();
        self.walk(None, 0, &all, None, &mut rows);
        rows
    }

    fn walk(
        &self,
        parent: Option<FolderId>,
        depth: usize,
        expanded: &HashSet<FolderId>,
        keep: Option<&HashSet<FolderId>>,
        out: &mut Vec<Row>,
    ) {
        for id in self.children(parent) {
            if keep.is_some_and(|k| !k.contains(&id)) {
                continue;
            }
            let is_open = expanded.contains(&id) || keep.is_some();
            out.push(Row {
                id,
                name: self.name(id).to_string(),
                depth,
                has_children: self.has_children(id),
                expanded: is_open,
                path: self.path(id),
            });
            if is_open && depth < 10_000 {
                self.walk(Some(id), depth + 1, expanded, keep, out);
            }
        }
    }

    fn create(&mut self, parent: Option<FolderId>) -> FolderId {
        let id = self.next_folder;
        self.next_folder += 1;
        let order = self.children(parent).len();
        let name = format!("新建文件夹 {}", self.name_seq);
        self.name_seq += 1;
        self.folders.insert(
            id,
            Folder {
                id,
                parent,
                name,
                order,
            },
        );
        id
    }

    /// 与基准节点同级；基准为空则建在根。
    pub fn create_sibling(&mut self, base: Option<FolderId>) -> FolderId {
        let parent = base.and_then(|b| self.folders.get(&b).and_then(|f| f.parent));
        self.create(parent)
    }

    pub fn create_child(&mut self, parent: FolderId) -> FolderId {
        self.create(Some(parent))
    }

    pub fn rename(&mut self, id: FolderId, name: impl Into<String>) {
        let name = name.into();
        if !name.trim().is_empty() {
            if let Some(f) = self.folders.get_mut(&id) {
                f.name = name;
            }
        }
    }

    /// 整棵子树里的子文件夹数量（删除确认文案用）。
    pub fn subfolder_count(&self, id: FolderId) -> usize {
        self.descendants(id).len()
    }

    /// 目标为 None 表示移到根。禁止移到自身或自己的后代，避免成环。
    pub fn move_to(&mut self, id: FolderId, target: Option<FolderId>) -> bool {
        if let Some(t) = target {
            if t == id || self.is_descendant(t, id) || !self.folders.contains_key(&t) {
                return false;
            }
        }
        if let Some(f) = self.folders.get_mut(&id) {
            f.parent = target;
            true
        } else {
            false
        }
    }

    /// 硬删除整棵子树。delete_contents = false 时内容解除归属变为未分类。
    pub fn delete(&mut self, id: FolderId, delete_contents: bool) {
        let set = self.subtree(id);
        let affected: Vec<ContentId> = self
            .contents
            .values()
            .filter(|c| c.folder.is_some_and(|f| set.contains(&f)))
            .map(|c| c.id)
            .collect();

        for cid in affected {
            if delete_contents {
                self.contents.remove(&cid);
            } else if let Some(c) = self.contents.get_mut(&cid) {
                c.folder = None;
            }
        }
        for fid in set {
            self.folders.remove(&fid);
        }
    }
}
