//! 微信小程序包（`.wxapkg`）的解析（ADR-0036 D70 第 6 点）：自有格式，不是 ZIP。
//!
//! 明文头部（大端）：首字节 `0xBE`、`info1`（u32）、`indexInfoLength`（u32）、`bodyInfoLength`（u32）、第 14 字节
//! `0xED`、`fileCount`（u32），随后是文件索引（名称长度、名称、绝对偏移、长度）与数据区。按索引把每个文件作为
//! 子文件回传（js、json、wxml、wxss、图片）；`app-config.json` / `app.json` 就地按键路径输出并汇总页面清单与 AppID。
//!
//! PC 端缓存里的包以 `V1MMWX` 开头（D70 第 6 点）：密钥由小程序 AppID 派生——PBKDF2-HMAC-SHA1、盐 `saltiest`、
//! 1000 次、32 字节密钥；前缀后 1024 字节 AES-256-CBC（IV 为 `the iv: 16 bytes`、无填充），其余字节与 AppID 的
//! 倒数第二个字符异或（AppID 不足两个字符时用 `0x66`）。候选口令来自 `task.passwords`（核心把出处路径里形如
//! `wx` + 16 位十六进制的目录名放进去，用户也可以 `password add`）；逐个试，解出的头部合法才算对；都不对以
//! `password_required` 结束；试出可用的候选时下标经 `Outcome.password_index` 回到 `done.password_index`。

use std::io::{self, Read, Seek, SeekFrom};

use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::NoPadding};
use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::worker::DoneStatus;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

use crate::kinds::container::app::{Acc, emit_json_leaves, emit_meta, emit_strings};
use crate::kinds::container::emit::ChildSink;
use crate::kinds::container::input::{BlockSource, SeekableInput};

use super::json;

/// 加密头的前缀。
const ENCRYPTED_MAGIC: &[u8; 6] = b"V1MMWX";
/// 前缀之后的加密块长度。
const ENCRYPTED_BLOCK: usize = 1024;
/// PBKDF2 的盐。
const SALT: &[u8] = b"saltiest";
/// AES-CBC 的 IV。
const IV: &[u8; 16] = b"the iv: 16 bytes";
/// PBKDF2 的迭代次数。
const ITERATIONS: u32 = 1000;
/// 索引区的读取上限。
const MAX_INDEX: u64 = 64 << 20;
/// 文件数上限。
const MAX_FILES: u32 = 1_000_000;
/// 就地解析的 `app-config.json` / `app.json` 上限。
const MAX_INLINE_JSON: usize = 8 << 20;
/// 一次从输入取数的上限。
const READ_CHUNK: usize = 1 << 20;

/// 包体：明文，或 PC 端的加密形态。
enum Body {
    /// 明文。
    Plain,
    /// `V1MMWX`：前 1024 字节已解密，之后的字节与 `xor` 异或。
    Encrypted { first: Vec<u8>, xor: u8 },
}

impl Body {
    /// 逻辑长度（加密形态去掉了 6 字节前缀）。
    fn logical_len(&self, source_len: u64) -> u64 {
        match self {
            Body::Plain => source_len,
            Body::Encrypted { .. } => source_len.saturating_sub(ENCRYPTED_MAGIC.len() as u64),
        }
    }
}

/// 解析一个 wxapkg。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    context: &crate::kinds::container::ParserContext<'_>,
    acc: &mut Acc,
) -> Result<DoneStatus, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let source_len = source.len();
    let head = match read_raw(source, 0, usize::try_from(source_len.min(6)).unwrap_or(0)) {
        Ok(bytes) => bytes,
        Err(()) => {
            acc.partial();
            return Ok(DoneStatus::Failed);
        }
    };
    let (body, password_index) = if head == ENCRYPTED_MAGIC {
        if source_len < (ENCRYPTED_MAGIC.len() + ENCRYPTED_BLOCK) as u64 {
            emit_meta(emitter, sink, acc, "wxapkg.error", "加密包太短", "wxapkg")?;
            acc.partial();
            return Ok(DoneStatus::Failed);
        }
        let ciphertext = match read_raw(source, ENCRYPTED_MAGIC.len() as u64, ENCRYPTED_BLOCK) {
            Ok(bytes) => bytes,
            Err(()) => {
                acc.partial();
                return Ok(DoneStatus::Failed);
            }
        };
        let mut chosen = None;
        for (index, password) in context.passwords.iter() {
            if let Some(first) = decrypt_first(password, &ciphertext)
                && valid_header(&first)
            {
                let xor = xor_key(password);
                chosen = Some((index, first, xor));
                break;
            }
        }
        match chosen {
            Some((index, first, xor)) => (Body::Encrypted { first, xor }, Some(index)),
            None => {
                emit_meta(
                    emitter,
                    sink,
                    acc,
                    "wxapkg.encrypted",
                    "PC 端加密包，候选口令都不对",
                    "wxapkg",
                )?;
                acc.flag(QualityFlag::PasswordRequired);
                return Ok(DoneStatus::PasswordRequired);
            }
        }
    } else {
        (Body::Plain, None)
    };
    // 试出可用的候选口令（AppID 候选或口令本里的一条）：下标回到 `done.password_index`，核心据此给口令本里的那一条记成功。
    if let Some(index) = password_index {
        acc.note_password(index);
    }

    let header = match read_range(source, &body, 0, 18) {
        Ok(bytes) => bytes,
        Err(()) => {
            acc.partial();
            return Ok(DoneStatus::Failed);
        }
    };
    if !valid_header(&header) {
        emit_meta(emitter, sink, acc, "wxapkg.error", "头部不合法", "wxapkg")?;
        acc.partial();
        return Ok(DoneStatus::Failed);
    }
    let info1 = be_u32(&header, 1).unwrap_or(0);
    let index_len = u64::from(be_u32(&header, 5).unwrap_or(0));
    let body_len = u64::from(be_u32(&header, 9).unwrap_or(0));
    let file_count = be_u32(&header, 14).unwrap_or(0).min(MAX_FILES);
    emit_meta(
        emitter,
        sink,
        acc,
        "wxapkg.file_count",
        file_count.to_string(),
        "wxapkg",
    )?;
    emit_meta(
        emitter,
        sink,
        acc,
        "wxapkg.info1",
        info1.to_string(),
        "wxapkg",
    )?;
    emit_meta(
        emitter,
        sink,
        acc,
        "wxapkg.index_info_length",
        index_len.to_string(),
        "wxapkg",
    )?;
    emit_meta(
        emitter,
        sink,
        acc,
        "wxapkg.body_info_length",
        body_len.to_string(),
        "wxapkg",
    )?;
    emit_meta(
        emitter,
        sink,
        acc,
        "wxapkg.encrypted",
        if matches!(body, Body::Encrypted { .. }) {
            "true"
        } else {
            "false"
        },
        "wxapkg",
    )?;
    if index_len == 0 || index_len > MAX_INDEX {
        acc.partial();
        return Ok(DoneStatus::Failed);
    }
    let index = match read_range(source, &body, 14, usize::try_from(index_len).unwrap_or(0)) {
        Ok(bytes) => bytes,
        Err(()) => {
            acc.partial();
            return Ok(DoneStatus::Failed);
        }
    };
    let logical_len = body.logical_len(source_len);
    let entries = parse_index(&index, file_count, logical_len);
    if entries.len() != usize::try_from(file_count).unwrap_or(usize::MAX) {
        acc.partial();
    }
    let mut pages = Vec::new();
    for entry in &entries {
        let name = crate::kinds::container::app::decode_name(&entry.name);
        if name.text.ends_with('/') {
            continue;
        }
        // app-config.json / app.json 就地解析
        let base = name.text.trim_start_matches('/');
        if base == "app-config.json" || base == "app.json" {
            if entry.size > MAX_INLINE_JSON as u64 {
                acc.truncated();
            } else if let Ok(bytes) = read_range(
                source,
                &body,
                entry.offset,
                usize::try_from(entry.size).unwrap_or(0),
            ) && let Some(value) = json::parse(&bytes)
            {
                let mut path = String::new();
                emit_json_leaves(emitter, sink, acc, &value, &mut path, &name.text, 0)?;
                collect_pages(&value, &mut pages);
                emit_app_id(emitter, sink, acc, &value, &name.text)?;
            }
        }
        // 每个文件作为子文件回传
        let spec = crate::kinds::container::emit::ChildSpec {
            name: name.text.clone(),
            name_raw: name.raw,
            name_encoding: name.encoding,
            relation: clairmap_contracts::ir::ChildRelation::ArchiveMember,
            modified: None,
            size: entry.size,
        };
        let mut range = RangeReader {
            source,
            body: &body,
            offset: entry.offset,
            remaining: entry.size,
        };
        match children.emit(spec, &mut range) {
            Ok(_) => {}
            Err(_) => {
                acc.partial();
            }
        }
    }
    for page in pages {
        emit_meta(emitter, sink, acc, "wxapkg.page", page, "app-config.json")?;
    }
    Ok(DoneStatus::Ok)
}

/// 一个索引条目。
struct Entry {
    name: Vec<u8>,
    offset: u64,
    size: u64,
}

/// 解析索引区（`fileCount` 已在头部读过，索引区前 4 字节是同一个数）。
fn parse_index(index: &[u8], file_count: u32, logical_len: u64) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut pos = 4_usize;
    for _ in 0..file_count {
        let Some(name_len) = be_u32(index, pos) else {
            break;
        };
        pos += 4;
        let name_len = usize::try_from(name_len).unwrap_or(usize::MAX);
        let Some(name) = index.get(pos..pos.saturating_add(name_len)) else {
            break;
        };
        pos += name_len;
        let (Some(offset), Some(size)) = (be_u32(index, pos), be_u32(index, pos + 4)) else {
            break;
        };
        pos += 8;
        let offset = u64::from(offset);
        let size = u64::from(size);
        if offset.saturating_add(size) > logical_len {
            break;
        }
        entries.push(Entry {
            name: name.to_vec(),
            offset,
            size,
        });
    }
    entries
}

/// 头部是否合法：首字节 `0xBE`、第 14 字节 `0xED`、文件数合理。
fn valid_header(header: &[u8]) -> bool {
    header.len() >= 18
        && header[0] == 0xBE
        && header[13] == 0xED
        && be_u32(header, 14).is_some_and(|count| count <= MAX_FILES)
}

/// PBKDF2 + AES-256-CBC（无填充）解出前 1024 字节。
fn decrypt_first(password: &str, ciphertext: &[u8]) -> Option<Vec<u8>> {
    if ciphertext.len() != ENCRYPTED_BLOCK {
        return None;
    }
    let mut key = [0_u8; 32];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password.as_bytes(), SALT, ITERATIONS, &mut key);
    type Decryptor = cbc::Decryptor<aes::Aes256>;
    let decryptor = Decryptor::new_from_slices(&key, IV).ok()?;
    decryptor.decrypt_padded_vec::<NoPadding>(ciphertext).ok()
}

/// AppID 的倒数第二个字节；不足两个字符时用 `0x66`。
fn xor_key(app_id: &str) -> u8 {
    let bytes = app_id.as_bytes();
    if bytes.len() < 2 {
        return 0x66;
    }
    bytes[bytes.len() - 2]
}

/// 从逻辑流的 `offset` 读 `len` 字节（加密形态按需解密 / 异或）。
fn read_range<S: BlockSource>(
    source: &mut SeekableInput<S>,
    body: &Body,
    offset: u64,
    len: usize,
) -> Result<Vec<u8>, ()> {
    let logical_len = body.logical_len(source.len());
    if offset
        .checked_add(len as u64)
        .is_none_or(|end| end > logical_len)
    {
        return Err(());
    }
    let mut out = Vec::with_capacity(len);
    let mut done = 0_usize;
    while done < len {
        let at = offset + done as u64;
        let want = (len - done).min(READ_CHUNK);
        match body {
            Body::Plain => out.extend(read_raw(source, at, want)?),
            Body::Encrypted { first, xor } => {
                if at < ENCRYPTED_BLOCK as u64 {
                    let available = (ENCRYPTED_BLOCK as u64 - at) as usize;
                    let take = available.min(want);
                    let start = usize::try_from(at).map_err(|_| ())?;
                    out.extend_from_slice(&first[start..start + take]);
                    done += take;
                    continue;
                }
                let raw = read_raw(source, at + ENCRYPTED_MAGIC.len() as u64, want)?;
                out.extend(raw.into_iter().map(|byte| byte ^ xor));
            }
        }
        done += want;
    }
    Ok(out)
}

/// 从原始输入读一段。
fn read_raw<S: BlockSource>(
    source: &mut SeekableInput<S>,
    offset: u64,
    len: usize,
) -> Result<Vec<u8>, ()> {
    source.seek(SeekFrom::Start(offset)).map_err(|_| ())?;
    let mut bytes = vec![0_u8; len];
    source.read_exact(&mut bytes).map_err(|_| ())?;
    Ok(bytes)
}

/// 子文件读取器：按索引里的偏移与长度流式取数，不把整个文件读进内存。
struct RangeReader<'a, S: BlockSource> {
    source: &'a mut SeekableInput<S>,
    body: &'a Body,
    offset: u64,
    remaining: u64,
}

impl<S: BlockSource> Read for RangeReader<'_, S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 || buf.is_empty() {
            return Ok(0);
        }
        let want = usize::try_from(self.remaining.min(buf.len() as u64)).unwrap_or(buf.len());
        let bytes = read_range(self.source, self.body, self.offset, want)
            .map_err(|_| io::Error::other("wxapkg read failed"))?;
        if bytes.len() != want {
            return Err(io::Error::other("wxapkg short read"));
        }
        buf[..want].copy_from_slice(&bytes);
        self.offset = self.offset.saturating_add(want as u64);
        self.remaining -= want as u64;
        Ok(want)
    }
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// 页面清单：`pages`、`subPackages[].pages`、`entryPagePath`。
fn collect_pages(value: &serde_json::Value, out: &mut Vec<String>) {
    let mut push = |page: &str| {
        if !out.iter().any(|known| known == page) {
            out.push(page.to_owned());
        }
    };
    if let Some(pages) = value.get("pages").and_then(|v| v.as_array()) {
        for page in pages.iter().filter_map(|v| v.as_str()) {
            push(page);
        }
    }
    if let Some(packages) = value.get("subPackages").and_then(|v| v.as_array()) {
        for package in packages {
            let Some(root) = package.get("root").and_then(|v| v.as_str()) else {
                continue;
            };
            if let Some(pages) = package.get("pages").and_then(|v| v.as_array()) {
                for page in pages.iter().filter_map(|v| v.as_str()) {
                    push(&format!("{root}/{page}"));
                }
            }
        }
    }
    if let Some(entry) = value.get("entryPagePath").and_then(|v| v.as_str()) {
        push(entry);
    }
}

/// AppID（若有）。常见键：`appId`、`appid`、`app_id`、`AppID`。
fn emit_app_id<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    value: &serde_json::Value,
    member: &str,
) -> Result<(), ConnError> {
    for key in ["appId", "appid", "app_id", "AppID"] {
        if let Some(app_id) = value.get(key).and_then(|v| v.as_str()) {
            emit_meta(emitter, sink, acc, "wxapkg.app_id", app_id, member)?;
            break;
        }
    }
    Ok(())
}

/// 拼接字符串段的入口（保留给以后从 js 里提取字符串；D70 没有要求）。
#[allow(dead_code, reason = "D70 对 wxapkg 只要求按文件回传，字符串段留给以后")]
fn emit_text<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    text: String,
    member: &str,
) -> Result<(), ConnError> {
    emit_strings(emitter, sink, acc, text, member)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kinds::container::app::AppFormat;
    use crate::kinds::container::app::tests::{child_bytes, run, task_for, value_of};

    /// 构造一个明文 wxapkg。返回（包的字节，文件清单）。
    pub(crate) fn build_plain() -> (Vec<u8>, Vec<(String, Vec<u8>)>) {
        let files = vec![
            (
                "app-config.json".to_owned(),
                br#"{"pages":["pages/index/index","pages/logs/logs"],"entryPagePath":"pages/index/index","appId":"wx1234567890abcdef"}"#.to_vec(),
            ),
            (
                "pages/index/index.js".to_owned(),
                format!("Page({{ data: {{ url: 'https://api.example.com' }} }});{}", "x".repeat(2000)).into_bytes(),
            ),
            (
                "pages/index/index.wxml".to_owned(),
                b"<view>hello</view>".to_vec(),
            ),
            ("logo.png".to_owned(), b"\x89PNG\r\n\x1A\n".to_vec()),
        ];
        // 数据区起点 = 14 + 索引长度
        let index_len = 4 + files
            .iter()
            .map(|(name, _)| 4 + name.len() + 8)
            .sum::<usize>();
        let data_start = 14 + index_len;
        let body_len: usize = files.iter().map(|(_, data)| data.len()).sum();
        let mut out = Vec::new();
        out.push(0xBE);
        out.extend_from_slice(&0_u32.to_be_bytes()); // info1
        out.extend_from_slice(&(index_len as u32).to_be_bytes());
        out.extend_from_slice(&(body_len as u32).to_be_bytes());
        out.push(0xED);
        out.extend_from_slice(&(files.len() as u32).to_be_bytes());
        let mut offset = data_start as u32;
        for (name, data) in &files {
            out.extend_from_slice(&(name.len() as u32).to_be_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&offset.to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            offset += data.len() as u32;
        }
        for (_, data) in &files {
            out.extend_from_slice(data);
        }
        (out, files)
    }

    /// 按公开算法加密一个明文包（测试自洽验证用）。
    fn encrypt_plain(plain: &[u8], app_id: &str) -> Vec<u8> {
        assert!(plain.len() > ENCRYPTED_BLOCK);
        let mut key = [0_u8; 32];
        pbkdf2::pbkdf2_hmac::<sha1::Sha1>(app_id.as_bytes(), SALT, ITERATIONS, &mut key);
        type Encryptor = cbc::Encryptor<aes::Aes256>;
        use aes::cipher::BlockModeEncrypt;
        let encryptor = Encryptor::new_from_slices(&key, IV).expect("key/iv");
        let ciphertext = encryptor.encrypt_padded_vec::<NoPadding>(&plain[..ENCRYPTED_BLOCK]);
        let xor = xor_key(app_id);
        let mut out = Vec::new();
        out.extend_from_slice(ENCRYPTED_MAGIC);
        out.extend_from_slice(&ciphertext);
        out.extend(plain[ENCRYPTED_BLOCK..].iter().map(|byte| byte ^ xor));
        out
    }

    // REQ: PRS-014（明文 wxapkg：头部与索引、每个文件回传、app-config.json 汇总）
    #[test]
    fn prs_014_plain_wxapkg_extracts_index_children_and_pages() {
        let (package, files) = build_plain();
        let task = task_for(&package);
        let run = run(package, AppFormat::Wxapkg, &task, &[]);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        let meta = |name: &str| -> Vec<&str> {
            run.blocks
                .iter()
                .filter_map(|block| match &block.kind {
                    clairmap_contracts::ir::BlockKind::Metadata { name: n } if n == name => {
                        Some(block.text.as_str())
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(meta("wxapkg.file_count"), vec![files.len().to_string()]);
        assert_eq!(meta("wxapkg.encrypted"), vec!["false"]);
        assert_eq!(meta("wxapkg.app_id"), vec!["wx1234567890abcdef"]);
        assert_eq!(
            meta("wxapkg.page"),
            vec!["pages/index/index", "pages/logs/logs"]
        );
        assert_eq!(value_of(&run, "pages[0]"), Some("pages/index/index"));
        for (name, data) in &files {
            assert_eq!(child_bytes(&run, name), Some(data.as_slice()), "{name}");
        }
    }

    // REQ: PRS-014（PC 端加密 wxapkg：候选口令试解、错口令 password_required）
    #[test]
    fn prs_014_encrypted_wxapkg_tries_app_id_candidates() {
        let (plain, files) = build_plain();
        let app_id = "wx1234567890abcdef";
        let encrypted = encrypt_plain(&plain, app_id);
        // 没有口令：password_required
        let task = task_for(&encrypted);
        let run_no = run(encrypted.clone(), AppFormat::Wxapkg, &task, &[]);
        assert_eq!(run_no.outcome.status, DoneStatus::PasswordRequired);
        assert!(
            run_no
                .outcome
                .quality
                .contains(&clairmap_contracts::ir::QualityFlag::PasswordRequired)
        );
        // 第一个候选不对、第二个对：解出全部文件
        let task = task_for(&encrypted);
        let run_ok = run(
            encrypted,
            AppFormat::Wxapkg,
            &task,
            &["wx0000000000000000".to_owned(), app_id.to_owned()],
        );
        assert_eq!(run_ok.outcome.status, DoneStatus::Ok);
        let meta = |name: &str| -> Vec<&str> {
            run_ok
                .blocks
                .iter()
                .filter_map(|block| match &block.kind {
                    clairmap_contracts::ir::BlockKind::Metadata { name: n } if n == name => {
                        Some(block.text.as_str())
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(meta("wxapkg.encrypted"), vec!["true"]);
        for (name, data) in &files {
            assert_eq!(child_bytes(&run_ok, name), Some(data.as_slice()), "{name}");
        }
    }

    // REQ: PRS-014（畸形与截断的 wxapkg 不 panic）
    #[test]
    fn prs_014_malformed_wxapkg_does_not_panic() {
        let (package, _) = build_plain();
        for cut in 0..package.len().min(400) {
            let task = task_for(&package[..cut]);
            let run = run(package[..cut].to_vec(), AppFormat::Wxapkg, &task, &[]);
            assert!(matches!(
                run.outcome.status,
                DoneStatus::Failed | DoneStatus::Ok | DoneStatus::PasswordRequired
            ));
        }
        let mut encrypted = encrypt_plain(&package, "wx1234567890abcdef");
        encrypted.truncate(600);
        let task = task_for(&encrypted);
        let run = run(
            encrypted,
            AppFormat::Wxapkg,
            &task,
            &["wx1234567890abcdef".to_owned()],
        );
        assert!(matches!(
            run.outcome.status,
            DoneStatus::Failed | DoneStatus::PasswordRequired
        ));
    }
}
