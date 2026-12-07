//! `clairmap.app`：apk、aab、xapk / apks、ipa、hap、wxapkg（ADR-0036 D70；PRS-014 的解析部分）。
//!
//! 原则（D70 第 2 点）：**包里的二进制清单与代码在包内就地读出要点，其余有用的文件作为子文件交给已有的解析器**；图片、
//! 编译过的布局等对安全分析没用的大量文件只在 `member` 块里列名、不展开。只提取元数据与字符串，不执行、不联网，外部
//! 引用只识别不访问（PRS-005）。所有签名只取证书元数据，**不验签**：
//!
//! - apk：二进制 AXML 的 `AndroidManifest.xml`（[`axml`]）按 D70 的键路径输出 `key_value` 并汇总 `metadata`；
//!   `resources.arsc` 的字符串资源（[`arsc`]）还原 `@string/…` 引用并按键输出；`classes*.dex` 只读 MUTF-8 字符串表
//!   （[`dex`]），去重后凑成至多 4 KiB 的段（`origin = strings`），类名只留包名前缀；签名取 v1 的 PKCS#7 证书与
//!   v2 / v3 签名块里的证书（[`apk_sig`]），主题、颁发者、有效期、SHA-256 指纹照 `clairmap.keys` 的写法输出，标出方案；
//! - ipa：`Info.plist`（[`ipa`]）、主程序 Mach-O 的动态库与字符串（[`macho`]）、`embedded.mobileprovision` 作为子文件；
//! - aab：`base/manifest/AndroidManifest.xml` 是 protobuf（[`aab`]），只取与 apk 相同的字段；
//! - xapk / apks：根目录的 `manifest.json` 按键路径输出，每个 `.apk` 作为子文件（[`xapk`]）；
//! - wxapkg：自有格式（[`wxapkg`]）；PC 端缓存以 `V1MMWX` 开头的包用 AppID 派生密钥解密（D70 第 6 点）；
//! - hap：`module.json`（旧版 `config.json`）按键路径输出并汇总（[`hap`]）；`libs/` 同 apk 的原生库规则。
//!
//! 本文件只放共用机制：格式分派、`metadata` / `key_value` / `member` 块的发射、ZIP 读取与子文件回传、限额与质量标记。
//! 各格式的解析在 `app/` 子模块。`run_container` 目前还是占位（轨道 P）；各模块的测试直接调用[`parse`]。
//!
//! 代码要求（AGENTS.md、common.md）：成员名是不可信文本，只进 `ChildSpec` 的字符串字段，从不当作文件系统路径；不 panic、
//! 不无界分配或递归；计数与偏移全部按输入长度核对；各项限额内截断并报告。

use std::io::Read;

use clairmap_contracts::ir::{
    BlockKind, HiddenReason, Locator, MemberEntry, NameEncoding, QualityFlag, TextEncoding,
    TextOrigin,
};
use clairmap_contracts::worker::{DoneStats, DoneStatus};
use zip::ZipArchive;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockNo, BlockSpec};

use super::emit::{ChildSink, ChildSpec};
use super::input::{BlockSource, SeekableInput};
use super::{Outcome, ParserContext};

mod aab;
mod android;
mod apk_sig;
mod arsc;
mod axml;
pub(crate) mod cert;
pub(crate) mod der;
mod dex;
mod hap;
mod ipa;
mod json;
mod macho;
mod wxapkg;
mod xapk;

/// 单个清单 / 资源 / 代码文件读入内存的上限（字节）：超出部分不读，标 `truncated`。
pub(crate) const MAX_META_BYTES: u64 = 64 << 20;

/// `member` 块与遍历条目数的上限：防止一个包列出几十万项把输出撑爆。
pub(crate) const MAX_LISTED_MEMBERS: u32 = 100_000;

/// 字符串段的目标大小（D70 第 3 点：`classes*.dex` 与 `__cstring` / `__cfstring` 去重后凑成至多 4 KiB 的段）。
pub(crate) const STRING_SEGMENT_MAX: usize = 4096;

/// 字符串段里最多收多少条（与 4 KiB 一起约束；超出的计入略去量）。
pub(crate) const MAX_STRING_ITEMS: u32 = 20_000;

/// 类名前缀最多收多少条。
pub(crate) const MAX_CLASS_PREFIXES: u32 = 256;

/// 汇总性的 `metadata` 项上限（清单要点、SDK 前缀等）。
pub(crate) const MAX_METADATA_ITEMS: u32 = 4_000;

/// 键路径的字节上限（与 `clairmap.config` 的 `common::MAX_KEY_BYTES` 一致）。
pub(crate) const MAX_KEY_BYTES: usize = 16 * 1024;

/// 应用包格式（ZIP 细分或 wxapkg 魔数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppFormat {
    /// Android 安装包（根目录的 `AndroidManifest.xml`）。
    Apk,
    /// Android App Bundle（`base/manifest/AndroidManifest.xml` 或 `BundleConfig.pb`）。
    Aab,
    /// 拆分安装包（根目录多个 `*.apk` 或 `manifest.json`）。
    Xapk,
    /// iOS 应用包（`Payload/` 下有 `*.app/`）。
    Ipa,
    /// 鸿蒙应用包（`module.json` 或 `config.json`）。
    Hap,
    /// 微信小程序包（首字节 `0xBE`、头部第 14 字节 `0xED`，不是 ZIP）。
    Wxapkg,
}

/// 解析一个应用包；`format` 由调用方按细分 / 魔数给出。见模块文档。
///
/// 解析器不 panic：内容层的失败体现为 `DoneStatus::Failed` 与质量标记；只有协议层的错误才返回 [`ConnError`]。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    format: AppFormat,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    context: &ParserContext<'_>,
) -> Result<Outcome, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut acc = Acc::default();
    let status = match format {
        AppFormat::Apk => android::parse_zip(
            source,
            android::Flavor::Apk,
            emitter,
            sink,
            children,
            context,
            &mut acc,
        )?,
        AppFormat::Aab => aab::parse(source, emitter, sink, children, context, &mut acc)?,
        AppFormat::Xapk => xapk::parse(source, emitter, sink, children, &mut acc)?,
        AppFormat::Ipa => ipa::parse(source, emitter, sink, children, &mut acc)?,
        AppFormat::Hap => hap::parse(source, emitter, sink, children, context, &mut acc)?,
        AppFormat::Wxapkg => wxapkg::parse(source, emitter, sink, children, context, &mut acc)?,
    };
    Ok(acc.outcome(status))
}

/// 一次解析的计数与质量标记。
#[derive(Default)]
pub(crate) struct Acc {
    quality: Vec<QualityFlag>,
    /// 已列名的 `member` 块数。
    members: u32,
    /// 已发出的汇总性 `metadata` 块数。
    metadata: u32,
    /// 解析器自己截掉的字节数（字符串段等），并入 `done.stats.omitted_bytes`。
    omitted_bytes: u64,
    /// 到达限额、后续条目不再列名（只计一次）。
    members_capped: bool,
    /// 试出的可用候选口令在 `task.passwords` 里的下标（wxapkg 的 PC 端加密包，D70 第 6 点；`done.password_index`）。
    password_index: Option<u32>,
}

impl Acc {
    /// 记一个质量标记（去重，保持加入顺序）。
    pub(crate) fn flag(&mut self, flag: QualityFlag) {
        if !self.quality.contains(&flag) {
            self.quality.push(flag);
        }
    }

    /// 记一次可恢复的解析失败：`partial_failure`。
    pub(crate) fn partial(&mut self) {
        self.flag(QualityFlag::PartialFailure);
    }

    /// 记一次限额截断：`truncated`。
    pub(crate) fn truncated(&mut self) {
        self.flag(QualityFlag::Truncated);
    }

    /// 记解析器自己截掉的字节数并标 `truncated`（并入 `done.stats.omitted_bytes`）。
    pub(crate) fn note_omitted(&mut self, bytes: u64) {
        if bytes > 0 {
            self.omitted_bytes = self.omitted_bytes.saturating_add(bytes);
            self.truncated();
        }
    }

    /// 还能再列一个 `member` 块吗；到上限时标 `truncated`，之后一直返回 `false`。
    pub(crate) fn allow_member(&mut self) -> bool {
        if self.members >= MAX_LISTED_MEMBERS {
            if !self.members_capped {
                self.members_capped = true;
                self.truncated();
            }
            return false;
        }
        self.members = self.members.saturating_add(1);
        true
    }

    /// 记下试出的可用候选口令下标（`done.password_index`）。
    pub(crate) fn note_password(&mut self, index: u32) {
        self.password_index = Some(index);
    }

    /// 还能再发一条汇总性 `metadata` 吗；到上限时标 `truncated`。
    pub(crate) fn allow_metadata(&mut self) -> bool {
        if self.metadata >= MAX_METADATA_ITEMS {
            self.truncated();
            return false;
        }
        self.metadata = self.metadata.saturating_add(1);
        true
    }

    /// 本层的质量标记（已去重；只有测试读）。
    #[cfg(test)]
    pub(crate) fn quality(&self) -> Vec<QualityFlag> {
        self.quality.clone()
    }

    fn outcome(self, status: DoneStatus) -> Outcome {
        Outcome {
            status,
            redirect_to: None,
            quality: self.quality,
            stats: DoneStats {
                omitted_bytes: self.omitted_bytes,
                ..DoneStats::default()
            },
            password_index: self.password_index,
        }
    }
}

/// 一个块的定位：容器的哪个成员里（D61 第 6 点：`locator.member` 是成员路径）。
pub(crate) fn member_locator(member: &str) -> Locator {
    Locator {
        member: Some(member.to_owned()),
        ..Locator::default()
    }
}

/// 发一个块，块号计入 `acc`。
pub(crate) fn emit_block<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    spec: BlockSpec,
) -> Result<Option<BlockNo>, ConnError> {
    emitter.emit(sink, spec)
}

/// 一个带键路径的 `key_value` 块。键在字符边界上截到 [`MAX_KEY_BYTES`]（与 `clairmap.config` 的上限一致）。
pub(crate) fn emit_kv<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    mut key: String,
    value: impl Into<String>,
    member: &str,
) -> Result<Option<BlockNo>, ConnError> {
    trim_to_char_boundary(&mut key, MAX_KEY_BYTES);
    emit_block(
        emitter,
        sink,
        BlockSpec::new(BlockKind::KeyValue { key }, value, member_locator(member)),
    )
}

/// 在字符边界上截到不超过 `max` 字节。
pub(crate) fn trim_to_char_boundary(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

/// 一个 `metadata` 块（`name` 是属性名），受 [`MAX_METADATA_ITEMS`] 约束。
pub(crate) fn emit_meta<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    name: impl Into<String>,
    value: impl Into<String>,
    member: &str,
) -> Result<(), ConnError> {
    if !acc.allow_metadata() {
        return Ok(());
    }
    emit_block(
        emitter,
        sink,
        BlockSpec::new(
            BlockKind::Metadata { name: name.into() },
            value,
            member_locator(member),
        ),
    )?;
    Ok(())
}

/// 一段字符串兜底（`origin = strings`）：`paragraph` 块。文本超过 [`STRING_SEGMENT_MAX`] 时在字符边界上截断，
/// 调用方负责把截掉的字节计入略去量（`emitter.note_omitted`）并标 `truncated`。
pub(crate) fn emit_strings<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    mut text: String,
    member: &str,
) -> Result<(), ConnError> {
    if text.len() > STRING_SEGMENT_MAX {
        let mut end = STRING_SEGMENT_MAX;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let omitted = text.len() - end;
        text.truncate(end);
        acc.note_omitted(u64::try_from(omitted).unwrap_or(u64::MAX));
    }
    if text.is_empty() {
        return Ok(());
    }
    emit_block(
        emitter,
        sink,
        BlockSpec::new(BlockKind::Paragraph, text, member_locator(member))
            .with_origin(TextOrigin::Strings),
    )?;
    Ok(())
}

/// 一个 `member` 块（清单类文件、图片等只在容器里列名、不回传内容）。
#[allow(
    clippy::too_many_arguments,
    reason = "member 块的字段就是协议里的那几个，分组反而绕"
)]
pub(crate) fn emit_member<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    name: &str,
    size: Option<u64>,
    packed_size: Option<u64>,
    modified: Option<i64>,
    encrypted: bool,
) -> Result<(), ConnError> {
    if !acc.allow_member() {
        return Ok(());
    }
    let spec = BlockSpec::new(
        BlockKind::Member {
            entry: MemberEntry::File,
            size,
            packed_size,
            modified,
            encrypted: Some(encrypted),
        },
        name,
        member_locator(name),
    );
    emit_block(emitter, sink, spec)?;
    Ok(())
}

/// 打开一个 ZIP 容器。打不开（畸形、不是 ZIP）返回 `None`，调用方以 `failed` 结束。
pub(crate) fn open_zip<S: BlockSource>(
    source: &mut SeekableInput<S>,
) -> Option<ZipArchive<&mut SeekableInput<S>>> {
    ZipArchive::new(&mut *source).ok()
}

/// 按条目名（原始字节，通常是 ASCII）找一个条目。
pub(crate) fn entry_index<R>(archive: &ZipArchive<R>, name: &[u8]) -> Option<usize>
where
    R: Read + std::io::Seek,
{
    archive.index_for_name_raw(name)
}

/// 读一个条目到内存，至多 `cap` 字节。返回（数据，是否因上限截断）。读取失败（加密、损坏）返回 `Err`。
pub(crate) fn read_entry<R>(
    archive: &mut ZipArchive<R>,
    index: usize,
    cap: u64,
) -> Result<(Vec<u8>, bool), ()>
where
    R: Read + std::io::Seek,
{
    let mut file = archive.by_index(index).map_err(|_| ())?;
    let declared = file.size();
    let mut data = Vec::new();
    if declared > cap {
        file.take(cap).read_to_end(&mut data).map_err(|_| ())?;
        return Ok((data, true));
    }
    file.read_to_end(&mut data).map_err(|_| ())?;
    Ok((data, false))
}

/// 一个 ZIP 条目名的解码结果（D64；A1 轨道有完整规则，这里用于应用包内通常是 ASCII 的成员名）。
pub(crate) struct DecodedName {
    pub(crate) text: String,
    pub(crate) raw: Option<Vec<u8>>,
    pub(crate) encoding: Option<NameEncoding>,
}

/// 按 D64 的后三步解码条目名：严格 UTF-8；否则 GB18030；再不行按 UTF-8 有损（原始字节仍进 `raw`，编码记 CP437）。
pub(crate) fn decode_name(raw: &[u8]) -> DecodedName {
    if let Ok(text) = std::str::from_utf8(raw) {
        return DecodedName {
            text: text.to_owned(),
            raw: None,
            encoding: None,
        };
    }
    let decoded = crate::kinds::text::encoding::decode_all(raw, TextEncoding::Gb18030);
    if !decoded.invalid {
        return DecodedName {
            text: decoded.text,
            raw: Some(raw.to_vec()),
            encoding: Some(NameEncoding::Gb18030),
        };
    }
    DecodedName {
        text: String::from_utf8_lossy(raw).into_owned(),
        raw: Some(raw.to_vec()),
        encoding: Some(NameEncoding::Cp437),
    }
}

/// ZIP 的修改时间转 Unix 毫秒。`zip::DateTime` 的字段已由库校验过范围。
pub(crate) fn zip_mtime_ms(time: &zip::DateTime) -> Option<i64> {
    let (year, month, day) = (
        i64::from(time.year()),
        u32::from(time.month()),
        u32::from(time.day()),
    );
    let seconds = days_from_civil(year, month, day)
        .checked_mul(86_400)?
        .checked_add(i64::from(time.hour()) * 3600)?
        .checked_add(i64::from(time.minute()) * 60)?
        .checked_add(i64::from(time.second()))?;
    seconds.checked_mul(1000)
}

/// 公历日期到 1970-01-01 的天数（Howard Hinnant 的 `days_from_civil`）。
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = if month > 2 { month - 3 } else { month + 9 } as i64;
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// 把一个 ZIP 条目作为子文件回传。名称与元数据来自中央目录；读取失败（加密、损坏）记 `partial_failure` 并跳过。
pub(crate) fn emit_zip_child<R, Children>(
    archive: &mut ZipArchive<R>,
    index: usize,
    children: &mut Children,
    acc: &mut Acc,
) -> Result<(), ConnError>
where
    R: Read + std::io::Seek,
    Children: ChildSink,
{
    let mut file = match archive.by_index(index) {
        Ok(file) => file,
        Err(_) => {
            acc.partial();
            return Ok(());
        }
    };
    let name = decode_name(file.name_raw());
    let modified = file.last_modified().and_then(|time| zip_mtime_ms(&time));
    let spec = ChildSpec {
        name: name.text,
        name_raw: name.raw,
        name_encoding: name.encoding,
        relation: clairmap_contracts::ir::ChildRelation::ArchiveMember,
        modified,
        size: file.size(),
    };
    if file.encrypted() {
        // 应用包里出现加密条目不是常规形态：不猜口令，标记后跳过（D63 的口令通道留给压缩包与 wxapkg）。
        acc.flag(QualityFlag::Encrypted);
        return Ok(());
    }
    match children.emit(spec, &mut file) {
        Ok(_) => Ok(()),
        Err(_) => Err(ConnError::Broken),
    }
}

/// 把一个 JSON 标量树按点分键路径发成 `key_value` 块（hap 的 `module.json`、xapk 的 `manifest.json`、
/// wxapkg 的 `app-config.json` 共用）。数组下标写 `[i]`；键里的点原样保留（不可信文本只进字符串）。
pub(crate) fn emit_json_leaves<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    value: &serde_json::Value,
    path: &mut String,
    member: &str,
    depth: u32,
) -> Result<(), ConnError> {
    /// 树的深度上限：再深的 JSON 只记 `partial_failure`，不再展开。
    const MAX_DEPTH: u32 = 64;

    if depth > MAX_DEPTH {
        acc.partial();
        return Ok(());
    }
    match value {
        serde_json::Value::Object(map) => {
            if map.is_empty() {
                return Ok(());
            }
            for (key, child) in map {
                let previous = path.len();
                if !path.is_empty() {
                    path.push('.');
                }
                push_key_segment(path, key);
                emit_json_leaves(emitter, sink, acc, child, path, member, depth + 1)?;
                path.truncate(previous);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                let previous = path.len();
                path.push('[');
                path.push_str(&index.to_string());
                path.push(']');
                emit_json_leaves(emitter, sink, acc, child, path, member, depth + 1)?;
                path.truncate(previous);
            }
        }
        serde_json::Value::String(text) => {
            emit_kv(emitter, sink, path.clone(), text.clone(), member)?;
        }
        serde_json::Value::Number(number) => {
            emit_kv(emitter, sink, path.clone(), number.to_string(), member)?;
        }
        serde_json::Value::Bool(boolean) => {
            emit_kv(emitter, sink, path.clone(), boolean.to_string(), member)?;
        }
        serde_json::Value::Null => {}
    }
    Ok(())
}

/// 键路径的一段：键里的 `.` 换成 `_`，避免读起来歧义（键仍原样进块文本以外的字段？不，这里只修路径）。
fn push_key_segment(path: &mut String, key: &str) {
    for ch in key.chars() {
        if ch == '.' {
            path.push('_');
        } else {
            path.push(ch);
        }
    }
}

/// 把清单里的布尔值转成 D70 的 `metadata` 文本。
pub(crate) fn bool_text(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

/// 应用包里一个成员的路径是否在给定的目录前缀下（区分 `res/raw/` 与 `res/rawx/`）。
pub(crate) fn under(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty())
}

/// 用 `hidden` 标一个块（应用包里的隐藏内容很少，保留入口）。
#[allow(dead_code, reason = "D70 的清单里没有需要标隐藏的项；保留给后续格式")]
pub(crate) fn with_hidden(mut spec: BlockSpec, hidden: HiddenReason) -> BlockSpec {
    spec.hidden = Some(hidden);
    spec
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(
        dead_code,
        reason = "各格式模块的测试共用这里的构造器；单个模块用不到全部"
    )]

    use std::io::Read;

    use clairmap_contracts::ir::{ChildRef, TextOrigin};
    use clairmap_contracts::worker::{Task, WireBlock};
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};
    use crate::kinds::container::Outcome;
    use crate::kinds::container::emit::{ChildOutcome, ChildSent};
    use crate::kinds::container::input::{BlockSource, InputError, SeekableInput};
    use crate::kinds::container::passwords::Candidates;

    /// 内存源：实现容器的可寻址输入。
    pub(crate) struct MemorySource {
        pub(crate) data: Vec<u8>,
    }

    impl MemorySource {
        pub(crate) fn new(data: Vec<u8>) -> Self {
            Self { data }
        }
    }

    impl BlockSource for MemorySource {
        fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError> {
            let start = usize::try_from(offset).map_err(|_| InputError::Broken)?;
            let len = len as usize;
            let end = start.checked_add(len).ok_or(InputError::Broken)?;
            if end > self.data.len() {
                return Err(InputError::Broken);
            }
            Ok(self.data[start..end].to_vec())
        }
    }

    /// 内存里的子文件去处：记下每个子文件的描述与内容。
    #[derive(Default)]
    pub(crate) struct MemoryChildren {
        pub(crate) items: Vec<(ChildSpec, Vec<u8>)>,
        pub(crate) omitted: u32,
        pub(crate) omitted_bytes: u64,
        pub(crate) refs: Vec<ChildRef>,
    }

    impl ChildSink for MemoryChildren {
        fn reserve(&mut self, _size: u64) -> bool {
            true
        }

        fn emit(
            &mut self,
            spec: ChildSpec,
            data: &mut dyn Read,
        ) -> Result<ChildOutcome, ConnError> {
            let mut bytes = Vec::new();
            data.read_to_end(&mut bytes)
                .map_err(|_| ConnError::Broken)?;
            if bytes.len() as u64 != spec.size {
                return Err(ConnError::Broken);
            }
            let digest: [u8; 32] = Sha256::digest(&bytes).into();
            self.refs.push(ChildRef {
                name: spec.name.clone(),
                sha256: crate::input::hex(&digest),
                size: spec.size,
                relation: spec.relation,
                name_raw: spec.name_raw.as_deref().map(super::super::emit::base64),
                name_encoding: spec.name_encoding,
                modified: spec.modified,
            });
            let index = self.items.len() as u32;
            self.items.push((spec, bytes));
            Ok(ChildOutcome::Sent(ChildSent {
                index,
                sha256: digest,
                size: self.items.last().expect("刚放进去").0.size,
            }))
        }

        fn refs(&self) -> Vec<ChildRef> {
            self.refs.clone()
        }

        fn sent(&self) -> u32 {
            self.items.len() as u32
        }

        fn omitted(&self) -> u32 {
            self.omitted
        }

        fn omitted_bytes(&self) -> u64 {
            self.omitted_bytes
        }
    }

    /// 一次 `parse` 的全部产出。
    pub(crate) struct Run {
        pub(crate) blocks: Vec<WireBlock>,
        pub(crate) outcome: Outcome,
        pub(crate) children: MemoryChildren,
        /// 发出的帧的种类，按顺序（检查没有外部引用、没有多余帧）。
        pub(crate) kinds: Vec<clairmap_contracts::worker::FrameKind>,
    }

    /// 用内存源跑一遍 `parse`（与 `run_container` 接线时相同的参数）。
    pub(crate) fn run(input: Vec<u8>, format: AppFormat, task: &Task, passwords: &[String]) -> Run {
        let mut source = SeekableInput::new(
            MemorySource::new(input),
            task.input_len,
            task.read_block,
            crate::kinds::container::input::single_read_max(task),
        );
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut children = MemoryChildren::default();
        let outcome;
        {
            let mut blocks = BlockEmitter::new(&mut emitter);
            // 口令候选借自一个与 task 等长的切片
            let owned;
            let task = if task.passwords.is_none() && !passwords.is_empty() {
                owned = Task {
                    passwords: Some(passwords.to_vec()),
                    yara: None,
                    ..task.clone()
                };
                &owned
            } else {
                task
            };
            let context = ParserContext {
                task,
                passwords: Candidates::new(task),
            };
            outcome = parse(
                &mut source,
                format,
                &mut blocks,
                &mut sink,
                &mut children,
                &context,
            )
            .expect("parse");
        }
        let _summary = emitter.finish(&mut sink).expect("finish");
        let kinds = sink.frames.iter().map(|(kind, _)| *kind).collect();
        Run {
            blocks: decode_blocks(&sink.frames),
            outcome,
            children,
            kinds,
        }
    }

    pub(crate) fn task_for(input: &[u8]) -> Task {
        Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: crate::input::sha256_hex(input),
            format_hint: None,
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        }
    }

    /// 读一个子文件的内容。
    pub(crate) fn child_bytes<'a>(run: &'a Run, name: &str) -> Option<&'a [u8]> {
        run.children
            .items
            .iter()
            .find(|(spec, _)| spec.name == name)
            .map(|(_, bytes)| bytes.as_slice())
    }

    /// 找键路径是 `key` 的 `key_value` 块的值。
    pub(crate) fn value_of<'a>(run: &'a Run, key: &str) -> Option<&'a str> {
        run.blocks.iter().find_map(|block| match &block.kind {
            BlockKind::KeyValue { key: k } if k == key => Some(block.text.as_str()),
            _ => None,
        })
    }

    /// 找 `metadata` 块 `name` 的值（第一条）。
    pub(crate) fn meta_of<'a>(run: &'a Run, name: &str) -> Option<&'a str> {
        run.blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: n } if n == name => Some(block.text.as_str()),
            _ => None,
        })
    }

    /// 有没有某个键路径的块。
    pub(crate) fn has_key(run: &Run, key: &str) -> bool {
        value_of(run, key).is_some()
    }

    /// 有没有某个 `metadata` 名。
    pub(crate) fn has_meta(run: &Run, name: &str) -> bool {
        meta_of(run, name).is_some()
    }

    /// 测试用的自签证书（DER）：只有 X.509 的外形，供签名与描述文件的用例使用。
    pub(crate) fn test_certificate_der() -> Vec<u8> {
        use super::der::tests::{der, oid, seq};
        let name = seq(&[der(
            0x31,
            &seq(&[oid(&[0x55, 0x04, 0x03]), der(0x0C, b"example test")]),
        )]);
        let signature_algorithm = seq(&[
            oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B]),
            der(0x05, &[]),
        ]);
        let validity = seq(&[der(0x17, b"260101000000Z"), der(0x17, b"270101000000Z")]);
        let spki = seq(&[
            seq(&[
                oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01]),
                der(0x05, &[]),
            ]),
            der(0x03, &[0x00, 0x30, 0x03, 0x02, 0x01, 0x01]),
        ]);
        let tbs = seq(&[
            der(0xA0, &der(0x02, &[2])),
            der(0x02, &[1]),
            signature_algorithm.clone(),
            name.clone(),
            validity,
            name,
            spki,
        ]);
        seq(&[
            tbs,
            signature_algorithm,
            der(0x03, &[0x00, 0x01, 0x02, 0x03, 0x04]),
        ])
    }

    // REQ: PRS-014（畸形与截断输入不 panic、有界结束；PRS-014 的验收要求畸形包被拒绝且主进程不受影响）
    #[test]
    fn prs_014_malformed_inputs_end_without_panicking() {
        for input in [
            Vec::new(),
            b"PK\x03\x04".to_vec(),
            b"PK\x05\x06".to_vec(),
            vec![0xBE; 64],
            b"V1MMWX".to_vec(),
            b"PK\x03\x04garbage".to_vec(),
        ] {
            for format in [
                AppFormat::Apk,
                AppFormat::Aab,
                AppFormat::Xapk,
                AppFormat::Ipa,
                AppFormat::Hap,
                AppFormat::Wxapkg,
            ] {
                let task = task_for(&input);
                let run = run(input.clone(), format, &task, &[]);
                assert!(
                    matches!(
                        run.outcome.status,
                        DoneStatus::Failed | DoneStatus::Ok | DoneStatus::PasswordRequired
                    ),
                    "{format:?}: {:?}",
                    run.outcome.status
                );
            }
        }
    }

    // REQ: PRS-014（字符串段至多 4 KiB，超出部分计入略去量并标 truncated）
    #[test]
    fn prs_014_strings_segment_is_capped_at_four_kib() {
        let task = task_for(b"x");
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut acc = Acc::default();
        {
            let mut blocks = BlockEmitter::new(&mut emitter);
            emit_strings(
                &mut blocks,
                &mut sink,
                &mut acc,
                "中".repeat(2000),
                "classes.dex",
            )
            .expect("emit");
        }
        let summary = emitter.finish(&mut sink).expect("finish");
        let blocks = decode_blocks(&sink.frames);
        assert_eq!(blocks.len(), 1);
        assert!(blocks[0].text.len() <= STRING_SEGMENT_MAX);
        assert_eq!(blocks[0].origin, TextOrigin::Strings);
        assert!(acc.quality().contains(&QualityFlag::Truncated));
        assert!(acc.omitted_bytes > 0);
        assert_eq!(summary.stats.blocks, 1);
    }

    // REQ: PRS-014（日期换算：ZIP 的修改时间进子文件描述）
    #[test]
    fn prs_014_zip_mtime_converts_to_unix_milliseconds() {
        let time = zip::DateTime::from_date_and_time(2026, 12, 4, 12, 0, 0).expect("合法时间");
        assert_eq!(
            zip_mtime_ms(&time),
            Some(1_796_385_600_000),
            "2026-12-04T12:00:00Z"
        );
        let epoch = zip::DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0).expect("合法时间");
        assert_eq!(zip_mtime_ms(&epoch), Some(315_532_800_000));
    }

    // REQ: PRS-014（名称解码：非法 UTF-8 保留原始字节并标 GB18030）
    #[test]
    fn prs_014_non_utf8_member_names_keep_raw_bytes() {
        let gbk = [0xB1, 0xA8, 0xB8, 0xE6]; // “报告”
        let name = decode_name(&gbk);
        assert_eq!(name.text, "报告");
        assert_eq!(name.raw.as_deref(), Some(&gbk[..]));
        assert_eq!(name.encoding, Some(NameEncoding::Gb18030));
        let ascii = decode_name(b"assets/app.js");
        assert_eq!(ascii.text, "assets/app.js");
        assert!(ascii.raw.is_none());
    }
    // REQ: PRS-005（应用包里的 URL 只作为文本与 metadata 提取，不产生外部引用、不访问）
    #[test]
    fn prs_005_apk_urls_are_recorded_as_text_and_never_followed() {
        let apk = super::android::tests::build_apk_without_signature();
        let task = task_for(&apk);
        let run = run(apk, AppFormat::Apk, &task, &[]);
        assert!(
            !run.kinds
                .contains(&clairmap_contracts::worker::FrameKind::IrRefs),
            "clairmap.app 不发 ir-refs（外部引用只识别、不访问，PRS-005）"
        );
        // 深链接与 dex 里的 URL 都作为文本留下
        assert!(
            run.blocks
                .iter()
                .any(|block| block.text.contains("api.example.com"))
        );
    }

    // REQ: PRS-007（畸形清单 partial_failure；字符串段超限 truncated 并计略去量）
    #[test]
    fn prs_007_app_quality_flags_for_partial_and_truncated() {
        use std::io::Write;
        // 畸形清单
        let input = {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zip.start_file("AndroidManifest.xml", options)
                .expect("start");
            zip.write_all(b"not axml").expect("write");
            zip.finish().expect("zip").into_inner()
        };
        let task = task_for(&input);
        let run_bad = run(input, AppFormat::Apk, &task, &[]);
        assert_eq!(run_bad.outcome.status, DoneStatus::Ok);
        assert!(
            run_bad
                .outcome
                .quality
                .contains(&QualityFlag::PartialFailure)
        );
        // 字符串段超过 4 KiB
        let long: Vec<String> = (0..120)
            .map(|index| format!("s{index:03}-{}", "x".repeat(60)))
            .collect();
        let refs: Vec<&str> = long.iter().map(String::as_str).collect();
        let dex = super::dex::tests::build(&refs);
        let input = {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zip.start_file("classes.dex", options).expect("start");
            zip.write_all(&dex).expect("write");
            zip.finish().expect("zip").into_inner()
        };
        let task = task_for(&input);
        let run_long = run(input, AppFormat::Apk, &task, &[]);
        assert!(run_long.outcome.quality.contains(&QualityFlag::Truncated));
        assert!(run_long.outcome.stats.omitted_bytes > 0);
    }

    // REQ: ING-009（子文件引用：名称、大小、关系与哈希）
    #[test]
    fn ing_009_app_children_carry_names_sizes_and_archive_member_relation() {
        let apk = super::android::tests::build_apk_without_signature();
        let task = task_for(&apk);
        let run = run(apk, AppFormat::Apk, &task, &[]);
        assert!(!run.children.refs.is_empty());
        for child in &run.children.refs {
            assert_eq!(
                child.relation,
                clairmap_contracts::ir::ChildRelation::ArchiveMember
            );
            assert_eq!(child.sha256.len(), 64);
        }
        let asset = run
            .children
            .refs
            .iter()
            .find(|child| child.name == "assets/config.json")
            .expect("assets/config.json");
        assert_eq!(asset.size, 7);
        // resources.arsc 只在 member 块里列名
        assert!(
            run.blocks.iter().any(|block| matches!(
                &block.kind,
                BlockKind::Member { .. } if block.text == "resources.arsc"
            )),
            "resources.arsc 要在 member 块里"
        );
    }
}
