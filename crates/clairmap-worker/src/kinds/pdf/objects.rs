//! 文档对象的走查（ADR-0038 D84 第 4、5、7 点）：动作与外部引用、附件、表单域。只经引擎门面的只读视图取数，不碰 hayro。
//!
//! - **动作**（只识别，绝不执行或访问，PRS-005、红线 3）：目录的 `OpenAction`、`AA` 与 `Names/JavaScript`，页面的 `AA`，
//!   注释（含链接注释、表单控件）的 `A` / `AA`，表单域的 `AA`，书签（`Outlines`）的 `A`，以及各动作的 `Next` 链。
//!   `URI` → `pdf_uri`；`Launch` → `pdf_launch`；`GoToR`、`GoToE`、`SubmitForm`、`ImportData`、`JavaScript`、`Rendition`
//!   → `other`，目标写成 `类型:目标`；目标是 UNC（`\\`、`//` 开头）或 `file:` 的一律记 `unc_path`。JavaScript 另把脚本的前
//!   [`SCRIPT_MAX_BYTES`] 字节交给调用方出 `code` 块（相同的脚本只出一次）。
//! - **附件**：`Names/EmbeddedFiles` 名称树与 `FileAttachment` 注释里的文件规格（`EF` 下的 `UF` / `F` 流）；同一个流只算一次。
//! - **表单域**：`AcroForm/Fields` 的域树，终端域的值（`V`）带完全限定名（父名与本名用 `.` 连）；控件的 `F` 标志有隐藏
//!   （第 2 位）或不显示（第 6 位）的，算隐藏。XFA 表单不读。
//!
//! 走查按对象号防环，整份文档至多访问 [`MAX_NODES`] 个节点，名称树与域树至多 [`MAX_TREE_DEPTH`] 层。

use std::collections::HashSet;

use clairmap_contracts::ir::ExternalRefKind;

use super::engine::{DictRef, Document, StreamRef, Value};
use super::strings::{file_name, text_string};

/// JavaScript 至多取这么多字节进 `code` 块（D84 第 4 点）。
pub(crate) const SCRIPT_MAX_BYTES: usize = 4 << 10;
/// 至多收这么多段不同的脚本。
const MAX_SCRIPTS: usize = 1_024;
/// 整份文档至多访问这么多个对象节点。
const MAX_NODES: usize = 200_000;
/// 名称树、域树、书签树至多这么多层。
const MAX_TREE_DEPTH: usize = 32;
/// 至多收这么多个表单域。
const MAX_FIELDS: usize = 50_000;
/// 至多收这么多个附件。
const MAX_ATTACHMENTS: usize = 10_000;
/// 注释标志：隐藏。
const ANNOT_HIDDEN: i64 = 1 << 1;
/// 注释标志：不显示。
const ANNOT_NO_VIEW: i64 = 1 << 5;

/// 一个外部引用。
pub(crate) struct FoundRef {
    pub(crate) kind: ExternalRefKind,
    pub(crate) target: String,
}

/// 一段 JavaScript（前 [`SCRIPT_MAX_BYTES`] 字节）。不实现 `Debug`。
pub(crate) struct Script {
    pub(crate) code: String,
    pub(crate) page: Option<u32>,
}

/// 一个附件。
pub(crate) struct Attachment<'d> {
    /// 文件名（展示形式）。
    pub(crate) name: String,
    pub(crate) stream: StreamRef<'d>,
    /// 文件规格 `Params/ModDate`（Unix 毫秒）。
    pub(crate) modified: Option<i64>,
    pub(crate) page: Option<u32>,
}

/// 一个表单域的值。
pub(crate) struct Field {
    pub(crate) key: String,
    pub(crate) value: String,
    pub(crate) hidden: bool,
    pub(crate) page: Option<u32>,
}

/// 走查的结果。
#[derive(Default)]
pub(crate) struct Found<'d> {
    pub(crate) refs: Vec<FoundRef>,
    pub(crate) scripts: Vec<Script>,
    pub(crate) attachments: Vec<Attachment<'d>>,
    pub(crate) fields: Vec<Field>,
    /// 走查碰到了节点数或层数上限，后面的没看。
    pub(crate) truncated: bool,
}

/// 走查器。
struct Walker<'d> {
    doc: &'d Document,
    found: Found<'d>,
    /// 已走过的字典：（用途，字典身份）。同一个字典可以既是注释又是表单域，按用途分开记。
    visited: HashSet<(Visit, u64)>,
    nodes: usize,
    script_seen: HashSet<String>,
    attachment_seen: HashSet<(u32, i32)>,
}

/// 走查整份文档：`pages` 是要看的页数（前多少页；超过页数上限的页不看）。
pub(crate) fn walk(doc: &Document, pages: usize) -> Found<'_> {
    let mut walker = Walker {
        doc,
        found: Found::default(),
        visited: HashSet::new(),
        nodes: 0,
        script_seen: HashSet::new(),
        attachment_seen: HashSet::new(),
    };
    if let Some(catalog) = doc.catalog() {
        walker.catalog(&catalog);
    }
    for index in 0..pages {
        if let Some(page) = doc.page_dict(index) {
            let number = u32::try_from(index + 1).ok();
            walker.page(&page, number);
        }
    }
    if let Some(catalog) = doc.catalog()
        && let Some(form) = catalog.dict("AcroForm")
        && let Some(fields) = form.array("Fields")
    {
        for field in fields.iter() {
            if let Value::Dict(field) = field {
                walker.field(&field, "", 0);
            }
        }
    }
    walker.found
}

/// 走对象图时一个字典的用途（防环与去重按用途分开）。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Visit {
    Annot,
    Action,
    Node,
    Outline,
    Field,
}

impl<'d> Walker<'d> {
    /// 记一次访问；超过节点上限时返回 `false`。
    fn budget(&mut self) -> bool {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            self.found.truncated = true;
            return false;
        }
        true
    }

    /// 间接对象只看一次。
    fn first_visit(&mut self, visit: Visit, dict: &DictRef<'_>) -> bool {
        self.visited.insert((visit, dict.identity()))
    }

    fn catalog(&mut self, catalog: &DictRef<'d>) {
        if let Some(Value::Dict(action)) = catalog.get("OpenAction") {
            self.action(&action, None, 0);
        }
        if let Some(triggers) = catalog.dict("AA") {
            self.triggers(&triggers, None);
        }
        if let Some(names) = catalog.dict("Names") {
            if let Some(tree) = names.dict("JavaScript") {
                let mut entries = Vec::new();
                self.name_tree(&tree, 0, &mut entries);
                for (_, value) in entries {
                    if let Value::Dict(action) = value {
                        self.action(&action, None, 0);
                    }
                }
            }
            if let Some(tree) = names.dict("EmbeddedFiles") {
                let mut entries = Vec::new();
                self.name_tree(&tree, 0, &mut entries);
                for (key, value) in entries {
                    if let Value::Dict(spec) = value {
                        self.file_spec_attachment(&spec, Some(&key), None);
                    }
                }
            }
        }
        if let Some(outlines) = catalog.dict("Outlines") {
            self.outlines(&outlines);
        }
    }

    fn page(&mut self, page: &DictRef<'d>, number: Option<u32>) {
        if let Some(triggers) = page.dict("AA") {
            self.triggers(&triggers, number);
        }
        let Some(annots) = page.array("Annots") else {
            return;
        };
        for annot in annots.iter() {
            let Value::Dict(annot) = annot else {
                continue;
            };
            if !self.budget() {
                return;
            }
            if !self.first_visit(Visit::Annot, &annot) {
                continue;
            }
            if let Some(Value::Dict(action)) = annot.get("A") {
                self.action(&action, number, 0);
            }
            if let Some(triggers) = annot.dict("AA") {
                self.triggers(&triggers, number);
            }
            if annot.name("Subtype").as_deref() == Some("FileAttachment")
                && let Some(Value::Dict(spec)) = annot.get("FS")
            {
                self.file_spec_attachment(&spec, None, number);
            }
        }
    }

    /// 附加动作字典（`AA`）：每个值是一个动作。
    fn triggers(&mut self, triggers: &DictRef<'d>, page: Option<u32>) {
        for key in triggers.keys() {
            if let Some(Value::Dict(action)) = triggers.get(&key) {
                self.action(&action, page, 0);
            }
        }
    }

    fn action(&mut self, action: &DictRef<'d>, page: Option<u32>, depth: usize) {
        if depth > MAX_TREE_DEPTH {
            self.found.truncated = true;
            return;
        }
        if !self.budget() || !self.first_visit(Visit::Action, action) {
            return;
        }
        let kind = action.name("S").unwrap_or_default();
        match kind.as_str() {
            "URI" => {
                if let Some(uri) = action.string("URI") {
                    let target = text_string(&uri);
                    let kind = if is_unc(&target) {
                        ExternalRefKind::UncPath
                    } else {
                        ExternalRefKind::PdfUri
                    };
                    self.push_ref(kind, target);
                }
            }
            "Launch" => {
                let target = action
                    .get("F")
                    .and_then(|spec| file_spec_name(&spec))
                    .or_else(|| {
                        action
                            .dict("Win")
                            .and_then(|win| win.string("F"))
                            .map(|name| file_name(&name))
                    })
                    .unwrap_or_default();
                let kind = if is_unc(&target) {
                    ExternalRefKind::UncPath
                } else {
                    ExternalRefKind::PdfLaunch
                };
                self.push_ref(kind, target);
            }
            "GoToR" | "GoToE" | "SubmitForm" | "ImportData" => {
                let file = action.get("F").and_then(|spec| file_spec_name(&spec));
                match file {
                    Some(file) if is_unc(&file) => {
                        self.push_ref(ExternalRefKind::UncPath, file);
                    }
                    Some(file) => {
                        self.push_ref(ExternalRefKind::Other, format!("{kind}:{file}"));
                    }
                    None => self.push_ref(ExternalRefKind::Other, kind.clone()),
                }
            }
            "JavaScript" => {
                self.script(action, page);
            }
            "Rendition" => {
                let file = action
                    .dict("R")
                    .and_then(|rendition| rendition.dict("C"))
                    .and_then(|clip| clip.get("D"))
                    .and_then(|spec| file_spec_name(&spec));
                match file {
                    Some(file) if is_unc(&file) => {
                        self.push_ref(ExternalRefKind::UncPath, file);
                    }
                    Some(file) => {
                        self.push_ref(ExternalRefKind::Other, format!("Rendition:{file}"));
                    }
                    None => self.push_ref(ExternalRefKind::Other, "Rendition".into()),
                }
                if action.contains("JS") {
                    self.script(action, page);
                }
            }
            _ => {}
        }
        match action.get("Next") {
            Some(Value::Dict(next)) => self.action(&next, page, depth + 1),
            Some(Value::Array(list)) => {
                for next in list.iter() {
                    if let Value::Dict(next) = next {
                        self.action(&next, page, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    /// `JS`（字符串或流）的前 4 KiB；外部引用记一条 `other` 的 `JavaScript`。
    fn script(&mut self, action: &DictRef<'d>, page: Option<u32>) {
        let raw = match action.get("JS") {
            Some(Value::Str(bytes)) => Some(bytes),
            Some(Value::Stream(stream)) => stream.decoded().ok(),
            _ => None,
        };
        self.push_ref(ExternalRefKind::Other, "JavaScript".into());
        let Some(raw) = raw else {
            return;
        };
        let text = text_string(&raw);
        let mut cut = text.len().min(SCRIPT_MAX_BYTES);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        let code = text[..cut].to_string();
        if code.trim().is_empty()
            || self.found.scripts.len() >= MAX_SCRIPTS
            || !self.script_seen.insert(code.clone())
        {
            return;
        }
        self.found.scripts.push(Script { code, page });
    }

    fn push_ref(&mut self, kind: ExternalRefKind, target: String) {
        let target = target.trim().to_string();
        if target.is_empty() {
            return;
        }
        if self
            .found
            .refs
            .iter()
            .any(|known| known.kind == kind && known.target == target)
        {
            return;
        }
        self.found.refs.push(FoundRef { kind, target });
    }

    /// 名称树：`(键的原始字节, 值)`，按树的顺序。
    fn name_tree(&mut self, node: &DictRef<'d>, depth: usize, out: &mut Vec<(Vec<u8>, Value<'d>)>) {
        if depth > MAX_TREE_DEPTH {
            self.found.truncated = true;
            return;
        }
        if !self.budget() || !self.first_visit(Visit::Node, node) {
            return;
        }
        if let Some(names) = node.array("Names") {
            let mut key: Option<Vec<u8>> = None;
            for item in names.iter() {
                match (key.take(), item) {
                    (None, Value::Str(name)) => key = Some(name),
                    (Some(name), value) => out.push((name, value)),
                    (None, _) => {}
                }
            }
        }
        if let Some(kids) = node.array("Kids") {
            for kid in kids.iter() {
                if let Value::Dict(kid) = kid {
                    self.name_tree(&kid, depth + 1, out);
                }
            }
        }
    }

    /// 书签树：每项的 `A`（`First` / `Next` 链，按对象号防环）。
    fn outlines(&mut self, root: &DictRef<'d>) {
        let mut stack: Vec<(DictRef<'d>, usize)> = Vec::new();
        if let Some(first) = root.dict("First") {
            stack.push((first, 0));
        }
        while let Some((item, depth)) = stack.pop() {
            if !self.budget() {
                return;
            }
            if !self.first_visit(Visit::Outline, &item) {
                continue;
            }
            if let Some(Value::Dict(action)) = item.get("A") {
                self.action(&action, None, 0);
            }
            if let Some(next) = item.dict("Next") {
                stack.push((next, depth));
            }
            if let Some(child) = item.dict("First") {
                if depth < MAX_TREE_DEPTH {
                    stack.push((child, depth + 1));
                } else {
                    self.found.truncated = true;
                }
            }
        }
    }

    /// 文件规格里的附件（`EF` 下的 `UF` / `F` 流）。`key` 是名称树的键（文件规格没有文件名时用它）。
    fn file_spec_attachment(&mut self, spec: &DictRef<'d>, key: Option<&[u8]>, page: Option<u32>) {
        if !self.budget() {
            return;
        }
        let Some(embedded) = spec.dict("EF") else {
            return;
        };
        let Some(stream) = embedded.stream("UF").or_else(|| embedded.stream("F")) else {
            return;
        };
        if !self.attachment_seen.insert(stream.id()) {
            return;
        }
        if self.found.attachments.len() >= MAX_ATTACHMENTS {
            self.found.truncated = true;
            return;
        }
        let name = file_spec_name(&Value::Dict(spec.clone()))
            .or_else(|| key.map(text_string))
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("attachment-{}", self.found.attachments.len() + 1));
        let modified = stream
            .dict()
            .dict("Params")
            .and_then(|params| params.string("ModDate"))
            .and_then(|date| super::meta::pdf_date_ms(&text_string(&date)));
        self.found.attachments.push(Attachment {
            name,
            stream,
            modified,
            page,
        });
    }

    /// 表单域树。`prefix` 是父域的完全限定名。
    fn field(&mut self, field: &DictRef<'d>, prefix: &str, depth: usize) {
        if depth > MAX_TREE_DEPTH || self.found.fields.len() >= MAX_FIELDS {
            self.found.truncated = true;
            return;
        }
        if !self.budget() || !self.first_visit(Visit::Field, field) {
            return;
        }
        let partial = field.string("T").map(|name| text_string(&name));
        let key = match (&partial, prefix.is_empty()) {
            (Some(name), true) => name.clone(),
            (Some(name), false) => format!("{prefix}.{name}"),
            (None, _) => prefix.to_string(),
        };
        let doc = self.doc;
        let page_of =
            |widget: &DictRef<'_>| widget.dict("P").and_then(|page| doc.page_number_of(&page));
        let mut page = page_of(field);
        if let Some(triggers) = field.dict("AA") {
            self.triggers(&triggers, page);
        }
        // 子项：有名字的是子域，没名字的是本域的控件。
        let mut widgets_hidden: Option<bool> = None;
        let mut child_fields = Vec::new();
        if let Some(kids) = field.array("Kids") {
            for kid in kids.iter() {
                let Value::Dict(kid) = kid else {
                    continue;
                };
                if kid.contains("T") {
                    child_fields.push(kid);
                } else {
                    let hidden = annotation_hidden(&kid);
                    widgets_hidden = Some(widgets_hidden.unwrap_or(true) && hidden);
                    if page.is_none() {
                        page = page_of(&kid);
                    }
                }
            }
        }
        for child in child_fields {
            self.field(&child, &key, depth + 1);
        }
        let hidden = annotation_hidden(field) || widgets_hidden == Some(true);
        let value = match field.get("V") {
            Some(value) => field_value(&value),
            None => None,
        };
        if let Some(value) = value.filter(|value| !value.trim().is_empty())
            && !key.is_empty()
        {
            self.found.fields.push(Field {
                key,
                value,
                hidden,
                page,
            });
        }
    }
}

/// 注释（控件）的 `F` 标志里有隐藏或不显示。
fn annotation_hidden(annot: &DictRef<'_>) -> bool {
    annot
        .int("F")
        .is_some_and(|flags| flags & (ANNOT_HIDDEN | ANNOT_NO_VIEW) != 0)
}

/// 表单域的值：字符串、名字、数字，或它们的数组（多选列表，用 `, ` 连接）；富文本流取解出的文字。
fn field_value(value: &Value<'_>) -> Option<String> {
    match value {
        Value::Str(bytes) => Some(text_string(bytes)),
        Value::Name(name) => Some(name.clone()),
        Value::Int(number) => Some(number.to_string()),
        Value::Real(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Array(items) => {
            let parts: Vec<String> = items
                .iter()
                .take(1_024)
                .filter_map(|item| field_value(&item))
                .collect();
            (!parts.is_empty()).then(|| parts.join(", "))
        }
        Value::Stream(stream) => stream.decoded().ok().map(|bytes| text_string(&bytes)),
        Value::Null | Value::Dict(_) => None,
    }
}

/// 文件规格的文件名：字符串本身，或字典的 `UF`、`F`、`Unix`、`DOS`、`Mac`（URL 形式的文件规格同样在 `F` 里）。
fn file_spec_name(spec: &Value<'_>) -> Option<String> {
    match spec {
        Value::Str(bytes) => Some(file_name(bytes)),
        Value::Dict(dict) => ["UF", "F", "Unix", "DOS", "Mac"]
            .iter()
            .find_map(|key| dict.string(key))
            .map(|bytes| file_name(&bytes)),
        _ => None,
    }
    .filter(|name| !name.trim().is_empty())
}

/// UNC 路径（`\\server\share`、`//server/share`）或 `file:` 地址。
pub(crate) fn is_unc(target: &str) -> bool {
    let target = target.trim();
    target.starts_with("\\\\")
        || target.starts_with("//")
        || target
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-005（UNC 与 file: 的目标一律按 unc_path 记）
    #[test]
    fn prs_005_unc_and_file_targets_are_recognized() {
        assert!(is_unc("\\\\server\\share\\a.exe"));
        assert!(is_unc("//server/share"));
        assert!(is_unc("FILE:///C:/x"));
        assert!(is_unc(" file://host/x"));
        assert!(!is_unc("https://example.com/"));
        assert!(!is_unc("calc.exe"));
    }
}
