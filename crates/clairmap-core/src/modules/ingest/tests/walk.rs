//! 遍历与过滤（设计 6.2）：ING-001、ING-002、ING-006、ING-010、ING-011、LOG-004。
//!
//! 约定：需要建符号链接、联接点、FIFO、隐藏与离线属性、不可读目录的用例，建不了时说明原因并跳过（不算失败）；
//! 纯函数（祖先环、文件系统闸门、系统目录名）在所有平台运行。

use std::fs;
use std::path::Path;

use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::{ImportParams, codes::method, codes::reason};
use clairmap_platform::source::{self, FileId, FsKind};

use super::fixture::{
    Tree, find, make_dir_link, make_file_link, params, plan_for, plan_with, recursive, rel_of,
    rows, set_hidden, skip, skipped_for, to_read, walk_all,
};
use crate::modules::ingest::request::{CASE_INSENSITIVE_FS, ProtectedSet};
use crate::modules::ingest::test_support::{TestProject, ids_of};
use crate::modules::ingest::walk::{
    Decision, EntryType, filesystem_gate, is_ancestor_loop, is_system_folder_name, path_units,
};

fn read() -> Decision {
    Decision::Read
}

fn skipped(code: &'static str) -> Decision {
    Decision::Skip(code)
}

// ---------- 顺序、序号与展示形式 ----------

// REQ: ING-001
#[test]
fn ing_001_walk_lists_entries_in_byte_order_with_contiguous_ordinals_and_relative_paths() {
    let tree = Tree::new();
    tree.write("b.txt", b"b");
    tree.write("a.txt", b"a");
    tree.write("Zeta.txt", b"z");
    tree.write("sub/z.txt", b"1");
    tree.write("sub/y.txt", b"2");
    tree.write("ä.txt", b"umlaut");
    let plan = plan_for(&recursive(tree.plain()));
    let (items, summary) = walk_all(&plan);
    let expected: Vec<(String, EntryType, Decision)> = [
        "Zeta.txt",
        "a.txt",
        "b.txt",
        "sub/y.txt",
        "sub/z.txt",
        "ä.txt",
    ]
    .iter()
    .map(|rel| ((*rel).to_string(), EntryType::File, read()))
    .collect();
    assert_eq!(
        rows(&items),
        expected,
        "按文件名的编码字节排序，目录与文件按名字交错"
    );
    assert_eq!(
        items.iter().map(|item| item.ordinal).collect::<Vec<_>>(),
        (0..6).collect::<Vec<u64>>(),
        "遍历序号从 0 连续递增"
    );
    assert_eq!(summary.files_seen, 6);
    assert_eq!(summary.dirs_skipped, 0);
    assert!(summary.limits_hit().is_empty());

    for item in &items {
        assert_eq!(item.method, method::FOLDER);
        assert_eq!(item.root, 0);
        assert_eq!(item.entry, EntryType::File);
        // 出处里的绝对路径是用户给的根形式加相对路径。
        let expected_abs = rel_of(item)
            .split('/')
            .fold(tree.plain().to_path_buf(), |path, part| path.join(part));
        assert_eq!(item.abs_path, expected_abs);
        assert_eq!(item.shown.rel.as_deref(), Some(rel_of(item).as_str()));
        assert!(
            item.shown.abs_raw.is_none(),
            "合法 Unicode 路径没有 path_raw"
        );
        assert_eq!(
            item.meta.len,
            fs::metadata(&item.abs_path).expect("元数据").len()
        );
    }
    // 同一棵树再走一遍，结果逐项相同（确定性）。
    let (again, _) = walk_all(&plan);
    assert_eq!(rows(&items), rows(&again));
}

// REQ: ING-001
#[test]
fn ing_001_a_file_root_is_one_item_with_method_file_and_no_relative_path() {
    let tree = Tree::new();
    let file = tree.write("only.txt", b"x");
    let plan = plan_for(&params(&[file.as_path()]));
    let (items, summary) = walk_all(&plan);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].method, method::FILE);
    assert_eq!(items[0].shown.rel, None);
    assert_eq!(items[0].shown.name, "only.txt");
    assert_eq!(items[0].decision, read());
    assert_eq!(summary.files_seen, 1);
}

// REQ: ING-001
#[test]
fn ing_001_an_unavailable_root_is_a_failed_item_and_the_other_roots_still_run() {
    let tree = Tree::new();
    tree.write("d/a.txt", b"a");
    let d = tree.plain().join("d");
    let missing = tree.plain().join("missing");
    let plan = plan_for(&params(&[missing.as_path(), d.as_path()]));
    let (items, summary) = walk_all(&plan);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].decision, Decision::Fail(reason::NOT_FOUND));
    assert_eq!(items[0].method, method::FILE);
    assert_eq!(items[0].root, 0);
    assert_eq!(items[1].decision, read());
    assert_eq!(items[1].root, 1);
    assert_eq!(
        summary.files_seen, 2,
        "失败的根算进 files_seen，使 files_seen 等于各状态之和"
    );
}

// ---------- 递归、深度 ----------

// REQ: ING-002
#[test]
fn ing_002_without_recursion_each_subdirectory_is_one_skipped_item() {
    let tree = Tree::new();
    tree.write("a.txt", b"a");
    tree.write("d1/x.txt", b"x");
    tree.write("d2/y.txt", b"y");
    let (items, summary) = walk_all(&plan_for(&params(&[tree.plain()])));
    assert_eq!(
        rows(&items),
        vec![
            ("a.txt".to_string(), EntryType::File, read()),
            (
                "d1".to_string(),
                EntryType::Dir,
                skipped(reason::NOT_RECURSIVE)
            ),
            (
                "d2".to_string(),
                EntryType::Dir,
                skipped(reason::NOT_RECURSIVE)
            ),
        ]
    );
    assert_eq!(summary.dirs_skipped, 2);
    assert_eq!(summary.files_seen, 1, "被跳过的目录不算文件");
}

// REQ: ING-002
#[test]
fn ing_002_depth_limits_how_many_levels_are_entered_and_zero_means_root_files_only() {
    let tree = Tree::new();
    tree.write("r.txt", b"r");
    tree.write("l1/a.txt", b"a");
    tree.write("l1/l2/b.txt", b"b");
    tree.write("l1/l2/l3/c.txt", b"c");
    let with_depth = |depth: Option<u32>| {
        let mut request = recursive(tree.plain());
        request.depth = depth;
        walk_all(&plan_for(&request)).0
    };
    let read_of = |depth| to_read(&with_depth(depth));
    assert_eq!(read_of(Some(0)), ["r.txt"]);
    assert_eq!(skipped_for(&with_depth(Some(0)), "too_deep"), ["l1"]);
    assert_eq!(read_of(Some(1)), ["l1/a.txt", "r.txt"]);
    assert_eq!(skipped_for(&with_depth(Some(1)), "too_deep"), ["l1/l2"]);
    assert_eq!(read_of(Some(2)), ["l1/a.txt", "l1/l2/b.txt", "r.txt"]);
    assert_eq!(read_of(None).len(), 4);
    // 只给 depth 不给 recursive：深度隐含递归。
    let implied = ImportParams {
        depth: Some(1),
        ..params(&[tree.plain()])
    };
    assert_eq!(
        to_read(&walk_all(&plan_for(&implied)).0),
        ["l1/a.txt", "r.txt"]
    );
}

// ---------- 过滤 ----------

fn filter_tree() -> Tree {
    let tree = Tree::new();
    tree.write("a.txt", b"a");
    tree.write("b.log", b"b");
    tree.write("docs/c.md", b"c");
    tree.write("docs/d.txt", b"d");
    tree.write("build/e.o", b"e");
    tree.write("node_modules/f.js", b"f");
    tree.write("x/node_modules/g.js", b"g");
    tree
}

// REQ: ING-002
#[test]
fn ing_002_exclude_patterns_skip_matching_files_and_whole_directories() {
    let tree = filter_tree();
    let mut request = recursive(tree.plain());
    request.exclude = vec![
        "node_modules".to_string(),
        "*.log".to_string(),
        "build/".to_string(),
    ];
    let (items, summary) = walk_all(&plan_for(&request));
    assert_eq!(to_read(&items), ["a.txt", "docs/c.md", "docs/d.txt"]);
    assert_eq!(
        skipped_for(&items, "excluded"),
        ["b.log", "build", "node_modules", "x/node_modules"]
    );
    assert_eq!(
        summary.dirs_skipped, 3,
        "三个目录整棵跳过，里面的文件没有逐个出现"
    );
    assert!(
        items
            .iter()
            .all(|item| !rel_of(item).contains("node_modules/"))
    );
}

// REQ: ING-002
#[test]
fn ing_002_include_patterns_keep_only_matching_files_and_always_enter_directories() {
    let tree = filter_tree();
    let mut request = recursive(tree.plain());
    request.include = vec!["*.md".to_string(), "*.txt".to_string()];
    let (items, _) = walk_all(&plan_for(&request));
    assert_eq!(to_read(&items), ["a.txt", "docs/c.md", "docs/d.txt"]);
    assert_eq!(
        skipped_for(&items, "not_included"),
        [
            "b.log",
            "build/e.o",
            "node_modules/f.js",
            "x/node_modules/g.js"
        ],
        "目录始终进入，里面不匹配的文件各记一条"
    );

    // 路径模式：相对导入根，`*` 不跨目录。
    let mut request = recursive(tree.plain());
    request.include = vec!["docs/*.md".to_string()];
    let (items, _) = walk_all(&plan_for(&request));
    assert_eq!(to_read(&items), ["docs/c.md"]);
}

// REQ: ING-002
#[test]
fn ing_002_glob_case_rules_follow_the_platform() {
    let tree = Tree::new();
    tree.write("Report.TXT", b"x");
    tree.write("note.txt", b"y");
    let mut request = recursive(tree.plain());
    request.include = vec!["*.txt".to_string()];
    let (items, _) = walk_all(&plan_for(&request));
    if CASE_INSENSITIVE_FS {
        assert_eq!(
            to_read(&items),
            ["Report.TXT", "note.txt"],
            "Windows 与 macOS 不区分大小写"
        );
    } else {
        assert_eq!(to_read(&items), ["note.txt"], "Linux 区分大小写");
        assert_eq!(skipped_for(&items, "not_included"), ["Report.TXT"]);
    }
}

// REQ: ING-011
#[test]
fn ing_011_extension_lists_and_the_size_limit_skip_with_their_own_reason_codes() {
    let tree = Tree::new();
    tree.write("a.docx", b"1");
    tree.write("b.exe", b"22");
    tree.write("c.pdf", b"333");
    tree.write("noext", b"4444");
    tree.write("big.bin", &vec![0u8; 2000]);
    let config = ImportConfig {
        deny_extensions: vec!["exe".to_string()],
        ..ImportConfig::default()
    };
    let (items, _) = walk_all(&plan_with(
        &recursive(tree.plain()),
        &config,
        ProtectedSet::empty(),
    ));
    assert_eq!(skipped_for(&items, "extension_denied"), ["b.exe"]);
    assert_eq!(to_read(&items), ["a.docx", "big.bin", "c.pdf", "noext"]);

    let config = ImportConfig {
        allow_extensions: vec!["docx".to_string(), ".PDF".to_string()],
        ..ImportConfig::default()
    };
    let (items, _) = walk_all(&plan_with(
        &recursive(tree.plain()),
        &config,
        ProtectedSet::empty(),
    ));
    assert_eq!(to_read(&items), ["a.docx", "c.pdf"]);
    assert_eq!(
        skipped_for(&items, "extension_not_allowed"),
        ["b.exe", "big.bin", "noext"]
    );

    // 大小上限：超过的跳过并带 too_large，刚好等于上限的导入。
    let mut request = recursive(tree.plain());
    request.max_size = Some("3".to_string());
    let (items, summary) = walk_all(&plan_for(&request));
    assert_eq!(skipped_for(&items, "too_large"), ["big.bin", "noext"]);
    assert_eq!(to_read(&items), ["a.docx", "b.exe", "c.pdf"]);
    assert_eq!(summary.files_seen, 5);
    // 缺省不设上限（D34）。
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    assert_eq!(to_read(&items).len(), 5);
}

// ---------- 隐藏 ----------

// REQ: ING-002
#[test]
fn ing_002_hidden_files_are_imported_by_default_and_skipped_on_request() {
    let tree = Tree::new();
    tree.write("visible.txt", b"v");
    tree.write(".env", b"PASSWORD=x");
    tree.write(".hidden-dir/inside.txt", b"i");
    let hidden_by_attribute = tree.write("flagged.txt", b"f");
    let windows_flag = set_hidden(&hidden_by_attribute);
    if cfg!(windows) && !windows_flag {
        return skip("attrib +h 不可用");
    }
    // 缺省：隐藏文件照常导入（口令与配置常放在 .env 一类的隐藏文件里，D30）。
    let (items, summary) = walk_all(&plan_for(&recursive(tree.plain())));
    assert_eq!(
        to_read(&items),
        [
            ".env",
            ".hidden-dir/inside.txt",
            "flagged.txt",
            "visible.txt"
        ]
    );
    assert_eq!(summary.dirs_skipped, 0);

    // skip_hidden：Unix 看点文件，Windows 看 HIDDEN 属性；隐藏目录整棵跳过。
    let mut request = recursive(tree.plain());
    request.skip_hidden = true;
    let (items, _) = walk_all(&plan_for(&request));
    let hidden = skipped_for(&items, "hidden");
    if cfg!(windows) {
        assert_eq!(hidden, ["flagged.txt"]);
        assert!(
            to_read(&items).contains(&".env".to_string()),
            "Windows 上点文件不是隐藏文件"
        );
    } else {
        assert_eq!(hidden, [".env", ".hidden-dir"]);
        assert_eq!(to_read(&items), ["flagged.txt", "visible.txt"]);
        assert_eq!(find(&items, ".hidden-dir").entry, EntryType::Dir);
    }
    // 配置里的 skip_hidden 与命令行取“或”。
    let config = ImportConfig {
        skip_hidden: true,
        ..ImportConfig::default()
    };
    let (items, _) = walk_all(&plan_with(
        &recursive(tree.plain()),
        &config,
        ProtectedSet::empty(),
    ));
    assert!(!skipped_for(&items, "hidden").is_empty());
}

// ---------- 链接、环 ----------

// REQ: ING-002
#[test]
fn ing_002_links_are_skipped_not_followed_and_a_loop_cannot_recurse_forever() {
    let tree = Tree::new();
    tree.write("real/a.txt", b"a");
    tree.mkdir("loop");
    let outside = Tree::new();
    outside.write("secret.txt", b"outside");
    if !make_dir_link(&tree.join("link-to-real"), &tree.join("real"))
        || !make_dir_link(&tree.join("loop/back"), tree.root())
        || !make_dir_link(&tree.join("to-outside"), outside.root())
    {
        return skip("建不了目录链接");
    }
    let (items, summary) = walk_all(&plan_for(&recursive(tree.plain())));
    let link_rows: Vec<_> = rows(&items)
        .into_iter()
        .filter(|(_, entry, _)| *entry == EntryType::Link)
        .collect();
    assert_eq!(
        link_rows,
        vec![
            (
                "link-to-real".to_string(),
                EntryType::Link,
                skipped(reason::SYMLINK)
            ),
            (
                "loop/back".to_string(),
                EntryType::Link,
                skipped(reason::SYMLINK)
            ),
            (
                "to-outside".to_string(),
                EntryType::Link,
                skipped(reason::SYMLINK)
            ),
        ]
    );
    assert_eq!(
        to_read(&items),
        ["real/a.txt"],
        "链接后面的内容一个也没有进入，真实目录只出现一次"
    );
    assert_eq!(
        summary.files_seen, 4,
        "链接按文件类条目计数：3 个链接加 1 个文件"
    );
    assert_eq!(summary.dirs_skipped, 0);

    // 文件符号链接（Windows 没有权限时跳过这一段）。
    let target = tree.write("target.txt", b"t");
    if make_file_link(&tree.join("file-link.txt"), &target) {
        let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
        let link = find(&items, "file-link.txt");
        assert_eq!(link.entry, EntryType::Link);
        assert_eq!(link.decision, skipped(reason::SYMLINK));
    }
}

// REQ: ING-002
#[test]
fn ing_002_directory_loop_is_detected_by_comparing_with_the_ancestor_stack() {
    let a = FileId::new(1, 10);
    let b = FileId::new(1, 11);
    let c = FileId::new(2, 10);
    let stack = [a, b];
    assert!(is_ancestor_loop(stack.iter(), &a));
    assert!(is_ancestor_loop(stack.iter(), &b));
    assert!(
        !is_ancestor_loop(stack.iter(), &c),
        "卷不同则不是同一个目录"
    );
    assert!(!is_ancestor_loop(stack.iter(), &FileId::new(1, 12)));
    assert!(!is_ancestor_loop([].iter(), &a));
}

// ---------- 自身数据 ----------

// REQ: ING-002
#[test]
fn ing_002_own_data_directories_are_skipped_by_path_when_a_root_is_their_ancestor() {
    let project = TestProject::new();
    let env = &project.env;
    fs::write(env.root().join("decoy.txt"), b"decoy").expect("写诱饵");
    let protected = ProtectedSet::discover(&env.data_dir(), &env.key_dir());
    let (items, summary) = walk_all(&plan_with(
        &recursive(&env.root()),
        &ImportConfig::default(),
        protected,
    ));
    assert_eq!(
        rows(&items),
        vec![
            (
                "data".to_string(),
                EntryType::Dir,
                skipped(reason::OWN_DATA)
            ),
            ("decoy.txt".to_string(), EntryType::File, read()),
            (
                "keys".to_string(),
                EntryType::Dir,
                skipped(reason::OWN_DATA)
            ),
        ],
        "数据目录与密钥目录整棵跳过，里面的文件一个也没有出现"
    );
    assert_eq!(summary.dirs_skipped, 2);
}

// REQ: ING-002
#[test]
fn ing_002_own_data_directories_are_skipped_by_identity_even_when_the_path_does_not_match() {
    let tree = Tree::new();
    tree.write("secret/key.bin", b"k");
    tree.write("plain/a.txt", b"a");
    let secret_id = source::dir_identity(&tree.join("secret")).expect("目录标识");
    // 路径键故意写成不会命中的值：只有标识能认出它（bind mount、别名路径）。
    let protected = ProtectedSet::from_parts(
        vec![(b"no-such-directory".to_vec(), Some(secret_id))],
        Vec::new(),
    );
    let (items, _) = walk_all(&plan_with(
        &recursive(tree.plain()),
        &ImportConfig::default(),
        protected,
    ));
    assert_eq!(skipped_for(&items, "own_data"), ["secret"]);
    assert_eq!(to_read(&items), ["plain/a.txt"]);
}

// ---------- 保留名、系统目录 ----------

// REQ: ING-010
#[test]
fn ing_010_reserved_device_names_found_inside_a_directory_are_ordinary_files() {
    let tree = Tree::new();
    // Windows 上经 `\\?\` 的规范路径才建得出这些名字；Unix 上它们本来就是普通名字。
    let mut names = vec!["CON", "NUL.txt", "aux", "COM1", "LPT9.log"];
    if cfg!(windows) {
        names.extend(["trailing-dot.", "trailing-space "]);
    }
    for name in &names {
        if fs::write(tree.join(name), b"x").is_err() {
            return skip("文件系统不接受这些名字");
        }
    }
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    let mut expected: Vec<String> = names.iter().map(|name| (*name).to_string()).collect();
    expected.sort();
    let mut listed = to_read(&items);
    listed.sort();
    assert_eq!(listed, expected, "枚举到的保留名条目都当普通文件导入");
    for item in &items {
        assert_eq!(item.decision, read());
    }
}

// REQ: ING-002
#[test]
fn ing_002_system_folder_names_are_recognized_case_insensitively() {
    for yes in [
        "System Volume Information",
        "system volume information",
        "$RECYCLE.BIN",
        "$Recycle.Bin",
    ] {
        assert!(is_system_folder_name(std::ffi::OsStr::new(yes)), "{yes}");
    }
    for no in ["System Volume", "recycle.bin", "$RECYCLE.BIN2", "data"] {
        assert!(!is_system_folder_name(std::ffi::OsStr::new(no)), "{no}");
    }
}

// REQ: ING-002
#[test]
fn ing_002_system_volume_information_and_recycle_bin_are_skipped_on_windows_only() {
    let tree = Tree::new();
    tree.write("System Volume Information/tracking.log", b"x");
    tree.write("$RECYCLE.BIN/S-1-5/junk", b"y");
    tree.write("keep.txt", b"k");
    let (items, summary) = walk_all(&plan_for(&recursive(tree.plain())));
    if cfg!(windows) {
        assert_eq!(
            skipped_for(&items, "system_folder"),
            ["$RECYCLE.BIN", "System Volume Information"]
        );
        assert_eq!(to_read(&items), ["keep.txt"]);
        assert_eq!(summary.dirs_skipped, 2);
    } else {
        // Unix 上这两个名字没有特殊含义。
        assert!(skipped_for(&items, "system_folder").is_empty());
        assert_eq!(to_read(&items).len(), 3);
    }
}

// ---------- 特殊文件、云占位、不可读目录 ----------

// REQ: ING-002
#[cfg(unix)]
#[test]
fn ing_002_a_fifo_is_a_skipped_special_file_and_is_never_opened() {
    let tree = Tree::new();
    tree.write("a.txt", b"a");
    let made = std::process::Command::new("mkfifo")
        .arg(tree.join("pipe"))
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !made {
        return skip("没有 mkfifo");
    }
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    assert_eq!(find(&items, "pipe").decision, skipped(reason::SPECIAL_FILE));
    assert_eq!(to_read(&items), ["a.txt"]);
}

// REQ: ING-002
#[cfg(not(unix))]
#[test]
fn ing_002_a_fifo_is_a_skipped_special_file_and_is_never_opened() {
    skip("Windows 没有 FIFO；特殊文件的分类在 clairmap-platform 的纯函数测试里覆盖");
}

// REQ: ING-002
#[cfg(windows)]
#[test]
fn ing_002_a_cloud_placeholder_is_skipped_without_being_opened() {
    let tree = Tree::new();
    tree.write("normal.txt", b"n");
    let placeholder = tree.write("online-only.txt", b"cloud");
    let set = std::process::Command::new("attrib")
        .arg("+o")
        .arg(super::fixture::plain_path(&placeholder))
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    if !set {
        return skip("attrib +o 不可用");
    }
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    let item = find(&items, "online-only.txt");
    assert_eq!(item.decision, skipped(reason::CLOUD_PLACEHOLDER));
    assert_eq!(to_read(&items), ["normal.txt"]);
    // 恢复属性，便于清理。
    let _ = std::process::Command::new("attrib")
        .arg("-o")
        .arg(super::fixture::plain_path(&placeholder))
        .output();
}

// REQ: ING-002
#[cfg(not(windows))]
#[test]
fn ing_002_a_cloud_placeholder_is_skipped_without_being_opened() {
    skip("云占位只有 Windows 才有；属性位判定在 clairmap-platform 的纯函数测试里覆盖");
}

/// 让目录读不了；返回恢复函数。建不了（权限、平台）返回 `None`。
fn deny_listing(dir: &Path) -> Option<Box<dyn FnOnce()>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).ok()?;
        let owned = dir.to_path_buf();
        Some(Box::new(move || {
            let _ = fs::set_permissions(&owned, fs::Permissions::from_mode(0o755));
        }))
    }
    #[cfg(windows)]
    {
        let plain = super::fixture::plain_path(dir);
        let denied = std::process::Command::new("icacls")
            .arg(&plain)
            .args(["/deny", "*S-1-1-0:(RD)"])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if !denied {
            return None;
        }
        Some(Box::new(move || {
            let _ = std::process::Command::new("icacls")
                .arg(&plain)
                .args(["/remove:d", "*S-1-1-0"])
                .output();
        }))
    }
}

// REQ: ING-002
#[test]
fn ing_002_not_readable_directory_is_failed_not_fatal() {
    let tree = Tree::new();
    tree.write("a.txt", b"a");
    tree.write("locked/inside.txt", b"i");
    tree.write("z.txt", b"z");
    let Some(restore) = deny_listing(&tree.join("locked")) else {
        return skip("建不了不可读目录");
    };
    if fs::read_dir(tree.join("locked")).is_ok() {
        restore();
        return skip("当前用户仍可列出该目录（管理员或 root）");
    }
    let (items, summary) = walk_all(&plan_for(&recursive(tree.plain())));
    restore();
    assert_eq!(
        rows(&items),
        vec![
            ("a.txt".to_string(), EntryType::File, read()),
            (
                "locked".to_string(),
                EntryType::Dir,
                Decision::Fail(reason::PERMISSION_DENIED)
            ),
            ("z.txt".to_string(), EntryType::File, read()),
        ],
        "不可读的目录记一条 failed，遍历继续"
    );
    assert_eq!(summary.files_seen, 3, "失败的目录算进 files_seen");
}

// ---------- 嵌套与重复的根 ----------

// REQ: ING-002
#[test]
fn ing_002_nested_and_duplicate_roots_import_each_path_once() {
    let tree = Tree::new();
    tree.write("outer/a.txt", b"a");
    tree.write("outer/inner/b.txt", b"b");
    tree.write("outer/inner/deep/c.txt", b"c");
    let outer = tree.plain().join("outer");
    let inner = outer.join("inner");
    let file = inner.join("deep").join("c.txt");
    let dotted = outer.join(".");
    let mut request = recursive(&outer);
    request.paths = [&outer, &inner, &file, &dotted]
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    request.source = Some("批次".to_string());
    request.source_for = vec![format!("{}=外层", outer.to_string_lossy())];
    let plan = plan_for(&request);
    assert_eq!(plan.roots.len(), 3, "标识相同的 `outer/.` 被丢弃");
    let (items, summary) = walk_all(&plan);

    // 同一路径只有一个条目。
    let mut abs: Vec<_> = items.iter().map(|item| item.abs_path.clone()).collect();
    let total = abs.len();
    abs.sort();
    abs.dedup();
    assert_eq!(abs.len(), total, "没有重复的路径");
    assert_eq!(summary.files_seen, 3);

    // 外层只导入自己的文件；内层根的 rel_path 相对内层根；文件根没有 rel_path。
    let outer_item = find(&items, "a.txt");
    assert_eq!((outer_item.root, outer_item.method), (0, method::FOLDER));
    let inner_item = items
        .iter()
        .find(|item| item.shown.name == "b.txt")
        .expect("内层根的文件");
    assert_eq!((inner_item.root, inner_item.method), (1, method::FOLDER));
    assert_eq!(inner_item.shown.rel.as_deref(), Some("b.txt"));
    let file_item = items
        .iter()
        .find(|item| item.shown.name == "c.txt")
        .expect("文件根");
    assert_eq!((file_item.root, file_item.method), (2, method::FILE));
    assert_eq!(file_item.shown.rel, None);
    // 来源：外层取覆盖，内层根与文件根取批次来源（不继承外层的覆盖）。
    assert_eq!(plan.roots[0].source.as_deref(), Some("外层"));
    assert_eq!(plan.roots[1].source.as_deref(), Some("批次"));
    assert_eq!(plan.roots[2].source.as_deref(), Some("批次"));
    // 中间层没有把更里面的文件根再导入一次。
    assert_eq!(
        items
            .iter()
            .filter(|item| item.shown.name == "c.txt")
            .count(),
        1
    );
}

// ---------- 资源上界 ----------

// REQ: ING-002
#[test]
fn ing_002_resource_limits_max_files_stops_enumeration_and_reports_the_limit() {
    let tree = Tree::new();
    for index in 0..5 {
        tree.write(&format!("f{index}.txt"), b"x");
    }
    let mut plan = plan_for(&recursive(tree.plain()));
    plan.limits.max_files = 3;
    let (items, summary) = walk_all(&plan);
    assert_eq!(to_read(&items), ["f0.txt", "f1.txt", "f2.txt"]);
    assert!(summary.too_many_files);
    assert_eq!(summary.limits_hit(), ["too_many_files"]);
    assert_eq!(summary.files_seen, 3);

    // 刚好等于上限：没有命中。
    let mut plan = plan_for(&recursive(tree.plain()));
    plan.limits.max_files = 5;
    let (items, summary) = walk_all(&plan);
    assert_eq!(items.len(), 5);
    assert!(!summary.too_many_files);

    // 配置与命令行的 max_files 进入上界。
    let mut request = recursive(tree.plain());
    request.max_files = Some(2);
    let (items, summary) = walk_all(&plan_for(&request));
    assert_eq!(items.len(), 2);
    assert!(summary.too_many_files);
}

// REQ: ING-002
#[test]
fn ing_002_resource_limits_a_directory_with_too_many_entries_is_skipped_and_the_rest_continue() {
    let tree = Tree::new();
    for index in 0..4 {
        tree.write(&format!("big/f{index}.txt"), b"x");
    }
    tree.write("small/only.txt", b"o");
    tree.write("top.txt", b"t");
    let mut plan = plan_for(&recursive(tree.plain()));
    plan.limits.max_dir_entries = 3;
    let (items, summary) = walk_all(&plan);
    assert_eq!(
        rows(&items),
        vec![
            (
                "big".to_string(),
                EntryType::Dir,
                skipped(reason::DIR_TOO_LARGE)
            ),
            ("small/only.txt".to_string(), EntryType::File, read()),
            ("top.txt".to_string(), EntryType::File, read()),
        ]
    );
    assert_eq!(summary.dirs_skipped, 1);

    // 导入根本身条目太多：整个根记一条 dir_too_large。
    let mut plan = plan_for(&recursive(tree.plain()));
    plan.limits.max_dir_entries = 2;
    let (items, _) = walk_all(&plan);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].decision, skipped(reason::DIR_TOO_LARGE));
    assert_eq!(items[0].entry, EntryType::Dir);
}

// REQ: ING-010
#[test]
fn ing_010_resource_limits_a_path_longer_than_the_stored_maximum_is_skipped() {
    let tree = Tree::new();
    tree.write("short.txt", b"s");
    tree.write("a-rather-long-file-name.txt", b"l");
    let mut plan = plan_for(&recursive(tree.plain()));
    let root_units = path_units(&plan.roots[0].given);
    plan.limits.max_path_units = root_units + 1 + "short.txt".len();
    let (items, _) = walk_all(&plan);
    assert_eq!(to_read(&items), ["short.txt"]);
    let long = find(&items, "a-rather-long-file-name.txt");
    assert_eq!(long.decision, skipped(reason::PATH_TOO_LONG));
    assert!(
        long.shown.abs.len() <= plan.limits.max_path_units,
        "超长路径的条目只存前缀"
    );
}

// REQ: ING-002
#[test]
fn ing_002_resource_limits_the_implementation_depth_limit_marks_deeper_directories_too_deep() {
    let tree = Tree::new();
    tree.write("l1/a.txt", b"a");
    tree.write("l1/l2/b.txt", b"b");
    let mut plan = plan_for(&recursive(tree.plain()));
    plan.limits.max_depth = 1;
    let (items, _) = walk_all(&plan);
    assert_eq!(to_read(&items), ["l1/a.txt"]);
    assert_eq!(skipped_for(&items, "too_deep"), ["l1/l2"]);
}

// REQ: ING-004
#[test]
fn ing_004_resource_limits_skipped_items_beyond_the_cap_are_counted_but_not_emitted() {
    let tree = Tree::new();
    for index in 0..5 {
        tree.write(&format!("t{index}.tmp"), b"x");
    }
    tree.write("keep.txt", b"k");
    for index in 0..4 {
        tree.mkdir(&format!("skipdir{index}/inner"));
    }
    let mut request = params(&[tree.plain()]);
    request.exclude = vec!["*.tmp".to_string()];
    let mut plan = plan_for(&request);
    plan.limits.skipped_items_cap = 2;
    let (items, summary) = walk_all(&plan);
    // 文件与目录各自计数：文件被跳过 5 个、留 2 个；目录被跳过 4 个、留 2 个。
    assert_eq!(summary.omitted_skipped_files, 3);
    assert_eq!(summary.omitted_skipped_dirs, 2);
    assert_eq!(summary.dirs_skipped, 4, "dirs_skipped 含没有产出条目的");
    assert_eq!(summary.files_seen, 6);
    assert_eq!(items.len(), 1 + 2 + 2);
    assert_eq!(
        items.iter().map(|item| item.ordinal).collect::<Vec<_>>(),
        (0..items.len() as u64).collect::<Vec<_>>(),
        "没有产出的条目不占序号，序号保持连续"
    );
    // 命令层与报告的算式：files_seen = 读取 + 跳过（产出）+ 被省略的。
    let kept_skips = items
        .iter()
        .filter(|item| item.entry != EntryType::Dir && matches!(item.decision, Decision::Skip(_)))
        .count() as u64;
    assert_eq!(
        summary.files_seen,
        to_read(&items).len() as u64 + kept_skips + summary.omitted_skipped_files
    );
}

// ---------- 文件系统闸门 ----------

// REQ: ING-002
#[test]
fn ing_002_other_filesystem_and_pseudo_filesystem_are_skipped() {
    // 同一文件系统：通过。
    assert_eq!(filesystem_gate(true, false, 7, 7, FsKind::Regular), None);
    // 与根不在同一文件系统且没开 --cross-mounts。
    assert_eq!(
        filesystem_gate(true, false, 7, 8, FsKind::Regular),
        Some(reason::OTHER_FILESYSTEM)
    );
    // 开了 --cross-mounts：放行普通文件系统，但伪文件系统无论如何都跳过。
    assert_eq!(filesystem_gate(true, true, 7, 8, FsKind::Regular), None);
    assert_eq!(
        filesystem_gate(true, true, 7, 8, FsKind::Pseudo),
        Some(reason::PSEUDO_FILESYSTEM)
    );
    assert_eq!(
        filesystem_gate(true, false, 7, 7, FsKind::Pseudo),
        Some(reason::PSEUDO_FILESYSTEM)
    );
    // Windows 不比较卷。
    assert_eq!(filesystem_gate(false, false, 7, 8, FsKind::Regular), None);
}

// REQ: ING-002
#[cfg(target_os = "linux")]
#[test]
fn ing_002_proc_is_a_pseudo_filesystem_root_and_is_not_entered() {
    let plan = plan_for(&recursive(Path::new("/proc")));
    let (items, summary) = walk_all(&plan);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].decision, skipped(reason::PSEUDO_FILESYSTEM));
    assert_eq!(items[0].entry, EntryType::Dir);
    assert_eq!(summary.files_seen, 0);
}

// ---------- 路径兼容 ----------

// REQ: ING-010
#[test]
fn ing_010_a_path_longer_than_the_legacy_limit_is_listed_with_its_full_display_form() {
    let tree = Tree::new();
    let mut rel = String::new();
    let mut index = 0;
    while rel.len() < 300 {
        rel.push_str(&format!("层级-{index:02}-{}/", "d".repeat(30)));
        index += 1;
    }
    rel.push_str(&format!("{}.txt", "f".repeat(60)));
    tree.write(&rel, b"deep");
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    assert_eq!(to_read(&items), [rel.as_str()]);
    let item = &items[0];
    assert!(item.shown.abs.len() > 400, "展示形式是完整路径");
    assert!(
        !item.shown.abs.starts_with(r"\\?\"),
        "去掉 Windows 的 verbatim 前缀"
    );
}

// REQ: ING-010
#[cfg(unix)]
#[test]
fn ing_010_non_utf8_names_round_trip_sort_by_bytes_and_get_distinct_ids() {
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let project = TestProject::new();
    let ids = ids_of(&project.session);
    let tree = Tree::new();
    // 两个有损转换后完全相同的名字，加一个普通名字。
    let high = OsString::from_vec(b"a\xFFb.txt".to_vec());
    let low = OsString::from_vec(b"a\xFEb.txt".to_vec());
    for name in [&high, &low] {
        if fs::write(tree.root().join(name), b"x").is_err() {
            return skip("文件系统不接受非 UTF-8 名字");
        }
    }
    tree.write("plain.txt", b"p");
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    assert_eq!(items.len(), 3);
    // 编码字节排序：`a\xFEb.txt` < `a\xFFb.txt` < `plain.txt`。
    let names: Vec<Vec<u8>> = items
        .iter()
        .map(|item| item.abs_path.file_name().expect("名").as_bytes().to_vec())
        .collect();
    assert_eq!(
        names,
        [
            b"a\xFEb.txt".to_vec(),
            b"a\xFFb.txt".to_vec(),
            b"plain.txt".to_vec()
        ]
    );
    // 展示形式有损：两个名字显示相同，但有无损字节，出处 ID 不同。
    assert_eq!(items[0].shown.name, items[1].shown.name);
    assert!(items[0].shown.abs.contains('\u{FFFD}'));
    assert_eq!(
        items[0].shown.abs_raw.as_deref(),
        Some(items[0].abs_path.as_os_str().as_bytes())
    );
    assert_eq!(
        items[1].shown.abs_raw.as_deref(),
        Some(items[1].abs_path.as_os_str().as_bytes())
    );
    assert!(items[2].shown.abs_raw.is_none());
    let first = items[0].item_ids(&ids, "batch").expect("ID");
    let second = items[1].item_ids(&ids, "batch").expect("ID");
    assert_ne!(first, second, "有损相同的两个名字得到不同的出处 ID");
    for item in &items {
        assert_eq!(item.decision, read());
    }
}

// REQ: ING-010
#[cfg(not(unix))]
#[test]
fn ing_010_non_utf8_names_round_trip_sort_by_bytes_and_get_distinct_ids() {
    skip("Unix 才有非 UTF-8 文件名；Windows 的孤立代理项见下一个测试");
}

// REQ: ING-010
#[cfg(windows)]
#[test]
fn ing_010_lone_surrogate_names_are_lossless_and_get_distinct_ids() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    let project = TestProject::new();
    let ids = ids_of(&project.session);
    let tree = Tree::new();
    let first = OsString::from_wide(&[u16::from(b'a'), 0xD800, u16::from(b'b')]);
    let second = OsString::from_wide(&[u16::from(b'a'), 0xD801, u16::from(b'b')]);
    if fs::write(tree.root().join(&first), b"1").is_err()
        || fs::write(tree.root().join(&second), b"2").is_err()
    {
        return skip("文件系统不接受孤立代理项的文件名");
    }
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].shown.name, items[1].shown.name, "展示形式有损相同");
    for item in &items {
        let raw = item.shown.abs_raw.as_ref().expect("有损路径带无损字节");
        assert!(!raw.is_empty());
    }
    assert_ne!(
        items[0].shown.abs_raw, items[1].shown.abs_raw,
        "无损字节不同"
    );
    let first_ids = items[0].item_ids(&ids, "batch").expect("ID");
    let second_ids = items[1].item_ids(&ids, "batch").expect("ID");
    assert_ne!(first_ids, second_ids, "有损相同的两个名字得到不同的出处 ID");
    // 顺序由编码字节决定：U+D800 在 U+D801 之前。
    assert!(
        items[0].abs_path.as_os_str().as_encoded_bytes()
            < items[1].abs_path.as_os_str().as_encoded_bytes()
    );
}

// REQ: ING-010
#[cfg(not(windows))]
#[test]
fn ing_010_lone_surrogate_names_are_lossless_and_get_distinct_ids() {
    skip("孤立代理项只有 Windows 才有");
}

// REQ: ING-010
#[test]
fn ing_010_unicode_normalization_forms_of_a_name_are_kept_apart_and_unchanged() {
    let tree = Tree::new();
    let nfc = "caf\u{e9}.txt";
    let nfd = "cafe\u{301}.txt";
    for name in [nfc, nfd] {
        if fs::write(tree.join(name), b"x").is_err() {
            return skip("文件系统不接受这个名字");
        }
    }
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    let names: Vec<String> = items.iter().map(|item| item.shown.name.clone()).collect();
    if names.len() == 2 {
        assert!(
            names.contains(&nfc.to_string()) && names.contains(&nfd.to_string()),
            "名字原样保留，不做规范化"
        );
    } else {
        // macOS 的文件系统会把两个写法合并成一个：此时只有一个条目，且不是我们改的。
        assert_eq!(names.len(), 1);
        skip("文件系统自己合并了两种 Unicode 写法");
    }
}

// ---------- 出处 ID 与调试输出 ----------

// REQ: ING-005
#[test]
fn ing_005_item_ids_depend_on_the_batch_and_the_given_path_and_are_stable() {
    let project = TestProject::new();
    let ids = ids_of(&project.session);
    let tree = Tree::new();
    tree.write("a.txt", b"a");
    tree.write("b.txt", b"b");
    let (items, _) = walk_all(&plan_for(&recursive(tree.plain())));
    let a = items[0].item_ids(&ids, "batch-1").expect("ID");
    assert_eq!(a, items[0].item_ids(&ids, "batch-1").expect("ID"));
    assert_ne!(
        a,
        items[0].item_ids(&ids, "batch-2").expect("ID"),
        "批次不同则 ID 不同"
    );
    assert_ne!(
        a,
        items[1].item_ids(&ids, "batch-1").expect("ID"),
        "路径不同则 ID 不同"
    );
    assert!(a.provenance_id.starts_with("prv_"));
    assert_eq!(a.provenance_id, format!("prv_{}", a.item_key));
}

// REQ: LOG-004
#[test]
fn log_004_walk_items_and_summaries_never_print_names_or_paths() {
    let tree = Tree::new();
    tree.write("SECRET-NAME.txt", b"x");
    tree.write("SECRET-DIR/inner.txt", b"y");
    let (items, summary) = walk_all(&plan_for(&recursive(tree.plain())));
    assert!(!items.is_empty());
    for item in &items {
        let shown = format!("{item:?}");
        assert!(!shown.contains("SECRET"), "{shown}");
    }
    assert!(!format!("{summary:?}").contains("SECRET"));
}
