//! 用现有表格坐标识别字段。先看每个表区的有限前缀，之后逐行验证，不从备注或值文本找标签。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::ir::{
    BlockKind, FieldPathSegment, FieldRecord, FieldStructure, TextOrigin,
};
use clairmap_contracts::ontology::EntityType;

use super::confidence::{Shape, Signals};
use super::matching::bind_group_id;
use super::session::FedBlock;

const START_ROWS: usize = 8;
const HEADER_DEPTH: usize = 3;
const PROBE_ROWS: usize = START_ROWS + HEADER_DEPTH + 1;
const MAX_CELLS: usize = 1024;
const MAX_BYTES: usize = 256 << 10;
const MAX_SAMPLES: u8 = 8;

pub(super) const RECORD_GROUP: &str = "_record_group";
pub(super) const RECORD_ROLE: &str = "_record_role";
pub(super) const RECORD_LABEL: &str = "_record_label_block";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Label {
    Host,
    Ip,
    Domain,
    Url,
    Service,
    Port,
    Account,
    Password,
    AccessKeyId,
    AccessKeySecret,
    Person,
    Department,
    Organization,
    System,
    Phone,
    Email,
    IdCard,
    Order,
    Note,
    Date,
    Index,
}

impl Label {
    fn spelling(text: &str) -> Option<String> {
        if text.len() > 96 || text.contains(['\r', '\n']) {
            return None;
        }
        Some(
            text.trim()
                .trim_end_matches([':', '：'])
                .trim_end()
                .chars()
                .map(|ch| match ch {
                    '\u{ff01}'..='\u{ff5e}' => {
                        char::from_u32(u32::from(ch) - 0xfee0).expect("全角 ASCII")
                    }
                    _ => ch,
                })
                .map(|ch| ch.to_ascii_lowercase())
                .collect(),
        )
    }

    fn of(spelling: &str) -> Option<Self> {
        Some(match spelling {
            "主机" | "主机名" | "服务器名" | "设备名" | "hostname" | "host name" | "host_name"
            | "host" | "computername" => Self::Host,
            "ip" | "ip地址" | "ip 地址" | "ipv4" | "ipv6" | "ip_address" => Self::Ip,
            "域名" | "domain" | "fqdn" => Self::Domain,
            "url" | "登录地址" | "控制台地址" | "服务地址" | "登录入口" => {
                Self::Url
            }
            "服务端点" | "service_endpoint" | "service" => Self::Service,
            "端口" | "端口号" | "服务端口" | "port" | "service_port" | "listen_port" => {
                Self::Port
            }
            "账号" | "帐号" | "用户名" | "登录账号" | "登录名" | "管理账号" | "管理员账号"
            | "维护账号" | "默认账号" | "数据库账号" | "应用账号" | "临时账号" | "username"
            | "user name" | "user_name" | "samaccountname" | "user" | "account" | "login" => {
                Self::Account
            }
            "密码" | "口令" | "当前口令" | "管理口令" | "初始口令" | "初始密码" | "默认口令"
            | "默认密码" | "登录口令" | "登录密码" | "数据库口令" | "数据库密码" | "password"
            | "passwd" | "pwd" | "passphrase" => Self::Password,
            "accesskey id" | "access key id" | "access_key_id" | "accesskeyid" => Self::AccessKeyId,
            "accesskey secret" | "access key secret" | "access_key_secret" | "accesskeysecret"
            | "secret access key" => Self::AccessKeySecret,
            "姓名" | "联系人" | "负责人" | "经办人" | "申请人" | "审核人" | "客户经理" | "签字"
            | "签名" | "displayname" | "contact_person" => Self::Person,
            "部门" | "所属部门" | "责任部门" | "department" => Self::Department,
            "单位名称" | "申请单位" | "接收单位" | "合作单位" | "建设单位" | "使用单位"
            | "所属单位" | "供应商" | "组织机构名称" | "organization" => {
                Self::Organization
            }
            "系统名称" | "业务系统" | "信息系统" | "所属系统" | "system_name" => {
                Self::System
            }
            "电话" | "手机号" | "手机" | "手机号码" | "联系电话" | "联系方式" | "mobile"
            | "phone" => Self::Phone,
            "邮箱" | "电子邮箱" | "邮件地址" | "email" | "mail" => Self::Email,
            "身份证号" | "身份证号码" | "证件号码" | "证件号" | "id_card" => {
                Self::IdCard
            }
            "编号" | "单号" | "订单号" | "流水号" | "柜员号" | "order_id" => {
                Self::Order
            }
            "备注" | "说明" | "备注说明" | "用途" | "note" | "notes" | "description"
            | "comment" => Self::Note,
            "日期" | "时间" | "修改日期" | "上次修改" | "date" | "time" => Self::Date,
            "序号" | "编号序号" | "index" => Self::Index,
            _ => return None,
        })
    }

    fn key(self) -> Option<&'static str> {
        Some(match self {
            Self::Host => "hostname",
            Self::Ip => "ip",
            Self::Domain => "domain",
            Self::Url => "url",
            Self::Service => "service",
            Self::Port => "port",
            Self::Account => "username",
            Self::Password => "口令",
            Self::AccessKeyId => "access_key_id",
            Self::AccessKeySecret => "access_key_secret",
            Self::Person => "姓名",
            Self::Department => "部门",
            Self::Organization => "单位名称",
            Self::System => "系统名称",
            Self::Phone => "phone",
            Self::Email => "email",
            Self::IdCard => "id_card",
            Self::Order | Self::Note | Self::Date | Self::Index => return None,
        })
    }

    fn role(self, kind: EntityType) -> Option<&'static str> {
        use EntityType as E;
        Some(match (self, kind) {
            (Self::Host, E::Host) => "host",
            (Self::Host, E::Ip) => "ip",
            (Self::Ip, E::Ip) => "ip",
            (Self::Domain, E::Domain) => "domain",
            (Self::Url, E::Url) => "url",
            (Self::Service, E::Service) => "service",
            (Self::Port, E::Service) => "port",
            (Self::Account, E::Account) => "account",
            (Self::Password, E::Credential) => "credential",
            (Self::Password, E::PasswordHash) => "password_hash",
            (Self::AccessKeyId, E::AccessKey) => "access_key_id",
            (Self::AccessKeySecret, E::AccessKey) => "access_key_secret",
            (Self::Person, E::Person) => "person",
            (Self::Department, E::Department) => "department",
            (Self::Organization, E::Organization) => "organization",
            (Self::System, E::BusinessSystem) => "system",
            (Self::Phone, E::Phone) => "phone",
            (Self::Email, E::Email) => "email",
            (Self::IdCard, E::IdCard) => "id_card",
            _ => return None,
        })
    }

    fn shape(self, value: &str) -> Shape {
        let value = value.trim();
        match self {
            Self::Password => Shape::password(value),
            Self::Account => Shape::account(value),
            Self::System => Shape::system(value),
            Self::Person => Shape::person(value),
            _ => Shape::Unknown,
        }
    }

    fn exact(self, spelling: &str) -> bool {
        self.key() == Some(spelling)
            || matches!(
                (self, spelling),
                (Self::Host, "主机名")
                    | (Self::Account, "账号" | "用户名")
                    | (Self::Password, "密码" | "password")
                    | (Self::System, "业务系统")
                    | (Self::Ip, "ip地址")
                    | (Self::Domain, "域名")
            )
    }
}

/// 词表已识别的表头（含备注等不产出实体的标签）保留确定性解释。
pub(super) fn known_header(text: &str) -> bool {
    Label::spelling(text)
        .as_deref()
        .and_then(Label::of)
        .is_some()
}

pub(super) fn access_header_type(text: &str) -> Option<clairmap_contracts::ontology::EntityType> {
    use clairmap_contracts::ontology::EntityType as E;
    Some(match Label::of(&Label::spelling(text)?)? {
        Label::Host => E::Host,
        Label::Account => E::Account,
        Label::Password => E::Credential,
        _ => return None,
    })
}

#[derive(Clone)]
struct Header {
    label: Label,
    block_id: String,
    spelling: String,
    path: Option<String>,
}

pub(super) struct Field {
    header: Header,
    pub group: String,
    pub signals: Signals,
}

/// 配置字段拥有显式的记录起点和键的分段。
pub(super) struct ConfigField {
    pub record: FieldRecord,
    pub group: String,
    keys: Vec<String>,
    label: Option<(Label, bool)>,
    relation_role: Option<ConfigRelationRole>,
}

#[derive(Clone, Copy)]
enum ConfigRelationRole {
    Listener,
    Upstream,
    WxPayMerchant,
}

impl ConfigRelationRole {
    fn of(field: &FieldStructure, label: &str) -> Option<Self> {
        // 渠道来自真实路径分段或完整结构键。字面键中的点不能冒充父级。
        let provider = field.path.iter().rev().nth(1);
        let wxpay = matches!(provider,
            Some(FieldPathSegment::Key { name } | FieldPathSegment::Element { name, .. })
                if name.eq_ignore_ascii_case("wxpay") || name.eq_ignore_ascii_case("wechatpay"));
        match label.to_ascii_lowercase().as_str() {
            "listener" => Some(Self::Listener),
            "proxy_pass" => Some(Self::Upstream),
            "wxpay_mch_id" | "wxpay_mchid" | "wechatpay_mch_id" | "wechatpay_mchid" => {
                Some(Self::WxPayMerchant)
            }
            "mch_id" | "mchid" if wxpay => Some(Self::WxPayMerchant),
            _ => None,
        }
    }

    fn role(self, kind: EntityType) -> Option<&'static str> {
        use EntityType as E;
        match (self, kind) {
            (Self::Listener, E::Ip | E::Service | E::Domain | E::Url) => Some("proxy_listener"),
            (Self::Upstream, E::Ip | E::Service | E::Domain | E::Url) => Some("proxy_upstream"),
            (Self::WxPayMerchant, E::AppId) => Some("wxpay_merchant"),
            _ => None,
        }
    }
}

impl ConfigField {
    pub fn new(field: &FieldStructure, legacy_key: &str, doc: &str) -> Self {
        let mut keys = Vec::new();
        let push = |keys: &mut Vec<String>, key: &str| {
            if !key.is_empty() && !keys.iter().any(|existing| existing == key) {
                keys.push(key.to_owned());
            }
        };
        let label = field
            .field_label()
            .filter(|key| !key.contains(['.', '[', ']', '/', ':', '\\', '@']));
        let declared = label.and_then(Label::spelling).and_then(|spelling| {
            let label = Label::of(&spelling).or_else(|| {
                Some(match spelling.as_str() {
                    "defaultusername" | "defaultaccount" | "localadminuser" | "login_user"
                    | "sasl_user" | "ops_user" | "if_user" | "test_user" | "gw_admin_user"
                    | "admin_user" => Label::Account,
                    "admin_pass" | "ops_pass" | "if_pass" | "defaultpassword"
                    | "admin_password" => Label::Password,
                    "pinnedhost" | "server_name" => Label::Host,
                    _ => return None,
                })
            })?;
            Some((label, label.exact(&spelling)))
        });
        if field.label.is_some()
            && let Some(label) = label
        {
            push(&mut keys, label);
        }
        if let Some(path) = field.rule_path() {
            push(&mut keys, &path);
            if field.label.is_none() {
                push(&mut keys, legacy_key);
            }
        }
        if let Some(label) = label {
            push(&mut keys, label);
        }
        if let Some((label, _)) = declared
            && let Some(alias) = label.key()
        {
            push(&mut keys, alias);
        }
        let relation_role = label.and_then(|label| ConfigRelationRole::of(field, label));
        if matches!(relation_role, Some(ConfigRelationRole::WxPayMerchant)) {
            push(&mut keys, "wxpay_mch_id");
        }
        Self {
            record: field.record,
            group: bind_group_id(
                doc,
                None,
                &format!("config:{:?}:{}", field.record.kind, field.record.start),
            ),
            keys,
            label: declared,
            relation_role,
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.keys.iter().map(String::as_str)
    }

    pub fn role(&self, kind: EntityType) -> Option<&'static str> {
        self.relation_role
            .and_then(|role| role.role(kind))
            .or_else(|| self.label?.0.role(kind))
    }

    pub fn signals(&self, value: &str) -> Option<Signals> {
        let (label, exact) = self.label?;
        Some(Signals {
            exact,
            shape: label.shape(value),
            column: 0.0,
            paired: false,
            sheet: false,
            hidden: false,
        })
    }
}

impl Field {
    pub(super) fn key(&self) -> Option<&'static str> {
        self.header.label.key()
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &str> {
        self.key().into_iter().flat_map(|alias| {
            [
                self.header.path.as_deref(),
                Some(self.header.spelling.as_str()),
                Some(alias),
            ]
            .into_iter()
            .flatten()
        })
    }

    pub(super) fn evidence(&self, kind: EntityType) -> Option<[(&'static str, &str); 3]> {
        Some([
            (RECORD_GROUP, &self.group),
            (RECORD_ROLE, self.header.label.role(kind)?),
            (RECORD_LABEL, &self.header.block_id),
        ])
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    row: u32,
    column: u32,
}

impl Position {
    fn of(block: &FedBlock) -> Option<Self> {
        let BlockKind::TableCell { row, column, .. } = block.kind else {
            return None;
        };
        Some(Self { row, column })
    }
}

fn span(block: &FedBlock) -> (u32, u32) {
    match block.kind {
        BlockKind::TableCell {
            row_span, col_span, ..
        } => (row_span, col_span),
        _ => (0, 0),
    }
}

fn label(block: &FedBlock) -> Option<Label> {
    if block.origin != TextOrigin::Native {
        return None;
    }
    Label::spelling(&block.text).and_then(|spelling| Label::of(&spelling))
}

fn header(block: &FedBlock) -> Option<Header> {
    if block.origin != TextOrigin::Native {
        return None;
    }
    let spelling = Label::spelling(&block.text)?;
    Some(Header {
        label: Label::of(&spelling)?,
        block_id: block.block_id.clone(),
        spelling,
        path: None,
    })
}

fn row_of(block: &FedBlock) -> u32 {
    Position::of(block).expect("表格研究只收集格").row
}

fn col_of(block: &FedBlock) -> u32 {
    Position::of(block).expect("表格研究只收集格").column
}

fn nonempty_native_cells(row: &[FedBlock]) -> impl Iterator<Item = &FedBlock> {
    row.iter()
        .filter(|cell| cell.origin == TextOrigin::Native && !cell.text.trim().is_empty())
}

fn unique_headers<'a>(
    headers: impl Iterator<Item = (u32, &'a FedBlock)>,
) -> Option<BTreeMap<u32, Header>> {
    let mut keys = BTreeSet::new();
    let mut result = BTreeMap::new();
    for (index, cell) in headers {
        if let Some(header) = header(cell) {
            keys.insert(header.label);
            if result.insert(index, header).is_some() {
                return None;
            }
        }
    }
    (keys.len() >= 2 && keys.iter().any(|label| label.key().is_some())).then_some(result)
}

fn row_headers(row: &[FedBlock]) -> Option<BTreeMap<u32, Header>> {
    unique_headers(
        nonempty_native_cells(row)
            .filter(|cell| span(cell) == (1, 1))
            .map(|cell| (col_of(cell), cell)),
    )
}

fn supports_row(row: &[FedBlock], fields: &BTreeMap<u32, Header>) -> bool {
    nonempty_native_cells(row)
        .filter(|cell| {
            fields.contains_key(&col_of(cell)) && label(cell).is_none() && span(cell) == (1, 1)
        })
        .take(2)
        .count()
        == 2
}

fn title_row(row: &[FedBlock]) -> bool {
    let mut cells = nonempty_native_cells(row);
    cells.next().is_none_or(|cell| label(cell).is_none()) && cells.next().is_none()
}

fn plausible_form_tag(text: &str) -> bool {
    let Some(spelling) = Label::spelling(text) else {
        return false;
    };
    let has_mark = text.trim_end().ends_with([':', '：'])
        || spelling
            .chars()
            .any(|ch| matches!(ch, '\u{3400}'..='\u{9fff}'));
    has_mark
        && spelling
            .chars()
            .all(|ch| ch.is_alphabetic() || matches!(ch, ' ' | '/'))
}

enum Layout {
    Rows {
        boundary: u32,
        fields: BTreeMap<u32, Header>,
    },
    Columns {
        boundary: u32,
        fields: BTreeMap<u32, Header>,
        records: BTreeSet<u32>,
    },
    Form {
        boundary: u32,
        fields: BTreeMap<u32, Header>,
    },
    Unknown,
}

impl Layout {
    fn horizontal(rows: &[&[FedBlock]]) -> Option<Self> {
        let first = rows
            .iter()
            .take(START_ROWS)
            .position(|row| !title_row(row))?;
        let start = row_of(&rows[first][0]);
        let mut choices = (first..first.saturating_add(HEADER_DEPTH)).filter_map(|index| {
            let row = *rows.get(index)?;
            let mut fields = row_headers(row)?;
            let boundary = row_of(&row[0]);
            let depth = u32::try_from(index - first).ok()?;
            if boundary.checked_sub(start)? != depth {
                return None;
            }
            // 多行表头要有覆盖叶标签的实际合并范围。
            if index > first
                && !(rows[first..index].iter().all(|upper| {
                    nonempty_native_cells(upper).any(|cell| {
                        let col = col_of(cell);
                        let (_, width) = span(cell);
                        width > 1
                            && fields.range(col..col.saturating_add(width)).take(2).count() >= 2
                    })
                }))
            {
                return None;
            }
            if index > first {
                for (column, header) in &mut fields {
                    let mut path = String::new();
                    for upper in &rows[first..index] {
                        let mut covering = nonempty_native_cells(upper).filter(|cell| {
                            let left = col_of(cell);
                            left <= *column && *column < left.saturating_add(span(cell).1)
                        });
                        let Some(cell) = covering.next() else {
                            continue;
                        };
                        if covering.next().is_some() {
                            return None;
                        }
                        if let Some(spelling) = Label::spelling(&cell.text)
                            && !spelling.contains(['.', '[', ']'])
                        {
                            path.push_str(&spelling);
                            path.push('.');
                        }
                    }
                    if !path.is_empty() {
                        path.push_str(&header.spelling);
                        header.path = Some(path);
                    }
                }
            }
            let next = *rows.get(index + 1)?;
            (row_of(&next[0]) == boundary.saturating_add(1) && supports_row(next, &fields))
                .then_some(Self::Rows { boundary, fields })
        });
        let choice = choices.next()?;
        choices.next().is_none().then_some(choice)
    }

    fn vertical(rows: &[&[FedBlock]]) -> Option<Self> {
        let first = rows
            .iter()
            .take(START_ROWS)
            .position(|row| !title_row(row))?;
        let axis = col_of(nonempty_native_cells(rows[first]).next()?);
        let group: Vec<_> = rows[first..]
            .iter()
            .take_while(|row| {
                nonempty_native_cells(row).next().is_some_and(|cell| {
                    col_of(cell) == axis && span(cell) == (1, 1) && label(cell).is_some()
                })
            })
            .take(START_ROWS + 1)
            .copied()
            .collect();
        if group.len() > START_ROWS {
            return None;
        }
        let mut records = BTreeSet::new();
        let first_row = *group.first()?;
        for cell in nonempty_native_cells(first_row)
            .skip(1)
            .filter(|cell| span(cell) == (1, 1))
        {
            let column = col_of(cell);
            if group.iter().all(|row| {
                nonempty_native_cells(row).any(|value| {
                    col_of(value) == column && span(value) == (1, 1) && label(value).is_none()
                })
            }) {
                records.insert(column);
            }
        }
        if records.is_empty() {
            return None;
        }
        // 多组横向标签和值应交给表单识别。
        if group.iter().any(|row| {
            nonempty_native_cells(row)
                .skip(1)
                .any(|cell| label(cell).is_some())
        }) {
            return None;
        }
        let fields = unique_headers(group.iter().filter_map(|row| {
            nonempty_native_cells(row)
                .next()
                .map(|cell| (row_of(cell), cell))
        }))?;
        Some(Self::Columns {
            boundary: row_of(&first_row[0]),
            fields,
            records,
        })
    }

    fn left_form(rows: &[&[FedBlock]]) -> Option<Self> {
        let first = rows
            .iter()
            .take(START_ROWS)
            .position(|row| !title_row(row))?;
        let mut fields = BTreeMap::new();
        let mut labels = BTreeSet::new();
        let mut label_columns = BTreeSet::new();
        for row in &rows[first..] {
            let mut cells = nonempty_native_cells(row);
            while let Some(tag) = cells.next() {
                let value = cells.next()?;
                let width = span(tag).1;
                if span(tag).0 != 1
                    || span(value).0 != 1
                    || width == 0
                    || col_of(tag).checked_add(width)? != col_of(value)
                    || label(value).is_some()
                {
                    return None;
                }
                label_columns.insert(col_of(tag));
                let Some(tag_header) = header(tag) else {
                    // 未知的短标签只用于验证布局，不能为相邻值赋类型。
                    if !plausible_form_tag(&tag.text) {
                        return None;
                    }
                    continue;
                };
                if tag_header.label.key().is_some() {
                    labels.insert(tag_header.label);
                }
                fields.insert(value.seq, tag_header);
            }
        }
        // 单列标签带一列值已经能按转置结构表达。
        (label_columns.len() >= 2 && labels.len() >= 2).then_some(Self::Form {
            boundary: row_of(&rows[first][0]),
            fields,
        })
    }

    fn above_form(rows: &[&[FedBlock]]) -> Option<Self> {
        let first = rows
            .iter()
            .take(START_ROWS)
            .position(|row| nonempty_native_cells(row).any(|cell| label(cell).is_some()))?;
        let (pairs, trailing) = rows[first..].as_chunks::<2>();
        if !rows[..first].iter().all(|row| title_row(row)) || !trailing.is_empty() {
            return None;
        }
        let mut labels = BTreeSet::new();
        let mut fields = BTreeMap::new();
        for [tags, values] in pairs {
            if row_of(&tags[0]).checked_add(1)? != row_of(&values[0]) {
                return None;
            }
            let mut values = nonempty_native_cells(values);
            for tag in nonempty_native_cells(tags) {
                let tag_header = header(tag)?;
                let value = values.next()?;
                if span(tag) != (1, 1)
                    || span(value) != (1, 1)
                    || col_of(tag) != col_of(value)
                    || label(value).is_some()
                    || !labels.insert(tag_header.label)
                {
                    return None;
                }
                fields.insert(value.seq, tag_header);
            }
            if values.next().is_some() {
                return None;
            }
        }
        (pairs.len() >= 2 && labels.len() >= 2 && labels.iter().any(|label| label.key().is_some()))
            .then_some(Self::Form {
                boundary: row_of(&rows[first][0]),
                fields,
            })
    }

    fn infer(pending: &[FedBlock], complete_region: bool) -> Self {
        let rows: Vec<_> = pending.chunk_by(|a, b| row_of(a) == row_of(b)).collect();
        let mut choices = [
            Self::horizontal(&rows),
            Self::vertical(&rows),
            complete_region.then(|| Self::left_form(&rows)).flatten(),
            complete_region.then(|| Self::above_form(&rows)).flatten(),
        ]
        .into_iter()
        .flatten();
        let layout = choices.next().unwrap_or(Self::Unknown);
        if choices.next().is_some() {
            Self::Unknown
        } else {
            layout
        }
    }

    fn next_header(&self, pending: &[FedBlock]) -> Option<usize> {
        let Self::Rows { boundary, fields } = self else {
            return None;
        };
        let mut offset = 0;
        for row in pending.chunk_by(|a, b| row_of(a) == row_of(b)) {
            if row_of(&row[0]) > *boundary {
                let mut labels =
                    nonempty_native_cells(row).filter(|cell| fields.contains_key(&col_of(cell)));
                // 原标签列都再次出现标签时，先结束前一区间。让下一行决定能否重新开区。
                if labels.next().is_some_and(|cell| label(cell).is_some())
                    && labels.next().is_some_and(|cell| label(cell).is_some())
                    && labels.all(|cell| label(cell).is_some())
                    && row_headers(row).is_some()
                {
                    return Some(offset);
                }
            }
            offset += row.len();
        }
        None
    }

    fn field(&self, block: &FedBlock) -> Option<(&Header, u32, u32, &'static str)> {
        if block.origin != TextOrigin::Native || block.text.trim().is_empty() {
            return None;
        }
        let position = Position::of(block)?;
        match self {
            Self::Rows { boundary, fields }
                if position.row > *boundary && span(block) == (1, 1) =>
            {
                Some((
                    fields.get(&position.column)?,
                    *boundary,
                    position.row,
                    "row",
                ))
            }
            Self::Columns {
                boundary,
                fields,
                records,
            } if records.contains(&position.column) && span(block) == (1, 1) => Some((
                fields.get(&position.row)?,
                *boundary,
                position.column,
                "column",
            )),
            Self::Form { boundary, fields } => {
                Some((fields.get(&block.seq)?, *boundary, *boundary, "form"))
            }
            _ => None,
        }
    }
}

#[derive(Default)]
struct Samples {
    total: u8,
    fits: u8,
    last: u32,
}

impl Samples {
    fn observe(&mut self, seq: u32, shape: Shape) {
        if self.total < MAX_SAMPLES && shape != Shape::Unknown {
            self.total += 1;
            self.fits += u8::from(shape == Shape::Fits);
            self.last = seq;
        }
    }

    fn contribution(&self, seq: u32, shape: Shape) -> f32 {
        let included = seq <= self.last && shape != Shape::Unknown;
        let total = self.total - u8::from(included);
        let fits = self.fits - u8::from(included && shape == Shape::Fits);
        if total < 3 {
            0.0
        } else {
            0.40 * (2.0 * f32::from(fits) / f32::from(total) - 1.0)
        }
    }
}

#[derive(Default)]
struct Record {
    account: Option<Shape>,
    password: Option<Shape>,
}

impl Record {
    fn observe(&mut self, label: Label, shape: Shape) {
        let slot = match label {
            Label::Account => &mut self.account,
            Label::Password => &mut self.password,
            _ => return,
        };
        // 同一记录同角色有多个字段时，保留歧义，即使其中一格的形态可疑。
        *slot = Some(slot.map_or(shape, |_| Shape::Unknown));
    }

    fn paired(&self, label: Label, shape: Shape) -> bool {
        match label {
            Label::Account => self.account == Some(shape) && self.password == Some(Shape::Fits),
            Label::Password => self.password == Some(shape) && self.account == Some(Shape::Fits),
            _ => false,
        }
    }
}

struct Table {
    seq: u32,
    id: String,
    pending: Vec<FedBlock>,
    bytes: usize,
    rows: usize,
    layout: Option<Layout>,
    samples: BTreeMap<String, Samples>,
    last: Option<Position>,
    row_has_text: bool,
    disabled: bool,
}

impl Table {
    fn new(block: &FedBlock) -> Self {
        Self {
            seq: block.seq,
            id: block.block_id.clone(),
            pending: Vec::new(),
            bytes: 0,
            rows: 0,
            layout: None,
            samples: BTreeMap::new(),
            last: None,
            row_has_text: false,
            disabled: false,
        }
    }

    fn flush(&mut self, doc: &str, complete_region: bool, ready: &mut Vec<FedBlock>) {
        if self.pending.is_empty() {
            return;
        }
        let mut pending = std::mem::take(&mut self.pending);
        if self.disabled {
            ready.append(&mut pending);
        } else {
            loop {
                let layout = self
                    .layout
                    .get_or_insert_with(|| Layout::infer(&pending, complete_region));
                let Some(start) = layout.next_header(&pending) else {
                    Self::attach(layout, &mut self.samples, pending, doc, &self.id, ready);
                    break;
                };
                let next_region = pending.split_off(start);
                Self::attach(layout, &mut self.samples, pending, doc, &self.id, ready);
                self.layout = None;
                self.samples.clear();
                pending = next_region;
                if !complete_region && row_of(&pending[0]) == row_of(&pending[pending.len() - 1]) {
                    self.bytes = pending.iter().map(|block| block.text.len()).sum();
                    self.rows = 1;
                    self.pending = pending;
                    return;
                }
            }
        }
        self.bytes = 0;
        self.rows = 0;
    }

    fn attach(
        layout: &Layout,
        samples: &mut BTreeMap<String, Samples>,
        pending: Vec<FedBlock>,
        doc: &str,
        table_id: &str,
        ready: &mut Vec<FedBlock>,
    ) {
        if matches!(layout, Layout::Unknown) {
            ready.extend(pending);
            return;
        }
        let mut records = BTreeMap::<u32, Record>::new();
        let shapes: Vec<_> = pending
            .iter()
            .map(|block| {
                let (header, _, record, _) = layout.field(block)?;
                let shape = header.label.shape(&block.text);
                if shape != Shape::Unknown {
                    if let Some(sample) = samples.get_mut(&header.block_id) {
                        sample.observe(block.seq, shape);
                    } else {
                        let mut sample = Samples::default();
                        sample.observe(block.seq, shape);
                        samples.insert(header.block_id.clone(), sample);
                    }
                }
                if matches!(header.label, Label::Password | Label::Account) {
                    records
                        .entry(record)
                        .or_default()
                        .observe(header.label, shape);
                }
                Some(shape)
            })
            .collect();
        let mut groups = BTreeMap::new();
        for (mut block, shape) in pending.into_iter().zip(shapes) {
            if let Some((header, boundary, record, axis)) = layout.field(&block) {
                let group = groups.entry(record).or_insert_with(|| {
                    bind_group_id(
                        doc,
                        Some(table_id),
                        &format!("table:{axis}:{boundary}:{record}"),
                    )
                });
                let shape = shape.unwrap_or(Shape::Unknown);
                let access = matches!(header.label, Label::Password | Label::Account);
                block.field = Some(Field {
                    header: header.clone(),
                    group: group.clone(),
                    signals: Signals {
                        exact: header.label.exact(&header.spelling),
                        shape,
                        column: samples
                            .get(&header.block_id)
                            .map_or(0.0, |sample| sample.contribution(block.seq, shape)),
                        paired: records
                            .get(&record)
                            .is_some_and(|roles| roles.paired(header.label, shape)),
                        sheet: access && block.password_sheet,
                        hidden: access && block.hidden.is_some(),
                    },
                });
            }
            ready.push(block);
        }
    }

    fn feed(&mut self, block: FedBlock, doc: &str, ready: &mut Vec<FedBlock>) {
        if self.disabled {
            ready.push(block);
            return;
        }
        let position = Position::of(&block).expect("表格研究只收集格");
        if let Some(last) = self.last {
            if position <= last {
                self.disabled = true;
                self.flush(doc, false, ready);
                ready.push(block);
                return;
            }
            if position.row != last.row {
                if position.row > last.row.saturating_add(1) || !self.row_has_text {
                    self.flush(doc, true, ready);
                    self.layout = None;
                    self.samples.clear();
                } else if self.layout.is_some() || self.rows >= PROBE_ROWS {
                    self.flush(doc, false, ready);
                }
            }
        }
        if self.last.is_none_or(|last| last.row != position.row) {
            self.rows += 1;
            self.row_has_text = false;
        }
        self.row_has_text |= !block.text.trim().is_empty();
        self.last = Some(position);
        if self.pending.len() >= MAX_CELLS
            || self.bytes.saturating_add(block.text.len()) > MAX_BYTES
        {
            self.disabled = true;
            self.flush(doc, false, ready);
            ready.push(block);
            return;
        }
        self.bytes += block.text.len();
        self.pending.push(block);
    }
}

#[derive(Default)]
pub(super) struct Tables {
    active: Option<Table>,
}

impl Tables {
    pub(super) fn handles(&self, block: &FedBlock) -> bool {
        self.active.is_some() || matches!(block.kind, BlockKind::Table { .. })
    }

    pub(super) fn feed(&mut self, block: FedBlock, doc: &str, ready: &mut Vec<FedBlock>) {
        if let Some(table) = &mut self.active
            && block.parent_seq == Some(table.seq)
            && Position::of(&block).is_some()
        {
            table.feed(block, doc, ready);
            return;
        }
        self.finish(doc, ready);
        if matches!(block.kind, BlockKind::Table { .. }) {
            self.active = Some(Table::new(&block));
        }
        ready.push(block);
    }

    pub(super) fn finish(&mut self, doc: &str, ready: &mut Vec<FedBlock>) {
        if let Some(mut table) = self.active.take() {
            table.flush(doc, true, ready);
        }
    }
}

#[cfg(test)]
mod tests;
