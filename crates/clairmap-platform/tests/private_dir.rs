//! 密钥目录权限的集成测试（SEC-002、PLT-011）。
//!
//! Windows 部分直接读回 DACL，并用 SDDL 与按受托人计算的有效权限做第二重验证（SDDL 里的 SID 可能写成
//! `LA` 之类的别名，比较时先规范成 `S-1-…`）；
//! Unix 部分读回模式位。临时目录都建在系统临时目录下，测试结束删除。
//!
//! 临时目录可能落在不能限制访问的文件系统上（测试套件以 TMPDIR 指向 FAT 卷的方式运行）：需要建密钥目录的用例
//! 先用 [`unrestricted_here`] 判断，这时改为断言“照常建出、交出判定、不覆盖”，并说明原因，不因为环境假设而失败。

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{Scratch, codes};

use clairmap_platform::{
    AccessControl, PlatformError, access_control, check_private_dir, create_private_dir,
    create_private_file, ensure_private_dir,
};

/// 临时目录所在的文件系统不能限制访问时，按这种情形断言（ADR-0033 的补充，2026-12-02）：新建密钥目录（含缺失的上级）、
/// 直接新建目录、严格版新建文件都照常成功，并交出同一个“不能限制访问”的判定；严格版不覆盖已有文件。
/// 返回 true 表示已经断言完毕，调用方结束本用例（本用例要断言的“只授当前用户”在这类文件系统上本来就做不到）。
fn unrestricted_here(scratch: &Scratch) -> bool {
    let control = access_control(scratch.path()).expect("临时目录的文件系统");
    if control.is_enforced() {
        return false;
    }
    eprintln!(
        "临时目录所在的文件系统不能限制访问（{control:?}）：本用例改为断言照常建出并交出判定"
    );
    let nested = scratch.path().join("a").join("keys");
    assert_eq!(
        ensure_private_dir(&nested).map_err(|error| error.to_string()),
        Ok(control)
    );
    assert!(nested.is_dir());
    let direct = scratch.path().join("keys");
    assert_eq!(
        create_private_dir(&direct).map_err(|error| error.to_string()),
        Ok(control)
    );
    let master = direct.join("master.key");
    let mut created = create_private_file(&master).expect("严格版照常创建");
    assert_eq!(created.access, control);
    std::io::Write::write_all(&mut created.file, b"fake").expect("写入");
    drop(created);
    assert!(
        create_private_file(&master).is_err_and(|error| error.is_already_exists()),
        "不覆盖"
    );
    assert_eq!(std::fs::read(&master).expect("读回"), b"fake");
    true
}

// ---------- 平台无关 ----------

// REQ: PLT-011
#[test]
fn plt_011_missing_dir_is_not_an_io_error() {
    let scratch = Scratch::new("missing-any");
    let report = check_private_dir(&scratch.path().join("missing")).expect("检查不存在的目录");
    assert!(!report.exists && !report.is_ok() && report.findings.is_empty());
}

#[test]
fn plt_011_a_plain_file_is_not_a_key_dir() {
    let scratch = Scratch::new("plain-file");
    let file = scratch.path().join("plain.txt");
    std::fs::write(&file, b"x").expect("写文件");
    let report = check_private_dir(&file).expect("检查普通文件");
    assert_eq!(codes(&report), ["NOT_A_DIRECTORY"]);
    assert!(report.findings[0].fix.is_some());
    // 已存在的普通文件不能被当作目录收紧。
    assert!(matches!(
        ensure_private_dir(&file),
        Err(PlatformError::NotADirectory(_))
    ));
}

// REQ: SEC-002
#[test]
fn sec_002_create_private_dir_refuses_to_reuse_an_existing_path() {
    let scratch = Scratch::new("exists");
    if unrestricted_here(&scratch) {
        return;
    }
    let dir = scratch.path().join("keys");
    create_private_dir(&dir).expect("首次创建");
    let error = create_private_dir(&dir).expect_err("第二次创建应失败");
    assert!(error.is_already_exists(), "{error}");
}

#[test]
fn sec_002_ensure_private_dir_creates_missing_parents_and_is_idempotent() {
    let scratch = Scratch::new("ensure-new");
    if unrestricted_here(&scratch) {
        return;
    }
    let dir = scratch.path().join("a").join("b").join("keys");
    assert_eq!(
        ensure_private_dir(&dir).map_err(|error| error.to_string()),
        Ok(AccessControl::Enforced)
    );
    let report = check_private_dir(&dir).expect("检查");
    assert!(report.is_ok(), "{:?}", report.findings);
    assert!(ensure_private_dir(&dir).expect("幂等").is_enforced());
}

#[test]
fn sec_002_create_private_file_never_overwrites() {
    let scratch = Scratch::new("file-excl");
    if unrestricted_here(&scratch) {
        return;
    }
    let path = scratch.path().join("exported.key");
    let mut file = create_private_file(&path).expect("创建文件").file;
    std::io::Write::write_all(&mut file, b"fake").expect("写入");
    drop(file);
    let error = create_private_file(&path).expect_err("已存在则失败");
    assert!(error.is_already_exists(), "{error}");
    assert_eq!(std::fs::read(&path).expect("读回"), b"fake");
}

// ---------- 已有目录：先检查、后决定（ADR-0026 的补充，2026-12-01） ----------

/// 用平台层新建一个私有文件并写入几个字节。
fn write_private(path: &Path) {
    let mut file = create_private_file(path).expect("创建私有文件").file;
    std::io::Write::write_all(&mut file, b"fake").expect("写入");
}

/// 一个对象的安全描述符文本：Windows 是所有者与 DACL 的 SDDL；Unix 是权限位、属主与状态变更时间
/// （chmod、chown 即使写入原值也会更新 ctime，所以 ctime 不变说明没有发生过权限写入）。
fn descriptor(path: &Path) -> String {
    #[cfg(windows)]
    {
        clairmap_platform::win::sddl_of(path).expect("SDDL")
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::symlink_metadata(path).expect("元数据");
        format!(
            "{:04o} uid={} ctime={}.{:09}",
            metadata.mode() & 0o7777,
            metadata.uid(),
            metadata.ctime(),
            metadata.ctime_nsec()
        )
    }
}

/// 目录本身及其下全部子项的安全描述符（路径 → 文本）。
fn descriptors(root: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        if std::fs::symlink_metadata(&path).expect("元数据").is_dir() {
            for entry in std::fs::read_dir(&path).expect("列目录") {
                pending.push(entry.expect("目录项").path());
            }
        }
        let text = descriptor(&path);
        out.insert(path, text);
    }
    out
}

/// 给已有的文件加上“其他人可读”的授权，返回检查应当报出的错误编码。
fn grant_others_read(path: &Path) -> &'static str {
    #[cfg(windows)]
    {
        let me = clairmap_platform::win::current_user_sid()
            .and_then(|sid| sid.to_sid_string())
            .expect("当前用户 SID");
        clairmap_platform::win::set_dacl_from_sddl(path, &format!("D:P(A;;FA;;;{me})(A;;FR;;;WD)"))
            .expect("加上 Everyone 的读权限");
        "ACL_EXTRA_ACE"
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
            .expect("放宽为 0644");
        "MODE_TOO_OPEN"
    }
}

// REQ: SEC-002
#[test]
fn sec_002_ensure_leaves_an_already_private_dir_and_its_children_untouched() {
    // 已经正确的目录：ensure_private_dir 只检查、不写权限，目录与其中每个子项的安全描述符前后完全一致。
    // Windows 上平台层建的文件带受保护的显式 DACL，收紧会把它们改写成继承来的 ACE（SDDL 随之改变）；
    // 并发创建时晚到的一方看到的正是这样的文件（先到者的私有临时文件与刚发布的 master.key），不能去碰。
    let scratch = Scratch::new("untouched");
    if unrestricted_here(&scratch) {
        return;
    }
    let dir = scratch.path().join("keys");
    create_private_dir(&dir).expect("创建");
    write_private(&dir.join("master.key"));
    write_private(&dir.join(".0badc0de.tmp"));
    create_private_dir(&dir.join("sub")).expect("建子目录");
    write_private(&dir.join("sub").join("x.key"));
    let check = check_private_dir(&dir).expect("检查");
    assert!(check.findings.is_empty(), "{:?}", check.findings);
    let before = descriptors(&dir);
    assert_eq!(before.len(), 5, "{before:?}");
    // Unix 的文件时间戳可能是粗粒度的（几毫秒一跳）：等一会儿再调用，真发生了 chmod 的话 ctime 一定不同。
    std::thread::sleep(Duration::from_millis(50));

    assert!(ensure_private_dir(&dir).expect("再次确保").is_enforced());
    let report = check_private_dir(&dir).expect("检查");
    assert!(
        report.is_ok() && report.findings.is_empty(),
        "{:?}",
        report.findings
    );
    assert_eq!(descriptors(&dir), before, "已经正确的目录不得被改写权限");
}

// REQ: SEC-002
#[test]
fn sec_002_ensure_still_tightens_a_private_dir_whose_child_has_an_extra_grant() {
    // 目录本身是对的，只有一个子项带着多余的授权（如备份的 master.key 带着原来的授权被放进来）：
    // 检查出收紧能解决的发现，照样收紧，结果只有当前用户可访问。
    let scratch = Scratch::new("extra-grant");
    if unrestricted_here(&scratch) {
        return;
    }
    let dir = scratch.path().join("keys");
    create_private_dir(&dir).expect("创建");
    let master = dir.join("master.key");
    write_private(&master);
    write_private(&dir.join("client.json"));
    let expected = grant_others_read(&master);
    let before = check_private_dir(&dir).expect("检查");
    assert_eq!(codes(&before), [expected], "{before:?}");
    assert_eq!(before.findings[0].path.as_deref(), Some(master.as_path()));
    assert!(!before.is_ok());

    assert!(ensure_private_dir(&dir).expect("收紧").is_enforced());
    let report = check_private_dir(&dir).expect("检查");
    assert!(
        report.is_ok() && report.findings.is_empty(),
        "{:?}",
        report.findings
    );
    #[cfg(windows)]
    {
        let snapshot = clairmap_platform::win::read_snapshot(&master).expect("读回");
        assert_eq!(snapshot.aces.len(), 1, "{snapshot:?}");
        assert_eq!(
            clairmap_platform::win::effective_rights_for(&master, "S-1-1-0").expect("有效权限"),
            0,
            "Everyone 的授权已被清掉"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&master)
            .expect("元数据")
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o600, "{mode:o}");
    }
    // 收紧之后再确保一次：已经正确，不再改写。
    let after = descriptors(&dir);
    assert!(ensure_private_dir(&dir).expect("再次确保").is_enforced());
    assert_eq!(descriptors(&dir), after);
}

// ---------- Windows ----------

#[cfg(windows)]
mod windows {
    use std::process::Command;

    use clairmap_platform::win;

    use super::*;

    const EVERYONE: &str = "S-1-1-0";
    const USERS: &str = "S-1-5-32-545";
    const ADMINISTRATORS: &str = "S-1-5-32-544";
    const SYSTEM: &str = "S-1-5-18";
    const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
    const OBJECT_INHERIT_ACE: u8 = 0x01;
    const CONTAINER_INHERIT_ACE: u8 = 0x02;
    const INHERIT_ONLY_ACE: u8 = 0x08;

    fn me() -> String {
        win::current_user_sid()
            .and_then(|sid| sid.to_sid_string())
            .expect("当前用户 SID")
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_create_private_dir_has_single_protected_user_ace() {
        let scratch = Scratch::new("create");
        let dir = scratch.path().join("keys");
        create_private_dir(&dir).expect("创建");

        let snapshot = win::read_snapshot(&dir).expect("读回 DACL");
        let me = me();
        assert!(snapshot.protected, "DACL 应断开继承");
        assert_eq!(snapshot.aces.len(), 1, "只应有一个 ACE：{snapshot:?}");
        let ace = &snapshot.aces[0];
        assert_eq!(ace.sid, me);
        assert_eq!(ace.mask & FILE_ALL_ACCESS, FILE_ALL_ACCESS, "应为完全控制");
        assert_eq!(
            ace.flags & (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE),
            OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
            "应同时继承到文件与子目录"
        );
        assert_eq!(ace.flags & INHERIT_ONLY_ACE, 0, "目录自身也要生效");
        assert_eq!(
            snapshot.owner.as_deref(),
            Some(me.as_str()),
            "创建时显式把所有者设为当前用户（提升令牌的默认所有者是 Administrators）"
        );

        // 第二种表示：SDDL。受保护 + 一条允许 ACE（OICI = 子项继承，FA = 完全控制）。
        // SDDL 里的 SID 可能写成别名（内置 Administrator 账户是 LA），按 SID 比较而不是按文本比较。
        let sddl = win::sddl_of(&dir).expect("SDDL");
        let parsed = parse_owner_and_dacl(&sddl);
        assert_eq!(same_sid(parsed.owner, &me), Ok(true), "所有者：{sddl}");
        assert_eq!(parsed.dacl_flags, "P", "DACL 受保护且无其他标志：{sddl}");
        assert_eq!(parsed.aces.len(), 1, "{sddl}");
        let [kind, flags, rights, object, inherited_object, trustee] = parsed.aces[0];
        assert_eq!(
            (kind, flags, rights, object, inherited_object),
            ("A", "OICI", "FA", "", ""),
            "{sddl}"
        );
        assert_eq!(same_sid(trustee, &me), Ok(true), "ACE 的受托人：{sddl}");

        let report = check_private_dir(&dir).expect("检查");
        assert!(report.is_ok(), "{:?}", report.findings);
    }

    /// 只含所有者与 DACL 的 SDDL（[`win::sddl_of`] 的输出）拆开后的结果。
    struct OwnerAndDacl<'a> {
        owner: &'a str,
        /// `D:` 与第一个 ACE 之间的标志（`P`、`AI` 等）。
        dacl_flags: &'a str,
        /// 每个 ACE 的六个字段：类型、标志、权限、对象 GUID、继承对象 GUID、受托人 SID。
        aces: Vec<[&'a str; 6]>,
    }

    /// 拆 `O:<sid>D:<flags>(<ace>)(<ace>)…`。格式不符直接断言失败（测试辅助函数，不做容错）。
    fn parse_owner_and_dacl(sddl: &str) -> OwnerAndDacl<'_> {
        let rest = sddl
            .strip_prefix("O:")
            .unwrap_or_else(|| panic!("SDDL 应以所有者开头：{sddl}"));
        // 所有者是 SID 或两个字母的别名，都不含冒号；`D:` 之前的就是所有者。
        let colon = rest
            .find(':')
            .unwrap_or_else(|| panic!("缺少 DACL：{sddl}"));
        let owner = rest[..colon]
            .strip_suffix('D')
            .unwrap_or_else(|| panic!("所有者之后应是 DACL：{sddl}"));
        let dacl = &rest[colon + 1..];
        let first_ace = dacl.find('(').unwrap_or(dacl.len());
        let dacl_flags = &dacl[..first_ace];
        let mut aces = Vec::new();
        let mut body = &dacl[first_ace..];
        while !body.is_empty() {
            let inner = body
                .strip_prefix('(')
                .unwrap_or_else(|| panic!("ACE 应以括号开头：{sddl}"));
            let close = inner
                .find(')')
                .unwrap_or_else(|| panic!("ACE 缺右括号：{sddl}"));
            let fields: Vec<&str> = inner[..close].split(';').collect();
            let fields: [&str; 6] = fields
                .try_into()
                .unwrap_or_else(|_| panic!("ACE 应有六个字段：{sddl}"));
            aces.push(fields);
            body = &inner[close + 1..];
        }
        OwnerAndDacl {
            owner,
            dacl_flags,
            aces,
        }
    }

    /// SDDL 里的 SID 记号（`S-1-…` 或别名）与 `S-1-…` 形式的 SID 是否同一个 SID。
    fn same_sid(token: &str, sid: &str) -> Result<bool, String> {
        win::canonical_sid_string(token)
            .map(|canonical| canonical == sid)
            .map_err(|error| format!("无法解析 SID 记号 {token:?}：{error}"))
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_sddl_helpers_compare_sids_through_aliases() {
        // 托管 CI 运行器（内置 Administrator 账户）上真实出现过的 SDDL 形态：所有者与受托人都是别名 LA。
        let parsed = parse_owner_and_dacl("O:LAD:P(A;OICI;FA;;;LA)");
        assert_eq!(parsed.owner, "LA");
        assert_eq!(parsed.dacl_flags, "P");
        assert_eq!(parsed.aces, [["A", "OICI", "FA", "", "", "LA"]]);
        let local_admin = win::canonical_sid_string("LA").expect("LA");
        assert_eq!(same_sid("LA", &local_admin), Ok(true));
        assert_eq!(same_sid("LA", ADMINISTRATORS), Ok(false));
        assert_eq!(same_sid("BA", ADMINISTRATORS), Ok(true));
        assert_eq!(same_sid(&me(), &me()), Ok(true));
        assert!(same_sid("??", &me()).is_err());

        // 普通用户：完整 SID、多个 ACE、继承标志。
        let me = me();
        let text = format!("O:{me}D:PAI(A;OICI;FA;;;{me})(A;;FR;;;WD)");
        let parsed = parse_owner_and_dacl(&text);
        assert_eq!(parsed.owner, me);
        assert_eq!(parsed.dacl_flags, "PAI");
        assert_eq!(parsed.aces.len(), 2);
        assert_eq!(same_sid(parsed.aces[1][5], EVERYONE), Ok(true));
    }

    #[test]
    fn sec_002_no_one_else_has_any_right_on_private_dir() {
        let scratch = Scratch::new("rights");
        let dir = scratch.path().join("keys");
        create_private_dir(&dir).expect("创建");
        for (name, sid) in [
            ("Everyone", EVERYONE),
            ("Users", USERS),
            ("Administrators", ADMINISTRATORS),
            ("SYSTEM", SYSTEM),
        ] {
            assert_eq!(
                win::effective_rights_for(&dir, sid).expect("有效权限"),
                0,
                "{name} 不应有任何权限"
            );
        }
        assert_eq!(
            win::effective_rights_for(&dir, &me()).expect("有效权限") & FILE_ALL_ACCESS,
            FILE_ALL_ACCESS
        );
    }

    #[test]
    fn sec_002_files_and_subdirs_created_inside_inherit_only_the_user_ace() {
        let scratch = Scratch::new("inherit");
        let dir = scratch.path().join("keys");
        create_private_dir(&dir).expect("创建");
        std::fs::write(dir.join("master.key"), b"fake").expect("写文件");
        std::fs::create_dir(dir.join("nested")).expect("建子目录");
        std::fs::write(dir.join("nested").join("x.key"), b"fake").expect("写文件");
        for entry in [
            dir.join("master.key"),
            dir.join("nested"),
            dir.join("nested").join("x.key"),
        ] {
            let snapshot = win::read_snapshot(&entry).expect("读回");
            assert_eq!(snapshot.aces.len(), 1, "{}：{snapshot:?}", entry.display());
            assert_eq!(snapshot.aces[0].sid, me());
            assert_eq!(
                win::effective_rights_for(&entry, EVERYONE).expect("有效权限"),
                0
            );
        }
        assert!(check_private_dir(&dir).expect("检查").is_ok());
    }

    #[test]
    fn sec_002_ensure_tightens_an_existing_loose_dir_and_its_children() {
        let scratch = Scratch::new("tighten");
        let dir = scratch.path().join("old-keys");
        std::fs::create_dir(&dir).expect("建目录");
        std::fs::write(dir.join("master.key"), b"fake").expect("写文件");
        std::fs::create_dir(dir.join("sub")).expect("建子目录");
        std::fs::write(dir.join("sub").join("x.key"), b"fake").expect("写文件");
        // 子项上显式加了别人的权限：传播不会清除它，必须被逐个重置。
        let me = me();
        win::set_dacl_from_sddl(
            &dir.join("master.key"),
            &format!("D:(A;;FA;;;{me})(A;;FR;;;WD)"),
        )
        .expect("构造被篡改的子文件");

        // 收紧前：继承来的授权不止当前用户一个（用户配置目录下通常还有 SYSTEM、Administrators）
        let before = check_private_dir(&dir).expect("检查");
        assert!(
            !before.is_ok(),
            "普通目录不应通过检查：{:?}",
            before.findings
        );

        assert!(ensure_private_dir(&dir).expect("收紧").is_enforced());
        let report = check_private_dir(&dir).expect("检查");
        assert!(report.is_ok(), "{:?}", report.findings);
        for entry in [
            dir.clone(),
            dir.join("master.key"),
            dir.join("sub"),
            dir.join("sub").join("x.key"),
        ] {
            let snapshot = win::read_snapshot(&entry).expect("读回");
            assert_eq!(snapshot.aces.len(), 1, "{}：{snapshot:?}", entry.display());
            assert_eq!(snapshot.aces[0].sid, me);
            assert_eq!(
                win::effective_rights_for(&entry, EVERYONE).expect("有效权限"),
                0
            );
        }
        let root = win::read_snapshot(&dir).expect("读回");
        assert!(root.protected, "根目录必须断开继承");
        // 幂等
        assert!(ensure_private_dir(&dir).expect("再次收紧").is_enforced());
    }

    #[test]
    fn sec_002_check_detects_tampering_inheritance_and_extra_aces() {
        let scratch = Scratch::new("tamper");
        let dir = scratch.path().join("keys");
        create_private_dir(&dir).expect("创建");
        std::fs::write(dir.join("master.key"), b"fake").expect("写文件");
        let me = me();

        // 1) 给 Users 加读权限
        win::set_dacl_from_sddl(&dir, &format!("D:P(A;OICI;FA;;;{me})(A;OICI;GR;;;BU)"))
            .expect("篡改");
        let report = check_private_dir(&dir).expect("检查");
        assert!(codes(&report).contains(&"ACL_EXTRA_ACE"), "{report:?}");
        assert!(!report.is_ok());

        // 2) 恢复为严格状态后重新通过
        assert!(ensure_private_dir(&dir).expect("修复").is_enforced());

        // 3) 打开继承（去掉 P）：应报“未断开继承”
        win::set_dacl_from_sddl(&dir, &format!("D:(A;OICI;FA;;;{me})")).expect("篡改");
        let report = check_private_dir(&dir).expect("检查");
        assert!(codes(&report).contains(&"ACL_NOT_PROTECTED"), "{report:?}");

        // 4) 子文件被单独加了别人的权限：应报出文件路径
        assert!(ensure_private_dir(&dir).expect("修复").is_enforced());
        let child = dir.join("master.key");
        win::set_dacl_from_sddl(&child, &format!("D:P(A;;FA;;;{me})(A;;FR;;;WD)")).expect("篡改");
        let report = check_private_dir(&dir).expect("检查");
        assert!(
            report.findings.iter().any(|finding| {
                finding.code == "ACL_EXTRA_ACE" && finding.path.as_deref() == Some(child.as_path())
            }),
            "{:?}",
            report.findings
        );
        assert!(
            report.findings.iter().all(|finding| finding.fix.is_some()
                || finding.severity == clairmap_platform::Severity::Warning),
            "每个异常项都应附修复建议（PLT-011）"
        );

        // 5) 不可继承：新建文件不会受保护
        assert!(ensure_private_dir(&dir).expect("修复").is_enforced());
        win::set_dacl_from_sddl(&dir, &format!("D:P(A;;FA;;;{me})")).expect("篡改");
        let report = check_private_dir(&dir).expect("检查");
        assert!(
            codes(&report).contains(&"ACL_DIR_NOT_INHERITABLE"),
            "{report:?}"
        );
    }

    #[test]
    fn sec_002_create_private_file_has_a_single_user_ace_from_the_start() {
        let scratch = Scratch::new("file");
        let path = scratch.path().join("exported.key");
        let mut file = create_private_file(&path).expect("创建文件").file;
        std::io::Write::write_all(&mut file, b"fake").expect("写入");
        drop(file);
        let snapshot = win::read_snapshot(&path).expect("读回");
        assert!(snapshot.protected);
        assert_eq!(snapshot.aces.len(), 1);
        assert_eq!(snapshot.aces[0].sid, me());
        assert_eq!(snapshot.aces[0].mask & FILE_ALL_ACCESS, FILE_ALL_ACCESS);
        assert_eq!(snapshot.owner.as_deref(), Some(me().as_str()));
        assert_eq!(
            win::effective_rights_for(&path, EVERYONE).expect("有效权限"),
            0
        );
    }

    #[test]
    fn sec_002_non_ascii_spaces_and_verbatim_paths_work() {
        let scratch = Scratch::new("路径");
        let dir = scratch.path().join("密钥 目录 (测试)");
        create_private_dir(&dir).expect("创建");
        assert!(check_private_dir(&dir).expect("检查").is_ok());

        let verbatim = PathBuf::from(format!(
            r"\\?\{}",
            scratch.path().join("verbatim 目录").display()
        ));
        create_private_dir(&verbatim).expect("创建 \\\\?\\ 路径");
        assert!(check_private_dir(&verbatim).expect("检查").is_ok());
    }

    #[test]
    fn sec_002_volume_acl_support_is_detected_on_ntfs() {
        let scratch = Scratch::new("vol");
        assert!(
            win::volume_supports_acls(scratch.path()).expect("卷信息"),
            "临时目录所在卷应为 NTFS"
        );
    }

    // REQ: PLT-011
    #[test]
    fn plt_011_the_manual_commands_in_the_fix_really_tighten_a_loose_directory() {
        use std::os::windows::process::CommandExt;

        let scratch = Scratch::new("manual-fix");
        // 路径里带空格：验证命令里的引号写法。
        let dir = scratch.path().join("my keys");
        std::fs::create_dir(&dir).expect("建目录");
        std::fs::write(dir.join("master.key"), b"fake").expect("写文件");
        std::fs::create_dir(dir.join("sub")).expect("建子目录");
        std::fs::write(dir.join("sub").join("x.key"), b"fake").expect("写文件");
        // 目录与子项上都显式加了 Everyone 的授权（它们还继承着上级目录授予别人的权限）。
        let me = me();
        win::set_dacl_from_sddl(&dir, &format!("D:(A;OICI;FA;;;{me})(A;OICI;GR;;;WD)"))
            .expect("构造被放宽的目录");
        for file in [dir.join("master.key"), dir.join("sub").join("x.key")] {
            win::set_dacl_from_sddl(&file, &format!("D:(A;;FA;;;{me})(A;;FR;;;WD)"))
                .expect("构造被放宽的文件");
        }
        let before = check_private_dir(&dir).expect("检查");
        assert!(!before.is_ok(), "{:?}", before.findings);

        let fix = before
            .findings
            .iter()
            .find(|finding| finding.severity == clairmap_platform::Severity::Error)
            .and_then(|finding| finding.fix.clone())
            .expect("错误级发现带修复建议");
        assert!(
            fix.starts_with("运行 clairmap init 修复权限，或手动执行："),
            "{fix}"
        );
        let commands: Vec<&str> = fix.lines().skip(1).map(str::trim).collect();
        assert_eq!(commands.len(), 3, "{fix}");
        for command in commands {
            let arguments = command
                .strip_prefix("icacls ")
                .unwrap_or_else(|| panic!("不是 icacls 命令：{command}"));
            // raw_arg：原样交给系统，与用户在 shell 里粘贴执行时一致。
            let output = Command::new("icacls")
                .raw_arg(arguments)
                .output()
                .expect("运行 icacls");
            assert!(
                output.status.success(),
                "{command}\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }

        let after = check_private_dir(&dir).expect("再检查");
        assert!(after.is_ok(), "{:?}", after.findings);
        for entry in [
            dir.clone(),
            dir.join("master.key"),
            dir.join("sub"),
            dir.join("sub").join("x.key"),
        ] {
            let snapshot = win::read_snapshot(&entry).expect("读回");
            assert_eq!(snapshot.aces.len(), 1, "{}：{snapshot:?}", entry.display());
            assert_eq!(snapshot.aces[0].sid, me);
            assert_eq!(
                win::effective_rights_for(&entry, EVERYONE).expect("有效权限"),
                0
            );
        }
        assert!(win::read_snapshot(&dir).expect("读回").protected);
    }

    /// 用 `mklink /J` 建联接点（不需要管理员权限）；建不起来时返回 false，由调用方跳过。
    fn make_junction(link: &Path, target: &Path) -> bool {
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|output| output.status.success())
    }

    #[test]
    fn sec_002_ensure_refuses_a_junction_and_check_reports_it() {
        let scratch = Scratch::new("junction");
        let real = scratch.path().join("real");
        std::fs::create_dir(&real).expect("建目录");
        let link = scratch.path().join("link");
        if !make_junction(&link, &real) {
            eprintln!("无法创建联接点，跳过");
            return;
        }
        assert!(matches!(
            ensure_private_dir(&link),
            Err(PlatformError::SymlinkRefused(_))
        ));
        // 被拒绝时不得改动链接指向的目录。
        let snapshot = win::read_snapshot(&real).expect("读回");
        assert!(!snapshot.protected, "拒绝后目标目录的权限不应被改动");

        let report = check_private_dir(&link).expect("检查");
        assert!(codes(&report).contains(&"IS_REPARSE_POINT"), "{report:?}");
    }

    #[test]
    fn sec_002_junction_inside_the_key_dir_is_reported_not_followed() {
        let scratch = Scratch::new("junction-inner");
        let outside = scratch.path().join("outside");
        std::fs::create_dir(&outside).expect("建目录");
        let dir = scratch.path().join("keys");
        create_private_dir(&dir).expect("创建");
        if !make_junction(&dir.join("sneaky"), &outside) {
            eprintln!("无法创建联接点，跳过");
            return;
        }
        let report = check_private_dir(&dir).expect("检查");
        assert_eq!(codes(&report), ["IS_REPARSE_POINT"], "{report:?}");
        assert!(report.is_ok(), "联接点只是警告");
        // 联接点指向的目录不被收紧，也不被检查。
        let snapshot = win::read_snapshot(&outside).expect("读回");
        assert!(!snapshot.protected);
    }
}

// ---------- Unix ----------

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn mode_of(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .expect("元数据")
            .permissions()
            .mode()
            & 0o7777
    }

    fn set_mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("改权限");
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_unix_dir_0700_and_file_0600() {
        let scratch = Scratch::new("unix");
        if unrestricted_here(&scratch) {
            return;
        }
        let dir = scratch.path().join("keys");
        create_private_dir(&dir).expect("创建");
        assert_eq!(mode_of(&dir), 0o700);
        let mut file = create_private_file(&dir.join("master.key"))
            .expect("创建文件")
            .file;
        std::io::Write::write_all(&mut file, b"fake").expect("写入");
        drop(file);
        assert_eq!(mode_of(&dir.join("master.key")), 0o600);
        assert!(check_private_dir(&dir).expect("检查").is_ok());
    }

    #[test]
    fn sec_002_unix_ensure_tightens_recursively_and_check_detects_loosening() {
        let scratch = Scratch::new("unix-tighten");
        if unrestricted_here(&scratch) {
            return;
        }
        let dir = scratch.path().join("keys");
        std::fs::create_dir(&dir).expect("建目录");
        set_mode(&dir, 0o755);
        std::fs::write(dir.join("master.key"), b"fake").expect("写文件");
        set_mode(&dir.join("master.key"), 0o644);
        std::fs::create_dir(dir.join("sub")).expect("建子目录");
        set_mode(&dir.join("sub"), 0o755);

        let before = check_private_dir(&dir).expect("检查");
        assert!(!before.is_ok());
        assert!(codes(&before).contains(&"MODE_TOO_OPEN"));

        assert!(ensure_private_dir(&dir).expect("收紧").is_enforced());
        assert_eq!(mode_of(&dir), 0o700);
        assert_eq!(mode_of(&dir.join("master.key")), 0o600);
        assert_eq!(mode_of(&dir.join("sub")), 0o700);

        set_mode(&dir.join("master.key"), 0o640);
        let report = check_private_dir(&dir).expect("检查");
        assert!(codes(&report).contains(&"MODE_TOO_OPEN"), "{report:?}");
        assert_eq!(
            report.findings[0].path.as_deref(),
            Some(dir.join("master.key").as_path())
        );
    }

    #[test]
    fn sec_002_unix_symlinks_are_refused_and_reported() {
        let scratch = Scratch::new("unix-symlink");
        if unrestricted_here(&scratch) {
            return;
        }
        let real = scratch.path().join("real");
        std::fs::create_dir(&real).expect("建目录");
        set_mode(&real, 0o755);
        let link = scratch.path().join("link");
        symlink(&real, &link).expect("建符号链接");

        assert!(matches!(
            ensure_private_dir(&link),
            Err(PlatformError::SymlinkRefused(_))
        ));
        assert_eq!(mode_of(&real), 0o755, "被拒绝时不得改动链接指向的目录");
        assert_eq!(
            codes(&check_private_dir(&link).expect("检查")),
            ["MODE_IS_SYMLINK"]
        );

        // 目录内部的符号链接：收紧时拒绝（chmod 会跟随链接改到别处）。
        let dir = scratch.path().join("keys");
        create_private_dir(&dir).expect("创建");
        symlink(&real, dir.join("inner")).expect("建符号链接");
        assert!(ensure_private_dir(&dir).is_err());
        assert_eq!(mode_of(&real), 0o755);
    }
}
