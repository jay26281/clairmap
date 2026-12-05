//! 超过 MAX_PATH（260 个字符）的路径（SEC-002、PLT-007：目录可经参数任意指定）。
//!
//! `std::fs` 会为超长路径自动加 `\\?\` 前缀，平台层自己调用的 Win32 接口（`CreateDirectoryW`、`CreateFileW`、
//! `GetNamedSecurityInfoW`、`GetVolumePathNameW`）不会，所以这里的包装必须自己处理（`win.rs` 的 `wide`）。
//! 这些测试在没有 `longPathAware` 清单的测试可执行文件里运行，不依赖系统的长路径开关。

#![cfg(windows)]

mod common;

use std::path::{Path, PathBuf};

use common::Scratch;

use clairmap_platform::{
    check_private_dir, create_private_dir, create_private_file, ensure_private_dir, win,
};

/// 在临时目录下建一条总长超过 `min_len` 个字符的目录链，返回最深一层。
fn deep_dir(scratch: &Scratch, min_len: usize) -> PathBuf {
    let mut dir = scratch.path().to_path_buf();
    let mut index = 0;
    while dir.as_os_str().len() <= min_len {
        dir.push(format!("层级目录-{index:02}-{}", "x".repeat(30)));
        index += 1;
    }
    std::fs::create_dir_all(&dir).expect("std 能建超长路径");
    dir
}

fn me() -> String {
    win::current_user_sid()
        .and_then(|sid| sid.to_sid_string())
        .expect("当前用户 SID")
}

// REQ: SEC-002
#[test]
fn sec_002_private_dir_and_file_work_beyond_max_path() {
    let scratch = Scratch::new("long");
    let base = deep_dir(&scratch, 300);
    assert!(base.as_os_str().len() > 300);

    // 密钥目录本身的路径也超过 260：创建、收紧、读回、检查都要成功。
    let keys = base.join("keys");
    assert!(keys.as_os_str().len() > 260);
    create_private_dir(&keys).expect("创建超长路径的私有目录");
    let report = check_private_dir(&keys).expect("检查");
    assert!(report.is_ok(), "{:?}", report.findings);

    let file = keys.join("master.key");
    let mut handle = create_private_file(&file)
        .expect("创建超长路径的私有文件")
        .file;
    std::io::Write::write_all(&mut handle, b"fake").expect("写入");
    drop(handle);
    let snapshot = win::read_snapshot(&file).expect("读回 DACL");
    assert_eq!(snapshot.aces.len(), 1, "{snapshot:?}");
    assert_eq!(snapshot.aces[0].sid, me());
    assert!(win::volume_supports_acls(&keys).expect("卷信息"));
    assert!(win::sddl_of(&keys).expect("SDDL").contains("D:P"));
    assert_eq!(
        win::effective_rights_for(&file, "S-1-1-0").expect("有效权限"),
        0
    );

    // 已存在且被放宽的超长目录：收紧并读回通过（ensure 走 SetNamedSecurityInfoW）。
    let loose = base.join("loose-keys");
    std::fs::create_dir(&loose).expect("建目录");
    std::fs::write(loose.join("master.key"), b"fake").expect("写文件");
    assert!(!check_private_dir(&loose).expect("检查").is_ok());
    assert!(
        ensure_private_dir(&loose)
            .expect("收紧超长路径的目录")
            .is_enforced()
    );
    assert!(check_private_dir(&loose).expect("再检查").is_ok());
}

#[test]
fn sec_002_ensure_private_dir_creates_missing_parents_beyond_max_path() {
    let scratch = Scratch::new("long-parents");
    let mut target = scratch.path().to_path_buf();
    for index in 0..6 {
        target.push(format!("缺失的上级-{index}-{}", "y".repeat(40)));
    }
    assert!(target.as_os_str().len() > 260);
    target.push("keys");
    assert!(
        ensure_private_dir(&target)
            .expect("上级目录由 std 建，最后一级由平台层建")
            .is_enforced()
    );
    assert!(check_private_dir(&target).expect("检查").is_ok());
}

#[test]
fn sec_002_relative_paths_and_explicit_verbatim_paths_still_work() {
    let scratch = Scratch::new("long-forms");
    let keys = scratch.path().join("keys");
    // 显式带前缀的路径原样可用（不会被重复加前缀）。
    let verbatim = PathBuf::from(format!(r"\\?\{}", keys.display()));
    create_private_dir(&verbatim).expect("显式前缀");
    assert!(check_private_dir(&verbatim).expect("检查").is_ok());
    // 去掉前缀的写法指向同一个目录。
    assert!(check_private_dir(Path::new(&keys)).expect("检查").is_ok());
    assert!(win::read_snapshot(&keys).expect("读回").protected);
}
