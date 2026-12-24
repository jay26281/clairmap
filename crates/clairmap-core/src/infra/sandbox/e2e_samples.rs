//! 端到端用例（生产构建的 worker）用的样本：都在测试代码里生成（ADR-0036 D69 第 1 点：炸弹与恶意样本不提交成品）。
//! 只写最小、合法的形状。核心不依赖压缩库，所以压缩包的成员都不压缩，gzip 用 DEFLATE 的非压缩块。
//!
//! - ZIP：stored 成员；可选 ZipCrypto 加密（PKWARE 传统加密，口令按字节算）；可选条目区间重叠（重叠式 ZIP 炸弹）；
//! - ustar 与 gzip（tar.gz）；
//! - 7z：每个文件一个文件夹，Copy coder，头部不加密；
//! - eml（带一个附件）、xlsx（带一张嵌入图片与一行隐藏行）、apk（二进制 AXML 清单、assets 与 res）。
//!
//! 成员名一律是不受信任的字节：GBK 名、带目录的成员名。

use base64::Engine as _;

fn u16le(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}

fn u32le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

fn u64le(v: u64) -> [u8; 8] {
    v.to_le_bytes()
}

/// CRC-32 的逐字节推进（IEEE，反射多项式 0xEDB88320；不取反）：ZIP、gzip、7z 头与 ZipCrypto 的密钥更新都用它。
fn crc32_byte(crc: u32, byte: u8) -> u32 {
    let mut c = crc ^ u32::from(byte);
    for _ in 0..8 {
        c = if (c & 1) != 0 {
            (c >> 1) ^ 0xEDB8_8320
        } else {
            c >> 1
        };
    }
    c
}

/// CRC-32（IEEE）：ZIP、gzip 与 7z 的头都用这个。
fn crc32(bytes: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFF;
    for &byte in bytes {
        c = crc32_byte(c, byte);
    }
    !c
}

// ---------------------------------------------------------------------------
// ZIP
// ---------------------------------------------------------------------------

/// 一个成员（`method` 0 是 stored、8 是 DEFLATE）；`encrypt` 为真时用 ZipCrypto 加密（口令由 [`zip_stored`] 给）。
struct ZipEntry {
    name: Vec<u8>,
    data: Vec<u8>,
    encrypt: bool,
    method: u16,
}

fn entry(name: &[u8], data: &[u8]) -> ZipEntry {
    ZipEntry {
        name: name.to_vec(),
        data: data.to_vec(),
        encrypt: false,
        method: 0,
    }
}

fn entry_encrypted(name: &[u8], data: &[u8]) -> ZipEntry {
    ZipEntry {
        encrypt: true,
        ..entry(name, data)
    }
}

/// 一个 DEFLATE 成员（压缩方法 8）：数据是 DEFLATE 的非压缩块（[`deflate_stored`]，核心不依赖压缩库），worker 照常走
/// inflate 的路径。
fn entry_deflate(name: &[u8], data: &[u8]) -> ZipEntry {
    ZipEntry {
        method: 8,
        ..entry(name, data)
    }
}

/// ZipCrypto 的三个密钥（PKWARE 传统加密）。
struct ZipCrypto {
    k0: u32,
    k1: u32,
    k2: u32,
}

impl ZipCrypto {
    fn new(password: &[u8]) -> Self {
        let mut keys = Self {
            k0: 0x1234_5678,
            k1: 0x2345_6789,
            k2: 0x3456_7890,
        };
        for &byte in password {
            keys.update(byte);
        }
        keys
    }

    fn update(&mut self, byte: u8) {
        self.k0 = crc32_byte(self.k0, byte);
        self.k1 = self
            .k1
            .wrapping_add(self.k0 & 0xFF)
            .wrapping_mul(134_775_813)
            .wrapping_add(1);
        self.k2 = crc32_byte(self.k2, (self.k1 >> 24) as u8);
    }

    fn encrypt(&mut self, plain: u8) -> u8 {
        let temp = (self.k2 | 2) & 0xFFFF;
        let cipher = plain ^ (((temp.wrapping_mul(temp ^ 1)) >> 8) & 0xFF) as u8;
        self.update(plain);
        cipher
    }
}

/// 一个成员的密文：12 字节的加密头（最后一字节是 CRC 的高 8 位，解密方据此初判口令）加上数据的密文。
fn zip_crypt(password: &[u8], data: &[u8], crc: u32) -> Vec<u8> {
    let mut keys = ZipCrypto::new(password);
    let header = [
        0x11,
        0x22,
        0x33,
        0x44,
        0x55,
        0x66,
        0x77,
        0x88,
        0x99,
        0xAA,
        0xBB,
        (crc >> 24) as u8,
    ];
    let mut out = Vec::with_capacity(header.len() + data.len());
    for byte in header {
        out.push(keys.encrypt(byte));
    }
    for &byte in data {
        out.push(keys.encrypt(byte));
    }
    out
}

/// 一个 ZIP（stored 成员，没有注释、扩展字段与数据描述符）。`encrypt` 的成员用 `password`（字节形式，与编码无关）做
/// ZipCrypto 加密。本地头的修改时间写 1980-01-01 00:00（DOS 时间的零点是 1979-11-31，取合法的最小值）。
fn zip_stored(entries: &[ZipEntry], password: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut central = Vec::new();
    for entry in entries {
        let crc = crc32(&entry.data);
        let (flags, payload) = if entry.encrypt {
            (0x0001_u16, zip_crypt(password, &entry.data, crc))
        } else if entry.method == 8 {
            (0, deflate_stored(&entry.data))
        } else {
            (0, entry.data.clone())
        };
        let offset = body.len() as u32;
        body.extend_from_slice(b"PK\x03\x04");
        body.extend_from_slice(&u16le(20));
        body.extend_from_slice(&u16le(flags));
        body.extend_from_slice(&u16le(entry.method));
        body.extend_from_slice(&u16le(0));
        body.extend_from_slice(&u16le(0x21));
        body.extend_from_slice(&u32le(crc));
        body.extend_from_slice(&u32le(payload.len() as u32));
        body.extend_from_slice(&u32le(entry.data.len() as u32));
        body.extend_from_slice(&u16le(entry.name.len() as u16));
        body.extend_from_slice(&u16le(0));
        body.extend_from_slice(&entry.name);
        body.extend_from_slice(&payload);
        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&u16le(20));
        central.extend_from_slice(&u16le(20));
        central.extend_from_slice(&u16le(flags));
        central.extend_from_slice(&u16le(entry.method));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0x21));
        central.extend_from_slice(&u32le(crc));
        central.extend_from_slice(&u32le(payload.len() as u32));
        central.extend_from_slice(&u32le(entry.data.len() as u32));
        central.extend_from_slice(&u16le(entry.name.len() as u16));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u32le(0));
        central.extend_from_slice(&u32le(offset));
        central.extend_from_slice(&entry.name);
    }
    let mut out = body;
    let central_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&u16le(0));
    out.extend_from_slice(&u16le(0));
    out.extend_from_slice(&u16le(entries.len() as u16));
    out.extend_from_slice(&u16le(entries.len() as u16));
    out.extend_from_slice(&u32le(central.len() as u32));
    out.extend_from_slice(&u32le(central_offset));
    out.extend_from_slice(&u16le(0));
    out
}

/// 只含一个 stored 成员 `member.txt`（内容 `data`）的 ZIP：耗时取数用（`estimate_bench_production_worker_costs`）。
pub(super) fn zip_one(data: &[u8]) -> Vec<u8> {
    zip_stored(&[entry(b"member.txt", data)], &[])
}

/// `count` 个 stored 成员（`member-<N>.txt`，各 `size` 字节、内容互不相同，`seed` 区分不同的 ZIP）的 ZIP：耗时取数用。
pub(super) fn zip_many(count: usize, size: usize, seed: usize) -> Vec<u8> {
    let entries: Vec<ZipEntry> = (0..count)
        .map(|index| {
            entry(
                format!("member-{index}.txt").as_bytes(),
                &text_of(size, seed * 100_000 + index),
            )
        })
        .collect();
    zip_stored(&entries, &[])
}

/// 只含一个 DEFLATE 成员 `member.bin`（内容 `data`，非压缩块）的 ZIP：大成员的端到端用例用。
pub(super) fn zip_deflate_one(data: &[u8]) -> Vec<u8> {
    zip_stored(&[entry_deflate(b"member.bin", data)], &[])
}

/// 只含一个成员 `member.bin` 的 tar.gz（gzip 用 DEFLATE 的非压缩块）：大成员的端到端用例用。
pub(super) fn tar_gz_one(data: &[u8]) -> Vec<u8> {
    gzip_stored(&tar_ustar(&[("member.bin", data)]))
}

/// 只含一个成员 `member.bin` 的 7z（Copy coder）：大成员的端到端用例用。
pub(super) fn sevenz_one(data: &[u8]) -> Vec<u8> {
    sevenz_copy(&[("member.bin", data)])
}

/// `size` 字节的伪随机内容（xorshift64*，`seed` 区分各份）：大成员用它，内容不可压缩，容器与成员一样大，worker 处理时
/// 必须边取数边发（成员比 worker 的输入缓存大）。
pub(super) fn random_of(size: usize, seed: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(size);
    let mut state = seed.max(1);
    while out.len() < size {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(size);
    out
}

/// `size` 字节的文本（每行不同，像日志；`seed` 让同大小的各份内容不同，导入时判重不到一起）：耗时取数用。
pub(super) fn text_of(size: usize, seed: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(size + 64);
    let mut line = 0usize;
    while out.len() < size {
        out.extend_from_slice(
            format!(
                "2026-12-04 10:{:02}:{:02} INFO worker {} task {line} finished, status ok\n",
                line % 60,
                seed % 60,
                seed
            )
            .as_bytes(),
        );
        line += 1;
    }
    out.truncate(size);
    out
}

/// 重叠式 ZIP 炸弹：条目 `b.bin` 的本地头放在条目 `a.bin` 的数据段里，两个条目在文件里的区间互相重叠
/// （ADR-0036 D62 第 2 点的炸弹特征之一）。每个条目各自都是合法的 stored 成员。
fn overlapping_zip() -> Vec<u8> {
    let name_b = b"b.bin";
    let data_b = [b'b'; 30];
    let crc_b = crc32(&data_b);
    let mut local_b = Vec::new();
    local_b.extend_from_slice(b"PK\x03\x04");
    local_b.extend_from_slice(&u16le(20));
    local_b.extend_from_slice(&u16le(0));
    local_b.extend_from_slice(&u16le(0));
    local_b.extend_from_slice(&u16le(0));
    local_b.extend_from_slice(&u16le(0x21));
    local_b.extend_from_slice(&u32le(crc_b));
    local_b.extend_from_slice(&u32le(data_b.len() as u32));
    local_b.extend_from_slice(&u32le(data_b.len() as u32));
    local_b.extend_from_slice(&u16le(name_b.len() as u16));
    local_b.extend_from_slice(&u16le(0));
    local_b.extend_from_slice(name_b);
    local_b.extend_from_slice(&data_b);
    // a 的数据：40 字节填充，然后 b 的本地头与数据，补零到 4 字节。
    let mut data_a = vec![0_u8; 40];
    data_a.extend_from_slice(&local_b);
    while !data_a.len().is_multiple_of(4) {
        data_a.push(0);
    }
    let name_a = b"a.bin";
    let mut local_a = Vec::new();
    local_a.extend_from_slice(b"PK\x03\x04");
    local_a.extend_from_slice(&u16le(20));
    local_a.extend_from_slice(&u16le(0));
    local_a.extend_from_slice(&u16le(0));
    local_a.extend_from_slice(&u16le(0));
    local_a.extend_from_slice(&u16le(0x21));
    local_a.extend_from_slice(&u32le(crc32(&data_a)));
    local_a.extend_from_slice(&u32le(data_a.len() as u32));
    local_a.extend_from_slice(&u32le(data_a.len() as u32));
    local_a.extend_from_slice(&u16le(name_a.len() as u16));
    local_a.extend_from_slice(&u16le(0));
    local_a.extend_from_slice(name_a);
    let offset_b = (local_a.len() + 40) as u32;
    let mut body = local_a;
    body.extend_from_slice(&data_a);
    let mut central = Vec::new();
    for (name, crc, size, offset) in [
        (
            name_a.as_slice(),
            crc32(&data_a),
            data_a.len() as u32,
            0_u32,
        ),
        (name_b.as_slice(), crc_b, data_b.len() as u32, offset_b),
    ] {
        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&u16le(20));
        central.extend_from_slice(&u16le(20));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0x21));
        central.extend_from_slice(&u32le(crc));
        central.extend_from_slice(&u32le(size));
        central.extend_from_slice(&u32le(size));
        central.extend_from_slice(&u16le(name.len() as u16));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u16le(0));
        central.extend_from_slice(&u32le(0));
        central.extend_from_slice(&u32le(offset));
        central.extend_from_slice(name);
    }
    let mut out = body;
    let central_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&u16le(0));
    out.extend_from_slice(&u16le(0));
    out.extend_from_slice(&u16le(2));
    out.extend_from_slice(&u16le(2));
    out.extend_from_slice(&u32le(central.len() as u32));
    out.extend_from_slice(&u32le(central_offset));
    out.extend_from_slice(&u16le(0));
    out
}

// ---------------------------------------------------------------------------
// tar（ustar）与 gzip
// ---------------------------------------------------------------------------

/// 一个 ustar 归档：每个成员一个 512 字节的头，内容补零到 512 的倍数，末尾两个零块。
pub(super) fn tar_ustar(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in entries {
        let mut header = [0_u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        let octal = |field: &mut [u8], value: u64| {
            let width = field.len() - 1;
            let digits = format!("{value:0width$o}");
            field[..width].copy_from_slice(digits.as_bytes());
            field[width] = 0;
        };
        octal(&mut header[100..108], 0o644);
        octal(&mut header[108..116], 0);
        octal(&mut header[116..124], 0);
        octal(&mut header[124..136], data.len() as u64);
        octal(&mut header[136..148], 0);
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        // 校验和：整个头按无符号字节求和，校验和字段本身按 8 个空格计。
        let sum = header.iter().map(|&byte| u64::from(byte)).sum::<u64>() + 8 * 0x20;
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        out.resize(out.len() + (512 - data.len() % 512) % 512, 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

/// 一个 DEFLATE 流，只有非压缩块（每块至多 65,535 字节）：核心不依赖压缩库，gzip 成员与 DEFLATE 的 ZIP 成员都用它。
fn deflate_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = data;
    loop {
        let take = rest.len().min(65_535);
        let (chunk, tail) = rest.split_at(take);
        rest = tail;
        let final_block = rest.is_empty();
        out.push(u8::from(final_block));
        out.extend_from_slice(&u16le(chunk.len() as u16));
        out.extend_from_slice(&u16le(!(chunk.len() as u16)));
        out.extend_from_slice(chunk);
        if final_block {
            break;
        }
    }
    out
}

/// 一个 gzip 流：头（没有文件名与时间戳）、DEFLATE 的非压缩块、CRC-32 与原始长度。
fn gzip_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0x03];
    out.extend(deflate_stored(data));
    out.extend_from_slice(&u32le(crc32(data)));
    out.extend_from_slice(&u32le(data.len() as u32));
    out
}

// ---------------------------------------------------------------------------
// 7z
// ---------------------------------------------------------------------------

/// 7z 的变长整数：首字节的高位给出后面还有几个字节（k 个 1 加一个 0，再是数值的高位；`0xFF` 后面是完整的 8 字节）。
fn sevenz_number(value: u64) -> Vec<u8> {
    let extra = (0..8)
        .find(|&k| value < (1_u64 << (7 + 8 * k)))
        .unwrap_or(8);
    let mut out = Vec::with_capacity(1 + extra);
    if extra == 8 {
        out.push(0xFF);
    } else {
        out.push(((0xFF_u16 << (8 - extra)) as u8) | (value >> (8 * extra)) as u8);
    }
    out.extend_from_slice(&value.to_le_bytes()[..extra]);
    out
}

/// 一个 7z：每个文件一个文件夹，Copy coder（不压缩、不加密），头部不加密；没有 CRC。
fn sevenz_copy(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut packed = Vec::new();
    for (_, data) in entries {
        packed.extend_from_slice(data);
    }
    let mut header = Vec::new();
    header.push(0x01); // kHeader
    header.push(0x04); // kMainStreamsInfo
    header.push(0x06); // kPackInfo
    header.extend(sevenz_number(0));
    header.extend(sevenz_number(entries.len() as u64));
    header.push(0x09); // kSize
    for (_, data) in entries {
        header.extend(sevenz_number(data.len() as u64));
    }
    header.push(0x00); // kEnd
    header.push(0x07); // kUnpackInfo
    header.push(0x0B); // kFolder
    header.extend(sevenz_number(entries.len() as u64));
    header.push(0x00); // kExternal = 0
    for _ in entries {
        header.extend(sevenz_number(1)); // NumCoders
        header.extend_from_slice(&[0x01, 0x00]); // id 大小 1、无属性；Copy
    }
    header.push(0x0C); // kCodersUnpackSize
    for (_, data) in entries {
        header.extend(sevenz_number(data.len() as u64));
    }
    header.push(0x00); // kEnd
    header.push(0x08); // kSubStreamsInfo
    header.push(0x0D); // kNumUnpackStream：每个文件夹恰好一条子流（大小即文件夹的大小，不另写 kSize）
    for _ in entries {
        header.extend(sevenz_number(1));
    }
    header.push(0x00); // kEnd
    header.push(0x00); // kEnd（MainStreamsInfo）
    header.push(0x05); // kFilesInfo
    header.extend(sevenz_number(entries.len() as u64));
    let mut names = Vec::new();
    for (name, _) in entries {
        for unit in name.encode_utf16() {
            names.extend_from_slice(&unit.to_le_bytes());
        }
        names.extend_from_slice(&[0, 0]);
    }
    let mut property = vec![0x00];
    property.extend_from_slice(&names);
    header.push(0x11); // kName
    header.extend(sevenz_number(property.len() as u64));
    header.extend(property);
    header.push(0x00); // kEnd（FilesInfo）
    header.push(0x00); // kEnd（Header）
    let mut start = Vec::new();
    start.extend_from_slice(&u64le(packed.len() as u64));
    start.extend_from_slice(&u64le(header.len() as u64));
    start.extend_from_slice(&u32le(crc32(&header)));
    let mut out = b"7z\xbc\xaf\x27\x1c\x00\x04".to_vec();
    out.extend_from_slice(&u32le(crc32(&start)));
    out.extend_from_slice(&start);
    out.extend_from_slice(&packed);
    out.extend_from_slice(&header);
    out
}

// ---------------------------------------------------------------------------
// PNG（1×1）、xlsx
// ---------------------------------------------------------------------------

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1_u32, 0_u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// 一张 1×1 的 RGB PNG：IDAT 是 zlib 流（头 + 一个非压缩的 DEFLATE 块 + Adler-32）。
fn png_1x1() -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut typed = kind.to_vec();
        typed.extend_from_slice(data);
        out.extend_from_slice(&crc32(&typed).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
    let raw = [0_u8, 0x10, 0x20, 0x30];
    let mut zlib = vec![0x78, 0x01, 0x01];
    zlib.extend_from_slice(&u16le(raw.len() as u16));
    zlib.extend_from_slice(&u16le(!(raw.len() as u16)));
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// 一个最小的 xlsx：一张表（两个可见单元格与一行隐藏行）、一张嵌入图片（`xl/media/image1.png`，经 drawing 关联）。
pub(super) fn xlsx() -> Vec<u8> {
    let ns = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";
    let rn = "xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
    let pkg = "http://schemas.openxmlformats.org/package/2006/relationships";
    let doc = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let parts: Vec<(&str, Vec<u8>)> = vec![
        ("[Content_Types].xml", b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/drawings/drawing1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawing+xml\"/></Types>".to_vec()),
        ("_rels/.rels", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"{pkg}\"><Relationship Id=\"rId1\" Type=\"{doc}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>").into_bytes()),
        ("xl/workbook.xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook {ns} {rn}><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>").into_bytes()),
        ("xl/_rels/workbook.xml.rels", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"{pkg}\"><Relationship Id=\"rId1\" Type=\"{doc}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>").into_bytes()),
        ("xl/worksheets/sheet1.xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet {ns} {rn}><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>hello</t></is></c><c r=\"B1\"><v>42</v></c></row><row r=\"2\" hidden=\"1\"><c r=\"A2\" t=\"inlineStr\"><is><t>hidden row</t></is></c></row></sheetData><drawing r:id=\"rId1\"/></worksheet>").into_bytes()),
        ("xl/worksheets/_rels/sheet1.xml.rels", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"{pkg}\"><Relationship Id=\"rId1\" Type=\"{doc}/drawing\" Target=\"../drawings/drawing1.xml\"/></Relationships>").into_bytes()),
        ("xl/drawings/drawing1.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><xdr:twoCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>4</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>6</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>10</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:pic><xdr:nvPicPr><xdr:cNvPr id=\"2\" name=\"Picture 1\"/><xdr:cNvPicPr/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"1000\" cy=\"1000\"/></a:xfrm><a:prstGeom prst=\"rect\"/></xdr:spPr></xdr:pic><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>".as_bytes().to_vec()),
        ("xl/drawings/_rels/drawing1.xml.rels", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"{pkg}\"><Relationship Id=\"rId1\" Type=\"{doc}/image\" Target=\"../media/image1.png\"/></Relationships>").into_bytes()),
        ("xl/media/image1.png", png_1x1()),
        ("docProps/app.xml", b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>clairmap-test</Application></Properties>".to_vec()),
        ("docProps/core.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>示例工作簿</dc:title></cp:coreProperties>".as_bytes().to_vec()),
    ];
    let entries: Vec<ZipEntry> = parts
        .iter()
        .map(|(name, data)| entry(name.as_bytes(), data))
        .collect();
    zip_stored(&entries, b"")
}

// ---------------------------------------------------------------------------
// AXML 与 apk
// ---------------------------------------------------------------------------

/// 一个 AXML 节点：开始元素（名字、命名空间、属性）或结束元素。
enum AxmlNode {
    Start {
        name: &'static str,
        namespace: Option<&'static str>,
        attrs: Vec<(Option<&'static str>, &'static str, &'static str)>,
    },
    End {
        name: &'static str,
    },
}

/// 一份最小的二进制 AXML（UTF-8 字符串池、命名空间声明、元素）：字段的字节序与 AOSP 一致。
fn axml(nodes: &[AxmlNode], namespaces: &[(&str, &str)]) -> Vec<u8> {
    let mut strings: Vec<&str> = Vec::new();
    fn intern<'a>(strings: &mut Vec<&'a str>, text: &'a str) -> u32 {
        if let Some(index) = strings.iter().position(|known| *known == text) {
            return index as u32;
        }
        strings.push(text);
        (strings.len() - 1) as u32
    }
    for (prefix, uri) in namespaces {
        intern(&mut strings, prefix);
        intern(&mut strings, uri);
    }
    let mut body = Vec::new();
    for (prefix, uri) in namespaces {
        body.extend_from_slice(&u16le(0x0100));
        body.extend_from_slice(&u16le(16));
        body.extend_from_slice(&u32le(24));
        body.extend_from_slice(&u32le(1));
        body.extend_from_slice(&u32le(u32::MAX));
        body.extend_from_slice(&u32le(intern(&mut strings, prefix)));
        body.extend_from_slice(&u32le(intern(&mut strings, uri)));
    }
    for node in nodes {
        match node {
            AxmlNode::Start {
                name,
                namespace,
                attrs,
            } => {
                body.extend_from_slice(&u16le(0x0102));
                body.extend_from_slice(&u16le(16));
                body.extend_from_slice(&u32le(36 + 20 * attrs.len() as u32));
                body.extend_from_slice(&u32le(1));
                body.extend_from_slice(&u32le(u32::MAX));
                body.extend_from_slice(&u32le(
                    namespace.map_or(u32::MAX, |uri| intern(&mut strings, uri)),
                ));
                body.extend_from_slice(&u32le(intern(&mut strings, name)));
                body.extend_from_slice(&u16le(20));
                body.extend_from_slice(&u16le(20));
                body.extend_from_slice(&u16le(attrs.len() as u16));
                body.extend_from_slice(&u16le(0));
                body.extend_from_slice(&u16le(0));
                body.extend_from_slice(&u16le(0));
                for (attr_ns, attr_name, value) in attrs {
                    body.extend_from_slice(&u32le(
                        attr_ns.map_or(u32::MAX, |uri| intern(&mut strings, uri)),
                    ));
                    body.extend_from_slice(&u32le(intern(&mut strings, attr_name)));
                    let raw = intern(&mut strings, value);
                    body.extend_from_slice(&u32le(raw));
                    body.extend_from_slice(&u16le(8));
                    body.extend_from_slice(&[0, 0x03]);
                    body.extend_from_slice(&u32le(raw));
                }
            }
            AxmlNode::End { name } => {
                body.extend_from_slice(&u16le(0x0103));
                body.extend_from_slice(&u16le(16));
                body.extend_from_slice(&u32le(24));
                body.extend_from_slice(&u32le(1));
                body.extend_from_slice(&u32le(u32::MAX));
                body.extend_from_slice(&u32le(u32::MAX));
                body.extend_from_slice(&u32le(intern(&mut strings, name)));
            }
        }
    }
    let mut data = Vec::new();
    let mut offsets = Vec::new();
    for text in &strings {
        offsets.push(data.len() as u32);
        let units = text.encode_utf16().count();
        let bytes = text.as_bytes();
        if units < 0x80 {
            data.push(units as u8);
        } else {
            data.push(0x80 | (units >> 8) as u8);
            data.push((units & 0xFF) as u8);
        }
        if bytes.len() < 0x80 {
            data.push(bytes.len() as u8);
        } else {
            data.push(0x80 | (bytes.len() >> 8) as u8);
            data.push((bytes.len() & 0xFF) as u8);
        }
        data.extend_from_slice(bytes);
        data.push(0);
    }
    while data.len() % 4 != 0 {
        data.push(0);
    }
    let strings_start = 28 + 4 * offsets.len() as u32;
    let mut pool = Vec::new();
    pool.extend_from_slice(&u16le(0x0001));
    pool.extend_from_slice(&u16le(28));
    pool.extend_from_slice(&u32le(strings_start + data.len() as u32));
    pool.extend_from_slice(&u32le(offsets.len() as u32));
    pool.extend_from_slice(&u32le(0));
    pool.extend_from_slice(&u32le(0x100));
    pool.extend_from_slice(&u32le(strings_start));
    pool.extend_from_slice(&u32le(0));
    for offset in offsets {
        pool.extend_from_slice(&u32le(offset));
    }
    pool.extend_from_slice(&data);
    let total = 8 + pool.len() + body.len();
    let mut out = Vec::new();
    out.extend_from_slice(&u16le(0x0003));
    out.extend_from_slice(&u16le(8));
    out.extend_from_slice(&u32le(total as u32));
    out.extend_from_slice(&pool);
    out.extend_from_slice(&body);
    out
}

/// 一个最小的 apk：二进制 `AndroidManifest.xml`（包名、版本号、一个导出的 Activity）、`assets/` 与 `res/raw/` 各一个文件。
pub(super) fn apk() -> Vec<u8> {
    let android = "http://schemas.android.com/apk/res/android";
    let manifest = axml(
        &[
            AxmlNode::Start {
                name: "manifest",
                namespace: None,
                attrs: vec![
                    (None, "package", "com.example.app"),
                    (Some(android), "versionCode", "1"),
                ],
            },
            AxmlNode::Start {
                name: "application",
                namespace: None,
                attrs: vec![(Some(android), "label", "Example")],
            },
            AxmlNode::Start {
                name: "activity",
                namespace: None,
                attrs: vec![
                    (Some(android), "name", "com.example.app.Main"),
                    (Some(android), "exported", "true"),
                ],
            },
            AxmlNode::End { name: "activity" },
            AxmlNode::End {
                name: "application",
            },
            AxmlNode::End { name: "manifest" },
        ],
        &[("android", android)],
    );
    let entries = vec![
        entry(b"AndroidManifest.xml", &manifest),
        entry(b"assets/readme.txt", b"assets readme\n"),
        entry(b"res/raw/data.bin", &[0, 1, 2, 3]),
    ];
    zip_stored(&entries, b"")
}

// ---------------------------------------------------------------------------
// eml
// ---------------------------------------------------------------------------

/// 一封邮件：纯文本正文、带外链图片的 HTML 正文（触发外部引用与子文件引用两次 `refs` 累计），另有一个附件 `data.bin`（base64）。
/// 主题是 RFC 2047 编码的中文。
pub(super) fn eml() -> Vec<u8> {
    let subject = base64::engine::general_purpose::STANDARD.encode("季度报告");
    let attachment = base64::engine::general_purpose::STANDARD.encode(b"attachment payload\n");
    format!(
        "From: alice@example.invalid\r\nTo: bob@example.invalid\r\nSubject: =?UTF-8?B?{subject}?=\r\n\
         Date: Fri, 04 Dec 2026 08:00:00 +0000\r\nMessage-ID: <m1@example.invalid>\r\n\
         MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"BOUND\"\r\n\r\n\
         --BOUND\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
         See http://example.invalid/report for details.\r\n\
         --BOUND\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
         <html><body><p>Report</p><img src=\"https://example.invalid/pixel.gif\"></body></html>\r\n\
         --BOUND\r\nContent-Type: application/octet-stream; name=\"data.bin\"\r\n\
         Content-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"data.bin\"\r\n\r\n\
         {attachment}\r\n--BOUND--\r\n"
    )
    .into_bytes()
}

// ---------------------------------------------------------------------------
// 端到端用的几个文件
// ---------------------------------------------------------------------------

/// `outer.zip`：一个 GBK 名的文本（名字不是合法 UTF-8）、一个嵌套的 `inner.tgz`（tar.gz 里是 `note.txt`）、一个普通文本。
pub(super) fn outer_zip() -> Vec<u8> {
    let inner = gzip_stored(&tar_ustar(&[("note.txt", b"nested note\n")]));
    // 成员名与内容用 GBK（`中文.txt`、`中文内容`）：名字的字节不是合法 UTF-8。核心没有 GBK 编码器，字节写死。
    let entries = vec![
        entry(
            &[0xD6, 0xD0, 0xCE, 0xC4, b'.', b't', b'x', b't'],
            &[0xD6, 0xD0, 0xCE, 0xC4, 0xC4, 0xDA, 0xC8, 0xDD, b'\n'],
        ),
        entry(b"inner.tgz", &inner),
        entry(b"plain.txt", b"plain text\n"),
    ];
    zip_stored(&entries, b"")
}

/// `secret.zip`：唯一一个成员用 ZipCrypto 加密，口令是 `示例口令` 的 GBK 字节（中文 Windows 上的压缩工具常这样设）。
pub(super) fn secret_zip() -> Vec<u8> {
    // GBK：示 CA BE、例 C0 FD、口 BF DA、令 C1 EE
    let password = [0xCA, 0xBE, 0xC0, 0xFD, 0xBF, 0xDA, 0xC1, 0xEE];
    zip_stored(
        &[entry_encrypted(b"secret.txt", b"top secret\n")],
        &password,
    )
}

/// `plain.7z`：两个文件，不加密。
pub(super) fn plain_7z() -> Vec<u8> {
    sevenz_copy(&[("a.txt", b"seven a\n"), ("dir/b.txt", b"seven b\n")])
}

/// `secret.7z`：一个文件 `secret7z.txt`（内容 `b"seven secret ok\n"`），用 7zAES（AES-256-CBC，属性 `[0x00, 0x00]`：
/// `num_cycles_power = 0`、无盐、全零 IV）加密，口令是 `"示例口令"`（UTF-16LE）。
/// 核心不带 AES 依赖、也不自写密码原语（SEC-004），所以这一块 16 字节的密文是固定的测试向量
/// （`key = SHA256(utf16le("示例口令") || 0u64_le)`，`AES-256-CBC(key, 0^16, b"seven secret ok\n")`），容器头在这里现拼。
pub(super) fn secret_7z() -> Vec<u8> {
    const PLAINTEXT: &[u8] = b"seven secret ok\n";
    const CIPHERTEXT: [u8; 16] = [
        0x9B, 0xB1, 0xA4, 0x4F, 0x31, 0x03, 0xA8, 0x7C, 0x3F, 0x5E, 0xCF, 0x23, 0x51, 0xBC, 0xE1,
        0x6D,
    ];
    let mut header = Vec::new();
    header.push(0x01); // kHeader
    header.push(0x04); // kMainStreamsInfo
    header.push(0x06); // kPackInfo
    header.extend(sevenz_number(0));
    header.extend(sevenz_number(1));
    header.push(0x09); // kSize
    header.extend(sevenz_number(CIPHERTEXT.len() as u64));
    header.push(0x00); // kEnd（PackInfo）
    header.push(0x07); // kUnpackInfo
    header.push(0x0B); // kFolder
    header.extend(sevenz_number(1));
    header.push(0x00); // kExternal = 0
    header.extend(sevenz_number(1)); // NumCoders
    // 0x24：has_attributes (0x20) | id_size (4)，简单 coder（1 进 1 出）；7zAES coder ID 与 2 字节属性
    header.extend_from_slice(&[0x24, 0x06, 0xF1, 0x07, 0x01, 0x02, 0x00, 0x00]);
    header.push(0x0C); // kCodersUnpackSize
    header.extend(sevenz_number(PLAINTEXT.len() as u64));
    header.push(0x0A); // kCRC（块级校验，验证口令不对时的密文错误）
    header.push(0x01); // AllAreDefined = 1
    header.extend_from_slice(&u32le(crc32(PLAINTEXT)));
    header.push(0x00); // kEnd（UnpackInfo）
    header.push(0x08); // kSubStreamsInfo
    header.push(0x0D); // kNumUnpackStream
    header.extend(sevenz_number(1));
    header.push(0x0A); // kCRC（沿用块级 CRC：num_digests = 0，AllAreDefined = 1）
    header.push(0x01);
    header.push(0x00); // kEnd（SubStreamsInfo）
    header.push(0x00); // kEnd（MainStreamsInfo）
    header.push(0x05); // kFilesInfo
    header.extend(sevenz_number(1));
    let mut property = vec![0x00];
    for unit in "secret7z.txt".encode_utf16() {
        property.extend_from_slice(&unit.to_le_bytes());
    }
    property.extend_from_slice(&[0, 0]);
    header.push(0x11); // kName
    header.extend(sevenz_number(property.len() as u64));
    header.extend(property);
    header.push(0x00); // kEnd（FilesInfo）
    header.push(0x00); // kEnd（Header）
    let mut start = Vec::new();
    start.extend_from_slice(&u64le(CIPHERTEXT.len() as u64));
    start.extend_from_slice(&u64le(header.len() as u64));
    start.extend_from_slice(&u32le(crc32(&header)));
    let mut out = b"7z\xbc\xaf\x27\x1c\x00\x04".to_vec();
    out.extend_from_slice(&u32le(crc32(&start)));
    out.extend_from_slice(&start);
    out.extend_from_slice(&CIPHERTEXT);
    out.extend_from_slice(&header);
    out
}

pub(super) fn bomb_zip() -> Vec<u8> {
    overlapping_zip()
}

/// 入库的 RAR 样本（A2 轨道从 libarchive 的测试集收入 `clairmap-worker/tests/data/rar/`，许可见同目录的 `LIBARCHIVE-COPYING`）。
/// RAR 的解压在 UnRAR 里，测试代码不另造样本：生产 worker 的端到端直接用其中三个。
pub(super) mod rar {
    /// 普通 RAR4：文件成员 `test.txt` 与 `testdir/test.txt`（内容相同），另有符号链接 `testlink` 与两个目录。
    pub(crate) const PLAIN: &[u8] =
        include_bytes!("../../../../clairmap-worker/tests/data/rar/test_read_format_rar.rar");
    /// 加密的固实 RAR5：`a.txt`、`b.txt`、`c.txt`、`d.txt`，口令见 [`PASSWORD`]（libarchive 测试集里写明的）。
    pub(crate) const ENCRYPTED: &[u8] = include_bytes!(
        "../../../../clairmap-worker/tests/data/rar/test_read_format_rar5_solid_encrypted.rar"
    );
    /// 分卷压缩包的第一卷：只列得出本卷的一个成员，解不出。
    pub(crate) const MULTIPART: &[u8] = include_bytes!(
        "../../../../clairmap-worker/tests/data/rar/test_read_format_rar5_multiarchive.part01.rar"
    );
    /// [`ENCRYPTED`] 的口令。
    pub(crate) const PASSWORD: &str = "password";
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ING-009（样本生成器自己先对一遍已知值：CRC-32 与 Adler-32 的标准测试向量、ZipCrypto 的密钥推进）
    #[test]
    fn ing_009_sample_generators_match_known_vectors() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_byte(0xFFFF_FFFF, b'a'), 0x1748_41BC);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        let zip = zip_stored(&[entry(b"a.txt", b"hello")], b"");
        assert_eq!(&zip[..4], b"PK\x03\x04");
        assert_eq!(&zip[zip.len() - 22..][..4], b"PK\x05\x06");
        let tar = tar_ustar(&[("note.txt", b"nested note\n")]);
        assert_eq!(&tar[257..263], b"ustar\0");
        // 校验和字段：按空格重新求和一致
        let header = &tar[..512];
        let sum = u64::from_str_radix(std::str::from_utf8(&header[148..154]).expect("数字"), 8)
            .expect("校验和");
        assert_eq!(
            sum,
            header[..148]
                .iter()
                .chain(header[156..].iter())
                .map(|&byte| u64::from(byte))
                .sum::<u64>()
                + 8 * 0x20
        );
        assert_eq!(&gzip_stored(b"abc")[..3], &[0x1F, 0x8B, 0x08]);
        assert_eq!(&sevenz_copy(&[("a", b"x")])[..6], b"7z\xbc\xaf\x27\x1c");
        assert_eq!(&secret_7z()[..6], b"7z\xbc\xaf\x27\x1c");
        assert_eq!(&png_1x1()[..8], b"\x89PNG\r\n\x1a\n");
    }
}
