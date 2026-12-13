//! `clairmap.archive` 的测试：样本一律在测试代码里生成（ADR-0036 D69 第 1 点），写到内存里，用内存的取数源与
//! 子文件接收器跑解析器。覆盖各格式的正常样本、文件名编码、炸弹、加密、分卷、截断与损坏的输入。

use std::io::{Cursor, Read, Write};

use clairmap_contracts::ir::{BlockKind, ChildRelation, MemberEntry, NameEncoding, QualityFlag};
use clairmap_contracts::worker::{DoneStatus, Task, TaskKind, TaskLimits, WireBlock};

use super::super::emit::{ChildOutcome, ChildSent, ChildSink, ChildSpec};
use super::super::input::BlockSource;
use super::super::{ParserContext, passwords};
use super::*;
use crate::emit::IrEmitter;
use crate::emit::tests::{MemorySink, decode_blocks, limits};
use crate::kinds::text::blocks::BlockEmitter;

// ---------------------------------------------------------------------------
// 测试支撑：内存取数、子文件接收器、跑一遍解析
// ---------------------------------------------------------------------------

/// 内存的取数源（与 `input.rs` 的测试源同构）；配额按请求的字节数算。
struct MemorySource {
    data: Vec<u8>,
    quota: u64,
    charged: u64,
}

impl MemorySource {
    fn new(data: &[u8]) -> Self {
        Self {
            data: data.to_vec(),
            quota: u64::MAX,
            charged: 0,
        }
    }
}

impl BlockSource for MemorySource {
    fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, super::super::input::InputError> {
        let cost = u64::from(len);
        if self.charged.saturating_add(cost) > self.quota {
            return Err(super::super::input::InputError::Quota);
        }
        self.charged += cost;
        let start = usize::try_from(offset).map_err(|_| super::super::input::InputError::Broken)?;
        let end = start + len as usize;
        self.data
            .get(start..end)
            .map(<[u8]>::to_vec)
            .ok_or(super::super::input::InputError::Broken)
    }
}

/// 一个发出的子文件。
struct Child {
    name: String,
    name_raw: Option<Vec<u8>>,
    name_encoding: Option<NameEncoding>,
    relation: ChildRelation,
    data: Vec<u8>,
}

/// 内存的子文件接收器：预算规则与 `FrameChildSink` 相同。
struct MemChildren {
    max_children: u32,
    max_child_bytes: u64,
    sent: u32,
    bytes: u64,
    omitted: u32,
    omitted_bytes: u64,
    children: Vec<Child>,
}

impl MemChildren {
    fn new(limits: &TaskLimits) -> Self {
        Self {
            max_children: limits.max_children,
            max_child_bytes: limits.max_child_bytes,
            sent: 0,
            bytes: 0,
            omitted: 0,
            omitted_bytes: 0,
            children: Vec::new(),
        }
    }
}

impl ChildSink for MemChildren {
    fn reserve(&mut self, size: u64) -> bool {
        self.sent < self.max_children && self.bytes.saturating_add(size) <= self.max_child_bytes
    }

    fn emit(
        &mut self,
        spec: ChildSpec,
        data: &mut dyn Read,
    ) -> Result<ChildOutcome, crate::frame::ConnError> {
        if !self.reserve(spec.size) {
            self.omitted = self.omitted.saturating_add(1);
            self.omitted_bytes = self.omitted_bytes.saturating_add(spec.size);
            return Ok(ChildOutcome::Omitted { bytes: spec.size });
        }
        let mut buffer = Vec::new();
        data.take(spec.size)
            .read_to_end(&mut buffer)
            .map_err(|_| crate::frame::ConnError::Broken)?;
        if buffer.len() as u64 != spec.size {
            return Err(crate::frame::ConnError::Broken);
        }
        self.sent = self.sent.saturating_add(1);
        self.bytes = self.bytes.saturating_add(spec.size);
        // 与 `IrEmitter::refs` 的 clean_string 一致：去掉 NUL。
        let mut name = spec.name;
        name.retain(|ch| ch != '\0');
        self.children.push(Child {
            name,
            name_raw: spec.name_raw,
            name_encoding: spec.name_encoding,
            relation: spec.relation,
            data: buffer,
        });
        Ok(ChildOutcome::Sent(ChildSent {
            index: self.sent - 1,
            sha256: [0; 32],
            size: spec.size,
        }))
    }

    fn refs(&self) -> Vec<clairmap_contracts::ir::ChildRef> {
        Vec::new()
    }

    fn sent(&self) -> u32 {
        self.sent
    }

    fn omitted(&self) -> u32 {
        self.omitted
    }

    fn omitted_bytes(&self) -> u64 {
        self.omitted_bytes
    }
}

/// 一次解析的全部产出。
struct Run {
    status: DoneStatus,
    quality: Vec<QualityFlag>,
    report: ArchiveReport,
    blocks: Vec<WireBlock>,
    children: Vec<Child>,
    omitted: u32,
}

impl Run {
    /// `member` 块的名字，按到达顺序。
    fn member_names(&self) -> Vec<&str> {
        self.blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Member { .. }))
            .map(|block| block.text.as_str())
            .collect()
    }

    /// `member` 块的条目种类，按到达顺序。
    fn member_entries(&self) -> Vec<MemberEntry> {
        self.blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Member { entry, .. } => Some(*entry),
                _ => None,
            })
            .collect()
    }

    fn child(&self, name: &str) -> Option<&Child> {
        self.children.iter().find(|child| child.name == name)
    }

    fn has(&self, flag: QualityFlag) -> bool {
        self.quality.contains(&flag)
    }
}

fn task_for(
    input: &[u8],
    hint: Option<&str>,
    passwords: &[&str],
    max_children: u32,
    max_child_bytes: u64,
) -> Task {
    let mut task_limits = limits();
    task_limits.max_children = max_children;
    task_limits.max_child_bytes = max_child_bytes;
    Task {
        ocr: None,
        task_id: "01900000-0000-7000-8000-000000000000".into(),
        task_kind: TaskKind::Parse,
        input_len: input.len() as u64,
        input_sha256: crate::input::sha256_hex(input),
        format_hint: hint.map(str::to_string),
        read_block: 4096,
        limits: task_limits,
        passwords: if passwords.is_empty() {
            None
        } else {
            Some(
                passwords
                    .iter()
                    .map(|password| (*password).to_string())
                    .collect(),
            )
        },
        yara: None,
    }
}

fn run_default(input: &[u8], format: ArchiveFormat) -> Run {
    run_with(input, format, &task_for(input, None, &[], 100, 64 << 20))
}

fn run_with(input: &[u8], format: ArchiveFormat, task: &Task) -> Run {
    let mut source = super::super::input::SeekableInput::new(
        MemorySource::new(input),
        input.len() as u64,
        4096,
        1024,
    );
    let task_limits = task.limits;
    let mut sink = MemorySink {
        max_frame: task_limits.max_frame as usize,
        ..MemorySink::default()
    };
    let mut ir = IrEmitter::new(&task_limits);
    let mut children = MemChildren::new(&task_limits);
    let (outcome, report) = {
        let mut emitter = BlockEmitter::new(&mut ir);
        let context = ParserContext {
            task,
            passwords: passwords::Candidates::new(task),
        };
        parse_with_report(
            &mut source,
            format,
            &mut emitter,
            &mut sink,
            &mut children,
            &context,
        )
        .expect("解析不应是会话错误")
    };
    let omitted = children.omitted;
    ir.note_children(children.sent, children.omitted, children.omitted_bytes);
    let summary = ir.finish(&mut sink).expect("finish");
    let mut quality = outcome.quality;
    for flag in summary.quality {
        push_flag(&mut quality, flag);
    }
    Run {
        status: outcome.status,
        quality,
        report,
        blocks: decode_blocks(&sink.frames),
        children: children.children,
        omitted,
    }
}

// ---------------------------------------------------------------------------
// 样本生成器
// ---------------------------------------------------------------------------

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(data).expect("deflate");
    encoder.finish().expect("deflate")
}

fn gzip_with_name(data: &[u8], name: Option<&[u8]>) -> Vec<u8> {
    let mut builder = flate2::GzBuilder::new();
    if let Some(name) = name {
        builder = builder.filename(name);
    }
    let mut encoder = builder.write(Vec::new(), flate2::Compression::best());
    encoder.write_all(data).expect("gzip");
    encoder.finish().expect("gzip")
}

fn bz2(data: &[u8]) -> Vec<u8> {
    let mut encoder = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    encoder.write_all(data).expect("bzip2");
    encoder.finish().expect("bzip2")
}

fn xz(data: &[u8]) -> Vec<u8> {
    let mut encoder =
        lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(0)).expect("xz");
    encoder.write_all(data).expect("xz");
    encoder.finish().expect("xz")
}

// ---- ZIP ----

#[derive(Clone)]
struct ZipEntry {
    name: Vec<u8>,
    flags: u16,
    method: u16,
    data: Vec<u8>,
    crc: u32,
    uncompressed: u64,
    extra: Vec<u8>,
    /// 覆盖中央目录里记录的本地头偏移（重叠式炸弹用）。
    local_offset: Option<u64>,
    /// 覆盖中央目录里记录的压缩后大小（谎报用）。
    compressed_field: Option<u64>,
    /// 覆盖中央目录里记录的解压后大小（谎报用）。
    uncompressed_field: Option<u64>,
    made_by: u16,
    external: u32,
}

impl ZipEntry {
    fn stored(name: &[u8], data: &[u8]) -> Self {
        Self {
            name: name.to_vec(),
            flags: 0,
            method: 0,
            data: data.to_vec(),
            crc: name::crc32(data),
            uncompressed: data.len() as u64,
            extra: Vec::new(),
            local_offset: None,
            compressed_field: None,
            uncompressed_field: None,
            made_by: 20,
            external: 0,
        }
    }

    fn deflated(name: &[u8], data: &[u8]) -> Self {
        Self {
            name: name.to_vec(),
            flags: 0,
            method: 8,
            data: deflate(data),
            crc: name::crc32(data),
            uncompressed: data.len() as u64,
            extra: Vec::new(),
            local_offset: None,
            compressed_field: None,
            uncompressed_field: None,
            made_by: 20,
            external: 0,
        }
    }

    fn dir(name: &str) -> Self {
        Self::stored(name.as_bytes(), b"")
    }
}

/// 手写 ZIP：本地头 + 数据 + 中央目录 + EOCD。`multipart` 置 EOCD 的分卷字段。
fn build_zip(entries: &[ZipEntry], comment: &[u8], multipart: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut offsets = Vec::new();
    for entry in entries {
        offsets.push(out.len() as u64);
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes());
        out.extend_from_slice(&entry.flags.to_le_bytes());
        out.extend_from_slice(&entry.method.to_le_bytes());
        out.extend_from_slice(&0x6000_u16.to_le_bytes());
        out.extend_from_slice(&0x5A21_u16.to_le_bytes());
        out.extend_from_slice(&entry.crc.to_le_bytes());
        out.extend_from_slice(
            &(entry.compressed_field.unwrap_or(entry.data.len() as u64) as u32).to_le_bytes(),
        );
        out.extend_from_slice(
            &(entry.uncompressed_field.unwrap_or(entry.uncompressed) as u32).to_le_bytes(),
        );
        out.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entry.extra.len() as u16).to_le_bytes());
        out.extend_from_slice(&entry.name);
        out.extend_from_slice(&entry.extra);
        out.extend_from_slice(&entry.data);
    }
    let cd_start = out.len() as u64;
    for (entry, offset) in entries.iter().zip(&offsets) {
        out.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        out.extend_from_slice(&entry.made_by.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes());
        out.extend_from_slice(&entry.flags.to_le_bytes());
        out.extend_from_slice(&entry.method.to_le_bytes());
        out.extend_from_slice(&0x6000_u16.to_le_bytes());
        out.extend_from_slice(&0x5A21_u16.to_le_bytes());
        out.extend_from_slice(&entry.crc.to_le_bytes());
        out.extend_from_slice(
            &(entry.compressed_field.unwrap_or(entry.data.len() as u64) as u32).to_le_bytes(),
        );
        out.extend_from_slice(
            &(entry.uncompressed_field.unwrap_or(entry.uncompressed) as u32).to_le_bytes(),
        );
        out.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entry.extra.len() as u16).to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&entry.external.to_le_bytes());
        out.extend_from_slice(&(entry.local_offset.unwrap_or(*offset) as u32).to_le_bytes());
        out.extend_from_slice(&entry.name);
        out.extend_from_slice(&entry.extra);
    }
    let cd_size = out.len() as u64 - cd_start;
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    let disk = u16::from(multipart);
    out.extend_from_slice(&disk.to_le_bytes());
    out.extend_from_slice(&disk.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(cd_size as u32).to_le_bytes());
    out.extend_from_slice(&(cd_start as u32).to_le_bytes());
    out.extend_from_slice(&(comment.len() as u16).to_le_bytes());
    out.extend_from_slice(comment);
    out
}

/// 只有本地头的一卷（`.z01` 这类没有 EOCD 的分卷）。
fn zip_fragment(entry: &ZipEntry) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
    out.extend_from_slice(&20_u16.to_le_bytes());
    out.extend_from_slice(&entry.flags.to_le_bytes());
    out.extend_from_slice(&entry.method.to_le_bytes());
    out.extend_from_slice(&0x6000_u16.to_le_bytes());
    out.extend_from_slice(&0x5A21_u16.to_le_bytes());
    out.extend_from_slice(&entry.crc.to_le_bytes());
    out.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(entry.uncompressed as u32).to_le_bytes());
    out.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entry.extra.len() as u16).to_le_bytes());
    out.extend_from_slice(&entry.name);
    out.extend_from_slice(&entry.extra);
    out.extend_from_slice(&entry.data);
    out
}

/// ZipCrypto（传统加密）：12 字节加密头 + 加密的数据。`check_byte` 是不置标志位 3 时 CRC 的高字节。
fn zipcrypto(password: &[u8], data: &[u8], check_byte: u8) -> Vec<u8> {
    struct Keys {
        key0: u32,
        key1: u32,
        key2: u32,
    }
    impl Keys {
        fn update(&mut self, byte: u8) {
            self.key0 = name::Crc32::update_byte(self.key0, byte);
            self.key1 = self
                .key1
                .wrapping_add(self.key0 & 0xFF)
                .wrapping_mul(134_775_813)
                .wrapping_add(1);
            self.key2 = name::Crc32::update_byte(self.key2, (self.key1 >> 24) as u8);
        }
        fn stream(&self) -> u8 {
            let temp = (self.key2 | 2) & 0xFFFF;
            ((temp.wrapping_mul(temp ^ 1)) >> 8) as u8
        }
    }
    let mut keys = Keys {
        key0: 0x1234_5678,
        key1: 0x2345_6789,
        key2: 0x3456_7890,
    };
    for byte in password {
        keys.update(*byte);
    }
    let mut header = [0_u8; 12];
    for (index, byte) in header.iter_mut().enumerate().take(11) {
        *byte = index as u8;
    }
    header[11] = check_byte;
    let mut out = Vec::new();
    for byte in header {
        out.push(byte ^ keys.stream());
        keys.update(byte);
    }
    for byte in data {
        out.push(byte ^ keys.stream());
        keys.update(*byte);
    }
    out
}

/// 传统加密的条目：`password` 按给的字节加密（GBK 口令由调用方给出 GBK 字节）。
fn zipcrypto_entry(name: &[u8], content: &[u8], password: &[u8]) -> ZipEntry {
    let crc = name::crc32(content);
    let compressed = deflate(content);
    let data = zipcrypto(password, &compressed, (crc >> 24) as u8);
    ZipEntry {
        name: name.to_vec(),
        flags: 1,
        method: 8,
        data,
        crc,
        uncompressed: content.len() as u64,
        extra: Vec::new(),
        local_offset: None,
        compressed_field: None,
        uncompressed_field: None,
        made_by: 20,
        external: 0,
    }
}

/// 用 `zip` crate 生成 AES（AE-2）样本（只在测试里用，写入功能带 getrandom）。
fn zip_aes_entries(entries: &[(&str, &[u8])], password: &str) -> Vec<u8> {
    let mut writer = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        let options = ::zip::write::SimpleFileOptions::default()
            .compression_method(::zip::CompressionMethod::Deflated)
            .with_aes_encryption(::zip::AesMode::Aes256, password);
        writer.start_file(*name, options).expect("AES 条目");
        writer.write_all(data).expect("写数据");
    }
    writer.finish().expect("finish").into_inner()
}

/// 部分加密：一篇 AES、一篇明文。
fn zip_partial_encryption(plain: &[u8], secret: &[u8], password: &str) -> Vec<u8> {
    let mut writer = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "plain.txt",
            ::zip::write::SimpleFileOptions::default()
                .compression_method(::zip::CompressionMethod::Stored),
        )
        .expect("明文条目");
    writer.write_all(plain).expect("写明文");
    writer
        .start_file(
            "secret.txt",
            ::zip::write::SimpleFileOptions::default()
                .compression_method(::zip::CompressionMethod::Deflated)
                .with_aes_encryption(::zip::AesMode::Aes256, password),
        )
        .expect("加密条目");
    writer.write_all(secret).expect("写密文");
    writer.finish().expect("finish").into_inner()
}

// ---- tar ----

fn put_octal(field: &mut [u8], value: u64) {
    let width = field.len() - 1;
    let text = format!("{value:0width$o}");
    let bytes = text.as_bytes();
    let start = width.saturating_sub(bytes.len());
    for byte in field.iter_mut() {
        *byte = b'0';
    }
    field[start..width].copy_from_slice(&bytes[bytes.len().saturating_sub(width)..]);
    field[width] = 0;
}

fn tar_header(
    name: &[u8],
    prefix: &[u8],
    typeflag: u8,
    size: u64,
    mtime: u64,
    link: &[u8],
) -> [u8; 512] {
    let mut header = [0_u8; 512];
    header[..name.len().min(100)].copy_from_slice(&name[..name.len().min(100)]);
    put_octal(&mut header[100..108], 0o644);
    put_octal(&mut header[108..116], 0);
    put_octal(&mut header[116..124], 0);
    put_octal(&mut header[124..136], size);
    put_octal(&mut header[136..148], mtime);
    header[148..156].fill(b' ');
    header[156] = typeflag;
    header[157..157 + link.len().min(100)].copy_from_slice(&link[..link.len().min(100)]);
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    header[345..345 + prefix.len().min(155)].copy_from_slice(&prefix[..prefix.len().min(155)]);
    let sum: u64 = header.iter().map(|byte| u64::from(*byte)).sum();
    let text = format!("{sum:06o}");
    header[148..154].copy_from_slice(text.as_bytes());
    header[154] = 0;
    header[155] = b' ';
    header
}

fn tar_append(out: &mut Vec<u8>, header: &[u8; 512], data: &[u8]) {
    out.extend_from_slice(header);
    out.extend_from_slice(data);
    let padding = (512 - data.len() % 512) % 512;
    out.extend(std::iter::repeat_n(0_u8, padding));
}

fn tar_end(out: &mut Vec<u8>) {
    out.extend(std::iter::repeat_n(0_u8, 1024));
}

/// PAX 记录：`"<总长> key=value\n"`（总长含自身数字与空格）。
fn pax_record(key: &[u8], value: &[u8]) -> Vec<u8> {
    let body = key.len() + 1 + value.len() + 1;
    let mut total = body + 2;
    loop {
        let candidate = body + total.to_string().len() + 1;
        if candidate == total {
            break;
        }
        total = candidate;
    }
    let mut record = format!("{total} ").into_bytes();
    record.extend_from_slice(key);
    record.push(b'=');
    record.extend_from_slice(value);
    record.push(b'\n');
    record
}

fn tar_with_entries(entries: &[(&[u8], &[u8], &[u8])]) -> Vec<u8> {
    // (名字, 内容, 符号链接目标)；内容非空的是普通文件，链接目标非空的是符号链接。
    let mut out = Vec::new();
    for (name, content, link) in entries {
        let typeflag = if !link.is_empty() {
            b'2'
        } else if name.ends_with(b"/") {
            b'5'
        } else {
            b'0'
        };
        let header = tar_header(
            name,
            b"",
            typeflag,
            content.len() as u64,
            1_700_000_000,
            link,
        );
        tar_append(&mut out, &header, content);
    }
    tar_end(&mut out);
    out
}

// ---- 7z ----

/// 用 `sevenz-rust2` 生成 7z（只在测试里用）。`directory` 为真的条目不写入内容。
fn sevenz(
    files: &[(&str, Option<&[u8]>)],
    password: Option<&str>,
    encrypt_header: bool,
) -> Vec<u8> {
    let mut writer = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).expect("7z writer");
    writer.set_encrypt_header(encrypt_header);
    if let Some(password) = password {
        let aes = sevenz_rust2::encoder_options::AesEncoderOptions::new(
            sevenz_rust2::Password::from(password),
        );
        writer.set_content_methods(vec![
            aes.into(),
            sevenz_rust2::EncoderConfiguration::new(sevenz_rust2::EncoderMethod::LZMA2),
        ]);
    }
    for (name, data) in files {
        let mut entry = sevenz_rust2::ArchiveEntry::new();
        entry.name = (*name).to_string();
        match data {
            Some(bytes) => {
                writer
                    .push_archive_entry(entry, Some(Cursor::new(bytes.to_vec())))
                    .expect("7z 条目");
            }
            None => {
                entry.is_directory = true;
                writer
                    .push_archive_entry::<Cursor<Vec<u8>>>(entry, None)
                    .expect("7z 目录");
            }
        }
    }
    writer.finish().expect("7z finish").into_inner()
}

/// 固实 7z：所有文件放进一个压缩块（库的 `push_archive_entries`）。
fn sevenz_solid(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).expect("7z writer");
    let entries: Vec<sevenz_rust2::ArchiveEntry> = files
        .iter()
        .map(|(name, _)| sevenz_rust2::ArchiveEntry::new_file(name))
        .collect();
    let readers: Vec<sevenz_rust2::SourceReader<Cursor<Vec<u8>>>> = files
        .iter()
        .map(|(_, data)| sevenz_rust2::SourceReader::new(Cursor::new(data.to_vec())))
        .collect();
    writer
        .push_archive_entries(entries, readers)
        .expect("固实块");
    writer.finish().expect("7z finish").into_inner()
}

// ---------------------------------------------------------------------------
// ZIP
// ---------------------------------------------------------------------------

// REQ: ING-009（ZIP 的成员清单、子文件回传与注释）
#[test]
fn ing_009_zip_lists_members_and_sends_children() {
    let zip = build_zip(
        &[
            ZipEntry::stored(b"a.txt", b"hello"),
            ZipEntry::dir("dir/"),
            ZipEntry::deflated(b"b.bin", &b"world world world".repeat(10)),
            ZipEntry::stored(b"empty.txt", b""),
            ZipEntry::stored(b"nul\0name.txt", b"x"),
        ],
        b"note",
        false,
    );
    let run = run_default(&zip, ArchiveFormat::Zip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert!(run.quality.is_empty(), "{:?}", run.quality);
    assert_eq!(
        run.member_names(),
        ["a.txt", "dir/", "b.bin", "empty.txt", "nulname.txt"]
    );
    assert_eq!(
        run.member_entries(),
        [
            MemberEntry::File,
            MemberEntry::Dir,
            MemberEntry::File,
            MemberEntry::File,
            MemberEntry::File
        ]
    );
    assert_eq!(run.children.len(), 4);
    let a = run.child("a.txt").expect("a.txt 子文件");
    assert_eq!(a.data, b"hello");
    assert_eq!(a.relation, ChildRelation::ArchiveMember);
    assert!(a.name_raw.is_none());
    let b = run.child("b.bin").expect("b.bin 子文件");
    assert_eq!(b.data, b"world world world".repeat(10));
    // 空文件也是子文件（0 字节）
    assert!(run.child("empty.txt").expect("空文件").data.is_empty());
    // 名字里的 NUL 去掉（核心拒收含 NUL 的字符串）
    assert!(run.child("nulname.txt").is_some());
    // 压缩包注释是 metadata 块
    let comment = run
        .blocks
        .iter()
        .find(|block| matches!(&block.kind, BlockKind::Metadata { name } if name == "comment"))
        .expect("注释块");
    assert_eq!(comment.text, "note");
    // 成员块带定位与属性（注释的 metadata 块在成员之前）
    let member = run
        .blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::Member { .. }))
        .expect("成员块");
    assert_eq!(member.locator.member.as_deref(), Some("a.txt"));
    assert!(matches!(
        member.kind,
        BlockKind::Member {
            size: Some(5),
            encrypted: Some(false),
            ..
        }
    ));
}

// REQ: ING-010（ZIP 名字的编码：GBK 不置位、Unicode Path、CP437 退路、原样保留 ../ 与绝对路径）
#[test]
fn ing_010_zip_name_encodings() {
    let gbk = [0xB1, 0xA8, 0xB8, 0xE6, b'.', b't', b'x', b't'];
    // Unicode Path 扩展字段：版本 1、原名的 CRC、UTF-8 的名字
    let mut body = vec![1];
    body.extend_from_slice(&name::crc32(&gbk).to_le_bytes());
    body.extend_from_slice("报告.txt".as_bytes());
    let mut extra = Vec::new();
    extra.extend_from_slice(&0x7075_u16.to_le_bytes());
    extra.extend_from_slice(&(body.len() as u16).to_le_bytes());
    extra.extend_from_slice(&body);
    let mut unicode_entry = ZipEntry::stored(&gbk, b"x");
    unicode_entry.extra = extra;

    let zip = build_zip(
        &[
            {
                let mut entry = ZipEntry::stored(&gbk, b"one");
                entry.flags = 0;
                entry
            },
            unicode_entry,
            ZipEntry::stored(&[0x82], b"two"),
            ZipEntry::stored(b"../../etc/passwd", b"three"),
            ZipEntry::stored(b"/abs/path", b"four"),
        ],
        b"",
        false,
    );
    let run = run_default(&zip, ArchiveFormat::Zip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(
        run.member_names(),
        ["报告.txt", "报告.txt", "é", "../../etc/passwd", "/abs/path"]
    );
    // GBK：带原始字节与编码
    let first = run.child("报告.txt").expect("GBK 子文件");
    assert_eq!(first.name_encoding, Some(NameEncoding::Gb18030));
    assert_eq!(first.name_raw.as_deref(), Some(&gbk[..]));
    // CP437 退路
    let cp = run.child("é").expect("CP437 子文件");
    assert_eq!(cp.name_encoding, Some(NameEncoding::Cp437));
    assert_eq!(cp.name_raw.as_deref(), Some(&[0x82][..]));
    // `../` 与绝对路径原样保留，从不当路径用
    assert!(run.child("../../etc/passwd").is_some());
    assert!(run.child("/abs/path").is_some());
}

// REQ: SBX-005（重叠式 ZIP 是炸弹特征，整份以 archive_limit 结束）
#[test]
fn sbx_005_zip_overlapping_entries_are_archive_limit() {
    let first = ZipEntry::stored(b"big.txt", &[b'A'; 200]);
    let mut second = ZipEntry::stored(b"overlap.txt", b"tiny");
    second.local_offset = Some(40); // 落在第一篇的数据里
    let zip = build_zip(&[first, second], b"", false);
    let run = run_default(&zip, ArchiveFormat::Zip);
    assert_eq!(run.status, DoneStatus::ArchiveLimit);
    assert!(run.blocks.is_empty());
    assert!(run.children.is_empty());
}

// REQ: SBX-005（ZIP 单成员高压缩比：解压后超过 64 MiB 且超过压缩后字节的 1,000 倍）
#[test]
fn sbx_005_zip_member_with_high_compression_ratio_is_archive_limit() {
    let zeros = vec![0_u8; 70 * 1024 * 1024];
    let entry = ZipEntry::deflated(b"bomb.bin", &zeros);
    let ratio = entry.uncompressed as f64 / entry.data.len() as f64;
    assert!(ratio > 1000.0, "样本的压缩比 {ratio} 不够 1000");
    let zip = build_zip(&[entry], b"", false);
    let run = run_default(&zip, ArchiveFormat::Zip);
    assert_eq!(run.status, DoneStatus::ArchiveLimit);
}

// REQ: ING-009（成员数超过 max_children：之后的只列出不回传，标 truncated）
#[test]
fn ing_009_zip_members_beyond_max_children_are_listed_not_sent() {
    let entries: Vec<ZipEntry> = (0..5)
        .map(|index| ZipEntry::stored(format!("f{index}.txt").as_bytes(), b"x"))
        .collect();
    let zip = build_zip(&entries, b"", false);
    let task = task_for(&zip, None, &[], 2, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(
        run.member_names(),
        ["f0.txt", "f1.txt", "f2.txt", "f3.txt", "f4.txt"]
    );
    assert_eq!(run.children.len(), 2);
    assert_eq!(run.omitted, 3);
    assert!(run.has(QualityFlag::Truncated));
}

// REQ: ING-009（自报长度小于实际：该成员不回传，容器标 partial_failure）
#[test]
fn ing_009_zip_member_with_a_short_declared_size_is_not_sent() {
    let content = b"0123456789";
    let mut entry = ZipEntry::deflated(b"lie.txt", content);
    entry.uncompressed_field = Some(5); // 少报
    let zip = build_zip(&[entry], b"", false);
    let run = run_default(&zip, ArchiveFormat::Zip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert!(run.has(QualityFlag::PartialFailure));
    assert_eq!(run.member_names(), ["lie.txt"]);
    assert!(run.children.is_empty(), "谎报长度的成员不回传");
}

// REQ: ING-009（ZIP 传统加密：ASCII 与 GBK 口令；口令不进任何输出）
#[test]
fn ing_009_zip_traditional_encryption_ascii_and_gbk_passwords() {
    let ascii = zipcrypto_entry(b"secret.txt", b"top secret", b"secret");
    let zip = build_zip(&[ascii], b"", false);
    let task = task_for(&zip, None, &["wrong", "secret"], 100, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.report.password_index, Some(1));
    assert_eq!(run.child("secret.txt").expect("子文件").data, b"top secret");

    // GBK 口令：候选按 UTF-8 的字节试过之后再按 GB18030 的字节试
    let gbk_password = [0xB1, 0xA8, 0xB8, 0xE6]; // “报告”
    let entry = zipcrypto_entry(b"note.txt", b"gbk content", &gbk_password);
    let zip = build_zip(&[entry], b"", false);
    let task = task_for(&zip, None, &["报告"], 100, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.report.password_index, Some(0));
    assert_eq!(run.child("note.txt").expect("子文件").data, b"gbk content");
}

// REQ: ING-009（口令全错：password_required，成员清单照常）
#[test]
fn ing_009_zip_all_passwords_wrong_requires_a_password() {
    let entry = zipcrypto_entry(b"secret.txt", b"top secret", b"right");
    let zip = build_zip(std::slice::from_ref(&entry), b"", false);
    // 选一个校验字节不会碰巧对上的错误口令（ZipCrypto 的校验字节有 1/256 的误报）。
    let expected = (name::crc32(b"top secret") >> 24) as u8;
    let mut wrong = String::new();
    for index in 0..1000 {
        let candidate = format!("wrong{index}");
        if zipcrypto_check_byte(candidate.as_bytes(), &entry.data[..12]) != expected {
            wrong = candidate;
            break;
        }
    }
    assert!(!wrong.is_empty(), "找一个校验字节不对的口令");
    let task = task_for(&zip, None, &[&wrong], 100, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::PasswordRequired);
    assert!(run.has(QualityFlag::PasswordRequired));
    assert_eq!(run.member_names(), ["secret.txt"]);
    assert!(run.children.is_empty());
    assert_eq!(run.report.password_index, None);
}

// REQ: ING-009（传统加密的校验字节 1/256 误报：CRC 再确认否决候选，仍是等口令，不是数据坏，D63 第 2 点）
#[test]
fn ing_009_zip_traditional_check_byte_false_positive_still_waits_for_a_password() {
    let entry = zipcrypto_entry(b"secret.txt", b"top secret", b"right");
    let zip = build_zip(std::slice::from_ref(&entry), b"", false);
    let expected = (name::crc32(b"top secret") >> 24) as u8;
    let mut candidate = String::new();
    for index in 0..10_000 {
        let wrong = format!("wrong{index}");
        if zipcrypto_check_byte(wrong.as_bytes(), &entry.data[..12]) == expected {
            candidate = wrong;
            break;
        }
    }
    assert!(!candidate.is_empty(), "找一个校验字节碰巧对上的错误口令");
    let task = task_for(&zip, None, &[&candidate], 100, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::PasswordRequired);
    assert!(run.has(QualityFlag::PasswordRequired));
    assert!(run.children.is_empty());
    assert_eq!(run.report.password_index, None);
}

/// 用给定口令解密 12 字节的 ZipCrypto 头，返回最后一个明文字节（校验字节）。
fn zipcrypto_check_byte(password: &[u8], encrypted_header: &[u8]) -> u8 {
    let mut key0 = 0x1234_5678_u32;
    let mut key1 = 0x2345_6789_u32;
    let mut key2 = 0x3456_7890_u32;
    let update = |byte: u8, key0: &mut u32, key1: &mut u32, key2: &mut u32| {
        *key0 = name::Crc32::update_byte(*key0, byte);
        *key1 = key1
            .wrapping_add(*key0 & 0xFF)
            .wrapping_mul(134_775_813)
            .wrapping_add(1);
        *key2 = name::Crc32::update_byte(*key2, (*key1 >> 24) as u8);
    };
    for byte in password {
        update(*byte, &mut key0, &mut key1, &mut key2);
    }
    let mut last = 0_u8;
    for byte in encrypted_header {
        let temp = (key2 | 2) & 0xFFFF;
        let stream = ((temp.wrapping_mul(temp ^ 1)) >> 8) as u8;
        last = *byte ^ stream;
        update(last, &mut key0, &mut key1, &mut key2);
    }
    last
}

// REQ: ING-009（WinZip AES-256：口令正确解开，错误时等口令）
#[test]
fn ing_009_zip_winzip_aes256() {
    let content = b"aes protected content";
    let zip = zip_aes_entries(&[("aes.txt", content)], "p@ss");
    let task = task_for(&zip, None, &["p@ss"], 100, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.report.password_index, Some(0));
    assert_eq!(run.child("aes.txt").expect("子文件").data, content);

    let task = task_for(&zip, None, &["wrong"], 100, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::PasswordRequired);
    assert!(run.children.is_empty());
    assert_eq!(run.member_names(), ["aes.txt"]);
}

// REQ: ING-009（部分加密：能展开的先展开，其余等口令，带已有结果）
#[test]
fn ing_009_zip_partial_encryption_sends_plain_members_first() {
    let zip = zip_partial_encryption(b"plain data", b"secret data", "pw");
    let task = task_for(&zip, None, &[], 100, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::PasswordRequired);
    assert!(run.has(QualityFlag::PasswordRequired));
    assert_eq!(run.member_names(), ["plain.txt", "secret.txt"]);
    assert_eq!(
        run.child("plain.txt").expect("明文子文件").data,
        b"plain data"
    );
    assert!(run.child("secret.txt").is_none());
    assert_eq!(run.report.password_index, None);

    let task = task_for(&zip, None, &["pw"], 100, 64 << 20);
    let run = run_with(&zip, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.report.password_index, Some(0));
    assert_eq!(
        run.child("secret.txt").expect("加密子文件").data,
        b"secret data"
    );
}

// REQ: ING-009（分卷：列出能列出的，质量标记 multi_volume；不是 partial_failure，核心照常落库）
#[test]
fn ing_009_zip_multipart_is_flagged() {
    let zip = build_zip(&[ZipEntry::stored(b"a.txt", b"x")], b"", true);
    let run = run_default(&zip, ArchiveFormat::Zip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert!(run.has(QualityFlag::MultiVolume));
    assert!(!run.has(QualityFlag::PartialFailure));
    assert_eq!(run.member_names(), ["a.txt"]);
    assert!(run.children.is_empty(), "分卷的数据不在本卷，不回传");

    // 只有本地头的一卷（`.z01`）：没有 EOCD，照样能列出名字
    let fragment = zip_fragment(&ZipEntry::stored(b"part.txt", b"x"));
    let task = task_for(&fragment, Some("z01"), &[], 100, 64 << 20);
    let run = run_with(&fragment, ArchiveFormat::Zip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert!(run.has(QualityFlag::MultiVolume));
    assert_eq!(run.member_names(), ["part.txt"]);

    // 卷首签名可在没有扩展名提示时认出分卷；签名之后的本地头仍可列出。
    let signed = [b"PK\x07\x08".as_slice(), &fragment].concat();
    let run = run_default(&signed, ArchiveFormat::Zip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert!(run.has(QualityFlag::MultiVolume));
    assert_eq!(run.member_names(), ["part.txt"]);
}

#[test]
fn ing_009_zip_missing_eocd_without_split_marker_is_truncated() {
    let zip = build_zip(&[ZipEntry::stored(b"report.txt", &[0; 128])], b"", false);
    let fragment = &zip[..64];
    let task = task_for(fragment, Some("zip"), &[], 100, 64 << 20);
    let run = run_with(fragment, ArchiveFormat::Zip, &task);
    assert!(!run.has(QualityFlag::MultiVolume));
    assert!(run.has(QualityFlag::Truncated));
    assert_eq!(run.member_names(), ["report.txt"]);
    assert!(run.children.is_empty());
}

// REQ: SBX-005（截断与损坏的 ZIP 不 panic）
#[test]
fn sbx_005_truncated_and_corrupt_zip_does_not_panic() {
    let zip = build_zip(
        &[
            ZipEntry::stored(b"a.txt", b"hello"),
            ZipEntry::deflated(b"b.txt", b"world world"),
        ],
        b"comment",
        false,
    );
    for cut in [0, 1, 5, 22, zip.len() / 2, zip.len() - 1] {
        let _ = run_default(&zip[..cut], ArchiveFormat::Zip);
    }
    for index in [0, 10, zip.len() / 3, zip.len() - 10] {
        let mut corrupt = zip.clone();
        corrupt[index] ^= 0xFF;
        let _ = run_default(&corrupt, ArchiveFormat::Zip);
    }
}

// ---------------------------------------------------------------------------
// tar 与单文件压缩
// ---------------------------------------------------------------------------

// REQ: ING-010（tar 的 GBK 名字与 PAX 的 UTF-8 路径）
#[test]
fn ing_010_tar_gbk_names_and_pax_paths() {
    let gbk = [0xB1, 0xA8, 0xB8, 0xE6, b'.', b't', b'x', b't'];
    let mut out = Vec::new();
    let header = tar_header(&gbk, b"", b'0', 3, 1_700_000_000, b"");
    tar_append(&mut out, &header, b"gbk");
    // PAX 的 path（UTF-8）：覆盖下一个条目的名字
    let record = pax_record(b"path", "更深/报告.txt".as_bytes());
    let pax_header = tar_header(
        b"PaxHeaders/entry",
        b"",
        b'x',
        record.len() as u64,
        1_700_000_000,
        b"",
    );
    tar_append(&mut out, &pax_header, &record);
    let header = tar_header(b"placeholder.txt", b"", b'0', 3, 1_700_000_000, b"");
    tar_append(&mut out, &header, b"pax");
    tar_end(&mut out);

    let run = run_default(&out, ArchiveFormat::Tar);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.member_names(), ["报告.txt", "更深/报告.txt"]);
    let gbk_child = run
        .children
        .iter()
        .find(|child| child.name == "报告.txt")
        .expect("GBK 名字的子文件");
    assert_eq!(gbk_child.name_encoding, Some(NameEncoding::Gb18030));
    assert_eq!(gbk_child.name_raw.as_deref(), Some(&gbk[..]));
    let pax_child = run
        .children
        .iter()
        .find(|child| child.name == "更深/报告.txt")
        .expect("PAX 名字的子文件");
    assert!(pax_child.name_raw.is_none(), "PAX 的路径是严格 UTF-8");
    assert_eq!(pax_child.data, b"pax");
}

// REQ: ING-009（tar 的符号链接与硬链接只列出、不跟随；目录也列出）
#[test]
fn ing_009_tar_links_are_listed_not_followed() {
    let mut out = Vec::new();
    let dir = tar_header(b"dir/", b"", b'5', 0, 1_700_000_000, b"");
    tar_append(&mut out, &dir, b"");
    let file = tar_header(b"dir/file.txt", b"", b'0', 4, 1_700_000_000, b"");
    tar_append(&mut out, &file, b"data");
    let symlink = tar_header(b"link", b"", b'2', 0, 1_700_000_000, b"dir/file.txt");
    tar_append(&mut out, &symlink, b"");
    let hardlink = tar_header(b"hard", b"", b'1', 0, 1_700_000_000, b"dir/file.txt");
    tar_append(&mut out, &hardlink, b"");
    tar_end(&mut out);

    let run = run_default(&out, ArchiveFormat::Tar);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.member_names(), ["dir/", "dir/file.txt", "link", "hard"]);
    assert_eq!(
        run.member_entries(),
        [
            MemberEntry::Dir,
            MemberEntry::File,
            MemberEntry::Link,
            MemberEntry::Link
        ]
    );
    assert_eq!(run.children.len(), 1);
    assert_eq!(run.child("dir/file.txt").expect("子文件").data, b"data");
}

// REQ: ING-009（PAX 的 size 覆盖头里的长度）
#[test]
fn ing_009_tar_pax_size_override() {
    let mut out = Vec::new();
    let record = pax_record(b"size", b"4");
    let pax_header = tar_header(b"PaxHeaders/size", b"", b'x', record.len() as u64, 0, b"");
    tar_append(&mut out, &pax_header, &record);
    let header = tar_header(b"file.txt", b"", b'0', 99, 0, b"");
    tar_append(&mut out, &header, b"data");
    tar_end(&mut out);
    let run = run_default(&out, ArchiveFormat::Tar);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.member_names(), ["file.txt"]);
    assert_eq!(run.child("file.txt").expect("子文件").data, b"data");
}

// REQ: ING-009（gzip 的单文件压缩：名称取 FNAME；没有时叫 data）
#[test]
fn ing_009_gzip_single_file_uses_the_header_name() {
    let gz = gzip_with_name(b"hello gzip", Some(b"inner.txt"));
    let run = run_default(&gz, ArchiveFormat::Gzip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.children.len(), 1);
    assert_eq!(run.children[0].name, "inner.txt");
    assert_eq!(run.children[0].data, b"hello gzip");

    let gz = gzip_with_name(b"no name", None);
    let run = run_default(&gz, ArchiveFormat::Gzip);
    assert_eq!(run.children[0].name, "data");
}

// REQ: ING-009（bzip2 与 xz 的单文件压缩叫 data）
#[test]
fn ing_009_bzip2_and_xz_single_file_are_named_data() {
    for (blob, format) in [
        (bz2(b"hello bzip2"), ArchiveFormat::Bzip2),
        (xz(b"hello xz"), ArchiveFormat::Xz),
    ] {
        let run = run_default(&blob, format);
        assert_eq!(run.status, DoneStatus::Ok);
        assert_eq!(run.children.len(), 1);
        assert_eq!(run.children[0].name, "data");
    }
}

// REQ: ING-009（tar.gz / tar.bz2 / tar.xz 一次展开到底：成员直接是压缩包的子文件）
#[test]
fn ing_009_compressed_tar_expands_to_members_in_one_pass() {
    let tar = tar_with_entries(&[
        (b"a.txt", b"alpha", b""),
        (b"dir/", b"", b""),
        (b"dir/b.txt", b"beta", b""),
    ]);
    let cases = [
        (gzip_with_name(&tar, None), ArchiveFormat::Gzip),
        (bz2(&tar), ArchiveFormat::Bzip2),
        (xz(&tar), ArchiveFormat::Xz),
    ];
    for (blob, format) in cases {
        let run = run_default(&blob, format);
        assert_eq!(run.status, DoneStatus::Ok);
        assert_eq!(run.member_names(), ["a.txt", "dir/", "dir/b.txt"]);
        assert_eq!(run.children.len(), 2, "目录不回传子文件");
        assert_eq!(run.child("a.txt").expect("a.txt").data, b"alpha");
        assert_eq!(run.child("dir/b.txt").expect("b.txt").data, b"beta");
    }
}

// REQ: ING-009（声明扩展名是 tar 系列时，即使前 512 字节没有 ustar 也按 tar 展开）
#[test]
fn ing_009_tar_hint_forces_tar_expansion() {
    // 老式（v7）tar 没有 ustar 魔数，只有扩展名提示
    let mut out = Vec::new();
    let mut header = tar_header(b"old.txt", b"", b'0', 3, 0, b"");
    header[257..263].fill(0);
    // 重新算校验和
    header[148..156].fill(b' ');
    let sum: u64 = header.iter().map(|byte| u64::from(*byte)).sum();
    header[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
    tar_append(&mut out, &header, b"old");
    tar_end(&mut out);
    let blob = gzip_with_name(&out, None);
    let task = task_for(&blob, Some("tgz"), &[], 100, 64 << 20);
    let run = run_with(&blob, ArchiveFormat::Gzip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.member_names(), ["old.txt"]);
    assert_eq!(run.child("old.txt").expect("子文件").data, b"old");
}

// REQ: SBX-005（gz / bz2 / xz 单文件的高压缩比是炸弹）
#[test]
fn sbx_005_single_file_compression_bombs_are_archive_limit() {
    let zeros = vec![0_u8; 70 * 1024 * 1024];
    for (blob, format) in [
        (gzip_with_name(&zeros, None), ArchiveFormat::Gzip),
        (bz2(&zeros), ArchiveFormat::Bzip2),
        (xz(&zeros), ArchiveFormat::Xz),
    ] {
        assert!(
            (zeros.len() as f64) / (blob.len() as f64) > 1000.0,
            "格式 {format:?} 的样本压缩比不够 1000（{} / {}）",
            zeros.len(),
            blob.len()
        );
        let run = run_default(&blob, format);
        assert_eq!(run.status, DoneStatus::ArchiveLimit, "格式 {format:?}");
    }
}

// REQ: ING-009（tar 的空文件是一个 0 字节子文件）
#[test]
fn ing_009_tar_empty_file_is_a_child() {
    let tar = tar_with_entries(&[(b"empty.txt", b"", b""), (b"a.txt", b"x", b"")]);
    let run = run_default(&tar, ArchiveFormat::Tar);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.member_names(), ["empty.txt", "a.txt"]);
    assert_eq!(run.children.len(), 2);
    assert!(run.child("empty.txt").expect("空文件").data.is_empty());
}

// REQ: SBX-005（截断与损坏的 tar / gz / bz2 / xz 不 panic）
#[test]
fn sbx_005_truncated_and_corrupt_tar_and_compression_do_not_panic() {
    let tar = tar_with_entries(&[(b"a.txt", b"hello world", b"")]);
    let gz = gzip_with_name(&tar, None);
    let bzip = bz2(&tar);
    let xz_blob = xz(&tar);
    for (blob, format) in [
        (tar.clone(), ArchiveFormat::Tar),
        (gz.clone(), ArchiveFormat::Gzip),
        (bzip.clone(), ArchiveFormat::Bzip2),
        (xz_blob.clone(), ArchiveFormat::Xz),
    ] {
        // 定长截断点可能比样本本身长（flate2 的后端不同，压缩结果的大小也不同）：截到样本长度。
        for cut in [0, 1, 100, blob.len() / 2, blob.len() - 1] {
            let _ = run_default(&blob[..cut.min(blob.len())], format);
        }
        for index in [0, 5, blob.len() / 3, blob.len().saturating_sub(5)] {
            let mut corrupt = blob.clone();
            corrupt[index] ^= 0xFF;
            let _ = run_default(&corrupt, format);
        }
    }
}

// ---------------------------------------------------------------------------
// 7z
// ---------------------------------------------------------------------------

// REQ: ING-009（7z 的成员清单、UTF-16 名字与子文件）
#[test]
fn ing_009_sevenz_lists_members_and_sends_children() {
    let archive = sevenz(
        &[
            ("a.txt", Some(b"alpha".as_slice())),
            ("dir", None),
            ("dir/b.txt", Some(b"beta".as_slice())),
            ("empty.txt", Some(b"".as_slice())),
        ],
        None,
        false,
    );
    let run = run_default(&archive, ArchiveFormat::SevenZip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(
        run.member_names(),
        ["a.txt", "dir", "dir/b.txt", "empty.txt"]
    );
    assert_eq!(
        run.member_entries(),
        [
            MemberEntry::File,
            MemberEntry::Dir,
            MemberEntry::File,
            MemberEntry::File
        ]
    );
    assert!(run.child("empty.txt").expect("空文件").data.is_empty());
    assert_eq!(run.child("a.txt").expect("a.txt").data, b"alpha");
    assert_eq!(run.child("dir/b.txt").expect("b.txt").data, b"beta");
    // 7z 的名字是 UTF-16LE：原始字节一律带上
    let child = run.child("a.txt").expect("a.txt");
    assert_eq!(child.name_encoding, Some(NameEncoding::Utf16));
    assert_eq!(
        child.name_raw.as_deref(),
        Some(
            &"a.txt"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()[..]
        )
    );
}

// REQ: ING-009（7z 固实：多个文件共用一个文件夹，按子流边界解码，全部回传）
#[test]
fn ing_009_sevenz_solid_archive_sends_all_members() {
    let archive = sevenz_solid(&[
        ("one.txt", b"first member".as_slice()),
        ("two.txt", b"second member".as_slice()),
        ("three.bin", &[0xA5_u8; 4096][..]),
    ]);
    let run = run_default(&archive, ArchiveFormat::SevenZip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.member_names(), ["one.txt", "two.txt", "three.bin"]);
    assert_eq!(run.child("one.txt").expect("one").data, b"first member");
    assert_eq!(run.child("two.txt").expect("two").data, b"second member");
    assert_eq!(
        run.child("three.bin").expect("three").data,
        &[0xA5_u8; 4096][..]
    );
}

// REQ: SBX-005（7z 的单成员高压缩比是炸弹）
#[test]
fn sbx_005_sevenz_member_with_high_compression_ratio_is_archive_limit() {
    let zeros = vec![0_u8; 70 * 1024 * 1024];
    let archive = sevenz(&[("bomb.bin", Some(zeros.as_slice()))], None, false);
    assert!(
        (zeros.len() as f64) / (archive.len() as f64) > 1000.0,
        "样本的压缩比不够 1000"
    );
    let run = run_default(&archive, ArchiveFormat::SevenZip);
    assert_eq!(run.status, DoneStatus::ArchiveLimit);
}

// REQ: ING-009（7z 的 AES：候选口令解开内容）
#[test]
fn ing_009_sevenz_aes_content_encryption() {
    let archive = sevenz(
        &[("secret.txt", Some(b"7z aes content".as_slice()))],
        Some("pw"),
        false,
    );
    let task = task_for(&archive, None, &["nope", "pw"], 100, 64 << 20);
    let run = run_with(&archive, ArchiveFormat::SevenZip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.report.password_index, Some(1));
    assert_eq!(
        run.child("secret.txt").expect("子文件").data,
        b"7z aes content"
    );

    let task = task_for(&archive, None, &["nope"], 100, 64 << 20);
    let run = run_with(&archive, ArchiveFormat::SevenZip, &task);
    assert_eq!(run.status, DoneStatus::PasswordRequired);
    assert!(run.has(QualityFlag::PasswordRequired));
    assert_eq!(run.member_names(), ["secret.txt"]);
    assert!(run.children.is_empty());
}

// REQ: ING-009（7z 的头部加密：没有口令连成员名都没有；有口令时解开）
#[test]
fn ing_009_sevenz_encrypted_header() {
    let archive = sevenz(
        &[("hidden.txt", Some(b"header secret".as_slice()))],
        Some("pw"),
        true,
    );
    let task = task_for(&archive, None, &[], 100, 64 << 20);
    let run = run_with(&archive, ArchiveFormat::SevenZip, &task);
    assert_eq!(run.status, DoneStatus::PasswordRequired);
    assert!(run.has(QualityFlag::PasswordRequired));
    assert!(run.member_names().is_empty(), "头部加密时没有成员名");

    let task = task_for(&archive, None, &["pw"], 100, 64 << 20);
    let run = run_with(&archive, ArchiveFormat::SevenZip, &task);
    assert_eq!(run.status, DoneStatus::Ok);
    assert_eq!(run.report.password_index, Some(0));
    assert_eq!(run.member_names(), ["hidden.txt"]);
    assert_eq!(
        run.child("hidden.txt").expect("子文件").data,
        b"header secret"
    );
}

// REQ: ING-009（7z 分卷：下一个头在别的卷里时认出来，质量标记 multi_volume）
#[test]
fn ing_009_sevenz_multipart_is_flagged() {
    let archive = sevenz(&[("a.txt", Some(b"x".as_slice()))], None, false);
    let first_volume = &archive[..32];
    let run = run_default(first_volume, ArchiveFormat::SevenZip);
    assert_eq!(run.status, DoneStatus::Ok);
    assert!(run.has(QualityFlag::MultiVolume));
    assert!(!run.has(QualityFlag::PartialFailure));
}

// REQ: SBX-005（截断与损坏的 7z 不 panic）
#[test]
fn sbx_005_truncated_and_corrupt_sevenz_does_not_panic() {
    let archive = sevenz(
        &[
            ("a.txt", Some(b"hello".as_slice())),
            ("b.txt", Some(b"world".as_slice())),
        ],
        None,
        false,
    );
    for cut in [0, 1, 32, 40, archive.len() / 2, archive.len() - 1] {
        let _ = run_default(&archive[..cut], ArchiveFormat::SevenZip);
    }
    for index in [6, 12, 32, 40, archive.len() / 2, archive.len() - 5] {
        let mut corrupt = archive.clone();
        corrupt[index] ^= 0xFF;
        let _ = run_default(&corrupt, ArchiveFormat::SevenZip);
    }
}
