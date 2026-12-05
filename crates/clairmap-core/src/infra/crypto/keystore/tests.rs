//! 密钥层级与密钥文件的测试（SEC-001、SEC-002、SEC-006、SEC-009、PLT-005、PLT-006）。
//!
//! 分五组：派生与密钥 ID、主密钥文件、信封包裹、客户端记录、项目密钥文件，最后是“秘密不外泄”的横切检查。
//! 篡改文件一律就地覆盖已有文件（保留创建时设置的私有权限），这样权限检查不会掩盖要测的失败原因。

use std::fs;
use std::path::{Path, PathBuf};

use base64::prelude::{
    BASE64_STANDARD, BASE64_STANDARD_NO_PAD, BASE64_URL_SAFE, BASE64_URL_SAFE_NO_PAD, Engine as _,
};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{Key, KeyInit, XChaCha20Poly1305, XNonce};
use clairmap_contracts::keystore::{
    CipherSuite, ClientRecord, KEY_FILE_FORMAT, KEY_FILE_VERSION, KeyFile, ProjectKeyFile,
    Protection,
};
use clairmap_platform::{Finding, check_private_dir, code};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::derive::{hex_encode, hkdf_sha256, is_key_id, key_id_bytes, sha256_hex};
use super::master::{gate_findings, parse_master_key_file};
use super::time::is_rfc3339_utc_millis;
use super::wrap::wrap_with_nonce_for_tests;
use super::*;
use crate::infra::ids;

// ---------------------------------------------------------------------------------------------
// 测试环境与辅助函数
// ---------------------------------------------------------------------------------------------

/// 一个临时的“密钥目录 + 数据目录”。临时目录在值释放时删除。
struct Env {
    root: TempDir,
    key_dir: PathBuf,
    data_dir: PathBuf,
}

impl Env {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("创建临时目录");
        let key_dir = root.path().join("keys");
        let data_dir = root.path().join("data");
        Self {
            root,
            key_dir,
            data_dir,
        }
    }

    fn master_path(&self) -> PathBuf {
        self.key_dir.join(MASTER_KEY_FILE)
    }

    fn client_path(&self) -> PathBuf {
        self.data_dir.join(CLIENT_RECORD_FILE)
    }

    fn project_dir(&self, project_id: &str) -> PathBuf {
        self.data_dir.join("projects").join(project_id)
    }
}

fn new_project_id() -> String {
    ids::uuid_v7().expect("生成项目 ID")
}

/// 就地改写一个 JSON 文件的内容（覆盖已有文件，保留其权限）。
fn tamper_json(path: &Path, edit: impl FnOnce(&mut Value)) {
    let mut value: Value =
        serde_json::from_slice(&fs::read(path).expect("读文件")).expect("解析 JSON");
    edit(&mut value);
    fs::write(path, serde_json::to_vec_pretty(&value).expect("序列化")).expect("改写文件");
}

/// 新建主密钥，按 `edit` 改写 `master.key`，再读取。返回读取结果与原主密钥的字节（供检查错误信息不外泄）。
fn load_after(edit: impl FnOnce(&mut Value)) -> (Result<MasterKey, KeyError>, Vec<u8>) {
    let env = Env::new();
    let original = create_master_key(&env.key_dir).expect("创建主密钥");
    tamper_json(&env.master_path(), edit);
    (load_master_key(&env.key_dir), original.secret().to_vec())
}

/// 新建主密钥，用原始字节覆盖 `master.key`，再读取。
fn load_after_raw(bytes: &[u8]) -> Result<MasterKey, KeyError> {
    let env = Env::new();
    create_master_key(&env.key_dir).expect("创建主密钥");
    fs::write(env.master_path(), bytes).expect("覆盖文件");
    load_master_key(&env.key_dir)
}

fn format_reason(error: &KeyError) -> &'static str {
    match error {
        KeyError::Format { reason, .. } => reason,
        other => panic!("预期格式错误，实际是 {other:?}"),
    }
}

fn assert_unsupported(error: &KeyError, expected_what: &str, expected_value: &str) {
    match error {
        KeyError::Unsupported { what, value, .. } => {
            assert_eq!(*what, expected_what, "{error}");
            assert_eq!(value, expected_value, "{error}");
        }
        other => panic!("预期“不支持”，实际是 {other:?}"),
    }
}

fn is_integrity(error: &KeyError) -> bool {
    matches!(error, KeyError::Integrity { .. })
}

/// 一个秘密值在文本里可能出现的各种写法：十六进制（大小写）、四种 base64，以及前缀（防止只泄露一部分）。
fn forms(secret: &[u8]) -> Vec<String> {
    let mut out = vec![
        hex_encode(secret),
        hex_encode(secret).to_uppercase(),
        BASE64_STANDARD.encode(secret),
        BASE64_STANDARD_NO_PAD.encode(secret),
        BASE64_URL_SAFE.encode(secret),
        BASE64_URL_SAFE_NO_PAD.encode(secret),
    ];
    if secret.len() >= 12 {
        // 12 字节恰好是 4 组 base64，前缀的编码一定是完整编码的前 16 个字符。
        out.push(BASE64_STANDARD.encode(&secret[..12]));
        out.push(hex_encode(&secret[..8]));
    }
    out
}

/// 目录本身与其中每个子项的安全描述符文本，供测试失败时取证：Windows 是所有者与 DACL 的 SDDL，Unix 是权限位与属主。
/// 读不出来的项写明原因，不让取证本身的失败盖住真正的失败信息。只含路径、SID 与权限，不含文件内容。
fn security_descriptors(dir: &Path) -> String {
    fn describe(path: &Path) -> String {
        #[cfg(windows)]
        {
            clairmap_platform::win::sddl_of(path)
                .unwrap_or_else(|error| format!("读不出 SDDL：{error}"))
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            match fs::symlink_metadata(path) {
                Ok(metadata) => format!(
                    "权限 {:04o}，属主 uid={} gid={}",
                    metadata.mode() & 0o7777,
                    metadata.uid(),
                    metadata.gid()
                ),
                Err(error) => format!("读不出元数据：{error}"),
            }
        }
    }
    let mut lines = vec![format!("{}：{}", dir.display(), describe(dir))];
    match fs::read_dir(dir) {
        Ok(entries) => {
            let mut children: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .collect();
            children.sort();
            for child in children {
                lines.push(format!("{}：{}", child.display(), describe(&child)));
            }
        }
        Err(error) => lines.push(format!("列不出目录：{error}")),
    }
    lines.join("\n")
}

fn leaked(text: &str, secret: &[u8]) -> Option<String> {
    forms(secret).into_iter().find(|form| text.contains(form))
}

fn assert_clean(text: &str, secrets: &[(String, Vec<u8>)], context: &str) {
    for (name, secret) in secrets {
        if let Some(form) = leaked(text, secret) {
            panic!("{context} 泄露了 {name}（写法 {form}）：{text}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 派生与密钥 ID
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_001_hkdf_matches_rfc_5869_test_case_3() {
    // RFC 5869 附录 A.3：IKM 为 22 个 0x0b，盐与 info 都为空，L = 42。
    // 本实现的输出是一个哈希块（32 字节），等于 OKM 的前 32 字节（T(1) 与 L 无关）。
    let okm = hkdf_sha256(&[0x0b; 22], b"");
    assert_eq!(
        hex_encode(&*okm),
        "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d"
    );
}

#[test]
fn sec_001_subkey_labels_are_pinned_and_match_an_independent_implementation() {
    // 期望值由独立的 Python 实现（hmac + hashlib，空盐按 RFC 5869 取 32 个零字节）算出，
    // 固定了标签字符串与“空盐”这两个约定：改动任何一个都会让已有数据无法解密。
    let parent = [0x42u8; 32];
    let expected = [
        (
            label::GLOBAL_DB,
            "clairmap/v1/global-db",
            "f958e8705421733666185a10d56c9371acd4784da895837e2cbed728f329fd47",
        ),
        (
            label::OBJECT,
            "clairmap/v1/object",
            "dcbde39c8625f8599dfeb74f6d186cd90b7e0f31048c64ad15edbfa53b42af74",
        ),
        (
            label::PROJECT_DB,
            "clairmap/v1/project-db",
            "bd077e17cb7e7d035358d0d31a18725028da0877a2c34280f67438f790316cd8",
        ),
        (
            label::INDEX,
            "clairmap/v1/index",
            "06c9dabd96827f2e228eb7b11381ecb90acc500f03a0d22896cd7c5b6814221e",
        ),
    ];
    for (constant, text, hex) in expected {
        assert_eq!(constant, text);
        assert_eq!(
            hex_encode(&*derive_subkey(&parent, constant)),
            hex,
            "{text}"
        );
    }
    assert_ne!(
        derive_subkey(&parent, label::OBJECT),
        derive_subkey(&[0x43u8; 32], label::OBJECT),
        "父密钥不同，子密钥不同"
    );
}

#[test]
fn sec_001_key_id_is_the_lowercase_hex_of_the_sha256_prefix() {
    let key = [0x42u8; 32];
    assert_eq!(key_id_of(&key), "425ed4e4a36b30ea");
    assert_eq!(key_id_of(&key), sha256_hex(&key)[..16]);
    assert_eq!(
        key_id_bytes("425ed4e4a36b30ea"),
        Some([0x42, 0x5e, 0xd4, 0xe4, 0xa3, 0x6b, 0x30, 0xea])
    );
    for bad in [
        "",
        "425ed4e4a36b30e",
        "425ed4e4a36b30eaa",
        "425ED4E4A36B30EA",
        "425ed4e4a36b30eg",
        " 25ed4e4a36b30ea",
    ] {
        assert!(!is_key_id(bad), "{bad:?}");
        assert_eq!(key_id_bytes(bad), None, "{bad:?}");
    }
}

#[test]
fn sec_001_global_db_key_comes_from_the_master_key_and_differs_from_it() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let expected = hkdf_sha256(master.secret(), b"clairmap/v1/global-db");
    assert_eq!(master.global_db_key(), expected);
    assert_ne!(&*master.global_db_key(), master.secret());
    let again = load_master_key(&env.key_dir).expect("读取");
    assert_eq!(again.global_db_key(), master.global_db_key());
}

// ---------------------------------------------------------------------------------------------
// 主密钥文件 master.key
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_002_master_key_round_trips_through_the_key_file() {
    let env = Env::new();
    let created = create_master_key(&env.key_dir).expect("创建主密钥");
    let loaded = load_master_key(&env.key_dir).expect("读取主密钥");
    assert_eq!(created.secret(), loaded.secret());
    assert_eq!(created.key_id(), loaded.key_id());
    assert_ne!(created.secret(), &[0u8; 32], "不是全零");
    assert!(is_key_id(created.key_id()));
}

#[test]
fn sec_002_master_key_file_layout_follows_the_contract() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let text = fs::read_to_string(env.master_path()).expect("读文件");
    assert!(text.ends_with('\n'));

    let json: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(json["format"], "clairmap-key-file");
    assert_eq!(json["version"], 1);
    assert_eq!(json["suite"], "std-v1");
    assert_eq!(json["protection"], "none");
    assert_eq!(json.as_object().expect("对象").len(), 7, "{json}");
    assert!(is_rfc3339_utc_millis(
        json["created_at"].as_str().expect("字符串")
    ));
    // key_id 用独立的 sha2 调用核对。
    let digest = Sha256::digest(master.secret());
    assert_eq!(json["key_id"], hex_encode(&digest[..8]));
    let decoded = BASE64_STANDARD
        .decode(json["master_key"].as_str().expect("字符串"))
        .expect("base64");
    assert_eq!(decoded, master.secret());

    let typed: KeyFile = serde_json::from_str(&text).expect("契约类型解析");
    assert_eq!(typed.protection, Protection::Plain);
    assert!(
        !format!("{typed:?}").contains(json["master_key"].as_str().expect("字符串")),
        "契约类型的 Debug 遮挡主密钥"
    );
}

#[test]
fn sec_002_master_key_is_created_in_missing_parent_directories_and_existing_empty_ones() {
    let env = Env::new();
    let nested = env.root.path().join("a").join("b").join("keys");
    let created = create_master_key(&nested).expect("缺失的上级目录应被创建");
    assert_eq!(
        load_master_key(&nested).expect("读取").secret(),
        created.secret()
    );

    let empty = env.root.path().join("empty-keys");
    fs::create_dir(&empty).expect("建空目录");
    let created = create_master_key(&empty).expect("已存在的空目录可以使用");
    assert_eq!(
        load_master_key(&empty).expect("读取").secret(),
        created.secret()
    );
    let report = check_private_dir(&empty).expect("检查");
    assert!(
        report.is_ok(),
        "已存在的目录应被收紧：{:?}",
        report.findings
    );
}

#[test]
fn plt_005_master_key_creation_never_overwrites_an_existing_file() {
    let env = Env::new();
    let first = create_master_key(&env.key_dir).expect("创建主密钥");
    let before = fs::read(env.master_path()).expect("读文件");

    let error = create_master_key(&env.key_dir).expect_err("第二次必须失败");
    assert!(matches!(error, KeyError::AlreadyExists { .. }), "{error}");
    assert!(error.to_string().contains("拒绝覆盖"), "{error}");
    assert!(
        error.to_string().contains(MASTER_KEY_FILE),
        "错误信息应带路径：{error}"
    );
    assert_eq!(fs::read(env.master_path()).expect("读文件"), before);
    assert_eq!(
        load_master_key(&env.key_dir).expect("读取").secret(),
        first.secret()
    );
    let names: Vec<_> = fs::read_dir(&env.key_dir)
        .expect("列目录")
        .map(|entry| entry.expect("目录项").file_name())
        .collect();
    assert_eq!(names, [MASTER_KEY_FILE], "不得留下临时文件");
}

#[test]
fn plt_005_each_initialization_gets_a_fresh_independent_master_key() {
    let a = Env::new();
    let b = Env::new();
    let first = create_master_key(&a.key_dir).expect("a");
    let second = create_master_key(&b.key_dir).expect("b");
    assert_ne!(first.secret(), second.secret());
    assert_ne!(first.key_id(), second.key_id());
}

#[test]
fn plt_005_repeating_initialization_keeps_the_existing_identity_and_keys() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("首次：主密钥");
    let identity = create_client(&env.data_dir, &master).expect("首次：客户端");

    // 第二次“初始化”：两个创建都被拒绝，已有的密钥与身份原样可读。
    assert!(create_master_key(&env.key_dir).is_err());
    assert!(create_client(&env.data_dir, &master).is_err());
    let master_again = load_master_key(&env.key_dir).expect("读取主密钥");
    let identity_again = load_client(&env.data_dir, &master_again).expect("读取客户端");
    assert_eq!(master_again.secret(), master.secret());
    assert_eq!(identity_again.client_id(), identity.client_id());
    assert_eq!(identity_again.fingerprint(), identity.fingerprint());
}

#[test]
fn sec_002_master_key_creation_refuses_a_directory_with_unrelated_files() {
    // 收紧权限会改动目录里全部已有文件：把 --key-dir 误指到普通目录时必须拒绝，且不改动任何东西。
    let env = Env::new();
    fs::create_dir(&env.key_dir).expect("建目录");
    let other = env.key_dir.join("notes.txt");
    fs::write(&other, b"unrelated").expect("写文件");

    let error = create_master_key(&env.key_dir).expect_err("非空目录必须拒绝");
    assert!(matches!(error, KeyError::DirNotEmpty { .. }), "{error}");
    assert!(error.to_string().contains("空目录"), "{error}");
    assert!(!env.master_path().exists());
    assert_eq!(fs::read(&other).expect("读文件"), b"unrelated");
}

#[test]
fn sec_002_a_zero_byte_or_truncated_master_key_is_reported_and_never_overwritten() {
    // 上次创建被中断（旧版本就地创建再写入）可能留下的样子：空文件、写了一半的文件。
    let original = {
        let env = Env::new();
        create_master_key(&env.key_dir).expect("创建主密钥");
        fs::read(env.master_path()).expect("读文件")
    };
    for length in [0, 1, original.len() / 2, original.len() - 2] {
        let env = Env::new();
        create_master_key(&env.key_dir).expect("创建主密钥");
        fs::write(env.master_path(), &original[..length]).expect("截断");

        let error = load_master_key(&env.key_dir).expect_err("残缺的文件不能读");
        assert!(
            matches!(error, KeyError::Format { .. }),
            "长度 {length}：{error}"
        );
        // 创建绝不覆盖：残缺的文件由人确认没有数据依赖后删除（runtime 给出专门的提示）。
        let error = create_master_key(&env.key_dir).expect_err("已存在");
        assert!(
            matches!(error, KeyError::AlreadyExists { .. }),
            "长度 {length}：{error}"
        );
        assert_eq!(
            fs::read(env.master_path()).expect("读文件"),
            original[..length]
        );
    }
}

#[test]
fn sec_002_crash_leftover_temp_files_do_not_block_creating_the_master_key() {
    // 崩溃留在密钥目录里的临时文件（私有、只含半截内容）不算“无关文件”，也不影响新建。
    let env = Env::new();
    clairmap_platform::ensure_private_dir(&env.key_dir).expect("建私有目录");
    let leftover = env.key_dir.join(".0badc0de.tmp");
    let mut file = clairmap_platform::create_private_file(&leftover)
        .expect("残留的临时文件")
        .file;
    std::io::Write::write_all(&mut file, b"{\"format\":\"clairmap-key-fi").expect("写半截");
    drop(file);

    let created = create_master_key(&env.key_dir).expect("残留的临时文件不得阻止新建");
    let loaded = load_master_key(&env.key_dir).expect("读取");
    assert_eq!(loaded.secret(), created.secret());
    assert!(
        leftover.exists(),
        "不到一小时的临时文件可能属于正在运行的进程，不动"
    );
    assert!(check_private_dir(&env.key_dir).expect("检查").is_ok());
}

#[test]
fn plt_005_concurrent_creators_of_the_same_master_key_get_exactly_one_winner() {
    for round in 0..8 {
        let env = Env::new();
        let workers = 6;
        let barrier = std::sync::Barrier::new(workers);
        let outcomes: Vec<Result<MasterKey, KeyError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let (dir, barrier) = (&env.key_dir, &barrier);
                    scope.spawn(move || {
                        barrier.wait();
                        create_master_key(dir)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("线程正常结束"))
                .collect()
        });
        let winners: Vec<&MasterKey> = outcomes
            .iter()
            .filter_map(|outcome| outcome.as_ref().ok())
            .collect();
        assert_eq!(winners.len(), 1, "第 {round} 轮：{outcomes:?}");
        for outcome in &outcomes {
            if let Err(error) = outcome {
                assert!(
                    matches!(error, KeyError::AlreadyExists { .. }),
                    "第 {round} 轮：输家只能得到“已存在”，实际是 {error:?}"
                );
            }
        }
        // 赢家写下的就是磁盘上的那一把；目录里只有 master.key（输家的临时文件都已清理）。
        // 读取失败时把密钥目录与每个子项的安全描述符带进 panic 信息，CI 日志里直接就能取证。
        let loaded = load_master_key(&env.key_dir).unwrap_or_else(|error| {
            panic!(
                "第 {round} 轮读取失败：{error:?}\n密钥目录与各子项的安全描述符：\n{}",
                security_descriptors(&env.key_dir)
            )
        });
        assert_eq!(loaded.secret(), winners[0].secret());
        let names: Vec<_> = fs::read_dir(&env.key_dir)
            .expect("列目录")
            .map(|entry| entry.expect("目录项").file_name())
            .collect();
        assert_eq!(names, [MASTER_KEY_FILE], "第 {round} 轮");
    }
}

#[test]
fn sec_002_missing_key_dir_and_missing_key_file_give_clear_errors() {
    let env = Env::new();
    let error = load_master_key(&env.key_dir).expect_err("目录不存在");
    match &error {
        KeyError::NotFound { path, what, hint } => {
            assert_eq!(path, &env.key_dir);
            assert_eq!(*what, "密钥目录");
            assert!(
                hint.contains("--key-dir") && hint.contains("备份"),
                "{hint}"
            );
        }
        other => panic!("预期“不存在”，实际是 {other:?}"),
    }
    assert!(error.to_string().contains("不存在"), "{error}");

    // 目录在、文件缺失：SEC-002“密钥文件缺失时给出明确错误”，并警告不要重新初始化。
    clairmap_platform::ensure_private_dir(&env.key_dir).expect("建私有目录");
    let error = load_master_key(&env.key_dir).expect_err("文件不存在");
    match &error {
        KeyError::NotFound { path, what, hint } => {
            assert_eq!(path, &env.master_path());
            assert_eq!(*what, "主密钥文件");
            assert!(
                hint.contains("备份") && hint.contains("不要重新初始化"),
                "{hint}"
            );
        }
        other => panic!("预期“不存在”，实际是 {other:?}"),
    }
}

#[test]
fn sec_002_a_key_id_that_does_not_match_the_key_is_rejected() {
    let (result, _) = load_after(|json| json["key_id"] = json!("0000000000000000"));
    let error = result.expect_err("key_id 被改");
    assert!(format_reason(&error).contains("不一致"), "{error}");

    let (result, _) = load_after(|json| json["key_id"] = json!("ABCDEF0123456789"));
    let error = result.expect_err("key_id 不是小写十六进制");
    assert!(
        format_reason(&error).contains("16 位小写十六进制"),
        "{error}"
    );

    let (result, _) = load_after(|json| json["key_id"] = json!("abc"));
    assert!(result.is_err());
}

#[test]
fn sec_002_a_master_key_that_is_not_32_bytes_is_rejected() {
    for length in [0usize, 1, 16, 31, 33, 48, 64] {
        let encoded = BASE64_STANDARD.encode(vec![7u8; length]);
        let (result, _) = load_after(|json| json["master_key"] = json!(encoded));
        let error = result.expect_err("长度不符必须拒绝");
        assert!(
            format_reason(&error).contains("32 字节"),
            "长度 {length}：{error}"
        );
    }
}

#[test]
fn sec_002_a_master_key_that_is_not_valid_base64_is_rejected() {
    for bad in [
        "not base64!!",
        "",
        "====",
        "AAAA AAAA",
        // 32 字节的合法编码改成 URL 安全字母表与不带填充：标准字母表要求带填充。
        "-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_-_",
    ] {
        let (result, _) = load_after(|json| json["master_key"] = json!(bad));
        let error = result.expect_err("非法 base64 必须拒绝");
        assert!(matches!(error, KeyError::Format { .. }), "{bad:?}：{error}");
    }
    let (result, _) = load_after(|json| json["master_key"] = json!(42));
    assert!(matches!(
        result.expect_err("类型不符"),
        KeyError::Format { .. }
    ));
}

#[test]
fn sec_009_unknown_version_suite_and_protection_are_rejected() {
    let (result, _) = load_after(|json| json["version"] = json!(2));
    assert_unsupported(&result.expect_err("版本 2"), "文件版本", "2");
    let (result, _) = load_after(|json| json["version"] = json!(0));
    assert_unsupported(&result.expect_err("版本 0"), "文件版本", "0");
    let (result, _) = load_after(|json| json["version"] = json!(1.5));
    assert!(matches!(
        result.expect_err("非整数版本"),
        KeyError::Format { .. }
    ));
    let (result, _) = load_after(|json| json["version"] = json!("1"));
    assert!(matches!(
        result.expect_err("字符串版本"),
        KeyError::Format { .. }
    ));
    let (result, _) = load_after(|json| {
        json.as_object_mut().expect("对象").remove("version");
    });
    assert!(matches!(
        result.expect_err("缺版本"),
        KeyError::Format { .. }
    ));

    let (result, _) = load_after(|json| json["suite"] = json!("std-v9"));
    assert_unsupported(&result.expect_err("未知套件"), "算法套件", "无法识别");
    let (result, _) = load_after(|json| json["protection"] = json!("hsm"));
    assert_unsupported(&result.expect_err("未知保护方式"), "保护方式", "无法识别");
}

#[test]
fn sec_009_reserved_suite_and_protections_report_unsupported() {
    // 预留项（SEC-003、D8）：格式认识它们，但 v1 没有实现，要给出“不支持”而不是“损坏”。
    let (result, _) = load_after(|json| json["suite"] = json!("gm-v1"));
    assert_unsupported(&result.expect_err("gm-v1"), "算法套件", "gm-v1");
    for protection in ["dpapi", "passphrase", "tpm"] {
        let (result, _) = load_after(|json| json["protection"] = json!(protection));
        let error = result.expect_err("预留的保护方式");
        assert_unsupported(&error, "保护方式", protection);
        assert!(error.to_string().contains("不支持"), "{error}");
    }
}

#[test]
fn sec_002_malformed_key_files_are_rejected_without_echoing_their_content() {
    let (result, _) = load_after(|json| json["format"] = json!("clairmap-project-key"));
    let error = result.expect_err("format 不符");
    assert!(format_reason(&error).contains("format"), "{error}");
    let (result, _) = load_after(|json| json["extra"] = json!(true));
    assert!(matches!(
        result.expect_err("多余字段"),
        KeyError::Format { .. }
    ));
    let (result, _) = load_after(|json| {
        json.as_object_mut().expect("对象").remove("created_at");
    });
    assert!(matches!(
        result.expect_err("缺字段"),
        KeyError::Format { .. }
    ));

    for raw in [
        &b""[..],
        b"null",
        b"[]",
        b"{}",
        b"not json at all",
        b"\xef\xbb\xbf{}",
        b"{\"format\":\"clairmap-key-file\",\"version\":1",
        b"\xff\xfe\x00\x01",
    ] {
        let error = load_after_raw(raw).expect_err("损坏的文件必须拒绝");
        assert!(matches!(error, KeyError::Format { .. }), "{raw:?}：{error}");
    }
    let oversized = vec![b' '; 70 * 1024];
    let error = load_after_raw(&oversized).expect_err("过大的文件必须拒绝");
    assert!(format_reason(&error).contains("大小"), "{error}");

    // 文件里的任意文本不得出现在错误信息里。
    let marker = "ZX-MARKER-9f3a";
    for edit in [
        (|json: &mut Value| json["format"] = json!("ZX-MARKER-9f3a")) as fn(&mut Value),
        |json| json["suite"] = json!("ZX-MARKER-9f3a"),
        |json| json["protection"] = json!("ZX-MARKER-9f3a"),
        |json| json["created_at"] = json!(["ZX-MARKER-9f3a"]),
        |json| json["extra-ZX-MARKER-9f3a"] = json!(1),
    ] {
        let (result, _) = load_after(edit);
        let error = result.expect_err("必须拒绝");
        assert!(!error.to_string().contains(marker), "{error}");
        assert!(!format!("{error:?}").contains(marker), "{error:?}");
    }
    let error = load_after_raw(format!("{{\"{marker}\": ").as_bytes()).expect_err("损坏的 JSON");
    assert!(!error.to_string().contains(marker), "{error}");
}

#[test]
fn sec_002_master_key_parser_checks_every_field_of_the_contract() {
    // 直接对解析函数做一次完整的正反校验（不经过文件系统）。
    let key = [0x42u8; 32];
    let good = json!({
        "format": "clairmap-key-file",
        "version": 1,
        "key_id": key_id_of(&key),
        "suite": "std-v1",
        "protection": "none",
        "created_at": "2026-11-29T00:00:00.000Z",
        "master_key": BASE64_STANDARD.encode(key),
    });
    let path = Path::new("master.key");
    let parsed = parse_master_key_file(path, good.to_string().as_bytes()).expect("合法文件");
    assert_eq!(parsed.secret(), &key);
    assert_eq!(parsed.key_id(), "425ed4e4a36b30ea");
}

#[test]
fn sec_002_master_key_wire_format_matches_the_contract_type() {
    // 解析用的线格式把 master_key 收进会清零的缓冲（SEC-007），字段必须与契约类型 `KeyFile` 一一对应：
    // 契约里增减字段而这里没跟上，这个测试会失败。
    let key = [0x42u8; 32];
    let file = KeyFile {
        format: KEY_FILE_FORMAT.to_string(),
        version: KEY_FILE_VERSION,
        key_id: key_id_of(&key),
        suite: CipherSuite::StdV1,
        protection: Protection::Plain,
        created_at: "2026-11-30T00:00:00.000Z".to_string(),
        master_key: BASE64_STANDARD.encode(key),
    };
    let value = serde_json::to_value(&file).expect("序列化契约类型");
    let path = Path::new("master.key");
    let parsed = parse_master_key_file(path, value.to_string().as_bytes())
        .expect("契约类型序列化出的文件必须能读");
    assert_eq!(parsed.secret(), &key);

    // 每个字段都是必需的，多出来的字段一律拒绝。
    let fields: Vec<String> = value.as_object().expect("对象").keys().cloned().collect();
    assert_eq!(fields.len(), 7, "{fields:?}");
    for field in &fields {
        let mut copy = value.clone();
        copy.as_object_mut().expect("对象").remove(field);
        let error =
            parse_master_key_file(path, copy.to_string().as_bytes()).expect_err("缺字段必须拒绝");
        assert!(
            matches!(error, KeyError::Format { .. }),
            "缺 {field}：{error}"
        );
    }
    let mut extra = value;
    extra["extra"] = json!(true);
    assert!(parse_master_key_file(path, extra.to_string().as_bytes()).is_err());
}

#[test]
fn sec_002_master_key_debug_shows_only_the_key_id() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let text = format!("{master:?}");
    assert!(text.contains(master.key_id()), "{text}");
    assert_clean(
        &text,
        &[("MK".to_string(), master.secret().to_vec())],
        "MasterKey 的 Debug",
    );
}

#[test]
fn sec_002_master_key_file_and_directory_are_private_to_the_current_user() {
    let env = Env::new();
    create_master_key(&env.key_dir).expect("创建主密钥");

    // 用平台层的检查函数：目录及其中的 master.key 都只有当前用户可访问。
    let report = check_private_dir(&env.key_dir).expect("检查");
    assert!(report.is_ok(), "{:?}", report.findings);
    assert!(
        report
            .findings
            .iter()
            .all(|finding| finding.severity == clairmap_platform::Severity::Warning),
        "{:?}",
        report.findings
    );

    #[cfg(windows)]
    {
        use clairmap_platform::win::effective_rights_for;
        let me = clairmap_platform::win::current_user_sid()
            .expect("当前用户 SID")
            .to_sid_string()
            .expect("SID 文本");
        let path = env.master_path();
        assert_eq!(
            effective_rights_for(&path, &me).expect("当前用户权限") & 0x1F01FF,
            0x1F01FF,
            "当前用户应有完全控制权限"
        );
        for (name, sid) in [
            ("Everyone", "S-1-1-0"),
            ("Users", "S-1-5-32-545"),
            ("Authenticated Users", "S-1-5-11"),
            ("Administrators", "S-1-5-32-544"),
            ("SYSTEM", "S-1-5-18"),
        ] {
            assert_eq!(
                effective_rights_for(&path, sid).expect("权限"),
                0,
                "{name} 不应对 master.key 有任何权限"
            );
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file_mode = fs::metadata(env.master_path())
            .expect("元数据")
            .permissions()
            .mode();
        let dir_mode = fs::metadata(&env.key_dir)
            .expect("元数据")
            .permissions()
            .mode();
        assert_eq!(file_mode & 0o777, 0o600);
        assert_eq!(dir_mode & 0o777, 0o700);
    }
}

#[test]
fn sec_002_loosened_permissions_are_rejected_with_a_fix_hint() {
    let env = Env::new();
    create_master_key(&env.key_dir).expect("创建主密钥");
    assert!(load_master_key(&env.key_dir).is_ok());

    #[cfg(windows)]
    let expected_code = {
        let me = clairmap_platform::win::current_user_sid()
            .expect("当前用户 SID")
            .to_sid_string()
            .expect("SID 文本");
        // 给 Everyone 加上读权限。
        clairmap_platform::win::set_dacl_from_sddl(
            &env.master_path(),
            &format!("D:P(A;;FA;;;{me})(A;;FR;;;WD)"),
        )
        .expect("放宽权限");
        "ACL_EXTRA_ACE"
    };
    #[cfg(unix)]
    let expected_code = {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(env.master_path(), fs::Permissions::from_mode(0o644))
            .expect("放宽权限");
        "MODE_TOO_OPEN"
    };

    let error = load_master_key(&env.key_dir).expect_err("权限被放宽必须拒绝读取");
    match &error {
        KeyError::Permission { path, codes, fix } => {
            assert_eq!(path, &env.key_dir);
            assert!(codes.contains(&expected_code), "{codes:?}");
            assert!(fix.is_some(), "必须附修复建议");
        }
        other => panic!("预期权限错误，实际是 {other:?}"),
    }
    let text = error.to_string();
    assert!(text.contains(expected_code), "{text}");
    assert!(
        text.contains(env.key_dir.to_string_lossy().as_ref()),
        "{text}"
    );
}

#[test]
fn sec_002_only_error_level_permission_findings_reject_warnings_pass_through() {
    // ADR-0026：Error 表示保护目标未达成，拒绝；Warning 表示需要人工判断，读取照常进行。
    let dir = Path::new("keys");
    let warning = Finding::warning(code::ACL_OWNER_MISMATCH, "所有者不是当前用户");
    let error = Finding::error(code::ACL_EXTRA_ACE, "含其他账户").with_fix("重新收紧目录");

    let passed = gate_findings(dir, vec![warning.clone()]).expect("只有警告应放行");
    assert_eq!(
        passed,
        std::slice::from_ref(&warning),
        "警告原样交还给调用方"
    );
    assert!(gate_findings(dir, Vec::new()).expect("无发现").is_empty());

    match gate_findings(dir, vec![warning, error]).expect_err("有 Error 必须拒绝") {
        KeyError::Permission { codes, fix, .. } => {
            assert_eq!(codes, [code::ACL_EXTRA_ACE], "只列 Error 级发现");
            assert_eq!(fix.as_deref(), Some("重新收紧目录"));
        }
        other => panic!("预期权限错误，实际是 {other:?}"),
    }
}

#[test]
fn sec_002_load_with_warnings_returns_the_non_blocking_findings() {
    let env = Env::new();
    let created = create_master_key(&env.key_dir).expect("创建主密钥");
    let (loaded, warnings) = load_master_key_with_warnings(&env.key_dir).expect("读取");
    assert_eq!(loaded.secret(), created.secret());
    assert!(
        warnings
            .iter()
            .all(|finding| finding.severity == clairmap_platform::Severity::Warning),
        "{warnings:?}"
    );
}

#[cfg(unix)]
#[test]
fn sec_002_a_symlinked_master_key_is_rejected() {
    let env = Env::new();
    create_master_key(&env.key_dir).expect("创建主密钥");
    let real = env.root.path().join("elsewhere.key");
    fs::rename(env.master_path(), &real).expect("挪走");
    std::os::unix::fs::symlink(&real, env.master_path()).expect("建符号链接");
    let error = load_master_key(&env.key_dir).expect_err("符号链接必须拒绝");
    assert!(matches!(error, KeyError::Permission { .. }), "{error}");
}

// ---------------------------------------------------------------------------------------------
// 信封包裹
// ---------------------------------------------------------------------------------------------

const WRAP_KEY: [u8; 32] = [0x11; 32];
const PROJECT_A: &str = "01900000-0000-7000-8000-00000000000a";
const PROJECT_B: &str = "01900000-0000-7000-8000-00000000000b";
const KEY_ID_X: &str = "0123456789abcdef";
const KEY_ID_Y: &str = "fedcba9876543210";

fn dek_context(project: &'static str, key_id: &'static str) -> WrapContext<'static> {
    WrapContext {
        purpose: purpose::PROJECT_DEK,
        project_id: project,
        key_id,
    }
}

#[test]
fn sec_001_wrap_round_trips_and_has_the_documented_layout() {
    let secret = [0x5au8; 32];
    let context = dek_context(PROJECT_A, KEY_ID_X);
    let text = wrap_secret(&WRAP_KEY, &context, &secret).expect("包裹");
    let blob = BASE64_STANDARD.decode(&text).expect("base64");
    assert_eq!(blob.len(), 1 + 1 + 24 + 32 + 16);
    assert_eq!(&blob[..2], [0x01, 0x01], "格式版本 1、套件 std-v1");
    assert!(
        !text.contains(&BASE64_STANDARD.encode(secret)),
        "密文里不能出现明文"
    );
    let plain = unwrap_secret(&WRAP_KEY, &context, &text).expect("解包");
    assert_eq!(plain.as_slice(), secret);

    // 空明文与较长明文也能往返（设备私钥是 64 字节）。
    for len in [0usize, 1, 64, 1000] {
        let data = vec![0xa5u8; len];
        let wrapped = wrap_secret(&WRAP_KEY, &context, &data).expect("包裹");
        assert_eq!(
            unwrap_secret(&WRAP_KEY, &context, &wrapped)
                .expect("解包")
                .as_slice(),
            data
        );
    }
}

#[test]
fn sec_001_wrap_associated_data_layout_is_pinned() {
    // 独立构造：用 chacha20poly1305 直接按规范拼关联数据 `用途 ‖ 0x00 ‖ 项目 ID ‖ 0x00 ‖ 密钥 ID`，
    // 与 wrap 的输出逐字节比较；再确认解包接受这份独立构造的密文。
    let nonce = [0x09u8; 24];
    let secret = [0x77u8; 32];
    let mut aad = Vec::new();
    aad.extend_from_slice(b"project-dek");
    aad.push(0);
    aad.extend_from_slice(PROJECT_A.as_bytes());
    aad.push(0);
    aad.extend_from_slice(KEY_ID_X.as_bytes());

    let mut key = Key::default();
    key.copy_from_slice(&WRAP_KEY);
    let sealed = XChaCha20Poly1305::new(&key)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &secret,
                aad: &aad,
            },
        )
        .expect("独立加密");
    let mut blob = vec![0x01, 0x01];
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&sealed);
    let expected = BASE64_STANDARD.encode(blob);

    let context = dek_context(PROJECT_A, KEY_ID_X);
    let actual = wrap_with_nonce_for_tests(&WRAP_KEY, &context, &secret, nonce).expect("包裹");
    assert_eq!(actual, expected);
    assert_eq!(
        unwrap_secret(&WRAP_KEY, &context, &expected)
            .expect("解包")
            .as_slice(),
        secret
    );

    // 不属于项目的对象：项目 ID 为空串，边界仍然是两个 0x00。
    let client = WrapContext {
        purpose: purpose::CLIENT_KEYS,
        project_id: "",
        key_id: KEY_ID_X,
    };
    let mut aad = b"client-keys".to_vec();
    aad.extend_from_slice(&[0, 0]);
    aad.extend_from_slice(KEY_ID_X.as_bytes());
    let sealed = XChaCha20Poly1305::new(&key)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &secret,
                aad: &aad,
            },
        )
        .expect("独立加密");
    let mut blob = vec![0x01, 0x01];
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&sealed);
    assert_eq!(
        wrap_with_nonce_for_tests(&WRAP_KEY, &client, &secret, nonce).expect("包裹"),
        BASE64_STANDARD.encode(blob)
    );
}

/// 独立于 `wrap` 模块的包裹实现：按规范（crypto.md 3.3）拼关联数据 `用途 ‖ 0x00 ‖ 项目 ID ‖ 0x00 ‖ 密钥 ID`，
/// 直接用 chacha20poly1305 加密，序列化为 `base64(0x01 ‖ 0x01 ‖ nonce ‖ 密文)`。用途以字面量传入。
fn independent_wrap(
    wrap_key: &[u8; 32],
    purpose_literal: &str,
    project_id: &str,
    key_id: &str,
    nonce: [u8; 24],
    secret: &[u8],
) -> String {
    let mut aad = purpose_literal.as_bytes().to_vec();
    aad.push(0);
    aad.extend_from_slice(project_id.as_bytes());
    aad.push(0);
    aad.extend_from_slice(key_id.as_bytes());
    let mut key = Key::default();
    key.copy_from_slice(wrap_key);
    let sealed = XChaCha20Poly1305::new(&key)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: secret,
                aad: &aad,
            },
        )
        .expect("独立加密");
    let mut blob = vec![0x01, 0x01];
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&sealed);
    BASE64_STANDARD.encode(blob)
}

#[test]
fn sec_001_wrap_purpose_strings_are_pinned_to_their_literal_values() {
    // 用途字符串进入关联数据，是磁盘格式的一部分：改任何一个，此前写下的文件都无法解包（crypto.md 3.2、3.3）。
    // 常量值与独立构造里的字面量都在这里写死，不经过常量自己解包自己。
    assert_eq!(purpose::CLIENT_KEYS, "client-keys");
    assert_eq!(purpose::PROJECT_DEK, "project-dek");
    assert_eq!(purpose::PROJECT_ID_KEY, "project-id-key");

    let nonce = [0x0au8; 24];
    let secret = [0x77u8; 32];
    for (constant, literal, project) in [
        (purpose::CLIENT_KEYS, "client-keys", ""),
        (purpose::PROJECT_DEK, "project-dek", PROJECT_A),
        (purpose::PROJECT_ID_KEY, "project-id-key", PROJECT_A),
    ] {
        let context = WrapContext {
            purpose: constant,
            project_id: project,
            key_id: KEY_ID_X,
        };
        let expected = independent_wrap(&WRAP_KEY, literal, project, KEY_ID_X, nonce, &secret);
        assert_eq!(
            wrap_with_nonce_for_tests(&WRAP_KEY, &context, &secret, nonce).expect("包裹"),
            expected,
            "{literal}"
        );
        assert_eq!(
            unwrap_secret(&WRAP_KEY, &context, &expected)
                .expect("解包独立构造的密文")
                .as_slice(),
            secret
        );
    }
}

#[test]
fn sec_001_a_project_key_file_built_independently_opens_and_pins_the_whole_format() {
    // 固定的 MK、DEK、项目 ID 密钥与 nonce，包裹与 HKDF 都不经过被测代码：
    // 字段名、用途字符串、关联数据、HKDF 标签任何一处改动，既有的 project.key 就打不开，这里会失败。
    let env = Env::new();
    let (mk, dek, id_key) = ([0x21u8; 32], [0x22u8; 32], [0x23u8; 32]);
    let mk_id = key_id_of(&mk);
    let dek_id = key_id_of(&dek);

    clairmap_platform::ensure_private_dir(&env.key_dir).expect("建私有目录");
    let mut file = clairmap_platform::create_private_file(&env.master_path())
        .expect("创建 master.key")
        .file;
    let master_json = json!({
        "format": "clairmap-key-file",
        "version": 1,
        "key_id": mk_id,
        "suite": "std-v1",
        "protection": "none",
        "created_at": "2026-11-30T00:00:00.000Z",
        "master_key": BASE64_STANDARD.encode(mk),
    });
    std::io::Write::write_all(&mut file, master_json.to_string().as_bytes())
        .expect("写 master.key");
    drop(file);
    let master = load_master_key(&env.key_dir).expect("读取主密钥");
    assert_eq!(master.key_id(), mk_id);

    let project_json = json!({
        "format": "clairmap-project-key",
        "version": 1,
        "project_id": PROJECT_A,
        "suite": "std-v1",
        "master_key_id": mk_id,
        "dek_id": dek_id,
        "wrapped_dek": independent_wrap(&mk, "project-dek", PROJECT_A, &mk_id, [1u8; 24], &dek),
        "wrapped_id_key": independent_wrap(&dek, "project-id-key", PROJECT_A, &dek_id, [2u8; 24], &id_key),
        "database": { "engine": "sqlcipher", "major": 4 },
        "created_at": "2026-11-30T00:00:00.000Z",
    });
    let dir = env.project_dir(PROJECT_A);
    fs::create_dir_all(&dir).expect("建项目目录");
    fs::write(dir.join(PROJECT_KEY_FILE), project_json.to_string()).expect("写 project.key");

    let keys = open_project_keys(&master, &dir, PROJECT_A).expect("打开独立构造的 project.key");
    assert_eq!(keys.dek_for_tests(), &dek);
    assert_eq!(keys.dek_id(), dek_id);
    assert_eq!(keys.id_key().as_slice(), id_key);
    assert_eq!(keys.object_key(), hkdf_sha256(&dek, b"clairmap/v1/object"));
    assert_eq!(keys.db_key(), hkdf_sha256(&dek, b"clairmap/v1/project-db"));
    assert_eq!(keys.index_key(), hkdf_sha256(&dek, b"clairmap/v1/index"));
}

#[test]
fn sec_001_every_wrap_uses_a_fresh_nonce() {
    let context = dek_context(PROJECT_A, KEY_ID_X);
    let a = wrap_secret(&WRAP_KEY, &context, &[1u8; 32]).expect("包裹");
    let b = wrap_secret(&WRAP_KEY, &context, &[1u8; 32]).expect("包裹");
    assert_ne!(a, b, "相同输入两次包裹的密文不同");
    let nonce = |text: &str| BASE64_STANDARD.decode(text).expect("base64")[2..26].to_vec();
    assert_ne!(nonce(&a), nonce(&b));
}

#[test]
fn sec_001_unwrap_rejects_every_kind_of_mismatch_with_one_identical_error() {
    let context = dek_context(PROJECT_A, KEY_ID_X);
    let text = wrap_secret(&WRAP_KEY, &context, &[0x5au8; 32]).expect("包裹");
    let raw = BASE64_STANDARD.decode(&text).expect("base64");

    let reference = unwrap_secret(&[0x12; 32], &context, &text).expect_err("错误密钥");
    assert!(matches!(reference, KeyError::Integrity { path: None }));
    let reference_text = reference.to_string();
    let reference_debug = format!("{reference:?}");

    let mut failures: Vec<(String, KeyError)> = Vec::new();
    let mut record = |what: String, result: Result<_, KeyError>| match result {
        Err(error) => failures.push((what, error)),
        Ok(_) => panic!("{what} 应当失败"),
    };

    record(
        "错误密钥".into(),
        unwrap_secret(&[0x12; 32], &context, &text),
    );
    record(
        "换用途".into(),
        unwrap_secret(
            &WRAP_KEY,
            &WrapContext {
                purpose: purpose::CLIENT_KEYS,
                ..context
            },
            &text,
        ),
    );
    record(
        "换项目 ID".into(),
        unwrap_secret(&WRAP_KEY, &dek_context(PROJECT_B, KEY_ID_X), &text),
    );
    record(
        "项目 ID 置空".into(),
        unwrap_secret(&WRAP_KEY, &dek_context("", KEY_ID_X), &text),
    );
    record(
        "换密钥 ID".into(),
        unwrap_secret(&WRAP_KEY, &dek_context(PROJECT_A, KEY_ID_Y), &text),
    );
    // 篡改任一字节（含头部的版本与套件字节、nonce、密文、标签）。
    for index in 0..raw.len() {
        let mut copy = raw.clone();
        copy[index] ^= 0x01;
        record(
            format!("篡改第 {index} 字节"),
            unwrap_secret(&WRAP_KEY, &context, &BASE64_STANDARD.encode(copy)),
        );
    }
    // 截断到任意长度（含空）与追加字节。
    for length in 0..raw.len() {
        record(
            format!("截断到 {length} 字节"),
            unwrap_secret(&WRAP_KEY, &context, &BASE64_STANDARD.encode(&raw[..length])),
        );
    }
    let mut longer = raw.clone();
    longer.push(0);
    record(
        "追加一个字节".into(),
        unwrap_secret(&WRAP_KEY, &context, &BASE64_STANDARD.encode(longer)),
    );
    // 不是合法的 base64。
    for bad in ["", "!!!!", "AQE", &text[..text.len() - 1], " ", "AQE=\n"] {
        record(
            format!("非法文本 {bad:?}"),
            unwrap_secret(&WRAP_KEY, &context, bad),
        );
    }
    let with_newline = format!("{text}\n");
    record(
        "末尾换行".into(),
        unwrap_secret(&WRAP_KEY, &context, &with_newline),
    );

    assert!(failures.len() > 150, "覆盖面：{}", failures.len());
    for (what, error) in &failures {
        assert!(
            matches!(error, KeyError::Integrity { path: None }),
            "{what}：{error:?}"
        );
        assert_eq!(error.to_string(), reference_text, "{what}");
        assert_eq!(format!("{error:?}"), reference_debug, "{what}");
    }
}

// ---------------------------------------------------------------------------------------------
// 客户端记录 client.json
// ---------------------------------------------------------------------------------------------

fn client_env() -> (Env, MasterKey, ClientIdentity) {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let identity = create_client(&env.data_dir, &master).expect("创建客户端");
    (env, master, identity)
}

#[test]
fn plt_006_client_identity_round_trips_through_client_json() {
    let (env, master, created) = client_env();
    let loaded = load_client(&env.data_dir, &master).expect("读取客户端");
    assert_eq!(loaded.client_id(), created.client_id());
    assert_eq!(loaded.created_at(), created.created_at());
    assert_eq!(loaded.fingerprint(), created.fingerprint());
    assert_eq!(loaded.signing_public_key(), created.signing_public_key());
    assert_eq!(
        loaded.agreement_public_key(),
        created.agreement_public_key()
    );
    assert_eq!(
        loaded.private_key_bytes_for_tests().as_slice(),
        created.private_key_bytes_for_tests().as_slice()
    );
    // 读出来的身份与创建时的身份签名一致（Ed25519 是确定性签名）。
    assert_eq!(loaded.sign(b"msg"), created.sign(b"msg"));
}

#[test]
fn plt_006_client_record_follows_the_contract_layout() {
    let (env, master, identity) = client_env();
    let text = fs::read_to_string(env.client_path()).expect("读文件");
    assert!(text.ends_with('\n'));
    let json: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(json["format"], "clairmap-client-record");
    assert_eq!(json["version"], 1);
    assert_eq!(json["suite"], "std-v1");
    assert_eq!(json.as_object().expect("对象").len(), 9, "{json}");
    assert!(ids::is_uuid_v7(json["client_id"].as_str().expect("字符串")));
    assert!(is_rfc3339_utc_millis(
        json["created_at"].as_str().expect("字符串")
    ));

    let signing = BASE64_STANDARD
        .decode(json["signing_public_key"].as_str().expect("字符串"))
        .expect("base64");
    assert_eq!(signing, identity.signing_public_key());
    assert_eq!(
        BASE64_STANDARD
            .decode(json["agreement_public_key"].as_str().expect("字符串"))
            .expect("base64"),
        identity.agreement_public_key()
    );
    // 指纹 = 签名公钥的 SHA-256，用独立的 sha2 调用核对。
    assert_eq!(
        json["fingerprint"],
        hex_encode(&Sha256::digest(&signing)),
        "指纹是签名公钥的 SHA-256"
    );
    assert_eq!(json["fingerprint"], identity.fingerprint());

    // 被包裹的私钥：64 字节明文，用途 client-keys、项目 ID 空串、密钥 ID 为 MK 的 key_id。
    let sealed = json["sealed_private_keys"].as_str().expect("字符串");
    let context = WrapContext {
        purpose: purpose::CLIENT_KEYS,
        project_id: "",
        key_id: master.key_id(),
    };
    let plain = unwrap_secret(master.secret(), &context, sealed).expect("解包");
    assert_eq!(
        plain.as_slice(),
        identity.private_key_bytes_for_tests().as_slice()
    );
    assert_eq!(plain.len(), 64);

    let typed: ClientRecord = serde_json::from_str(&text).expect("契约类型解析");
    assert_eq!(typed.client_id, identity.client_id());
}

#[test]
fn plt_006_two_fresh_initializations_get_different_identities() {
    let (_env_a, _master_a, a) = client_env();
    let (_env_b, _master_b, b) = client_env();
    assert_ne!(a.client_id(), b.client_id());
    assert_ne!(a.fingerprint(), b.fingerprint());
    assert_ne!(a.signing_public_key(), b.signing_public_key());
    assert_ne!(a.agreement_public_key(), b.agreement_public_key());
    assert!(ids::is_uuid_v7(a.client_id()) && ids::is_uuid_v7(b.client_id()));
    assert_ne!(
        a.signing_public_key(),
        a.agreement_public_key(),
        "两对密钥相互独立"
    );
}

#[test]
fn plt_006_client_creation_never_overwrites_an_existing_record() {
    let (env, master, identity) = client_env();
    let before = fs::read(env.client_path()).expect("读文件");
    let error = create_client(&env.data_dir, &master).expect_err("第二次必须失败");
    assert!(matches!(error, KeyError::AlreadyExists { .. }), "{error}");
    assert_eq!(fs::read(env.client_path()).expect("读文件"), before);
    assert_eq!(
        load_client(&env.data_dir, &master)
            .expect("读取")
            .client_id(),
        identity.client_id()
    );
    let names: Vec<_> = fs::read_dir(&env.data_dir)
        .expect("列目录")
        .map(|entry| entry.expect("目录项").file_name())
        .collect();
    assert_eq!(names, [CLIENT_RECORD_FILE], "不得留下临时文件");
}

#[test]
fn plt_006_client_creation_makes_the_data_dir_when_missing() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let nested = env.root.path().join("x").join("y").join("data");
    let identity = create_client(&nested, &master).expect("创建客户端");
    assert_eq!(
        load_client(&nested, &master).expect("读取").client_id(),
        identity.client_id()
    );
}

#[test]
fn plt_006_missing_client_record_is_reported_with_a_hint() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    fs::create_dir_all(&env.data_dir).expect("建目录");
    let error = load_client(&env.data_dir, &master).expect_err("文件不存在");
    match &error {
        KeyError::NotFound { path, what, hint } => {
            assert_eq!(path, &env.client_path());
            assert_eq!(*what, "客户端记录");
            assert!(hint.contains("备份"), "{hint}");
        }
        other => panic!("预期“不存在”，实际是 {other:?}"),
    }
}

#[test]
fn plt_006_signatures_verify_only_for_the_right_key_and_message() {
    let (_env_a, _master_a, a) = client_env();
    let (_env_b, _master_b, b) = client_env();
    let message = b"audit checkpoint 42";
    let signature = a.sign(message);
    assert!(verify_signature(
        &a.signing_public_key(),
        message,
        &signature
    ));
    assert!(!verify_signature(
        &b.signing_public_key(),
        message,
        &signature
    ));
    assert!(!verify_signature(
        &a.signing_public_key(),
        b"audit checkpoint 43",
        &signature
    ));
    let mut flipped = signature;
    flipped[10] ^= 1;
    assert!(!verify_signature(
        &a.signing_public_key(),
        message,
        &flipped
    ));
    // 空消息可签；非法公钥（不在曲线上的编码）不 panic，直接判不通过。
    assert!(verify_signature(&a.signing_public_key(), b"", &a.sign(b"")));
    assert!(!verify_signature(&[0xff; 32], message, &signature));
    assert!(!verify_signature(&[0; 32], message, &signature));
    // Ed25519 是确定性签名。
    assert_eq!(a.sign(message), signature);
}

#[test]
fn plt_006_agreement_keys_derive_the_same_shared_secret_on_both_sides() {
    let (_env_a, _master_a, a) = client_env();
    let (_env_b, _master_b, b) = client_env();
    let ab = a.agree(&b.agreement_public_key()).expect("a 与 b 协商");
    let ba = b.agree(&a.agreement_public_key()).expect("b 与 a 协商");
    assert_eq!(ab, ba);
    assert_ne!(ab.as_slice(), [0u8; 32]);
    // 低阶点（全零公钥）得到全零共享秘密：拒绝。
    assert!(a.agree(&[0u8; 32]).is_none());
}

#[test]
fn plt_006_tampered_client_records_are_detected() {
    let (env, master, identity) = client_env();
    let (other_env, _other_master, other) = client_env();
    let original = fs::read(env.client_path()).expect("读文件");
    let other_signing = BASE64_STANDARD.encode(other.signing_public_key());
    let other_agreement = BASE64_STANDARD.encode(other.agreement_public_key());

    let check = |what: &str, edit: &dyn Fn(&mut Value)| -> KeyError {
        fs::write(env.client_path(), &original).expect("还原");
        tamper_json(&env.client_path(), |json| edit(json));
        let error = load_client(&env.data_dir, &master).expect_err(what);
        fs::write(env.client_path(), &original).expect("还原");
        assert!(
            load_client(&env.data_dir, &master).is_ok(),
            "还原后应能读取"
        );
        error
    };

    // 只换签名公钥：指纹对不上。
    let error = check("换签名公钥", &|json| {
        json["signing_public_key"] = json!(other_signing)
    });
    assert!(format_reason(&error).contains("fingerprint"), "{error}");
    // 签名公钥与指纹一起换成别人的（自洽但与私钥对不上）：完整性错误。
    let other_fingerprint = other.fingerprint().to_string();
    let error = check("公钥与指纹一起换", &|json| {
        json["signing_public_key"] = json!(other_signing);
        json["fingerprint"] = json!(other_fingerprint);
    });
    assert!(is_integrity(&error), "{error}");
    // 换协商公钥。
    let error = check("换协商公钥", &|json| {
        json["agreement_public_key"] = json!(other_agreement)
    });
    assert!(is_integrity(&error), "{error}");
    // 改指纹的一个字符。
    let mut changed = identity.fingerprint().to_string();
    changed.replace_range(0..1, if changed.starts_with('0') { "1" } else { "0" });
    let error = check("改指纹", &|json| json["fingerprint"] = json!(changed));
    assert!(format_reason(&error).contains("fingerprint"), "{error}");
    // 密文被改。
    let error = check("改密文", &|json| {
        let sealed = json["sealed_private_keys"]
            .as_str()
            .expect("字符串")
            .to_string();
        let mut raw = BASE64_STANDARD.decode(sealed).expect("base64");
        let last = raw.len() - 1;
        raw[last] ^= 1;
        json["sealed_private_keys"] = json!(BASE64_STANDARD.encode(raw));
    });
    assert!(is_integrity(&error), "{error}");
    // 密文换成别的客户端的（同样合法，但属于另一把主密钥）。
    let other_sealed = {
        let text = fs::read_to_string(other_env.client_path()).expect("读文件");
        let json: Value = serde_json::from_str(&text).expect("JSON");
        json["sealed_private_keys"]
            .as_str()
            .expect("字符串")
            .to_string()
    };
    let error = check("换密文", &|json| {
        json["sealed_private_keys"] = json!(other_sealed)
    });
    assert!(is_integrity(&error), "{error}");
    // 客户端 ID 不是 UUIDv7。
    for bad in [
        "not-a-uuid",
        "123e4567-e89b-42d3-a456-426614174000",
        "01900000-0000-7000-8000-00000000000A",
        "",
    ] {
        let error = check("坏的 client_id", &|json| json["client_id"] = json!(bad));
        assert!(
            format_reason(&error).contains("client_id"),
            "{bad:?}：{error}"
        );
    }
    // 公钥不是合法的 base64 或不是 32 字节。
    let error = check("公钥非法", &|json| {
        json["signing_public_key"] = json!("###")
    });
    assert!(matches!(error, KeyError::Format { .. }), "{error}");
    let error = check("公钥太短", &|json| {
        json["agreement_public_key"] = json!(BASE64_STANDARD.encode([1u8; 31]));
    });
    assert!(format_reason(&error).contains("32 字节"), "{error}");
    // 版本、套件、格式、多余字段。
    let error = check("版本", &|json| json["version"] = json!(2));
    assert_unsupported(&error, "文件版本", "2");
    let error = check("套件", &|json| json["suite"] = json!("gm-v1"));
    assert_unsupported(&error, "算法套件", "gm-v1");
    let error = check("格式", &|json| {
        json["format"] = json!("clairmap-key-file")
    });
    assert!(format_reason(&error).contains("format"), "{error}");
    let error = check("多余字段", &|json| json["extra"] = json!(1));
    assert!(matches!(error, KeyError::Format { .. }), "{error}");
}

#[test]
fn plt_006_client_record_cannot_be_opened_with_another_master_key() {
    let (env, _master, _identity) = client_env();
    let other_env = Env::new();
    let other_master = create_master_key(&other_env.key_dir).expect("另一把主密钥");
    let error = load_client(&env.data_dir, &other_master).expect_err("主密钥不对");
    assert!(is_integrity(&error), "{error}");
    match &error {
        KeyError::Integrity { path } => {
            assert_eq!(path.as_deref(), Some(env.client_path().as_path()))
        }
        other => panic!("{other:?}"),
    }
    assert!(error.to_string().contains(CLIENT_RECORD_FILE), "{error}");
}

#[test]
fn plt_006_client_record_file_is_private_to_the_current_user() {
    let (env, _master, _identity) = client_env();
    #[cfg(windows)]
    {
        use clairmap_platform::win::effective_rights_for;
        let path = env.client_path();
        for sid in ["S-1-1-0", "S-1-5-32-545", "S-1-5-11"] {
            assert_eq!(effective_rights_for(&path, sid).expect("权限"), 0, "{sid}");
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(env.client_path())
            .expect("元数据")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    #[cfg(not(any(windows, unix)))]
    let _ = env;
}

// ---------------------------------------------------------------------------------------------
// 项目密钥文件 project.key
// ---------------------------------------------------------------------------------------------

fn project_env() -> (Env, MasterKey, String, ProjectKeys) {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let project_id = new_project_id();
    let keys = create_project_keys(&master, &env.project_dir(&project_id), &project_id)
        .expect("创建项目密钥");
    (env, master, project_id, keys)
}

#[test]
fn sec_001_project_keys_round_trip_through_project_key() {
    let (env, master, project_id, created) = project_env();
    let opened = open_project_keys(&master, &env.project_dir(&project_id), &project_id)
        .expect("打开项目密钥");
    assert_eq!(opened.project_id(), project_id);
    assert_eq!(opened.dek_id(), created.dek_id());
    assert_eq!(opened.dek_for_tests(), created.dek_for_tests());
    assert_eq!(opened.db_key(), created.db_key());
    assert_eq!(opened.object_key(), created.object_key());
    assert_eq!(opened.index_key(), created.index_key());
    assert_eq!(opened.id_key(), created.id_key());
    assert_eq!(opened.dek_id_bytes(), created.dek_id_bytes());
    assert_eq!(
        key_id_bytes(created.dek_id()),
        Some(created.dek_id_bytes()),
        "对象头部的 8 字节密钥 ID 就是 DEK 的 key_id"
    );
}

#[test]
fn sec_001_project_key_file_follows_the_documented_layout() {
    let (env, master, project_id, keys) = project_env();
    let path = env.project_dir(&project_id).join(PROJECT_KEY_FILE);
    let text = fs::read_to_string(&path).expect("读文件");
    assert!(text.ends_with('\n'));
    let json: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(json["format"], "clairmap-project-key");
    assert_eq!(json["version"], 1);
    assert_eq!(json["suite"], "std-v1");
    assert_eq!(json["project_id"], project_id);
    assert_eq!(json["master_key_id"], master.key_id());
    assert_eq!(json["dek_id"], key_id_of(keys.dek_for_tests()));
    assert_eq!(
        json["database"],
        json!({ "engine": "sqlcipher", "major": 4 })
    );
    assert!(is_rfc3339_utc_millis(
        json["created_at"].as_str().expect("字符串")
    ));
    assert_eq!(json.as_object().expect("对象").len(), 10, "{json}");

    // DEK 由 MK 包裹（项目 ID、MK 的 key_id 入关联数据）；项目 ID 密钥由 DEK 包裹（项目 ID、DEK 的 key_id 入关联数据）。
    let dek = unwrap_secret(
        master.secret(),
        &WrapContext {
            purpose: purpose::PROJECT_DEK,
            project_id: &project_id,
            key_id: master.key_id(),
        },
        json["wrapped_dek"].as_str().expect("字符串"),
    )
    .expect("解包 DEK");
    assert_eq!(dek.as_slice(), keys.dek_for_tests());
    let id_key = unwrap_secret(
        keys.dek_for_tests(),
        &WrapContext {
            purpose: purpose::PROJECT_ID_KEY,
            project_id: &project_id,
            key_id: keys.dek_id(),
        },
        json["wrapped_id_key"].as_str().expect("字符串"),
    )
    .expect("解包项目 ID 密钥");
    assert_eq!(id_key.as_slice(), keys.id_key().as_slice());

    let typed: ProjectKeyFile = serde_json::from_str(&text).expect("契约类型解析");
    assert_eq!(typed.project_id, project_id);
}

#[test]
fn sec_001_subkeys_come_from_the_dek_and_the_id_key_is_independent() {
    let (_env, _master, _project_id, keys) = project_env();
    let dek = keys.dek_for_tests();
    assert_eq!(keys.object_key(), hkdf_sha256(dek, b"clairmap/v1/object"));
    assert_eq!(keys.db_key(), hkdf_sha256(dek, b"clairmap/v1/project-db"));
    assert_eq!(keys.index_key(), hkdf_sha256(dek, b"clairmap/v1/index"));
    assert_eq!(keys.dek_id(), key_id_of(dek));

    let all: Vec<(&str, Vec<u8>)> = vec![
        ("DEK", dek.to_vec()),
        ("对象密钥", keys.object_key().to_vec()),
        ("项目库密钥", keys.db_key().to_vec()),
        ("索引密钥", keys.index_key().to_vec()),
        ("项目 ID 密钥", keys.id_key().to_vec()),
    ];
    for (i, (name_a, a)) in all.iter().enumerate() {
        for (name_b, b) in &all[i + 1..] {
            assert_ne!(a, b, "{name_a} 与 {name_b} 必须不同");
        }
    }
    // 项目 ID 密钥不是 DEK 派生的：它是独立的随机数，DEK 轮换时可以保持不变（SEC-010）。
    for label in [label::OBJECT, label::PROJECT_DB, label::INDEX] {
        assert_ne!(keys.id_key(), derive_subkey(dek, label));
    }
}

#[test]
fn sec_001_different_projects_get_different_keys() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let a_id = new_project_id();
    let b_id = new_project_id();
    let a = create_project_keys(&master, &env.project_dir(&a_id), &a_id).expect("a");
    let b = create_project_keys(&master, &env.project_dir(&b_id), &b_id).expect("b");
    assert_ne!(a.dek_for_tests(), b.dek_for_tests());
    assert_ne!(a.dek_id(), b.dek_id());
    assert_ne!(a.db_key(), b.db_key());
    assert_ne!(a.object_key(), b.object_key());
    assert_ne!(a.index_key(), b.index_key());
    assert_ne!(a.id_key(), b.id_key());
}

#[test]
fn sec_001_a_project_cannot_be_opened_with_another_master_key() {
    let (env, master, project_id, _keys) = project_env();
    let other_env = Env::new();
    let other = create_master_key(&other_env.key_dir).expect("另一把主密钥");
    let dir = env.project_dir(&project_id);

    let error = open_project_keys(&other, &dir, &project_id).expect_err("主密钥不对");
    match &error {
        KeyError::WrongMasterKey {
            path,
            file_key_id,
            current_key_id,
        } => {
            assert_eq!(path, &dir.join(PROJECT_KEY_FILE));
            assert_eq!(file_key_id, master.key_id());
            assert_eq!(current_key_id, other.key_id());
        }
        other => panic!("预期 WrongMasterKey，实际是 {other:?}"),
    }
    let text = error.to_string();
    assert!(text.contains("另一个主密钥"), "{text}");
    assert!(
        text.contains(master.key_id()) && text.contains(other.key_id()),
        "{text}"
    );
    assert!(text.contains(PROJECT_KEY_FILE), "{text}");
}

#[test]
fn sec_001_project_key_file_cannot_be_moved_to_another_project() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let a_id = new_project_id();
    let b_id = new_project_id();
    create_project_keys(&master, &env.project_dir(&a_id), &a_id).expect("a");
    let b_keys = create_project_keys(&master, &env.project_dir(&b_id), &b_id).expect("b");

    // 把 A 的 project.key 复制到 B 的目录（先移走 B 自己的）。
    let a_file = env.project_dir(&a_id).join(PROJECT_KEY_FILE);
    let b_file = env.project_dir(&b_id).join(PROJECT_KEY_FILE);
    let b_original = fs::read(&b_file).expect("读文件");
    fs::remove_file(&b_file).expect("删除");
    fs::copy(&a_file, &b_file).expect("复制");

    // 1) 文件里记录的项目 ID 是 A：按 B 打开，项目不一致。
    let error = open_project_keys(&master, &env.project_dir(&b_id), &b_id).expect_err("项目不一致");
    assert!(matches!(error, KeyError::ProjectMismatch { .. }), "{error}");
    assert!(error.to_string().contains("项目"), "{error}");

    // 2) 把文件里的项目 ID 也改成 B：关联数据里的项目 ID 仍是 A，解包失败。
    tamper_json(&b_file, |json| json["project_id"] = json!(b_id));
    let error = open_project_keys(&master, &env.project_dir(&b_id), &b_id).expect_err("完整性");
    assert!(is_integrity(&error), "{error}");

    // 3) 只把 A 的 wrapped_dek 塞进 B 自己的文件：同样失败。
    fs::write(&b_file, &b_original).expect("还原");
    let a_json: Value = serde_json::from_slice(&fs::read(&a_file).expect("读文件")).expect("JSON");
    tamper_json(&b_file, |json| {
        json["wrapped_dek"] = a_json["wrapped_dek"].clone()
    });
    let error = open_project_keys(&master, &env.project_dir(&b_id), &b_id).expect_err("完整性");
    assert!(is_integrity(&error), "{error}");

    // 还原后 B 仍然正常。
    fs::write(&b_file, &b_original).expect("还原");
    let reopened = open_project_keys(&master, &env.project_dir(&b_id), &b_id).expect("打开");
    assert_eq!(reopened.dek_for_tests(), b_keys.dek_for_tests());
}

#[test]
fn sec_001_tampered_project_key_files_are_detected() {
    let (env, master, project_id, _keys) = project_env();
    let dir = env.project_dir(&project_id);
    let file = dir.join(PROJECT_KEY_FILE);
    let original = fs::read(&file).expect("读文件");
    let flip = |text: &str| -> Value {
        let mut raw = BASE64_STANDARD.decode(text).expect("base64");
        let last = raw.len() - 1;
        raw[last] ^= 1;
        json!(BASE64_STANDARD.encode(raw))
    };

    let check = |what: &str, edit: &dyn Fn(&mut Value)| -> KeyError {
        fs::write(&file, &original).expect("还原");
        tamper_json(&file, |json| edit(json));
        let error = open_project_keys(&master, &dir, &project_id).expect_err(what);
        fs::write(&file, &original).expect("还原");
        assert!(
            open_project_keys(&master, &dir, &project_id).is_ok(),
            "还原后应能打开"
        );
        error
    };

    let error = check("DEK 密文被改", &|json| {
        json["wrapped_dek"] = flip(json["wrapped_dek"].as_str().expect("字符串"));
    });
    assert!(is_integrity(&error), "{error}");
    let error = check("ID 密钥密文被改", &|json| {
        json["wrapped_id_key"] = flip(json["wrapped_id_key"].as_str().expect("字符串"));
    });
    assert!(is_integrity(&error), "{error}");
    let error = check("两段密文对调", &|json| {
        let dek = json["wrapped_dek"].clone();
        json["wrapped_dek"] = json["wrapped_id_key"].clone();
        json["wrapped_id_key"] = dek;
    });
    assert!(is_integrity(&error), "{error}");
    let error = check("dek_id 被改（形状合法）", &|json| {
        json["dek_id"] = json!("0000000000000000")
    });
    assert!(is_integrity(&error), "{error}");
    let error = check("记录的项目 ID 被改", &|json| {
        json["project_id"] = json!(PROJECT_B)
    });
    assert!(matches!(error, KeyError::ProjectMismatch { .. }), "{error}");
    let error = check("master_key_id 被改（形状合法）", &|json| {
        json["master_key_id"] = json!("0000000000000000");
    });
    assert!(matches!(error, KeyError::WrongMasterKey { .. }), "{error}");
    let error = check("master_key_id 形状不对", &|json| {
        json["master_key_id"] = json!("XYZ")
    });
    assert!(matches!(error, KeyError::Format { .. }), "{error}");
    let error = check("dek_id 形状不对", &|json| {
        json["dek_id"] = json!("ABCDEF0123456789")
    });
    assert!(matches!(error, KeyError::Format { .. }), "{error}");
    let error = check("版本", &|json| json["version"] = json!(2));
    assert_unsupported(&error, "文件版本", "2");
    let error = check("套件", &|json| json["suite"] = json!("gm-v1"));
    assert_unsupported(&error, "算法套件", "gm-v1");
    let error = check("数据库主版本", &|json| {
        json["database"]["major"] = json!(5)
    });
    assert_unsupported(&error, "数据库引擎主版本", "5");
    let error = check("数据库引擎", &|json| {
        json["database"]["engine"] = json!("other")
    });
    assert!(matches!(error, KeyError::Format { .. }), "{error}");
    let error = check("格式", &|json| {
        json["format"] = json!("clairmap-key-file")
    });
    assert!(format_reason(&error).contains("format"), "{error}");
    let error = check("多余字段", &|json| json["extra"] = json!(1));
    assert!(matches!(error, KeyError::Format { .. }), "{error}");
}

#[test]
fn sec_001_project_key_creation_never_overwrites_and_validates_the_project_id() {
    let (env, master, project_id, keys) = project_env();
    let dir = env.project_dir(&project_id);
    let file = dir.join(PROJECT_KEY_FILE);
    let before = fs::read(&file).expect("读文件");

    let error = create_project_keys(&master, &dir, &project_id).expect_err("第二次必须失败");
    assert!(matches!(error, KeyError::AlreadyExists { .. }), "{error}");
    assert_eq!(fs::read(&file).expect("读文件"), before);
    let names: Vec<_> = fs::read_dir(&dir)
        .expect("列目录")
        .map(|entry| entry.expect("目录项").file_name())
        .collect();
    assert_eq!(names, [PROJECT_KEY_FILE], "不得留下临时文件");
    assert_eq!(
        open_project_keys(&master, &dir, &project_id)
            .expect("打开")
            .dek_for_tests(),
        keys.dek_for_tests()
    );

    // 项目 ID 必须是 UUIDv7：创建与打开都校验。
    let other_dir = env.project_dir("whatever");
    for bad in ["", "not-a-uuid", "123e4567-e89b-42d3-a456-426614174000"] {
        assert!(matches!(
            create_project_keys(&master, &other_dir, bad).expect_err("非法项目 ID"),
            KeyError::Format { .. }
        ));
        assert!(matches!(
            open_project_keys(&master, &dir, bad).expect_err("非法项目 ID"),
            KeyError::Format { .. }
        ));
    }
    assert!(!other_dir.exists(), "非法项目 ID 不应创建目录");
}

#[test]
fn sec_001_missing_project_key_file_is_reported_with_a_hint() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let project_id = new_project_id();
    let dir = env.project_dir(&project_id);
    fs::create_dir_all(&dir).expect("建目录");
    let error = open_project_keys(&master, &dir, &project_id).expect_err("文件不存在");
    match &error {
        KeyError::NotFound { path, what, hint } => {
            assert_eq!(path, &dir.join(PROJECT_KEY_FILE));
            assert_eq!(*what, "项目密钥文件");
            assert!(hint.contains("备份"), "{hint}");
        }
        other => panic!("预期“不存在”，实际是 {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// 秘密不外泄（红线 1：SEC-006、LOG-004）
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_006_errors_and_debug_output_never_contain_key_material() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let identity = create_client(&env.data_dir, &master).expect("创建客户端");
    let project_id = new_project_id();
    let dir = env.project_dir(&project_id);
    let keys = create_project_keys(&master, &dir, &project_id).expect("创建项目密钥");

    let private = identity.private_key_bytes_for_tests();
    let mut secrets: Vec<(String, Vec<u8>)> = vec![
        ("MK".into(), master.secret().to_vec()),
        ("全局库密钥".into(), master.global_db_key().to_vec()),
        ("DEK".into(), keys.dek_for_tests().to_vec()),
        ("项目 ID 密钥".into(), keys.id_key().to_vec()),
        ("项目库密钥".into(), keys.db_key().to_vec()),
        ("对象密钥".into(), keys.object_key().to_vec()),
        ("索引密钥".into(), keys.index_key().to_vec()),
        ("Ed25519 种子".into(), private[..32].to_vec()),
        ("X25519 私钥".into(), private[32..].to_vec()),
    ];

    // 各种失败：每个都收集下来，检查 Display 与 Debug。
    let mut errors: Vec<KeyError> = vec![
        create_master_key(&env.key_dir).expect_err("已存在"),
        load_master_key(&env.root.path().join("missing")).expect_err("不存在"),
        create_client(&env.data_dir, &master).expect_err("已存在"),
        create_project_keys(&master, &dir, &project_id).expect_err("已存在"),
        open_project_keys(&master, &dir, &new_project_id()).expect_err("项目不一致"),
        unwrap_secret(
            master.secret(),
            &dek_context(PROJECT_A, KEY_ID_X),
            &BASE64_STANDARD.encode([1u8; 80]),
        )
        .expect_err("完整性"),
    ];

    let other_env = Env::new();
    let other = create_master_key(&other_env.key_dir).expect("另一把主密钥");
    secrets.push(("另一把 MK".into(), other.secret().to_vec()));
    errors.push(open_project_keys(&other, &dir, &project_id).expect_err("另一把主密钥"));
    errors.push(load_client(&env.data_dir, &other).expect_err("另一把主密钥"));

    // 被篡改的 master.key 各一例。
    let tampers: Vec<fn(&mut Value)> = vec![
        |json| json["key_id"] = json!("0000000000000000"),
        |json| json["master_key"] = json!(BASE64_STANDARD.encode([9u8; 31])),
        |json| json["master_key"] = json!("%%%"),
        |json| json["suite"] = json!("gm-v1"),
        |json| json["protection"] = json!("tpm"),
        |json| json["version"] = json!(3),
        |json| json["extra"] = json!(0),
    ];
    for edit in tampers {
        let (result, original) = load_after(edit);
        errors.push(result.expect_err("必须拒绝"));
        secrets.push(("被篡改文件的原 MK".into(), original));
    }

    assert!(errors.len() >= 14);
    for error in &errors {
        assert_clean(&error.to_string(), &secrets, "错误的 Display");
        assert_clean(&format!("{error:?}"), &secrets, "错误的 Debug");
    }

    // 各类型的 Debug。
    assert_clean(&format!("{master:?}"), &secrets, "MasterKey 的 Debug");
    assert_clean(&format!("{keys:?}"), &secrets, "ProjectKeys 的 Debug");
    assert_clean(
        &format!("{identity:?}"),
        &secrets,
        "ClientIdentity 的 Debug",
    );
    assert_clean(
        &format!(
            "{:?}",
            WrapContext {
                purpose: "p",
                project_id: "",
                key_id: "k"
            }
        ),
        &secrets,
        "WrapContext 的 Debug",
    );

    // 契约类型的 Debug 遮挡被包裹的密文与主密钥（不是秘密的字段照常显示）。
    let master_file: KeyFile =
        serde_json::from_slice(&fs::read(env.master_path()).expect("读文件")).expect("解析");
    let master_debug = format!("{master_file:?}");
    assert_clean(&master_debug, &secrets, "KeyFile 的 Debug");
    assert!(!master_debug.contains(&master_file.master_key));
    let client_record: ClientRecord =
        serde_json::from_slice(&fs::read(env.client_path()).expect("读文件")).expect("解析");
    let client_debug = format!("{client_record:?}");
    assert_clean(&client_debug, &secrets, "ClientRecord 的 Debug");
    assert!(!client_debug.contains(&client_record.sealed_private_keys));
    let project_file: ProjectKeyFile =
        serde_json::from_slice(&fs::read(dir.join(PROJECT_KEY_FILE)).expect("读文件"))
            .expect("解析");
    let project_debug = format!("{project_file:?}");
    assert_clean(&project_debug, &secrets, "ProjectKeyFile 的 Debug");
    assert!(!project_debug.contains(&project_file.wrapped_dek));
    assert!(!project_debug.contains(&project_file.wrapped_id_key));
}

#[test]
fn sec_006_key_files_do_not_contain_unwrapped_secrets() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    let identity = create_client(&env.data_dir, &master).expect("创建客户端");
    let project_id = new_project_id();
    let dir = env.project_dir(&project_id);
    let keys = create_project_keys(&master, &dir, &project_id).expect("创建项目密钥");

    // 检查器自检：master.key 里确实有 MK 的 base64，扫描函数应当发现它。
    let master_text = fs::read_to_string(env.master_path()).expect("读文件");
    assert!(
        leaked(&master_text, master.secret()).is_some(),
        "扫描函数应能发现 master.key 里的 MK"
    );

    let private = identity.private_key_bytes_for_tests();
    let in_data_dir: Vec<(String, Vec<u8>)> = vec![
        ("MK".into(), master.secret().to_vec()),
        ("Ed25519 种子".into(), private[..32].to_vec()),
        ("X25519 私钥".into(), private[32..].to_vec()),
    ];
    let client_text = fs::read_to_string(env.client_path()).expect("读文件");
    assert_clean(&client_text, &in_data_dir, "client.json");

    let in_project: Vec<(String, Vec<u8>)> = vec![
        ("MK".into(), master.secret().to_vec()),
        ("DEK".into(), keys.dek_for_tests().to_vec()),
        ("项目 ID 密钥".into(), keys.id_key().to_vec()),
        ("项目库密钥".into(), keys.db_key().to_vec()),
        ("对象密钥".into(), keys.object_key().to_vec()),
        ("索引密钥".into(), keys.index_key().to_vec()),
    ];
    let project_text = fs::read_to_string(dir.join(PROJECT_KEY_FILE)).expect("读文件");
    assert_clean(&project_text, &in_project, "project.key");
    // master.key 里只有 MK，没有任何别的密钥。
    let in_master: Vec<(String, Vec<u8>)> = in_project[1..]
        .iter()
        .cloned()
        .chain(in_data_dir[1..].iter().cloned())
        .collect();
    assert_clean(&master_text, &in_master, "master.key");
}

#[test]
fn sec_006_creation_leaves_no_temporary_files_behind() {
    let env = Env::new();
    let master = create_master_key(&env.key_dir).expect("创建主密钥");
    create_client(&env.data_dir, &master).expect("创建客户端");
    let project_id = new_project_id();
    let dir = env.project_dir(&project_id);
    create_project_keys(&master, &dir, &project_id).expect("创建项目密钥");

    let listing = |path: &Path| -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(path)
            .expect("列目录")
            .map(|entry| {
                entry
                    .expect("目录项")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    };
    assert_eq!(listing(&env.key_dir), [MASTER_KEY_FILE]);
    assert_eq!(listing(&env.data_dir), [CLIENT_RECORD_FILE, "projects"]);
    assert_eq!(listing(&dir), [PROJECT_KEY_FILE]);
}

// ---------------------------------------------------------------------------------------------
// Windows 长路径
// ---------------------------------------------------------------------------------------------

/// 在 `base` 下一层层建目录，直到整条路径长度达到 `target_len`（字符数）。返回最深一层。
#[cfg(windows)]
fn nested_dir_of_len(base: &Path, target_len: usize) -> PathBuf {
    let mut dir = base.to_path_buf();
    while dir.as_os_str().len() + 1 + 40 < target_len {
        dir.push(format!("层级目录-{}", "x".repeat(34)));
    }
    let remaining = target_len.saturating_sub(dir.as_os_str().len() + 1);
    dir.push("y".repeat(remaining.max(1)));
    dir
}

#[cfg(windows)]
#[test]
fn sec_002_key_files_work_beyond_max_path_and_temp_names_do_not_add_to_the_length() {
    // 密钥目录路径超过 260 个字符：平台层的 Win32 调用要用 \?\ 形式；
    // 数据目录只有 240 多个字符：client.json 的路径在限制内，旧的长临时名（比目标长 22 个字符）会让它超限。
    let env = Env::new();
    let key_dir = nested_dir_of_len(&env.key_dir, 300);
    assert!(
        key_dir.as_os_str().len() > 260,
        "{}",
        key_dir.as_os_str().len()
    );
    let created = create_master_key(&key_dir).expect("超长路径下创建主密钥");
    assert_eq!(
        load_master_key(&key_dir).expect("读取").secret(),
        created.secret()
    );
    assert!(check_private_dir(&key_dir).expect("检查").is_ok());

    let data_dir = nested_dir_of_len(&env.data_dir, 240);
    let client_path = data_dir.join(CLIENT_RECORD_FILE);
    assert!(
        (230..=259).contains(&client_path.as_os_str().len()),
        "{}",
        client_path.as_os_str().len()
    );
    let identity = create_client(&data_dir, &created).expect("超长路径下创建客户端记录");
    assert_eq!(
        load_client(&data_dir, &created).expect("读取").client_id(),
        identity.client_id()
    );
    // 项目目录更深，project.key 同样能建能读。
    let project_id = new_project_id();
    let project_dir = data_dir.join("projects").join(&project_id);
    create_project_keys(&created, &project_dir, &project_id).expect("创建项目密钥");
    open_project_keys(&created, &project_dir, &project_id).expect("打开项目密钥");
}
