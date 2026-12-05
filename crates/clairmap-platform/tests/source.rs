//! 源文件访问（`clairmap_platform::source`）的集成测试：ING-002（文件夹导入的平台部分）、ING-007（出处元数据与只读）、
//! ING-008（Zone.Identifier）、ING-010（路径兼容）。
//!
//! 约定：
//! - 纯函数（根文本校验、重解析标签与属性分类、文件系统魔数、路径比较、Zone 解析）在所有平台运行。
//! - 需要建符号链接、联接点、FIFO、备用数据流的用例，建不了时说明原因并跳过（不算失败）。
//! - 测试里的名字与路径都是虚构的，不读取任何真实资料。

mod common;

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use clairmap_platform::source::{
    self, EntryKind, FsKind, OpenError, RootError, attr, classify_windows, fs_magic,
    is_cloud_placeholder, is_pseudo_fs_magic, reparse,
};
use common::Scratch;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn root_check(text: &str) -> Result<(), RootError> {
    source::validate_windows_root_units(&units(text))
}

fn skip(reason: &str) {
    eprintln!("跳过：{reason}");
}

/// 临时目录的规范路径（Windows 为 `\\?\` 形式）。
fn canonical(scratch: &Scratch) -> PathBuf {
    source::resolve_root(scratch.path())
        .expect("解析临时目录")
        .path
}

fn write(path: &Path, content: &[u8]) {
    fs::write(path, content).expect("写文件");
}

fn names(entries: &[source::DirEntryInfo]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| entry.name.to_string_lossy().into_owned())
        .collect()
}

fn find<'a>(entries: &'a [source::DirEntryInfo], name: &str) -> &'a source::DirEntryInfo {
    entries
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("目录里没有 {name}"))
}

/// 建目录链接：Unix 用符号链接，Windows 用联接点（`mklink /J` 不需要管理员权限）。建不了时返回实际的原因，供跳过说明使用。
#[cfg(unix)]
fn make_dir_link(link: &Path, target: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link)
        .map_err(|error| format!("临时目录所在的文件系统建不了符号链接：{error}"))
}

#[cfg(windows)]
fn make_dir_link(link: &Path, target: &Path) -> Result<(), String> {
    let output = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .map_err(|error| format!("运行 cmd mklink 失败：{error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "mklink /J 失败（{}），联接点需要临时目录在 NTFS 卷上",
            output.status
        ))
    }
}

/// 建文件符号链接。建不了时返回实际的原因，供跳过说明使用。
#[cfg(unix)]
fn make_file_link(link: &Path, target: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link)
        .map_err(|error| format!("临时目录所在的文件系统建不了符号链接：{error}"))
}

#[cfg(windows)]
fn make_file_link(link: &Path, target: &Path) -> Result<(), String> {
    std::os::windows::fs::symlink_file(target, link)
        .map_err(|error| format!("Windows 建文件符号链接需要开发者模式或管理员权限：{error}"))
}

// ---------- 根路径文本校验（纯函数，所有平台） ----------

// REQ: ING-002
#[test]
fn ing_002_root_text_validation_accepts_ordinary_roots() {
    for text in [
        r"C:\data",
        r"C:\data\",
        r"C:/data/x",
        r"D:",
        r"C:\data\.hidden",
        r"C:\dir\file.txt",
        r"\\server\share\dir",
        r"relative\dir",
        r"..\sibling",
        r".",
        r"..",
        r"C:\data\.",
        // \\?\ 形式：保留名、末尾的点与空格都是普通文件名
        r"\\?\C:\data\CON",
        r"\\?\C:\data\NUL.txt",
        r"\\?\C:\data\file.",
        r"\\?\C:\data\trailing ",
        r"\\?\UNC\server\share\dir",
        r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\dir",
        // 不是保留名
        r"C:\data\CONSOLE",
        r"C:\data\COM0",
        r"C:\data\COM10",
        r"C:\data\LPT",
        r"C:\data\console.log",
    ] {
        assert_eq!(root_check(text), Ok(()), "{text}");
    }
    // 非 Windows 平台上的 Unix 路径含冒号与点结尾都是合法的，validate_root_text 恒 Ok。
    #[cfg(unix)]
    {
        for text in ["a:b", "file.", "CON", "/tmp/x "] {
            assert_eq!(
                source::validate_root_text(std::ffi::OsStr::new(text)),
                Ok(())
            );
        }
    }
}

// REQ: ING-002
#[test]
fn ing_002_root_text_validation_rejects_device_namespace_streams_reserved_names_and_trailing_dots()
{
    let cases: &[(&str, RootError)] = &[
        (r"\\.\pipe\x", RootError::DeviceNamespace),
        (r"\\.\CON", RootError::DeviceNamespace),
        (r"\\.\C:\x", RootError::DeviceNamespace),
        (r"//./pipe/x", RootError::DeviceNamespace),
        (r"//?/C:/x", RootError::DeviceNamespace),
        (r"\??\C:\x", RootError::DeviceNamespace),
        (r"\\.", RootError::DeviceNamespace),
        (
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\x",
            RootError::DeviceNamespace,
        ),
        (r"\\?\globalroot", RootError::DeviceNamespace),
        (r"a.txt:Zone.Identifier", RootError::AlternateStream),
        (r"C:\a.txt::$DATA", RootError::AlternateStream),
        (r"C:\dir:stream\x", RootError::AlternateStream),
        (r"\\?\C:\a.txt:s", RootError::AlternateStream),
        (r"\\server\share:x", RootError::AlternateStream),
        (r"file.", RootError::TrailingDotOrSpace),
        (r"C:\dir\file ", RootError::TrailingDotOrSpace),
        (r"C:\dir\...", RootError::TrailingDotOrSpace),
        (r"C:\dir\name.\", RootError::TrailingDotOrSpace),
        (r"CON", RootError::ReservedName),
        (r"con.txt", RootError::ReservedName),
        (r"C:\dir\NUL", RootError::ReservedName),
        (r"C:\dir\Aux.log", RootError::ReservedName),
        (r"C:\dir\COM1.log", RootError::ReservedName),
        (r"C:\dir\com9", RootError::ReservedName),
        (r"C:\dir\LPT9", RootError::ReservedName),
        (r"C:\dir\NUL .txt", RootError::ReservedName),
        (r"C:\dir\CONIN$", RootError::ReservedName),
        (r"C:\dir\conout$", RootError::ReservedName),
    ];
    for (text, expected) in cases {
        assert_eq!(root_check(text), Err(*expected), "{text}");
    }
    // COM¹ 与 LPT² 是保留名（带上标数字）
    assert_eq!(
        root_check("C:\\dir\\COM\u{00B9}"),
        Err(RootError::ReservedName)
    );
    assert_eq!(
        root_check("C:\\dir\\lpt\u{00B2}.txt"),
        Err(RootError::ReservedName)
    );
    // 含 NUL
    assert_eq!(
        source::validate_windows_root_units(&[u16::from(b'C'), 0, u16::from(b'x')]),
        Err(RootError::Nul)
    );
    // 孤立代理项不影响判断
    assert_eq!(
        source::validate_windows_root_units(&[0xD800, u16::from(b':'), u16::from(b'x')]),
        Err(RootError::AlternateStream)
    );
    // 原因码稳定，错误信息不含路径
    assert_eq!(RootError::ReservedName.code(), "reserved_name");
    assert!(!RootError::AlternateStream.to_string().contains("Zone"));
}

// REQ: ING-002
#[test]
fn ing_002_reserved_device_name_detection_is_case_insensitive_and_exact() {
    for name in [
        "CON",
        "con",
        "Prn",
        "AUX",
        "nul",
        "COM1",
        "com9",
        "LPT1",
        "lpt9",
        "nul.txt",
        "CON.tar.gz",
    ] {
        assert!(source::is_reserved_device_name(&units(name)), "{name}");
    }
    for name in [
        "CONSOLE", "COM0", "COM10", "LPT", "LP1", "NULL", "xCON", "", "a.CON",
    ] {
        assert!(!source::is_reserved_device_name(&units(name)), "{name}");
    }
}

// REQ: ING-002
#[cfg(windows)]
#[test]
fn ing_002_validate_root_text_applies_the_windows_rules_to_os_strings() {
    use std::os::windows::ffi::OsStringExt;
    assert_eq!(
        source::validate_root_text(std::ffi::OsStr::new("CON")),
        Err(RootError::ReservedName)
    );
    assert_eq!(
        source::validate_root_text(std::ffi::OsStr::new(r"C:\data")),
        Ok(())
    );
    // 孤立代理项的根文本也能校验（不是合法 Unicode 也不 panic）
    let lone = OsString::from_wide(&[u16::from(b'C'), u16::from(b':'), u16::from(b'\\'), 0xD800]);
    assert_eq!(source::validate_root_text(&lone), Ok(()));
}

// ---------- 重解析标签与属性分类（纯函数） ----------

// REQ: ING-002
#[test]
fn ing_002_reparse_tags_are_classified_by_family() {
    use reparse::{TagClass, classify_tag};
    for tag in [
        reparse::SYMLINK,
        reparse::MOUNT_POINT,
        reparse::LX_SYMLINK,
        0xA000_0019,
        0x2000_0001,
    ] {
        assert_eq!(classify_tag(tag), TagClass::NameSurrogate, "{tag:#x}");
    }
    // 云文件：CLOUD 与 CLOUD_1..CLOUD_F
    for sub in 0..16u32 {
        assert_eq!(
            classify_tag(reparse::CLOUD | (sub << 12)),
            TagClass::Cloud,
            "{sub}"
        );
    }
    assert_eq!(classify_tag(reparse::WOF), TagClass::Wof);
    assert_eq!(classify_tag(reparse::DEDUP), TagClass::Dedup);
    // APPEXECLINK、HSM、SIS、未知：不放行
    for tag in [
        reparse::APPEXECLINK,
        0xC000_0004,
        0x8000_0007,
        0x8000_0006,
        0x1234_5678,
        0,
    ] {
        assert_eq!(classify_tag(tag), TagClass::Unknown, "{tag:#x}");
    }
}

// REQ: ING-002
#[test]
fn ing_002_cloud_placeholder_is_decided_by_attribute_bits() {
    assert!(is_cloud_placeholder(attr::OFFLINE));
    assert!(is_cloud_placeholder(attr::RECALL_ON_OPEN));
    assert!(is_cloud_placeholder(attr::RECALL_ON_DATA_ACCESS));
    assert!(is_cloud_placeholder(
        attr::REPARSE_POINT | attr::RECALL_ON_DATA_ACCESS
    ));
    assert!(!is_cloud_placeholder(0));
    assert!(!is_cloud_placeholder(
        attr::REPARSE_POINT | attr::HIDDEN | attr::SYSTEM
    ));
    // 数值与 Windows 头文件一致（0x1000、0x40000、0x400000）
    assert_eq!(attr::OFFLINE, 0x1000);
    assert_eq!(attr::RECALL_ON_OPEN, 0x40000);
    assert_eq!(attr::RECALL_ON_DATA_ACCESS, 0x400000);
}

// REQ: ING-002
#[test]
fn ing_002_windows_entries_are_classified_from_attributes_and_tag() {
    let plain = |kind| (kind, false);
    let class = |attributes, tag| {
        let result = classify_windows(attributes, tag);
        (result.kind, result.transparent)
    };
    // 无重解析点
    assert_eq!(class(0, None), plain(EntryKind::File));
    assert_eq!(class(attr::DIRECTORY, None), plain(EntryKind::Dir));
    assert_eq!(
        class(attr::HIDDEN | attr::SYSTEM, None),
        plain(EntryKind::File)
    );
    // 名称代理类：符号链接、联接点（带不带 DIRECTORY 属性都是）
    for tag in [reparse::SYMLINK, reparse::MOUNT_POINT, reparse::LX_SYMLINK] {
        assert_eq!(
            class(attr::REPARSE_POINT | attr::DIRECTORY, Some(tag)),
            plain(EntryKind::Symlink)
        );
        assert_eq!(
            class(attr::REPARSE_POINT, Some(tag)),
            plain(EntryKind::Symlink)
        );
    }
    // 云：已在本地 → 透明普通文件；占位 → CloudPlaceholder
    assert_eq!(
        class(attr::REPARSE_POINT, Some(reparse::CLOUD)),
        (EntryKind::File, true)
    );
    assert_eq!(
        class(
            attr::REPARSE_POINT | attr::DIRECTORY,
            Some(reparse::CLOUD | 0x3000)
        ),
        (EntryKind::Dir, true)
    );
    for bit in [
        attr::OFFLINE,
        attr::RECALL_ON_OPEN,
        attr::RECALL_ON_DATA_ACCESS,
    ] {
        assert_eq!(
            class(attr::REPARSE_POINT | bit, Some(reparse::CLOUD)),
            plain(EntryKind::CloudPlaceholder)
        );
        // 没有重解析点的离线文件（HSM）同样不读
        assert_eq!(class(bit, None), plain(EntryKind::CloudPlaceholder));
    }
    // WOF、DEDUP 透明
    assert_eq!(
        class(attr::REPARSE_POINT, Some(reparse::WOF)),
        (EntryKind::File, true)
    );
    assert_eq!(
        class(attr::REPARSE_POINT, Some(reparse::DEDUP)),
        (EntryKind::File, true)
    );
    // 未知标签与读不到标签：ReparsePoint
    assert_eq!(
        class(attr::REPARSE_POINT, Some(0x1234_5678)),
        plain(EntryKind::ReparsePoint)
    );
    assert_eq!(
        class(attr::REPARSE_POINT, None),
        plain(EntryKind::ReparsePoint)
    );
    assert_eq!(
        class(attr::REPARSE_POINT, Some(reparse::APPEXECLINK)),
        plain(EntryKind::ReparsePoint)
    );
}

// ---------- 文件系统类型（纯函数） ----------

// REQ: ING-002
#[test]
fn ing_002_pseudo_filesystem_magics_are_recognized() {
    let named: &[(&str, u64)] = &[
        ("procfs", 0x9fa0),
        ("sysfs", 0x6265_6572),
        ("devpts", 0x1cd1),
        ("cgroup", 0x0027_e0eb),
        ("cgroup2", 0x6367_7270),
        ("debugfs", 0x6462_6720),
        ("tracefs", 0x7472_6163),
        ("securityfs", 0x7363_6673),
        ("configfs", 0x6265_6570),
        ("bpf", 0xcafe_4a11),
    ];
    for (name, magic) in named {
        assert!(is_pseudo_fs_magic(*magic), "{name}");
        // 32 位平台上魔数以有符号数返回，符号扩展后仍应识别
        assert!(is_pseudo_fs_magic(*magic | 0xFFFF_FFFF_0000_0000), "{name}");
    }
    assert!(is_pseudo_fs_magic((0xcafe_4a11u32 as i32 as i64) as u64));
    // 普通文件系统：ext4、xfs、btrfs、tmpfs、nfs、ntfs-3g(fuseblk)、apfs 等
    for magic in [
        0xEF53u64,
        0x5846_5342,
        0x9123_683E,
        fs_magic::TMPFS,
        0x6969,
        0x6573_5546,
        0x4d44,
    ] {
        assert!(!is_pseudo_fs_magic(magic), "{magic:#x}");
    }
    assert!(fs_magic::PSEUDO.len() >= 10);
}

// REQ: ING-002
#[test]
fn ing_002_devtmpfs_is_found_in_the_mount_table_by_device_number() {
    let table = "\
22 28 0:21 / /proc rw,nosuid,nodev,noexec,relatime shared:12 - proc proc rw
23 28 0:22 / /sys rw,nosuid,nodev,noexec,relatime shared:2 - sysfs sysfs rw
24 28 0:6 / /dev rw,nosuid,relatime shared:8 - devtmpfs udev rw,size=8140776k,nr_inodes=2035194,mode=755
25 24 0:23 / /dev/pts rw,nosuid,noexec,relatime shared:9 - devpts devpts rw,gid=5,mode=620
26 28 0:24 / /run rw,nosuid,nodev,noexec,relatime shared:5 - tmpfs tmpfs rw,size=1632304k,mode=755
28 0 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw,errors=remount-ro
";
    assert!(source::mountinfo_is_devtmpfs(table, 0, 6));
    assert!(
        !source::mountinfo_is_devtmpfs(table, 0, 24),
        "/run 是普通 tmpfs"
    );
    assert!(!source::mountinfo_is_devtmpfs(table, 8, 1));
    assert!(!source::mountinfo_is_devtmpfs(table, 9, 9));
    assert!(!source::mountinfo_is_devtmpfs(
        "garbage line without separator",
        0,
        6
    ));
    // 设备号拆分与 glibc 一致
    assert_eq!(source::linux_dev_major_minor(6), (0, 6));
    assert_eq!(source::linux_dev_major_minor(0x0801), (8, 1));
    // glibc 的 makedev(major, minor)：次设备号超过 8 位的部分放到第 20 位以上，主设备号超过 12 位的部分放到第 32 位以上
    let makedev = |major: u64, minor: u64| {
        ((major & 0xfff) << 8) | ((major & !0xfff) << 32) | (minor & 0xff) | ((minor & !0xff) << 12)
    };
    for (major, minor) in [
        (259u64, 2u64),
        (8, 300),
        (4095, 0xfffff),
        (0x12345, 0x6789a),
    ] {
        assert_eq!(
            source::linux_dev_major_minor(makedev(major, minor)),
            (major as u32, minor as u32),
            "{major}:{minor}"
        );
    }
}

// ---------- 路径比较与展示（纯函数） ----------

// REQ: ING-002
#[test]
fn ing_002_final_path_comparison_ignores_prefix_case_separators_and_trailing_slash() {
    let same = |a: &str, b: &str| source::final_path_matches(&units(a), &units(b));
    assert!(same(r"\\?\C:\Data\File.txt", r"\\?\C:\Data\File.txt"));
    assert!(same(r"\\?\C:\Data\File.txt", r"\\?\c:\data\file.TXT"));
    assert!(same(r"\\?\C:\Data\File.txt", r"C:\Data\File.txt"));
    assert!(same(r"\\?\C:\Data\File.txt", r"C:/Data/File.txt"));
    assert!(same(r"\\?\C:\Data\", r"\\?\C:\Data"));
    assert!(same(r"\\?\UNC\srv\share\a", r"\\srv\share\a"));
    assert!(same(r"\\?\UNC\SRV\Share\a", r"\\?\unc\srv\share\A"));
    assert!(same(r"\\?\C:\数据\文件.txt", r"\\?\c:\数据\文件.TXT"));
    assert!(!same(r"\\?\C:\Data\a.txt", r"\\?\C:\Data\b.txt"));
    assert!(!same(r"\\?\C:\Data\a.txt", r"\\?\C:\Other\a.txt"));
    assert!(!same(r"\\?\C:\Data\a.txt", r"\\?\D:\Data\a.txt"));
    assert!(!same(r"\\?\UNC\srv\share\a", r"\\?\C:\srv\share\a"));
    // 孤立代理项逐单元比较
    assert!(source::final_path_matches(&[0xD800, 0x61], &[0xD800, 0x61]));
    assert!(!source::final_path_matches(
        &[0xD800, 0x61],
        &[0xD801, 0x61]
    ));
}

// REQ: ING-002
#[test]
fn ing_002_unix_path_comparison_ignores_empty_segments_and_dots_only() {
    let same = |a: &str, b: &str| source::unix_paths_equal(a.as_bytes(), b.as_bytes());
    assert!(same("/a/b/c", "/a/b/c"));
    assert!(same("/a//b/./c/", "/a/b/c"));
    assert!(!same("/a/b/c", "/a/b/d"));
    assert!(!same("/a/b/c", "/a/c"));
    assert!(!same("/a/b/../c", "/a/c"), "`..` 原样保留，不当作已规整");
    assert!(!same("/a/B", "/a/b"), "Unix 区分大小写");
    assert!(source::unix_paths_equal(b"/a/\xFF/c", b"/a//\xFF/c"));
}

// REQ: ING-010
#[test]
fn ing_010_display_strips_the_verbatim_prefix_and_keeps_lossless_bytes_only_when_lossy() {
    assert_eq!(
        source::strip_verbatim_prefix(br"\\?\C:\data\a.txt").as_ref(),
        br"C:\data\a.txt"
    );
    assert_eq!(
        source::strip_verbatim_prefix(br"\\?\UNC\srv\share\a").as_ref(),
        br"\\srv\share\a"
    );
    for untouched in [
        br"\\?\Volume{1234}\a".as_slice(),
        br"C:\data".as_slice(),
        br"\\srv\share".as_slice(),
        b"/home/user".as_slice(),
        br"\\.\pipe\x".as_slice(),
    ] {
        assert_eq!(source::strip_verbatim_prefix(untouched).as_ref(), untouched);
    }
    // 合法 UTF-8：展示形式即原文，没有无损字节
    let (shown, raw) = source::display(Path::new("目录/文件 名.txt"));
    assert_eq!(shown, "目录/文件 名.txt");
    assert_eq!(raw, None);
    #[cfg(windows)]
    {
        let (shown, raw) = source::display(Path::new(r"\\?\C:\数据\a.txt"));
        assert_eq!(shown, r"C:\数据\a.txt");
        assert_eq!(raw, None);
        let (shown, _) = source::display(Path::new(r"\\?\UNC\srv\share\a"));
        assert_eq!(shown, r"\\srv\share\a");
    }
}

// REQ: ING-010
#[cfg(unix)]
#[test]
fn ing_010_display_of_a_non_utf8_unix_path_returns_the_original_bytes() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let raw = b"/data/a\xFFb.txt".to_vec();
    let path = PathBuf::from(OsString::from_vec(raw.clone()));
    let (shown, lossless) = source::display(&path);
    assert_eq!(shown, "/data/a\u{FFFD}b.txt");
    assert_eq!(lossless.as_deref(), Some(raw.as_slice()));
    assert_eq!(path.as_os_str().as_bytes(), raw.as_slice());
}

// REQ: ING-010
#[cfg(windows)]
#[test]
fn ing_010_display_of_a_path_with_a_lone_surrogate_returns_wtf8_bytes() {
    use std::os::windows::ffi::OsStringExt;
    let name = OsString::from_wide(&[u16::from(b'a'), 0xD800, u16::from(b'b')]);
    let path = Path::new(r"\\?\C:\data").join(&name);
    let (shown, lossless) = source::display(&path);
    assert!(
        shown.starts_with(r"C:\data\a") && shown.contains('\u{FFFD}'),
        "{shown}"
    );
    let raw = lossless.expect("有损时应给出无损字节");
    // WTF-8：孤立代理项 U+D800 编码成 ED A0 80；展示形式已去掉前缀。
    assert!(raw.starts_with(br"C:\data\a"), "{raw:?}");
    assert!(raw.windows(3).any(|window| window == [0xED, 0xA0, 0x80]));
}

// ---------- Zone.Identifier（纯函数） ----------

const ZONE_SAMPLE: &str = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.test/download?id=1\r\nHostUrl=https://cdn.example.test/file.zip\r\n";

// REQ: ING-008
#[test]
fn ing_008_zone_identifier_parses_the_three_keys_from_plain_utf8() {
    let info = source::parse_zone_identifier(ZONE_SAMPLE.as_bytes()).expect("应能解析");
    assert_eq!(info.zone_id, Some(3));
    assert_eq!(
        info.referrer_url.as_deref(),
        Some("https://example.test/download?id=1")
    );
    assert_eq!(
        info.host_url.as_deref(),
        Some("https://cdn.example.test/file.zip")
    );
    // 键不区分大小写、LF 换行、其他小节与其他键被忽略
    let text = "[Other]\nZoneId=9\n[zonetransfer]\nzoneid=2\nLastWriterPackageFamilyName=x\nHOSTURL=https://h.test/\n[Later]\nReferrerUrl=https://ignored.test/\n";
    let info = source::parse_zone_identifier(text.as_bytes()).expect("应能解析");
    assert_eq!(info.zone_id, Some(2));
    assert_eq!(info.referrer_url, None);
    assert_eq!(info.host_url.as_deref(), Some("https://h.test/"));
    // 前导零、两端空白、`;` 注释行、空值的 URL 键（当作没有）都不算异常
    let text = "; 注释\r\n[ZoneTransfer]\r\n  ZoneId = 03 \r\n; 另一行注释\r\nReferrerUrl=\r\nHostUrl=https://h.test/\r\n";
    let info = source::parse_zone_identifier(text.as_bytes()).expect("应能解析");
    assert_eq!(info.zone_id, Some(3));
    assert_eq!(info.referrer_url, None);
    assert_eq!(info.host_url.as_deref(), Some("https://h.test/"));
    // 只有 ZoneId、只有 HostUrl 都可以
    assert_eq!(
        source::parse_zone_identifier(b"[ZoneTransfer]\nZoneId=0\n")
            .expect("只有 ZoneId")
            .zone_id,
        Some(0)
    );
    let only_host = source::parse_zone_identifier(b"[ZoneTransfer]\nHostUrl=about:internet\n")
        .expect("只有 HostUrl");
    assert_eq!(only_host.zone_id, None);
    assert_eq!(only_host.host_url.as_deref(), Some("about:internet"));
    // 其他小节里的东西（含不是 键=值 的行）不检查、不采用
    let text = "garbage before\n[Other]\nnot a pair\nHostUrl=https://other.test/\n[ZoneTransfer]\nZoneId=2\n[Third]\nZoneId=9\n";
    let info = source::parse_zone_identifier(text.as_bytes()).expect("应能解析");
    assert_eq!(info.zone_id, Some(2));
    assert_eq!(info.host_url, None);
}

// REQ: ING-008
#[test]
fn ing_008_zone_identifier_accepts_utf8_bom_and_utf16le_bom() {
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(ZONE_SAMPLE.as_bytes());
    let info = source::parse_zone_identifier(&with_bom).expect("UTF-8 BOM");
    assert_eq!(info.zone_id, Some(3));
    assert_eq!(
        info.host_url.as_deref(),
        Some("https://cdn.example.test/file.zip")
    );

    let mut utf16 = vec![0xFF, 0xFE];
    for unit in ZONE_SAMPLE.encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    let info = source::parse_zone_identifier(&utf16).expect("UTF-16LE BOM");
    assert_eq!(info.zone_id, Some(3));
    assert_eq!(
        info.referrer_url.as_deref(),
        Some("https://example.test/download?id=1")
    );
    // 非 ASCII 的值在 UTF-16LE 里也完整
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in "[ZoneTransfer]\r\nHostUrl=https://例子.test/文件\r\n".encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    let info = source::parse_zone_identifier(&utf16).expect("非 ASCII");
    assert_eq!(info.host_url.as_deref(), Some("https://例子.test/文件"));
}

// REQ: ING-008
#[test]
fn ing_008_zone_identifier_ignores_malformed_streams_as_a_whole() {
    let none = |bytes: &[u8]| source::parse_zone_identifier(bytes).is_none();
    assert!(none(b""));
    assert!(none(b"\r\n\r\n"));
    assert!(none(b"ZoneId=3\r\n"), "没有 [ZoneTransfer] 小节");
    assert!(none(b"[ZoneTransfer]\r\n"), "小节里没有可用的键");
    assert!(none(b"[ZoneTransfer]\r\nZoneId=abc\r\n"), "ZoneId 不是数字");
    assert!(none(b"[ZoneTransfer]\r\nZoneId=\r\nHostUrl=\r\n"));
    assert!(none(b"[ZoneTransfer]\r\nOther=1\r\n"));
    assert!(none(b"\xFE\xFF\x00[\x00Z"), "UTF-16BE 不支持");
    assert!(none(&[0xFF, 0xFE, 0x5B]), "奇数长度的 UTF-16LE");
    // 无 BOM 的 UTF-16LE（含 NUL）
    let mut raw = Vec::new();
    for unit in "[ZoneTransfer]\r\nZoneId=3\r\n".encode_utf16() {
        raw.extend_from_slice(&unit.to_le_bytes());
    }
    assert!(none(&raw), "无 BOM 的 UTF-16 含 NUL，整体忽略");
    // 二进制垃圾
    assert!(none(&[0x00, 0x01, 0x02, 0xFF, 0xFE, 0xFD, 0x80]));
    assert!(none(&[0xFFu8; 4096]));
    // ZoneId 不是合法的非负整数：整体忽略，同一个流里的 URL 也不采用
    for bad in [
        "99999999999",
        "4294967296",
        "+3",
        "-1",
        "3 4",
        "0x3",
        "３",
        "",
        "abc",
    ] {
        let text = format!("[ZoneTransfer]\r\nZoneId={bad}\r\nHostUrl=https://h.test/\r\n");
        assert!(none(text.as_bytes()), "ZoneId={bad:?}");
    }
    // 边界值：u32::MAX 合法
    let text = "[ZoneTransfer]\r\nZoneId=4294967295\r\n";
    assert_eq!(
        source::parse_zone_identifier(text.as_bytes())
            .expect("u32::MAX")
            .zone_id,
        Some(u32::MAX)
    );
}

// REQ: ING-008
#[test]
fn ing_008_zone_identifier_ignores_the_whole_stream_in_each_documented_case() {
    let none = |text: &str| source::parse_zone_identifier(text.as_bytes()).is_none();
    let good = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://h.test/\r\n";
    assert!(!none(good), "对照：这个是好的");
    // 1. 解码失败（字节级的情形见 `..._decoding_is_strict_...`）：UTF-8 中间有无效字节
    let mut bytes = good.as_bytes().to_vec();
    bytes.splice(20..20, [0xFF]);
    assert!(
        source::parse_zone_identifier(&bytes).is_none(),
        "无效 UTF-8"
    );
    // 2. 含 NUL
    assert!(none(
        "[ZoneTransfer]\r\nZoneId=3\0\r\nHostUrl=https://h.test/\r\n"
    ));
    assert!(none("\0[ZoneTransfer]\r\nZoneId=3\r\n"));
    // 3. 没有 [ZoneTransfer] 段头，或段里没有可用的键
    assert!(none("ZoneId=3\r\nHostUrl=https://h.test/\r\n"));
    assert!(none("[Zone Transfer]\r\nZoneId=3\r\n"));
    assert!(none("[ZoneTransfer\r\nZoneId=3\r\n"), "段头缺 ]");
    assert!(none("[ZoneTransfer]\r\nUnrelated=1\r\n"));
    assert!(none("[ZoneTransfer]\r\nReferrerUrl=\u{202E}\u{200B}\r\n"));
    // 4. 段内有既不是注释也不是 键=值 的行
    assert!(none("[ZoneTransfer]\r\nZoneId=3\r\nstray line\r\n"));
    assert!(none("[ZoneTransfer]\r\nstray line\r\nZoneId=3\r\n"));
    // 5. 三个键里任何一个重复（同一小节内，或在两个 [ZoneTransfer] 小节里）
    for dup in [
        "[ZoneTransfer]\nZoneId=3\nZoneId=3\n",
        "[ZoneTransfer]\nZoneId=3\nZoneId=4\nHostUrl=https://first.test/\n",
        "[ZoneTransfer]\nZoneId=3\nHostUrl=https://a.test/\nHostUrl=https://b.test/\n",
        "[ZoneTransfer]\nZoneId=3\nReferrerUrl=https://a.test/\nreferrerurl=https://b.test/\n",
        "[ZoneTransfer]\nZoneId=3\n[ZoneTransfer]\nZoneId=3\n",
        "[ZoneTransfer]\nHostUrl=\nHostUrl=https://b.test/\n",
    ] {
        assert!(none(dup), "{dup:?}");
    }
    // 6. ZoneId 不是非负整数
    assert!(none(
        "[ZoneTransfer]\r\nZoneId=abc\r\nHostUrl=https://h.test/\r\n"
    ));
    assert!(none("[ZoneTransfer]\r\nZoneId=\r\n"));
    assert!(none("[ZoneTransfer]\r\nZoneId=-1\r\n"));
    // 键名为空的 `=值` 行是 键=值 形式，不是三个键之一：忽略这一行，不算异常
    let info = source::parse_zone_identifier(b"[ZoneTransfer]\r\n=x\r\nZoneId=3\r\n")
        .expect("空键名的行被忽略");
    assert_eq!(info.zone_id, Some(3));
}

// REQ: ING-008
#[test]
fn ing_008_zone_identifier_decoding_is_strict_but_tolerates_a_cut_tail() {
    let sample = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://例子.test/文件\r\n";
    // UTF-8 BOM、无 BOM：非 ASCII 的值完整
    for prefix in [&[][..], &[0xEF, 0xBB, 0xBF][..]] {
        let mut bytes = prefix.to_vec();
        bytes.extend_from_slice(sample.as_bytes());
        let info = source::parse_zone_identifier(&bytes).expect("UTF-8");
        assert_eq!(info.host_url.as_deref(), Some("https://例子.test/文件"));
    }
    // 有 BOM 与无 BOM 的 UTF-8 里的无效字节都是解码失败
    for prefix in [&[][..], &[0xEF, 0xBB, 0xBF][..]] {
        let mut bytes = prefix.to_vec();
        bytes.extend_from_slice(
            b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://a.test/\xC3\x28\r\n",
        );
        assert!(source::parse_zone_identifier(&bytes).is_none());
    }
    // UTF-16LE：孤立的低位与高位代理项、奇数长度都是解码失败
    let utf16 = |units: &[u16]| {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    };
    let mut units: Vec<u16> = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://a.test/"
        .encode_utf16()
        .collect();
    assert!(
        source::parse_zone_identifier(&utf16(&units)).is_some(),
        "对照"
    );
    let mut lone_low = units.clone();
    lone_low.extend([0xDC00, u16::from(b'\r'), u16::from(b'\n')]);
    assert!(
        source::parse_zone_identifier(&utf16(&lone_low)).is_none(),
        "孤立的低位代理项"
    );
    let mut lone_high = units.clone();
    lone_high.extend([0xD800, u16::from(b'x'), u16::from(b'\n')]);
    assert!(
        source::parse_zone_identifier(&utf16(&lone_high)).is_none(),
        "高位代理项后面不是低位"
    );
    let mut odd = utf16(&units);
    odd.push(0x20);
    assert!(source::parse_zone_identifier(&odd).is_none(), "奇数长度");
    // 被 4096 字节上限截断：末尾不完整的字符（UTF-8 的半个字、UTF-16 的半个代理对）丢掉，其余照常
    let mut cut = b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://a.test/".to_vec();
    cut.extend_from_slice(&"文".as_bytes()[..2]);
    let info = source::parse_zone_identifier(&cut).expect("UTF-8 末尾半个字");
    assert_eq!(info.host_url.as_deref(), Some("https://a.test/"));
    units.extend("😀".encode_utf16().take(1));
    let info = source::parse_zone_identifier(&utf16(&units)).expect("UTF-16 末尾半个代理对");
    assert_eq!(info.host_url.as_deref(), Some("https://a.test/"));
    // 一个满 4096 字节的数据流（尾部被截断）：前面的内容照常解析
    let mut long = b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://a.test/".to_vec();
    long.resize(source::ZONE_STREAM_MAX, b'z');
    let info = source::parse_zone_identifier(&long).expect("长数据流");
    assert_eq!(info.zone_id, Some(3));
    assert!(
        info.host_url
            .as_deref()
            .is_some_and(|url| url.starts_with("https://a.test/z"))
    );
}

// REQ: ING-008
#[test]
fn ing_008_zone_identifier_truncates_long_values_and_strips_control_and_bidi_characters() {
    // 超长：值限 2048 个字符
    let long_url = format!("https://example.test/{}", "a".repeat(3000));
    let text = format!("[ZoneTransfer]\r\nHostUrl={long_url}\r\n");
    let info = source::parse_zone_identifier(text.as_bytes()).expect("超长");
    let host = info.host_url.expect("HostUrl");
    assert_eq!(host.chars().count(), source::ZONE_VALUE_MAX);
    assert!(host.starts_with("https://example.test/"));
    // 超长的非 ASCII 值按字符而不是字节截断，且不会切在字符中间
    let long_cjk = "文".repeat(3000);
    let text = format!("[ZoneTransfer]\r\nReferrerUrl={long_cjk}\r\n");
    let referrer = source::parse_zone_identifier(text.as_bytes())
        .and_then(|info| info.referrer_url)
        .expect("ReferrerUrl");
    assert_eq!(referrer.chars().count(), source::ZONE_VALUE_MAX);

    // ESC 序列、C0、DEL、C1、双向控制、零宽、行分隔符都被剔除
    let hostile = "https://ev\u{1b}[31mil.test/\u{7}a\u{7f}b\u{85}c\u{9f}d\u{202E}e\u{2066}f\u{200B}g\u{200D}h\u{FEFF}i\u{2028}j\u{61C}k\u{2060}l\u{E0001}m";
    let text = format!("[ZoneTransfer]\r\nHostUrl={hostile}\r\n");
    let host = source::parse_zone_identifier(text.as_bytes())
        .and_then(|info| info.host_url)
        .expect("HostUrl");
    assert_eq!(host, "https://ev[31mil.test/abcdefghijklm");
    for character in host.chars() {
        assert!(!source::is_hostile_char(character), "{character:?}");
    }
    // 清洗后为空的值当作没有
    assert_eq!(
        source::sanitize_zone_value("\u{202E}\u{200B}  \u{1b}"),
        None
    );
    assert_eq!(
        source::sanitize_zone_value("  keep  ").as_deref(),
        Some("keep")
    );
    // 合法的非 ASCII 字符与变体选择符以外的字符不受影响
    assert_eq!(
        source::sanitize_zone_value("https://例子.test/路径").as_deref(),
        Some("https://例子.test/路径")
    );
    // 内容里的换行不会把后面的内容并进同一个值（按行拆分后各自处理）
    let text = "[ZoneTransfer]\r\nHostUrl=https://a.test/\rZoneId=3\n";
    let info = source::parse_zone_identifier(text.as_bytes()).expect("裸 CR");
    assert_eq!(info.zone_id, Some(3));
    assert_eq!(info.host_url.as_deref(), Some("https://a.test/"));
}

// REQ: ING-008
#[test]
fn ing_008_zone_info_debug_output_does_not_contain_urls() {
    let info = source::parse_zone_identifier(ZONE_SAMPLE.as_bytes()).expect("应能解析");
    let text = format!("{info:?}");
    assert!(
        !text.contains("example.test") && !text.contains("https"),
        "{text}"
    );
    assert!(text.contains("zone_id"), "{text}");
}

// REQ: ING-008
#[test]
fn ing_008_zone_stream_reading_is_none_when_there_is_no_stream() {
    let scratch = Scratch::new("zone-none");
    let file = scratch.path().join("plain.bin");
    write(&file, b"content");
    assert!(
        source::zone_identifier_raw(&file)
            .expect("无数据流不是错误")
            .is_none()
    );
    assert!(
        source::zone_identifier(&file)
            .expect("无数据流不是错误")
            .is_none()
    );
    // 路径不存在：Windows 返回 None（找不到数据流），其他平台恒 None
    let missing = scratch.path().join("missing.bin");
    match source::zone_identifier_raw(&missing) {
        Ok(found) => assert!(found.is_none()),
        Err(_) if cfg!(windows) => {}
        Err(error) => panic!("只有 Windows 可能报错：{error}"),
    }
}

// REQ: ING-008
#[cfg(windows)]
#[test]
fn ing_008_ntfs_alternate_stream_is_read_as_raw_bytes_and_can_be_parsed() {
    let scratch = Scratch::new("zone-ads");
    let root = canonical(&scratch);
    let file = root.join("download.bin");
    write(&file, b"payload");
    let mut stream = file.clone().into_os_string();
    stream.push(":Zone.Identifier");
    if fs::write(Path::new(&stream), ZONE_SAMPLE).is_err() {
        return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
    }
    let raw = source::zone_identifier_raw(&file)
        .expect("读取数据流")
        .expect("应有数据流");
    assert_eq!(&raw[..], ZONE_SAMPLE.as_bytes(), "原始字节原样保存");
    let info = source::zone_identifier(&file)
        .expect("读取")
        .expect("应能解析");
    assert_eq!(info.zone_id, Some(3));
    assert_eq!(
        info.referrer_url.as_deref(),
        Some("https://example.test/download?id=1")
    );

    // 超长数据流只读前 4096 字节
    let big = root.join("big.bin");
    write(&big, b"x");
    let mut big_stream = big.clone().into_os_string();
    big_stream.push(":Zone.Identifier");
    let mut content = ZONE_SAMPLE.as_bytes().to_vec();
    content.resize(20_000, b'z');
    fs::write(Path::new(&big_stream), &content).expect("写大数据流");
    let raw = source::zone_identifier_raw(&big)
        .expect("读取")
        .expect("应有数据流");
    assert_eq!(raw.len(), source::ZONE_STREAM_MAX);
    assert_eq!(&raw[..ZONE_SAMPLE.len()], ZONE_SAMPLE.as_bytes());

    // 空数据流视为没有
    let empty = root.join("empty.bin");
    write(&empty, b"x");
    let mut empty_stream = empty.clone().into_os_string();
    empty_stream.push(":Zone.Identifier");
    fs::write(Path::new(&empty_stream), b"").expect("写空数据流");
    assert!(source::zone_identifier_raw(&empty).expect("读取").is_none());

    // 数据流内容是畸形的：原始字节照读，解析整体忽略
    let junk = root.join("junk.bin");
    write(&junk, b"x");
    let mut junk_stream = junk.clone().into_os_string();
    junk_stream.push(":Zone.Identifier");
    fs::write(Path::new(&junk_stream), [0xFFu8, 0xFE, 0x01]).expect("写畸形数据流");
    assert_eq!(
        source::zone_identifier_raw(&junk)
            .expect("读取")
            .expect("应有数据流")
            .len(),
        3
    );
    assert!(source::zone_identifier(&junk).expect("读取").is_none());
}

// ---------- NTFS 备用数据流（ADR-0036 D67） ----------

/// 一条 `FILE_STREAM_INFO`：`next` 是到下一条的偏移（0 表示最后一条）。
fn stream_info_entry(next: u32, name: &str, size: i64) -> Vec<u8> {
    let name: Vec<u16> = name.encode_utf16().collect();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&next.to_le_bytes());
    bytes.extend_from_slice(&((name.len() * 2) as u32).to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    for unit in name {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

// REQ: PRS-004
#[test]
fn prs_004_stream_entries_are_classified_main_zone_other_and_named() {
    use source::StreamEntryKind as Kind;
    let classify = |text: &str| source::classify_stream_entry(&units(text));
    assert_eq!(classify("::$DATA"), Kind::Main);
    assert_eq!(classify(":Zone.Identifier:$DATA"), Kind::ZoneIdentifier);
    assert_eq!(
        classify(":zone.IDENTIFIER:$data"),
        Kind::ZoneIdentifier,
        "不区分大小写"
    );
    assert_eq!(classify(":秘密:$DATA"), Kind::Named(units("秘密")));
    assert_eq!(classify(":a b.txt:$Data"), Kind::Named(units("a b.txt")));
    // 非 $DATA 类型、格式不对的都不收
    assert_eq!(classify(":$TXF_DATA:$LOGGED_UTILITY_STREAM"), Kind::Other);
    assert_eq!(classify(":x:$INDEX_ALLOCATION"), Kind::Other);
    assert_eq!(classify("x:$DATA"), Kind::Other);
    assert_eq!(classify(":nocolon"), Kind::Other);
    assert_eq!(classify(""), Kind::Other);
    // Debug 不输出流名
    assert!(!format!("{:?}", classify(":秘密:$DATA")).contains("秘密"));
}

// REQ: PRS-004
#[test]
fn prs_004_stream_info_buffer_is_parsed_within_bounds() {
    let first = stream_info_entry(0, "::$DATA", 5);
    let first_len = first.len() as u32;
    // 第二条从 8 字节对齐处开始
    let pad = (8 - first.len() % 8) % 8;
    let mut buffer = stream_info_entry(first_len + pad as u32, "::$DATA", 5);
    buffer.extend(std::iter::repeat_n(0u8, pad));
    buffer.extend(stream_info_entry(0, ":a:$DATA", 3));
    let parsed = source::parse_stream_info(&buffer).expect("合法缓冲");
    assert_eq!(parsed, vec![(units("::$DATA"), 5), (units(":a:$DATA"), 3)]);
    assert_eq!(
        source::parse_stream_info(&[]),
        Some(Vec::new()),
        "空缓冲是没有流"
    );
    // 名称越界、头不完整、原地打转、名称长度为奇数：整体拒绝
    let mut truncated = stream_info_entry(0, ":abc:$DATA", 1);
    truncated.truncate(truncated.len() - 2);
    assert_eq!(source::parse_stream_info(&truncated), None);
    assert_eq!(source::parse_stream_info(&[0u8; 10]), None);
    let looping = stream_info_entry(4, ":a:$DATA", 1);
    assert_eq!(source::parse_stream_info(&looping), None);
    let mut odd = stream_info_entry(0, ":a:$DATA", 1);
    odd[4] = 3;
    assert_eq!(source::parse_stream_info(&odd), None);
}

// REQ: PRS-004
#[test]
fn prs_004_stream_names_with_separators_controls_or_too_long_are_rejected() {
    use std::ffi::OsStr;
    let ok = |text: &str| source::is_valid_stream_name(OsStr::new(text));
    assert!(ok("secret"));
    assert!(ok("口令 本.txt"));
    assert!(ok(&"x".repeat(255)));
    assert!(!ok(""));
    assert!(!ok(&"x".repeat(256)));
    for bad in ["a:b", "a/b", "a\\b", "a\u{1}b", "a\nb", "a\0b"] {
        assert!(!ok(bad), "{:?}", bad.escape_debug().to_string());
    }
}

/// 给 `file` 写一条名为 `name` 的流；卷不支持备用数据流时返回 `false`。
#[cfg(windows)]
fn write_stream(file: &Path, name: &str, content: &[u8]) -> bool {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":");
    stream.push(name);
    fs::write(Path::new(&stream), content).is_ok()
}

// REQ: PRS-004
#[cfg(windows)]
#[test]
fn prs_004_streams_are_listed_by_handle_and_by_path_without_main_and_zone_identifier() {
    let scratch = Scratch::new("ads-list");
    let root = canonical(&scratch);
    let file = root.join("host.txt");
    write(&file, b"main content");
    if !write_stream(&file, "Zone.Identifier", ZONE_SAMPLE.as_bytes()) {
        return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
    }
    assert!(write_stream(&file, "hidden.txt", b"hidden one"));
    assert!(write_stream(&file, "口令", "中文的流".as_bytes()));
    assert!(write_stream(&file, "empty", b""));

    let opened = source::open_regular(&file, &file).expect("打开宿主");
    let mut by_handle = source::alternate_streams_of(&opened, &file).expect("按句柄枚举");
    let mut by_path = source::alternate_streams(&file).expect("按路径枚举");
    by_handle.sort_by(|a, b| a.name.cmp(&b.name));
    by_path.sort_by(|a, b| a.name.cmp(&b.name));
    let expected = vec![
        source::AlternateStream {
            name: OsString::from("empty"),
            size: 0,
        },
        source::AlternateStream {
            name: OsString::from("hidden.txt"),
            size: 10,
        },
        source::AlternateStream {
            name: OsString::from("口令"),
            size: "中文的流".len() as u64,
        },
    ];
    assert_eq!(by_handle, expected, "主数据流与 Zone.Identifier 不列出");
    assert_eq!(by_path, expected, "按路径与按句柄的结果一致");

    // 没有流的文件、目录上的流不在本函数的范围（只对普通文件调用）
    let plain = root.join("plain.txt");
    write(&plain, b"x");
    let opened = source::open_regular(&plain, &plain).expect("打开");
    assert!(
        source::alternate_streams_of(&opened, &plain)
            .expect("枚举")
            .is_empty()
    );
}

// REQ: PRS-004
#[cfg(windows)]
#[test]
fn prs_004_a_stream_opens_read_only_with_its_own_length_and_the_host_identity_is_checked() {
    let scratch = Scratch::new("ads-open");
    let root = canonical(&scratch);
    let file = root.join("host.bin");
    write(&file, b"0123456789");
    if !write_stream(&file, "口令", b"abc") {
        return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
    }
    let host = source::open_regular(&file, &file).expect("打开宿主");
    let mut opened =
        source::open_alternate_stream_checked(&file, "口令".as_ref(), host.id).expect("打开流");
    assert_eq!(opened.meta.len, 3, "长度按流计，不是宿主的 10 字节");
    assert_eq!(opened.id, host.id);
    let mut content = Vec::new();
    opened.file.read_to_end(&mut content).expect("读流");
    assert_eq!(content, b"abc");
    // 只读：写入失败
    use std::io::Write;
    assert!(opened.file.write_all(b"x").is_err(), "流以只读方式打开");

    // 宿主标识对不上（宿主在枚举之后被换成了别的文件）：不交出句柄
    let other = root.join("other.bin");
    write(&other, b"other");
    assert!(write_stream(&other, "口令", b"zzz"));
    match source::open_alternate_stream_checked(&other, "口令".as_ref(), host.id) {
        Err(OpenError::PathChanged) => {}
        other => panic!("应为 PathChanged：{:?}", other.map(|opened| opened.meta)),
    }
    // 不存在的流、不合格的名称
    match source::open_alternate_stream_checked(&file, "missing".as_ref(), host.id) {
        Err(OpenError::Io(error)) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
        other => panic!("应为 NotFound：{:?}", other.map(|opened| opened.meta)),
    }
    for bad in ["a:b", "a\\..\\b", "\u{1}"] {
        match source::open_alternate_stream_checked(&file, bad.as_ref(), host.id) {
            Err(OpenError::Io(error)) => {
                assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput)
            }
            other => panic!("应为 InvalidInput：{:?}", other.map(|opened| opened.meta)),
        }
    }
}

// REQ: PRS-004
#[cfg(not(windows))]
#[test]
fn prs_004_other_platforms_have_no_alternate_streams() {
    let scratch = Scratch::new("ads-none");
    let file = scratch.path().join("f.txt");
    write(&file, b"x");
    let opened = source::open_regular(&file, &file).expect("打开");
    assert!(source::alternate_streams(&file).expect("枚举").is_empty());
    assert!(
        source::alternate_streams_of(&opened, &file)
            .expect("枚举")
            .is_empty()
    );
    assert!(matches!(
        source::open_alternate_stream_checked(&file, "s".as_ref(), opened.id),
        Err(OpenError::Io(_))
    ));
}

// ---------- 目录枚举、分类与打开（真实文件系统） ----------

// REQ: ING-002
#[test]
fn ing_002_list_dir_is_sorted_by_encoded_bytes_and_classifies_files_and_dirs() {
    let scratch = Scratch::new("list");
    let root = canonical(&scratch);
    write(&root.join("b.txt"), b"bb");
    write(&root.join("a.txt"), b"a");
    write(&root.join("Z.txt"), b"");
    write(&root.join(".hidden"), b"h");
    fs::create_dir(root.join("sub")).expect("建子目录");
    write(&root.join("sub").join("inner.txt"), b"i");

    let entries = source::list_dir(&root).expect("枚举");
    // 按字节排序：'.' < 'Z' < 'a' < 'b' < 's'（大写排在小写前）
    assert_eq!(
        names(&entries),
        [".hidden", "Z.txt", "a.txt", "b.txt", "sub"]
    );
    assert!(entries.iter().all(|entry| entry.meta_error.is_none()));
    let file = find(&entries, "b.txt");
    assert_eq!(file.meta.kind, EntryKind::File);
    assert_eq!(file.meta.len, 2);
    assert!(!file.meta.transparent && !file.meta.system);
    assert!(
        file.meta
            .modified_ms
            .is_some_and(|ms| ms > 1_500_000_000_000)
    );
    let dir = find(&entries, "sub");
    assert_eq!(dir.meta.kind, EntryKind::Dir);
    assert_eq!(dir.meta.len, 0);
    assert!(!dir.meta.hidden);
    // Unix 的点文件是隐藏的；Windows 的隐藏看属性（刚建的文件没有）
    assert_eq!(find(&entries, ".hidden").meta.hidden, cfg!(unix));
    assert!(!find(&entries, "a.txt").meta.hidden);

    // stat 与 list_dir 一致
    let stat = source::stat(&root.join("b.txt")).expect("stat");
    assert_eq!(stat.kind, EntryKind::File);
    assert_eq!(stat.len, 2);
    assert_eq!(stat.modified_ms, file.meta.modified_ms);
    assert_eq!(
        source::stat(&root.join("sub")).expect("stat").kind,
        EntryKind::Dir
    );
    assert_eq!(
        source::stat(&root.join(".hidden")).expect("stat").hidden,
        cfg!(unix)
    );
    assert!(source::stat(&root.join("nope")).is_err());
}

// REQ: ING-002
#[cfg(windows)]
#[test]
fn ing_002_offline_attribute_file_is_a_cloud_placeholder_and_is_never_opened() {
    let scratch = Scratch::new("offline");
    let root = canonical(&scratch);
    let placeholder = root.join("offline.bin");
    let normal = root.join("normal.bin");
    write(&placeholder, b"content that must not be read");
    write(&normal, b"ordinary");
    // OFFLINE 是可由用户设置的属性：与云占位、HSM 离线文件一样，读取它的内容可能触发召回。
    let set = std::process::Command::new("attrib")
        .arg("+o")
        .arg(&placeholder)
        .status();
    if !set.is_ok_and(|status| status.success()) {
        return skip("attrib +o 不可用");
    }
    let attributes = std::fs::metadata(&placeholder)
        .map(|meta| std::os::windows::fs::MetadataExt::file_attributes(&meta))
        .unwrap_or(0);
    if attributes & attr::OFFLINE == 0 {
        return skip("该卷不接受 OFFLINE 属性");
    }
    let entries = source::list_dir(&root).expect("枚举");
    assert_eq!(
        find(&entries, "offline.bin").meta.kind,
        EntryKind::CloudPlaceholder
    );
    assert_eq!(find(&entries, "offline.bin").meta.len, 0);
    assert_eq!(find(&entries, "normal.bin").meta.kind, EntryKind::File);
    assert_eq!(
        source::stat(&placeholder).expect("stat").kind,
        EntryKind::CloudPlaceholder
    );
    match source::open_regular(&placeholder, &placeholder) {
        Err(OpenError::CloudPlaceholder) => {}
        other => panic!("云占位必须在打开内容之前被拒绝：{other:?}"),
    }
    // 不影响同目录的普通文件
    source::open_regular(&normal, &normal).expect("普通文件照常打开");
    let _ = std::process::Command::new("attrib")
        .arg("-o")
        .arg(&placeholder)
        .status();
}

// REQ: ING-002
#[cfg(windows)]
#[test]
fn ing_002_windows_hidden_and_system_attributes_are_reported() {
    let scratch = Scratch::new("attrs");
    let root = canonical(&scratch);
    let file = root.join("secret.txt");
    write(&file, b"x");
    // attrib 设置隐藏与系统属性（只改测试自己建的文件）
    let status = std::process::Command::new("attrib")
        .args(["+h", "+s"])
        .arg(&file)
        .status();
    if !status.is_ok_and(|status| status.success()) {
        return skip("attrib 不可用");
    }
    let entries = source::list_dir(&root).expect("枚举");
    let entry = find(&entries, "secret.txt");
    assert!(entry.meta.hidden && entry.meta.system);
    assert_eq!(entry.meta.kind, EntryKind::File);
    let stat = source::stat(&file).expect("stat");
    assert!(stat.hidden && stat.system);
    // 隐藏文件仍可读
    let opened = source::open_regular(&file, &file).expect("隐藏文件可以打开");
    assert!(opened.meta.hidden && opened.meta.system);
}

// REQ: ING-002
#[test]
fn ing_002_list_dir_capped_stops_when_the_directory_has_too_many_entries() {
    let scratch = Scratch::new("capped");
    let root = canonical(&scratch);
    for index in 0..5 {
        write(&root.join(format!("f{index}.txt")), b"x");
    }
    let all = source::list_dir_capped(&root, 5)
        .expect("枚举")
        .expect("刚好 5 个不超限");
    assert_eq!(all.len(), 5);
    assert!(source::list_dir_capped(&root, 4).expect("枚举").is_none());
    assert!(source::list_dir_capped(&root, 0).expect("枚举").is_none());
    let empty = root.join("empty");
    fs::create_dir(&empty).expect("建空目录");
    assert_eq!(
        source::list_dir_capped(&empty, 0)
            .expect("枚举")
            .map(|list| list.len()),
        Some(0)
    );
}

// REQ: ING-002
#[test]
fn ing_002_list_dir_of_a_missing_or_non_directory_path_is_an_error_not_a_panic() {
    let scratch = Scratch::new("list-err");
    let root = canonical(&scratch);
    let error = source::list_dir(&root.join("missing")).expect_err("目录不存在");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    let file = root.join("file.txt");
    write(&file, b"x");
    assert!(source::list_dir(&file).is_err(), "文件不是目录");
}

// REQ: ING-002
#[test]
fn ing_002_file_symlink_is_reported_not_followed_and_refused_on_open() {
    let scratch = Scratch::new("filelink");
    let root = canonical(&scratch);
    write(&root.join("target.txt"), b"secret target");
    // 链接用普通路径创建（Windows 的 symlink_file 要特权或开发者模式）
    if let Err(reason) = make_file_link(
        &scratch.path().join("link.txt"),
        &scratch.path().join("target.txt"),
    ) {
        return skip(&format!("建不了文件符号链接（{reason}）"));
    }
    let entries = source::list_dir(&root).expect("枚举");
    assert_eq!(find(&entries, "link.txt").meta.kind, EntryKind::Symlink);
    assert_eq!(find(&entries, "link.txt").meta.len, 0);
    assert_eq!(find(&entries, "target.txt").meta.kind, EntryKind::File);
    assert_eq!(
        source::stat(&root.join("link.txt")).expect("stat").kind,
        EntryKind::Symlink
    );
    let link = root.join("link.txt");
    match source::open_regular(&link, &link) {
        Err(OpenError::NotRegular(EntryKind::Symlink)) => {}
        other => panic!("符号链接必须被拒绝：{other:?}"),
    }
}

// REQ: ING-002
#[test]
fn ing_002_directory_link_is_reported_as_a_link_and_not_entered() {
    let scratch = Scratch::new("dirlink");
    let root = canonical(&scratch);
    fs::create_dir(root.join("real")).expect("建目录");
    write(&root.join("real").join("x.txt"), b"x");
    if let Err(reason) = make_dir_link(&scratch.path().join("link"), &scratch.path().join("real")) {
        return skip(&format!("建不了目录链接（{reason}）"));
    }
    let entries = source::list_dir(&root).expect("枚举");
    assert_eq!(names(&entries), ["link", "real"]);
    let link = find(&entries, "link");
    assert_eq!(
        link.meta.kind,
        EntryKind::Symlink,
        "联接点与目录符号链接按链接报告"
    );
    assert!(!link.meta.transparent);
    assert_eq!(find(&entries, "real").meta.kind, EntryKind::Dir);
    assert_eq!(
        source::stat(&root.join("link")).expect("stat").kind,
        EntryKind::Symlink
    );
    // 目录链接的标识是链接自己的，不是目标的（lstat 语义）
    let link_id = source::dir_identity(&root.join("link")).expect("链接标识");
    let real_id = source::dir_identity(&root.join("real")).expect("目标标识");
    assert_ne!(link_id, real_id);
}

// REQ: ING-002
#[test]
fn ing_002_intermediate_directory_swapped_for_a_link_is_caught_by_the_final_path_check() {
    let scratch = Scratch::new("midlink");
    let root = canonical(&scratch);
    fs::create_dir(root.join("real")).expect("建目录");
    write(&root.join("real").join("x.txt"), b"x");
    if let Err(reason) = make_dir_link(&scratch.path().join("link"), &scratch.path().join("real")) {
        return skip(&format!("建不了目录链接（{reason}）"));
    }
    // 正常路径：通过
    let direct = root.join("real").join("x.txt");
    source::open_regular(&direct, &direct).expect("无链接的路径应当通过复核");
    // 经由链接目录打开：最后一级是普通文件，句柄也没问题，但最终路径是 real\x.txt，不等于期望的 link\x.txt
    let via_link = root.join("link").join("x.txt");
    if cfg!(any(windows, target_os = "linux")) {
        match source::open_regular(&via_link, &via_link) {
            Err(OpenError::PathChanged) => {}
            other => panic!("中间目录被换成链接必须被发现：{other:?}"),
        }
    } else {
        skip("macOS 的最终路径复核（F_GETPATH）随 M2");
    }
}

// REQ: ING-002
#[cfg(unix)]
#[test]
fn ing_002_fifo_is_special_and_opening_it_neither_blocks_nor_reads() {
    let scratch = Scratch::new("fifo");
    let root = canonical(&scratch);
    let fifo = root.join("pipe.fifo");
    // 跳过说明写实际原因：没有命令，还是文件系统不接受 FIFO（FAT、exFAT 上 mknod 得到 EPERM）。
    let refused = match std::process::Command::new("mkfifo").arg(&fifo).output() {
        Ok(output) if output.status.success() => None,
        Ok(output) => Some(format!(
            "mkfifo 失败（{}），临时目录所在的文件系统可能不支持 FIFO：{}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Some("没有 mkfifo 命令".to_string())
        }
        Err(error) => Some(format!("运行 mkfifo 失败：{error}")),
    };
    if let Some(reason) = refused {
        return skip(&reason);
    }
    let entries = source::list_dir(&root).expect("枚举");
    assert_eq!(find(&entries, "pipe.fifo").meta.kind, EntryKind::Special);
    assert_eq!(source::stat(&fifo).expect("stat").kind, EntryKind::Special);
    match source::open_regular(&fifo, &fifo) {
        Err(OpenError::NotRegular(EntryKind::Special)) => {}
        other => panic!("FIFO 必须被拒绝且不能阻塞：{other:?}"),
    }
}

// REQ: ING-002
#[test]
fn ing_002_open_regular_refuses_directories_and_reports_missing_files() {
    let scratch = Scratch::new("open-refuse");
    let root = canonical(&scratch);
    fs::create_dir(root.join("dir")).expect("建目录");
    let dir = root.join("dir");
    match source::open_regular(&dir, &dir) {
        Err(OpenError::NotRegular(EntryKind::Dir)) => {}
        other => panic!("目录必须被拒绝：{other:?}"),
    }
    let missing = root.join("missing.txt");
    match source::open_regular(&missing, &missing) {
        Err(OpenError::Io(error)) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
        other => panic!("缺失的文件应是 NotFound：{other:?}"),
    }
    // 错误信息不含路径
    let text = source::open_regular(&missing, &missing)
        .expect_err("缺失")
        .to_string();
    assert!(
        !text.contains("missing.txt") && !text.contains("clairmap-platform"),
        "{text}"
    );
}

// REQ: ING-002
#[test]
fn ing_002_open_regular_returns_a_read_only_handle_with_metadata_and_identity() {
    let scratch = Scratch::new("open-ok");
    let root = canonical(&scratch);
    let path = root.join("evidence.bin");
    let content: Vec<u8> = (0..=255u8).cycle().take(100_000).collect();
    write(&path, &content);

    let mut opened = source::open_regular(&path, &path).expect("打开");
    assert_eq!(opened.meta.kind, EntryKind::File);
    assert_eq!(opened.meta.len, content.len() as u64);
    assert!(!opened.meta.transparent);
    assert!(opened.meta.modified_ms.is_some());
    let mut read_back = Vec::new();
    opened.file.read_to_end(&mut read_back).expect("读取");
    assert_eq!(read_back, content);
    // 句柄是只读的
    use std::io::Write;
    assert!(
        opened.file.write_all(b"x").is_err(),
        "不得以写权限打开源文件"
    );

    // 标识：与按路径取的一致；硬链接得到相同标识，另一个文件不同
    assert_eq!(opened.id, source::path_identity(&path).expect("路径标识"));
    let other = root.join("other.bin");
    write(&other, b"other");
    let other_id = source::path_identity(&other).expect("路径标识");
    assert_ne!(opened.id, other_id);
    let hard = root.join("hard.bin");
    match fs::hard_link(&path, &hard) {
        Ok(()) => {
            assert_eq!(
                source::path_identity(&hard).expect("硬链接标识"),
                opened.id,
                "硬链接形式的副本标识相同（自身数据保护靠它）"
            );
            let via_hard = source::open_regular(&hard, &hard).expect("打开硬链接");
            assert_eq!(via_hard.id, opened.id);
        }
        Err(error) => skip(&format!(
            "建不了硬链接（临时目录所在的文件系统不支持：{error}）"
        )),
    }

    // Debug 输出不含路径
    let text = format!("{opened:?}");
    assert!(
        !text.contains("evidence") && !text.contains("clairmap-platform"),
        "{text}"
    );
}

// REQ: ING-002
#[test]
fn ing_002_open_regular_refuses_when_the_expected_path_differs() {
    let scratch = Scratch::new("open-expected");
    let root = canonical(&scratch);
    let a = root.join("a.txt");
    let b = root.join("b.txt");
    write(&a, b"a");
    write(&b, b"b");
    // 句柄指向 a，调用者期望的是 b：最终路径不符
    if cfg!(any(windows, target_os = "linux")) {
        match source::open_regular(&a, &b) {
            Err(OpenError::PathChanged) => {}
            other => panic!("最终路径不符必须被拒绝：{other:?}"),
        }
    } else {
        skip("macOS 的最终路径复核（F_GETPATH）随 M2");
    }
    // 期望路径的写法差异不影响：多余的分隔符与 `.`
    let dotted = root.join(".").join("a.txt");
    #[cfg(unix)]
    source::open_regular(&a, &dotted).expect("`.` 段不影响比较");
    #[cfg(windows)]
    {
        let _ = &dotted;
        // Windows：大小写不同的期望路径通过
        let upper = PathBuf::from(a.to_string_lossy().to_uppercase());
        source::open_regular(&a, &upper).expect("不区分大小写");
    }
}

// REQ: ING-002
#[test]
fn ing_002_resolve_root_resolves_a_link_root_once_and_reports_identity_and_kind() {
    let scratch = Scratch::new("root");
    let root = canonical(&scratch);
    fs::create_dir(root.join("data")).expect("建目录");
    write(&root.join("data").join("one.txt"), b"1");

    let resolved = source::resolve_root(&root.join("data")).expect("目录根");
    assert_eq!(resolved.kind, EntryKind::Dir);
    assert_eq!(resolved.meta.kind, EntryKind::Dir);
    assert_eq!(resolved.path, root.join("data"));
    assert_eq!(
        resolved.id,
        source::dir_identity(&root.join("data")).expect("标识")
    );

    let file_root = source::resolve_root(&root.join("data").join("one.txt")).expect("文件根");
    assert_eq!(file_root.kind, EntryKind::File);
    assert_eq!(file_root.meta.len, 1);

    // 根可以是链接：解析一次，得到目标的规范路径与标识
    match make_dir_link(
        &scratch.path().join("link-root"),
        &scratch.path().join("data"),
    ) {
        Ok(()) => {
            let via_link = source::resolve_root(&root.join("link-root")).expect("链接根");
            assert_eq!(via_link.kind, EntryKind::Dir);
            assert_eq!(via_link.path, resolved.path, "规范路径是链接的目标");
            assert_eq!(via_link.id, resolved.id);
        }
        Err(reason) => skip(&format!("建不了目录链接，跳过链接根（{reason}）")),
    }

    // 相对路径与 `.` 也能解析
    let cwd_root = source::resolve_root(Path::new(".")).expect("当前目录");
    assert_eq!(cwd_root.kind, EntryKind::Dir);
    assert!(cwd_root.path.is_absolute());

    // 不存在 / 空路径
    let error = source::resolve_root(&root.join("missing")).expect_err("不存在");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert!(source::resolve_root(Path::new("")).is_err());

    // Debug 输出不含路径
    let text = format!("{resolved:?}");
    assert!(
        !text.contains("clairmap-platform") && !text.contains("data"),
        "{text}"
    );
}

// REQ: ING-002
#[test]
fn ing_002_directory_identity_differs_between_directories_and_is_stable() {
    let scratch = Scratch::new("dirid");
    let root = canonical(&scratch);
    fs::create_dir(root.join("one")).expect("建目录");
    fs::create_dir(root.join("two")).expect("建目录");
    let one = source::dir_identity(&root.join("one")).expect("标识");
    assert_eq!(one, source::dir_identity(&root.join("one")).expect("标识"));
    assert_ne!(one, source::dir_identity(&root.join("two")).expect("标识"));
    assert_ne!(one, source::dir_identity(&root).expect("标识"));
    assert!(source::dir_identity(&root.join("missing")).is_err());
}

// REQ: ING-002
#[test]
fn ing_002_fs_kind_is_regular_for_ordinary_directories() {
    let scratch = Scratch::new("fskind");
    assert_eq!(
        source::fs_kind(scratch.path()).expect("fs_kind"),
        FsKind::Regular
    );
    #[cfg(target_os = "linux")]
    {
        assert_eq!(
            source::fs_kind(Path::new("/proc")).expect("fs_kind"),
            FsKind::Pseudo
        );
        if Path::new("/sys/kernel").exists() {
            assert_eq!(
                source::fs_kind(Path::new("/sys")).expect("fs_kind"),
                FsKind::Pseudo
            );
        }
        // /dev 在容器里常是普通 tmpfs，只在宿主上是 devtmpfs，所以不在这里断言。
    }
    #[cfg(windows)]
    {
        assert_eq!(
            source::fs_kind(Path::new(r"\\?\C:\Windows")).expect("fs_kind"),
            FsKind::Regular
        );
    }
}

// REQ: ING-001
#[test]
fn ing_001_free_space_reports_available_bytes_for_directories_and_files() {
    let scratch = Scratch::new("space");
    let root = canonical(&scratch);
    let for_dir = source::free_space(&root).expect("目录可用空间");
    assert!(for_dir > 0);
    let file = root.join("f.txt");
    write(&file, b"x");
    let for_file = source::free_space(&file).expect("文件所在卷的可用空间");
    assert!(for_file > 0);
    // 同一个卷上两次读数相差不大（并发的其他测试可能写文件，所以只比较量级）
    assert!(for_file / 2 <= for_dir && for_dir / 2 <= for_file);
    assert!(source::free_space(&root.join("missing").join("deeper")).is_err());
}

// REQ: ING-007
#[test]
fn ing_007_open_and_read_leave_content_modified_time_and_access_time_unchanged() {
    let scratch = Scratch::new("readonly");
    let root = canonical(&scratch);
    let path = root.join("evidence.txt");
    write(&path, b"original evidence");
    // 把访问时间设成很久以前、早于修改时间：relatime 下一次普通读取会更新访问时间，O_NOATIME 不会。
    let old_atime = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    {
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("以写打开仅为设置时间");
        let times = fs::FileTimes::new().set_accessed(old_atime);
        file.set_times(times).expect("设置访问时间");
    }
    let before = fs::metadata(&path).expect("元数据");
    let mut opened = source::open_regular(&path, &path).expect("打开");
    let mut content = Vec::new();
    opened.file.read_to_end(&mut content).expect("读取");
    drop(opened);
    let after = fs::metadata(&path).expect("元数据");

    assert_eq!(content, b"original evidence");
    assert_eq!(fs::read(&path).expect("再读"), b"original evidence");
    assert_eq!(
        before.modified().expect("mtime"),
        after.modified().expect("mtime")
    );
    assert_eq!(before.len(), after.len());
    let atime_unchanged = before.accessed().expect("atime") == after.accessed().expect("atime");
    // O_NOATIME 只对文件属主有效，非属主得到 EPERM 后按设计降级重试（ingest.md 第 13 节）。临时目录在 umask=000 等方式
    // 挂载的 FAT 卷上时，自己建的文件显示为挂载参数给的属主，走的正是降级分支：这时如实跳过，不按属主的情形断言。
    #[cfg(unix)]
    let owned = {
        use std::os::unix::fs::MetadataExt;
        before.uid() == clairmap_platform::unix::euid()
    };
    #[cfg(not(unix))]
    let owned = true;
    if cfg!(target_os = "linux") && !owned {
        skip(
            "文件属主不是当前用户（临时目录所在文件系统的属主来自挂载参数），O_NOATIME 按设计降级，访问时间不在保证之内",
        );
    } else if cfg!(target_os = "linux") {
        assert!(
            atime_unchanged,
            "Linux 上以 O_NOATIME 打开，访问时间不得改变"
        );
    } else if !atime_unchanged {
        // Windows 的 NTFS 是否更新访问时间取决于系统的 disablelastaccess 设置；macOS 没有 O_NOATIME。
        // 做不到的平台在验收记录里写明（docs/acceptance/M1.md）。
        skip("该平台在读取时更新了访问时间（ING-007 的 atime 要求只在可行平台断言）");
    }
}

// ---------- 路径兼容（保留名、长路径、非 UTF-8 名） ----------

// REQ: ING-010
#[cfg(windows)]
#[test]
fn ing_010_reserved_device_names_in_a_directory_are_ordinary_files() {
    let scratch = Scratch::new("reserved");
    let root = canonical(&scratch);
    let names = [
        "CON",
        "NUL",
        "aux.txt",
        "COM1",
        "file.",
        "trailing ",
        "Lpt9.log",
    ];
    for name in names {
        if fs::write(root.join(name), name.as_bytes()).is_err() {
            return skip("该文件系统不允许建保留名文件");
        }
    }
    let entries = source::list_dir(&root).expect("枚举");
    for name in names {
        let entry = find(&entries, name);
        assert_eq!(entry.meta.kind, EntryKind::File, "{name}");
        assert_eq!(entry.meta.len, name.len() as u64, "{name}");
        let path = root.join(name);
        let mut opened =
            source::open_regular(&path, &path).unwrap_or_else(|error| panic!("{name}：{error}"));
        let mut text = String::new();
        opened.file.read_to_string(&mut text).expect("读取");
        assert_eq!(text, name, "读到的必须是文件内容，而不是设备");
        assert_eq!(source::stat(&path).expect("stat").len, name.len() as u64);
    }
    // 用户把保留名当根参数传入则被校验函数拒绝（见 ing_002_root_text_validation_*）
    assert_eq!(
        source::validate_root_text(std::ffi::OsStr::new("CON")),
        Err(RootError::ReservedName)
    );
    // 保留名与末尾带点或空格的文件只能经 verbatim 路径删除，Scratch 的清理可能不认识它们
    for name in names {
        let _ = fs::remove_file(root.join(name));
    }
}

// REQ: ING-010
#[test]
fn ing_010_paths_longer_than_max_path_can_be_listed_statted_and_opened() {
    let scratch = Scratch::new("long");
    let root = canonical(&scratch);
    let mut dir = root.clone();
    let mut index = 0;
    while dir.as_os_str().len() <= 400 {
        dir.push(format!("层级-{index:02}-{}", "d".repeat(30)));
        index += 1;
    }
    fs::create_dir_all(&dir).expect("建超长目录链");
    let file = dir.join(format!("{}.txt", "f".repeat(60)));
    write(&file, b"long path content");
    assert!(file.as_os_str().len() > 400);

    let entries = source::list_dir(&dir).expect("枚举超长路径");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].meta.kind, EntryKind::File);
    assert_eq!(source::stat(&file).expect("stat").len, 17);
    let mut opened = source::open_regular(&file, &file).expect("打开超长路径");
    let mut text = String::new();
    opened.file.read_to_string(&mut text).expect("读取");
    assert_eq!(text, "long path content");
    assert!(source::free_space(&dir).expect("可用空间") > 0);
    assert!(source::path_identity(&dir).is_ok());
    // 超长路径的根也能解析
    let resolved = source::resolve_root(&dir).expect("解析超长根");
    assert_eq!(resolved.kind, EntryKind::Dir);
}

// REQ: ING-010
#[cfg(unix)]
#[test]
fn ing_010_non_utf8_unix_file_names_round_trip_and_sort_by_bytes() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let scratch = Scratch::new("non-utf8");
    let root = canonical(&scratch);
    // 两个有损转换后完全相同的名字
    let high = OsString::from_vec(b"a\xFFb.txt".to_vec());
    let low = OsString::from_vec(b"a\xFEb.txt".to_vec());
    if fs::write(root.join(&high), b"high").is_err() || fs::write(root.join(&low), b"low").is_err()
    {
        return skip("文件系统不接受非 UTF-8 文件名");
    }
    write(&root.join("plain.txt"), b"plain");
    let entries = source::list_dir(&root).expect("枚举");
    let order: Vec<&[u8]> = entries.iter().map(|entry| entry.name.as_bytes()).collect();
    assert_eq!(
        order,
        [&b"a\xFEb.txt"[..], b"a\xFFb.txt", b"plain.txt"],
        "按编码字节排序"
    );
    assert_eq!(
        entries[0].name.to_string_lossy(),
        entries[1].name.to_string_lossy(),
        "两个名字的有损形式相同，顺序仍然确定"
    );
    for entry in &entries[..2] {
        let path = root.join(&entry.name);
        let (shown, lossless) = source::display(&path);
        assert!(shown.contains('\u{FFFD}'));
        assert_eq!(
            lossless.as_deref(),
            Some(path.as_os_str().as_bytes()),
            "无损字节取回原始路径"
        );
        let mut opened = source::open_regular(&path, &path).expect("打开非 UTF-8 名");
        let mut text = String::new();
        opened.file.read_to_string(&mut text).expect("读取");
        assert!(text == "high" || text == "low");
    }
}

// REQ: ING-010
#[cfg(windows)]
#[test]
fn ing_010_windows_names_with_lone_surrogates_round_trip() {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let scratch = Scratch::new("lone-surrogate");
    let root = canonical(&scratch);
    let first = OsString::from_wide(&[u16::from(b'a'), 0xD800, u16::from(b'b')]);
    let second = OsString::from_wide(&[u16::from(b'a'), 0xD801, u16::from(b'b')]);
    if fs::write(root.join(&first), b"first").is_err()
        || fs::write(root.join(&second), b"second").is_err()
    {
        return skip("文件系统不接受孤立代理项的文件名");
    }
    let entries = source::list_dir(&root).expect("枚举");
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0].name.to_string_lossy(),
        entries[1].name.to_string_lossy(),
        "有损形式相同"
    );
    let wide: Vec<Vec<u16>> = entries
        .iter()
        .map(|entry| entry.name.encode_wide().collect())
        .collect();
    assert_eq!(
        wide[0],
        [u16::from(b'a'), 0xD800, u16::from(b'b')],
        "按编码字节排序，U+D800 在前"
    );
    assert_eq!(wide[1], [u16::from(b'a'), 0xD801, u16::from(b'b')]);
    for entry in &entries {
        let path = root.join(&entry.name);
        let mut opened = source::open_regular(&path, &path).expect("打开");
        let mut text = String::new();
        opened.file.read_to_string(&mut text).expect("读取");
        assert!(text == "first" || text == "second");
    }
}

// REQ: ING-010
#[test]
fn ing_010_unicode_normalization_forms_of_a_name_are_not_rewritten() {
    let scratch = Scratch::new("nfc-nfd");
    let root = canonical(&scratch);
    // é 的两种写法：NFC（U+00E9）与 NFD（e + U+0301）
    let nfc = "caf\u{00E9}.txt";
    let nfd = "cafe\u{0301}.txt";
    write(&root.join(nfc), b"nfc");
    if fs::write(root.join(nfd), b"nfd").is_err() {
        return skip("文件系统不接受 NFD 名");
    }
    let entries = source::list_dir(&root).expect("枚举");
    let listed: Vec<OsString> = entries.iter().map(|entry| entry.name.clone()).collect();
    // 区分 / 不区分归一化的文件系统（macOS 的 APFS 保留写法但按归一化比较）都至少保留创建时的写法
    assert!(listed.contains(&OsString::from(nfc)) || listed.contains(&OsString::from(nfd)));
    for entry in &entries {
        let written = entry.name.to_string_lossy().into_owned();
        assert!(
            written == nfc || written == nfd,
            "名称不得被改写成第三种形式：{written:?}"
        );
    }
}

// REQ: ING-002
#[test]
fn ing_002_debug_output_of_entries_never_contains_names() {
    let scratch = Scratch::new("debug");
    let root = canonical(&scratch);
    write(&root.join("SECRET-MARKER-名称.txt"), b"x");
    let entries = source::list_dir(&root).expect("枚举");
    let text = format!("{entries:?}");
    assert!(!text.contains("SECRET") && !text.contains("名称"), "{text}");
    assert!(text.contains("meta"), "{text}");
}
