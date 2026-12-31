//! 从保留的出处回溯导入位置，同一容器的每个位置都可带出它的成员。

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
};

use crate::infra::db::{Query, SqlError};

use super::store;

pub(super) const WALK_LIMIT: usize = 250_000;

#[derive(Default)]
struct DocumentOrigins {
    origins: Vec<store::PlaceOrigin>,
    branch: Cell<Option<Walk>>,
    count: Cell<Option<u64>>,
}

#[derive(Default)]
pub(crate) struct ImportPlaceIndex {
    documents: HashMap<String, DocumentOrigins>,
    // 导出换页时丢掉本页出处，保留已达到上限的资料及其直接出处数。
    limited: RefCell<HashMap<String, u64>>,
}

impl ImportPlaceIndex {
    #[cfg(test)]
    pub(crate) fn file_places_fixture(
        document: &str,
        paths: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut index = Self::default();
        index
            .documents
            .entry(document.into())
            .or_default()
            .origins
            .extend(paths.into_iter().map(|path| store::PlaceOrigin {
                filename: None,
                path: Some(path),
                parent: None,
                at_root: true,
            }));
        index
    }

    pub(crate) fn load<'a>(
        view: &Query<'_>,
        documents: impl IntoIterator<Item = &'a str>,
        with_paths: bool,
    ) -> Result<Self, SqlError> {
        let mut index = Self::default();
        index.reload(view, documents, with_paths)?;
        Ok(index)
    }

    pub(crate) fn reload<'a>(
        &mut self,
        view: &Query<'_>,
        documents: impl IntoIterator<Item = &'a str>,
        with_paths: bool,
    ) -> Result<(), SqlError> {
        self.documents.clear();
        let mut documents: Vec<_> = documents.into_iter().collect();
        documents.sort_unstable();
        documents.dedup();
        if documents.is_empty() {
            return Ok(());
        }
        for (document, origin) in store::place_origins(view, &documents, with_paths)? {
            self.documents
                .entry(document)
                .or_default()
                .origins
                .push(origin);
        }
        Ok(())
    }

    pub(crate) fn filename(&self, document: &str) -> &str {
        self.documents
            .get(document)
            .and_then(|node| node.origins.first())
            .and_then(|origin| origin.filename.as_deref())
            .unwrap_or_default()
    }

    /// 返回处数与未核全标记。达到上限时，只报能直接从出处读到的下界。
    pub(crate) fn count(&self, document: &str) -> (u64, bool) {
        let Some(node) = self.documents.get(document) else {
            return (0, false);
        };
        if let Some(count) = node
            .count
            .get()
            .or_else(|| node.branch.get().map(|w| w.places))
        {
            return (count, false);
        }
        if let Some(&lower) = self.limited.borrow().get(document) {
            return (lower, true);
        }
        if let Some(count) = self.count_walk(document, node) {
            node.count.set(Some(count));
            return (count, false);
        }
        let lower = node
            .origins
            .iter()
            .take(WALK_LIMIT)
            .filter(|origin| origin.at_root)
            .count() as u64;
        self.limited.borrow_mut().insert(document.to_owned(), lower);
        (lower, true)
    }

    fn count_walk(&self, document: &str, node: &DocumentOrigins) -> Option<u64> {
        if node.origins.len() > WALK_LIMIT {
            return None;
        }
        if node.origins.iter().all(|origin| origin.parent.is_none()) {
            return Some(node.origins.iter().filter(|origin| origin.at_root).count() as u64);
        }
        let mut budget = WALK_LIMIT;
        let mut active = HashSet::from([document]);
        let mut stack = vec![CountFrame::new(document, node)];
        loop {
            let frame = stack.last_mut().expect("有待处理的容器");
            if let Some(origin) = frame.origins.next() {
                budget = budget.checked_sub(1)?;
                frame.walk.add(Walk {
                    places: u64::from(origin.at_root),
                    steps: 1,
                })?;
                if let Some(parent) = origin.parent.as_deref() {
                    if active.contains(parent) {
                        frame.acyclic = false;
                    } else if let Some(node) = self.documents.get(parent) {
                        if let Some(walk) = node.branch.get() {
                            frame.walk.add(walk)?;
                        } else {
                            active.insert(parent);
                            stack.push(CountFrame::new(parent, node));
                        }
                    }
                }
            } else {
                let done = stack.pop().expect("完成一层容器");
                active.remove(done.document);
                // 走到环时，此支的结果依赖来路，不能拿去给另一条链计数。
                if done.acyclic {
                    done.node.branch.set(Some(done.walk));
                }
                let Some(next) = stack.last_mut() else {
                    return Some(done.walk.places);
                };
                next.walk.add(done.walk)?;
                next.acyclic &= done.acyclic;
            }
        }
    }

    pub(crate) fn paths(&self, document: &str, offset: u64, limit: usize) -> Vec<String> {
        self.paths_from(document, offset).take(limit).collect()
    }

    pub(crate) fn paths_from<'a>(
        &'a self,
        document: &'a str,
        offset: u64,
    ) -> impl Iterator<Item = String> + 'a {
        let (_, direct_only) = self.count(document);
        let mut budget = WALK_LIMIT;
        let mut active = HashSet::new();
        let mut stack = Vec::new();
        if let Some(node) = self.documents.get(document) {
            stack.push(PathFrame {
                document,
                origins: node.origins.iter(),
                member: None,
            });
        }
        let mut offset = offset;
        std::iter::from_fn(move || {
            while let Some(frame) = stack.last_mut() {
                let Some(origin) = frame.origins.next() else {
                    active.remove(frame.document);
                    stack.pop();
                    continue;
                };
                budget = budget.checked_sub(1)?;
                if direct_only && !origin.at_root {
                    continue;
                }
                let Some(path) = origin.path.as_deref() else {
                    continue;
                };
                if let Some(parent) = origin.parent.as_deref() {
                    if parent == document || active.contains(parent) {
                        continue;
                    }
                    let Some(node) = self.documents.get(parent) else {
                        continue;
                    };
                    // 只有对任意来路都成立的计数才用来跳过整支。
                    if let Some(walk) = node.branch.get()
                        && offset >= walk.places
                    {
                        offset -= walk.places;
                        continue;
                    }
                    active.insert(parent);
                    stack.push(PathFrame {
                        document: parent,
                        origins: node.origins.iter(),
                        member: Some(path),
                    });
                } else if offset > 0 {
                    offset -= 1;
                } else {
                    let mut path = path.to_owned();
                    for member in stack.iter().rev().filter_map(|frame| frame.member) {
                        path.push_str(" › ");
                        path.push_str(member);
                    }
                    return Some(path);
                }
            }
            None
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Walk {
    places: u64,
    // 也给顺序列路径计入展开后的工作量，避免计数复用掩盖重复遍历。
    steps: usize,
}

impl Walk {
    fn add(&mut self, other: Self) -> Option<()> {
        self.places = self.places.checked_add(other.places)?;
        self.steps += other.steps;
        (self.steps <= WALK_LIMIT).then_some(())
    }
}

struct CountFrame<'a> {
    document: &'a str,
    node: &'a DocumentOrigins,
    origins: std::slice::Iter<'a, store::PlaceOrigin>,
    walk: Walk,
    acyclic: bool,
}

impl<'a> CountFrame<'a> {
    fn new(document: &'a str, node: &'a DocumentOrigins) -> Self {
        Self {
            document,
            node,
            origins: node.origins.iter(),
            walk: Walk::default(),
            acyclic: true,
        }
    }
}

struct PathFrame<'a> {
    document: &'a str,
    origins: std::slice::Iter<'a, store::PlaceOrigin>,
    member: Option<&'a str>,
}

#[test]
fn ing_009_place_walk_bounds_shared_branches_with_a_member_cycle() {
    let mut index = ImportPlaceIndex::default();
    for layer in 0..=20 {
        let id = layer.to_string();
        let mut origins = vec![store::PlaceOrigin {
            path: Some(format!("/{id}.zip")),
            parent: None,
            at_root: true,
            filename: None,
        }];
        origins.extend((0..10).map(|_| store::PlaceOrigin {
            path: Some("member".into()),
            parent: Some((layer + 1).min(20).to_string()),
            at_root: false,
            filename: None,
        }));
        index.documents.insert(
            id,
            DocumentOrigins {
                origins,
                ..Default::default()
            },
        );
    }
    assert_eq!(index.count("0"), (1, true));
    assert_eq!(index.paths("0", 0, 10_001), ["/0.zip"]);
    assert!(index.paths("0", 1, 1).is_empty());
    assert_eq!(index.limited.borrow().get("0"), Some(&1));
    assert!(
        Walk {
            places: u64::MAX,
            steps: 1
        }
        .add(Walk {
            places: 1,
            steps: 1
        })
        .is_none()
    );
}
