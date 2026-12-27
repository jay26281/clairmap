//! 生产构建的 worker 的端到端用例（切片 5 第二轮）：样本在 [`super::samples`] 里生成，经导入模块登记为磁盘上的文件，
//! 用生产的输入规格（按扩展名派种类）跑消费循环。测试种类的端到端在 [`super`] 里；这里跑的是真的
//! `clairmap.archive`、`clairmap.mail`、`clairmap.workbook`、`clairmap.app` 与 `clairmap.text`。

use super::samples;
use super::*;

/// 生产构建的 worker（`cargo build -p clairmap-worker` 的产物）的路径；没有设置时跳过。
pub(super) const PROD_WORKER_ENV: &str = "CLAIRMAP_TEST_PROD_WORKER_EXE";

macro_rules! need_prod_worker {
    () => {
        match std::env::var_os(PROD_WORKER_ENV)
            .map(PathBuf::from)
            .filter(|path| path.is_file())
        {
            Some(path) => path,
            None => {
                eprintln!("跳过：没有设置 {PROD_WORKER_ENV}（生产构建的 clairmap-worker 可执行文件）");
                return;
            }
        }
    };
}

/// 真实的沙箱启动（Linux：Landlock 与 seccomp）：生产构建的 worker 不接受测试用的 `unconfined` 参数，自检种类就是生产的
/// `selfcheck`。
fn production_options() -> BrokerOptions {
    options(true)
}

/// 把样本登记为磁盘上导入的文件（`/资料/<名字>`，名字带扩展名：种类由它决定），返回文档 ID（顺序同 `files`）。
/// 解析任务由登记文档的那一步入队（与导入相同）。
fn import_files<B: AsRef<[u8]>>(
    session: &crate::modules::project::ProjectSession,
    files: &[(&str, B)],
) -> Vec<String> {
    use crate::modules::ingest::{
        ContentContext, FileOrigin, ProvenanceKind, file_item_ids, prepare_bytes, record_content,
    };
    use clairmap_contracts::ingest::{DuplicatePolicy, codes};
    // 批次 ID 是固定的：这里只看文档与出处，不建批次行。
    const BATCH: &str = "0190aaaa-0000-7000-8000-0000000000e2";
    files
        .iter()
        .map(|(name, bytes)| {
            let abs = format!("/资料/{name}");
            let prepared = prepare_bytes(session, bytes.as_ref()).expect("准备");
            let ids = ids_of(session);
            let item = file_item_ids(&ids, BATCH, abs.as_bytes()).expect("ID");
            write_tx(session, |tx| {
                record_content(
                    tx,
                    &prepared,
                    &ContentContext {
                        on_duplicate: DuplicatePolicy::Append,
                        source: None,
                        kind: ProvenanceKind::File {
                            batch_id: BATCH,
                            ordinal: 0,
                            origin: FileOrigin {
                                provenance_id: &item.provenance_id,
                                method: codes::method::FILE,
                                parent_document_id: None,
                                relation: None,
                                abs_path: &abs,
                                path_raw: None,
                                rel_path: None,
                                file_name: name,
                                size: Some(prepared.size),
                                modified_ms: None,
                                created_ms: None,
                                zone_raw: None,
                                origin_url: None,
                                referrer_url: None,
                                zone_id: None,
                            },
                        },
                    },
                )
            });
            prepared.document_id
        })
        .collect()
}

/// 跑一次消费运行（生产的输入规格：根与子文件都按各自最早出处的扩展名派种类；真实的沙箱、2 个 worker）。
fn run_production(bench: &Bench) -> ParseOutcome {
    let session = &bench.project.session;
    let vault = vault_of(session);
    let ids = ids_of(session);
    let inputs = crate::modules::parse::SessionInputs::new(&session.db);
    thread::scope(|scope| {
        let mut broker = Broker::with_options(scope, production_options());
        let outcome = run_parse(
            session,
            &request(bench, None),
            &vault,
            &ids,
            &inputs,
            &mut broker,
        )
        .expect("运行");
        assert!(broker.closed, "shutdown 恰好一次");
        outcome
    })
}

/// `parent` 的直接子文件：成员名 → 文档 ID（按列出的顺序；同名取第一个）。
fn named_children(
    session: &crate::modules::project::ProjectSession,
    parent: &str,
) -> Vec<(String, String)> {
    children_of(session, parent)
        .into_iter()
        .map(|(document_id, _, _)| (location_of(session, &document_id).member_name, document_id))
        .collect()
}

#[test]
fn ext_012_grf_001_expanded_sec1_key_publishes_fingerprinted_entity() {
    let exe = need_prod_worker!();
    let bench = Bench::new(&exe, true, 2, 120);
    let session = &bench.project.session;
    // 测试样本·虚拟数据：私钥标量为 1，公钥是公开的 P-256 生成元。
    let pem = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../clairmap-worker/tests/fixtures/sec1-fixture.pem"
    ));
    let archive = samples::tar_ustar(&[("fixture.key", pem)]);
    let docs = import_files(session, &[("fixture.tar", archive)]);
    assert_eq!(run_production(&bench).counts.done, 2);
    let children = named_children(session, &docs[0]);
    let [(name, child)] = children.as_slice() else {
        panic!("归档应只展开一份资料");
    };
    assert_eq!(name, "fixture.key");

    let engine = bench.project.env.engine();
    let command = |name, params| {
        let reply = engine.run_command(name, params).expect("命令已登记");
        assert!(reply.error.is_none(), "命令失败：{name}");
        reply.data
    };
    command(
        "pipeline.run",
        serde_json::json!({"segment": ["extract", "graph"]}),
    );
    let expected = "SHA256:XNJS+wzokyQ2+vjM0QQJgbie5K1rn+niorfnGqyyfNM";
    let mentions = command(
        "mention.list",
        serde_json::json!({"doc": child, "entity_type": "private_key"}),
    );
    let [mention] = mentions["items"].as_array().unwrap().as_slice() else {
        panic!("展开件应有一条私钥提及");
    };
    assert!(mention["normalized"] == expected, "私钥提及指纹错误");
    let entities = command(
        "entity.list",
        serde_json::json!({"doc": child, "type": "private_key"}),
    );
    let [entity] = entities["items"].as_array().unwrap().as_slice() else {
        panic!("展开件应有一个可见私钥实体");
    };
    assert!(entity["normalized"] == expected, "私钥实体指纹错误");
}

fn openssh_private_key_sample(keys: usize, cipher: &str, kdf: &str) -> Vec<u8> {
    use base64::Engine as _;

    fn ssh_string(value: &[u8]) -> Vec<u8> {
        let mut output = (value.len() as u32).to_be_bytes().to_vec();
        output.extend_from_slice(value);
        output
    }

    let blob = {
        let mut blob = ssh_string(b"ssh-ed25519");
        blob.extend(ssh_string(&[7; 32]));
        blob
    };
    let mut wire = b"openssh-key-v1\0".to_vec();
    wire.extend(ssh_string(cipher.as_bytes()));
    wire.extend(ssh_string(kdf.as_bytes()));
    wire.extend(ssh_string(&[]));
    wire.extend((keys as u32).to_be_bytes());
    for _ in 0..keys {
        wire.extend(ssh_string(&blob));
    }
    wire.extend(ssh_string(b"synthetic private section"));
    let encoded = base64::engine::general_purpose::STANDARD.encode(wire);
    let mut pem = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n");
    for chunk in encoded.as_bytes().chunks(70) {
        pem.push_str(std::str::from_utf8(chunk).expect("base64 是 ASCII"));
        pem.push('\n');
    }
    pem.push_str("-----END OPENSSH PRIVATE KEY-----\n");
    pem.into_bytes()
}

#[test]
fn prs_003_grf_002_openssh_encryption_properties_reach_risk_results() {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_prod_worker!();
    let bench = Bench::new(&exe, true, 2, 120);
    let files = [
        (
            "encrypted-single.pem",
            openssh_private_key_sample(1, "aes256-ctr", "bcrypt"),
        ),
        (
            "encrypted-multi.pem",
            openssh_private_key_sample(2, "aes256-ctr", "bcrypt"),
        ),
        (
            "plain-multi.pem",
            openssh_private_key_sample(2, "none", "none"),
        ),
    ];
    let docs = import_files(&bench.project.session, &files);
    assert_eq!(run_production(&bench).counts.done, 3);
    let engine = bench.project.env.engine();
    let command = |name, params| {
        let reply = engine.run_command(name, params).expect("命令已登记");
        assert!(reply.error.is_none(), "命令失败：{name}");
        reply.data
    };
    command(
        "pipeline.run",
        serde_json::json!({"segment": ["extract", "graph"]}),
    );
    command("finding.run", serde_json::json!({"all": true}));
    for (doc, expected) in docs.iter().zip(["medium", "medium", "high"]) {
        let listing = command("finding.list", serde_json::json!({"doc": doc}));
        let items = listing["items"]
            .as_array()
            .expect("发现列表")
            .iter()
            .filter(|item| item["subkind"] == "private_key")
            .collect::<Vec<_>>();
        assert!(!items.is_empty(), "{doc} 应有私钥发现");
        assert!(
            items.iter().all(|item| item["severity"] == expected),
            "{doc}: {items:?}"
        );
    }
}

fn pem_with_preamble(preamble: &str) -> Vec<u8> {
    format!("{preamble}\n-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n")
        .into_bytes()
}

#[test]
fn prs_003_grf_002_private_key_example_phrases_reach_risk_results() {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_prod_worker!();
    let bench = Bench::new(&exe, true, 2, 120);
    let files = [
        ("example-key-1.pem", pem_with_preamble("example key")),
        ("example-key-2.pem", pem_with_preamble("sample private key")),
        ("example-key-3.pem", pem_with_preamble("示例私钥")),
        (
            "real-key-1.pem",
            pem_with_preamble("generated from example command"),
        ),
        (
            "real-key-2.pem",
            pem_with_preamble("https://example.com/example key"),
        ),
        ("real-key-3.pem", pem_with_preamble("# test key")),
    ];
    let docs = import_files(&bench.project.session, &files);
    assert_eq!(run_production(&bench).counts.done, 6);
    let engine = bench.project.env.engine();
    let command = |name, params| {
        let reply = engine.run_command(name, params).expect("命令已登记");
        assert!(reply.error.is_none(), "命令失败：{name}");
        reply.data
    };
    command(
        "pipeline.run",
        serde_json::json!({"segment": ["extract", "graph"]}),
    );
    command("finding.run", serde_json::json!({"all": true}));
    for (doc, expected) in docs.iter().zip([true, true, true, false, false, false]) {
        let listing = command("finding.list", serde_json::json!({"doc": doc}));
        let items = listing["items"]
            .as_array()
            .expect("发现列表")
            .iter()
            .filter(|item| item["subkind"] == "private_key")
            .collect::<Vec<_>>();
        assert_eq!(items.len(), 1, "{doc} 应有一条私钥发现");
        assert_eq!(items[0]["example_only"], expected, "{doc}");
    }
}

/// 解析中途、尚未提交时的落盘状态（SEC-006）：worker 已交回含标记的 IR、核心已校验并写进加密暂存，消费线程停在提交之前，
/// 这时扫描这次运行用到的全部目录（数据目录、密钥目录、程序与运行时目录）。进程在这一刻被杀留下的就是这些文件——被杀的进程
/// 不会再写任何东西；核心里不能起子进程（`cargo xtask arch` 的 R13），真实的强杀在 `clairmap-cli` 的
/// `tests/m1_privacy_e2e.rs`（`slow_ci_sec_006_parse_killed_after_the_marker_reaches_ir_staging_leaves_no_plaintext`）。
/// 放行之后照常提交，再扫一遍。
#[test]
fn slow_ci_sec_006_parse_paused_before_commit_has_only_ciphertext_on_disk() {
    use crate::infra::sandbox::{StagedBlocks, StagedIr};
    use std::sync::atomic::{AtomicBool, Ordering};

    const MARK: &str = "M1-SEC006-虚构解析中止正文-V73K";
    const FILE: &str = "M1-SEC006-虚构解析中止文件-K73V.txt";
    static REACHED: AtomicBool = AtomicBool::new(false);
    static RELEASE: AtomicBool = AtomicBool::new(false);

    fn scan(dir: &Path, needles: &[Vec<u8>], saw: &mut [bool; 4]) {
        for entry in dir.read_dir().unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            let kind = entry.file_type().unwrap();
            assert!(!name.to_string_lossy().contains("M1-SEC006-虚构解析中止"));
            if kind.is_dir() {
                scan(&entry.path(), needles, saw);
            } else if kind.is_file() {
                saw[0] |= name == "global.db";
                saw[1] |= name == "master.key";
                saw[2] |= name.to_string_lossy().ends_with("-wal");
                saw[3] |= name.to_string_lossy().starts_with("ir-")
                    && entry
                        .path()
                        .ancestors()
                        .any(|path| path.file_name().is_some_and(|part| part == "staging"));
                let bytes = match std::fs::read(entry.path()) {
                    Ok(bytes) => bytes,
                    // 运行中的进程按字节区间锁住的锁文件（Windows 上读被锁的区间会失败）；锁文件不存放内容。
                    Err(error) if name.to_string_lossy().ends_with("lock") => {
                        eprintln!("锁文件读不了（{:?}），跳过", error.kind());
                        continue;
                    }
                    Err(error) => panic!("扫描文件失败：{:?}", error.kind()),
                };
                assert!(
                    needles
                        .iter()
                        .all(|needle| !bytes.windows(needle.len()).any(|part| part == needle)),
                    "有明文标记落盘"
                );
            }
        }
    }
    /// 扫描中途断言失败时也要放行消费线程，否则 `thread::scope` 等它结束会永远等下去。
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            RELEASE.store(true, Ordering::SeqCst);
        }
    }

    let exe = need_prod_worker!();
    let bench = Bench::new(&exe, true, 1, 180);
    let session = &bench.project.session;
    let text = format!(
        "{MARK}\n{}",
        "虚构列表 ScanFixtureV73K row source payload.\n".repeat(280_000)
    );
    import_files(session, &[(FILE, text)]);
    let vault = vault_of(session);
    let ids = ids_of(session);
    let inputs = crate::modules::parse::SessionInputs::new(&session.db);
    let mut fault = ParseFault::new();
    fault.before_commit = Some(|ir: &mut StagedIr<'_>| {
        assert!(
            matches!(ir.blocks, StagedBlocks::Spilled(_)),
            "夹具必须进入加密暂存"
        );
        let block = ir.iter_blocks().unwrap().next().unwrap().unwrap();
        assert!(block.text.contains(MARK), "暂存首块必须含已读取的标记");
        REACHED.store(true, Ordering::SeqCst);
        while !RELEASE.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(10));
        }
    });
    let mut needles = Vec::new();
    for marker in [MARK, FILE] {
        needles.push(marker.as_bytes().to_vec());
        needles.push(marker.encode_utf16().flat_map(u16::to_le_bytes).collect());
        needles.push(marker.encode_utf16().flat_map(u16::to_be_bytes).collect());
    }
    let roots = [
        bench.project.env.root(),
        bench.install.dir.path().to_path_buf(),
        bench.install.keys.path().to_path_buf(),
    ];
    let request = request(&bench, Some(Arc::new(fault)));
    let outcome = thread::scope(|scope| {
        let consumer = scope.spawn(|| {
            let mut broker = Broker::with_options(scope, production_options());
            run_parse(session, &request, &vault, &ids, &inputs, &mut broker)
        });
        let release = Release;
        let deadline = Instant::now() + Duration::from_secs(180);
        while !REACHED.load(Ordering::SeqCst) {
            assert!(
                !consumer.is_finished() && Instant::now() < deadline,
                "消费运行没有停在提交之前"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let mut saw = [false; 4];
        for root in &roots {
            scan(root, &needles, &mut saw);
        }
        drop(release);
        assert_eq!(
            saw, [true; 4],
            "必须实际扫描全局库、主密钥、WAL 与 IR 暂存文件"
        );
        consumer.join().expect("消费线程")
    })
    .expect("运行");
    assert_eq!(outcome.counts.done, 1);
    let mut saw = [false; 4];
    for root in &roots {
        scan(root, &needles, &mut saw);
    }
}

/// 文档最新一代解析摘要里的质量标记与成员数。
fn parse_detail(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
) -> clairmap_contracts::parse_cmd::DocDetailParse {
    parse_of(session, document_id).expect("有解析结果")
}

// REQ: ING-009、ING-010、PRS-003、PRS-004、PRS-014（端到端，生产构建的 worker：zip（GBK 名、嵌套 tar.gz）、普通与加密 7z、
//      带附件的 eml、带嵌入图片与隐藏行的 xlsx、最小 apk 各自展开成文档，出处回溯到磁盘上的文件，`doc show` 给出所在位置与
//      成员数；加密的 7z（AES-256）与 ZIP（ZipCrypto，GBK 口令）先 `blocked`，`password add` 后重排并展开、口令记成功；
//      重叠式 ZIP 炸弹以 `archive_limit` 结束；ADR-0036 D61、D62 第 2 点、D63、D65、D66、D70）
#[test]
fn ing_009_production_worker_expands_archives_mail_workbook_and_app_packages_end_to_end() {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_prod_worker!();
    within(Duration::from_secs(900), move || {
        let bench = Bench::new(&exe, true, 2, 120);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let files = [
            ("outer.zip", samples::outer_zip()),
            ("plain.7z", samples::plain_7z()),
            ("mail.eml", samples::eml()),
            ("book.xlsx", samples::xlsx()),
            ("app.apk", samples::apk()),
            ("secret.7z", samples::secret_7z()),
            ("secret.zip", samples::secret_zip()),
            ("bomb.zip", samples::bomb_zip()),
        ];
        let roots = import_files(session, &files);
        let [outer, sevenz, mail, xlsx, apk, secret_7z, secret_zip, bomb] =
            roots.try_into().expect("八个根");
        let objects_before = vault.scan_ids().count();

        let outcome = run_production(&bench);
        let rows = states(session);
        assert!(
            outcome.net_basis.is_some(),
            "真实沙箱的运行有网络自检的依据"
        );
        assert_state(&rows, &outer, "done", None);
        assert_state(&rows, &sevenz, "done", None);
        assert_state(&rows, &mail, "done", None);
        assert_state(&rows, &xlsx, "done", None);
        assert_state(&rows, &apk, "done", None);
        // 加密的 7z 与 ZIP：口令本为空 → 等口令；炸弹：worker 判定的特征 → 原因 archive_limit，不重试（只试了一次）。
        assert_state(&rows, &secret_7z, "blocked", None);
        assert_state(&rows, &secret_zip, "blocked", None);
        assert_state(&rows, &bomb, "failed", Some("archive_limit"));
        assert_eq!(rows[bomb.as_str()].1, 1, "{bomb}");
        assert!(children_of(session, &bomb).is_empty(), "炸弹不展开");

        // zip：GBK 名的成员、嵌套的 tar.gz、普通文本；名字按 GBK 解开，原始字节另存。
        let outer_children = named_children(session, &outer);
        let names: Vec<&str> = outer_children
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(names, ["中文.txt", "inner.tgz", "plain.txt"], "{names:?}");
        let inner = outer_children[1].1.clone();
        // 嵌套的 tar.gz 自己也展开了：note.txt 的所在位置从磁盘上的文件一路回溯（`doc show`：outer.zip › inner.tgz › note.txt）。
        assert_state(&rows, &inner, "done", None);
        let inner_children = named_children(session, &inner);
        assert_eq!(
            inner_children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["note.txt"]
        );
        let note = &inner_children[0].1;
        let location = location_of(session, note);
        assert_eq!(location.member_name, "note.txt");
        assert_eq!(location.other_occurrences, 0);
        assert_eq!(location.containers.len(), 2);
        assert_eq!(location.containers[0].document_id, outer);
        assert_eq!(location.containers[0].name, "outer.zip");
        assert_eq!(location.containers[0].method, "file");
        assert_eq!(location.containers[1].document_id, inner);
        assert_eq!(location.containers[1].name, "inner.tgz");
        assert_eq!(location.containers[1].method, "member");
        assert_eq!(
            location.containers[1].relation.as_deref(),
            Some("archive_member")
        );
        // 直接子文件的所在位置只有一层。
        let gbk = location_of(session, &outer_children[0].1);
        assert_eq!(gbk.containers.len(), 1);
        assert_eq!(gbk.containers[0].name, "outer.zip");
        // 文本子文件由 text 种类解析（内容读到了）。
        for (_, document_id) in &outer_children {
            let parse = parse_detail(session, document_id);
            assert_eq!(parse.state, "current", "{document_id}");
            assert!(parse.blocks > 0, "{document_id}: {parse:?}");
        }
        // `doc show` 的成员数：列出 3、展开 3；扩展名与识别一致。
        let outer_parse = parse_detail(session, &outer);
        assert!(!outer_parse.extension_mismatch, "{outer_parse:?}");
        let members = outer_parse.members.expect("容器有成员数");
        assert_eq!((members.listed, members.published), (3, 3));

        // 7z、eml、xlsx、apk 各自的子文件与解析摘要。
        let sevenz_children = named_children(session, &sevenz);
        assert_eq!(
            sevenz_children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["a.txt", "dir/b.txt"]
        );
        let sevenz_parse = parse_detail(session, &sevenz);
        assert!(!sevenz_parse.extension_mismatch, "{sevenz_parse:?}");
        assert_eq!(
            sevenz_parse.members,
            Some(clairmap_contracts::parse_cmd::MemberCounts {
                listed: 2,
                published: 2,
            })
        );
        let mail_children = named_children(session, &mail);
        assert_eq!(
            mail_children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["data.bin"]
        );
        let mail_parse = parse_detail(session, &mail);
        assert!(!mail_parse.extension_mismatch, "{mail_parse:?}");
        assert!(mail_parse.blocks > 0, "{mail_parse:?}");
        assert_eq!(mail_parse.omitted_bytes, 0);
        let xlsx_children = named_children(session, &xlsx);
        assert_eq!(
            xlsx_children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["xl/media/image1.png"]
        );
        let xlsx_parse = parse_detail(session, &xlsx);
        assert!(!xlsx_parse.extension_mismatch, "{xlsx_parse:?}");
        assert!(xlsx_parse.blocks > 0, "{xlsx_parse:?}");
        assert_eq!(xlsx_parse.omitted_bytes, 0);
        let apk_children = named_children(session, &apk);
        assert_eq!(
            apk_children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["assets/readme.txt", "res/raw/data.bin"]
        );
        let apk_parse = parse_detail(session, &apk);
        assert!(!apk_parse.extension_mismatch, "{apk_parse:?}");
        assert!(apk_parse.blocks > 0, "{apk_parse:?}");
        // xlsx 的隐藏行经 IrEmitter::push 计入 hidden_content，eml/xlsx 的外部引用经 refs 计入 external_refs。
        assert!(
            outcome
                .counts
                .warnings
                .get("hidden_content")
                .copied()
                .unwrap_or(0)
                >= 1,
            "{:?}",
            outcome.counts.warnings
        );
        assert!(
            outcome
                .counts
                .warnings
                .get("external_refs")
                .copied()
                .unwrap_or(0)
                >= 1,
            "{:?}",
            outcome.counts.warnings
        );

        // 第一次运行发布的子文件：3 + 1 + 2 + 1 + 1 + 2。
        assert_eq!(outcome.children_published, 10);
        assert_eq!(vault.scan_ids().count(), objects_before + 10);
        assert_eq!(published_in_audit(session), Some(10));

        // 加密的 7z 与 ZIP：结果是 password_required（IR 已落库、任务 blocked）；补上口令后同时以新代次重排并展开。
        for secret in [&secret_7z, &secret_zip] {
            let blocked = parse_detail(session, secret);
            assert!(
                blocked
                    .quality
                    .contains(&clairmap_contracts::ir::QualityFlag::PasswordRequired),
                "{secret}: {blocked:?}"
            );
        }
        let added = write_tx(session, |tx| {
            crate::modules::parse::add_password(
                tx,
                &ids_of(session),
                &zeroize::Zeroizing::new("示例口令".to_string()),
            )
        });
        assert_eq!((added.added, added.requeued), (true, 2), "7z 与 zip 都重排");
        let outcome = run_production(&bench);
        let rows = states(session);
        assert_state(&rows, &secret_7z, "done", None);
        assert_state(&rows, &secret_zip, "done", None);
        let secret_7z_children = named_children(session, &secret_7z);
        assert_eq!(
            secret_7z_children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["secret7z.txt"]
        );
        let secret_zip_children = named_children(session, &secret_zip);
        assert_eq!(
            secret_zip_children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["secret.txt"]
        );
        // 两个加密容器各自展开出的文本子文件也接着被解析完了。
        assert_state(&rows, &secret_7z_children[0].1, "done", None);
        assert_state(&rows, &secret_zip_children[0].1, "done", None);
        assert_eq!(outcome.children_published, 2);
        // 口令本里那一条记了两次成功（7z 用 UTF-16LE、ZIP 按 UTF-8 试失败后按 GB18030 成功）。
        let entries: Vec<(u64, Option<String>)> = session
            .db
            .read(|view| crate::modules::parse::list_passwords(view, false))
            .expect("列出")
            .entries
            .into_iter()
            .map(|entry| (entry.success_count, entry.last_success_at))
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, 2);
        assert!(entries[0].1.is_some(), "有最近一次成功的时间");
        for secret in [&secret_7z, &secret_zip] {
            let done = parse_detail(session, secret);
            assert_eq!(done.generation, 1, "{secret}: {done:?}");
            assert!(
                !done
                    .quality
                    .contains(&clairmap_contracts::ir::QualityFlag::PasswordRequired),
                "{secret}: {done:?}"
            );
            assert_eq!(
                done.members,
                Some(clairmap_contracts::parse_cmd::MemberCounts {
                    listed: 1,
                    published: 1,
                }),
                "{secret}: {done:?}"
            );
        }
        assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
    });
}

// REQ: ING-009、PRS-007、PRS-014（端到端，生产构建的 worker，RAR 经 UnRAR 展开：普通 RAR4 的文件成员成为文档、出处回溯到
//      磁盘上的文件、`doc show` 的成员数；加密的固实 RAR5 先 `blocked`，`password add` 后重排并展开、口令记成功；分卷的
//      第一卷只列出，质量标记 `multi_volume`、没有子文件；ADR-0036 D61 第 5 点、D63、D65 第 4、5 点）
#[test]
fn ing_009_production_worker_expands_rar_archives_end_to_end() {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_prod_worker!();
    within(Duration::from_secs(900), move || {
        let bench = Bench::new(&exe, true, 2, 120);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let files = [
            ("plain.rar", samples::rar::PLAIN),
            ("secret.rar", samples::rar::ENCRYPTED),
            ("volume.part01.rar", samples::rar::MULTIPART),
        ];
        let roots = import_files(session, &files);
        let [plain, secret, volume] = roots.try_into().expect("三个根");
        let objects_before = vault.scan_ids().count();

        let outcome = run_production(&bench);
        let rows = states(session);
        assert!(
            outcome.net_basis.is_some(),
            "真实沙箱的运行有网络自检的依据"
        );
        assert_state(&rows, &plain, "done", None);
        assert_state(&rows, &secret, "blocked", None);
        assert_state(&rows, &volume, "done", None);

        // 普通 RAR4：两个文件成员内容相同 → 一个文档、两条出处；符号链接与目录只列不出文档。
        let plain_children = children_of(session, &plain);
        assert_eq!(plain_children.len(), 1, "{plain_children:?}");
        let shared = &plain_children[0].0;
        assert_state(&rows, shared, "done", None);
        let location = location_of(session, shared);
        assert_eq!(location.containers.len(), 1);
        assert_eq!(location.containers[0].document_id, plain);
        assert_eq!(location.containers[0].name, "plain.rar");
        assert_eq!(location.containers[0].method, "file");
        assert_eq!(location.member_name, "test.txt");
        assert_eq!(
            location.other_occurrences, 1,
            "testdir/test.txt 是同一内容的另一处"
        );
        let plain_parse = parse_detail(session, &plain);
        assert!(!plain_parse.extension_mismatch, "{plain_parse:?}");
        assert_eq!(plain_parse.quality, [], "{plain_parse:?}");
        assert_eq!(
            plain_parse.members,
            Some(clairmap_contracts::parse_cmd::MemberCounts {
                listed: 5,
                published: 1,
            })
        );
        // 解出的内容由 text 种类解析。
        let text_parse = parse_detail(session, shared);
        assert_eq!(text_parse.parser_id.as_deref(), Some("clairmap.text"));
        assert!(text_parse.blocks > 0, "{text_parse:?}");

        // 分卷的第一卷：只列得出本卷的一个成员，没有子文件；`doc show` 据质量标记提示“只列出了本卷”。
        let volume_parse = parse_detail(session, &volume);
        assert!(!volume_parse.extension_mismatch, "{volume_parse:?}");
        assert_eq!(
            volume_parse.quality,
            [clairmap_contracts::ir::QualityFlag::MultiVolume],
            "{volume_parse:?}"
        );
        assert_eq!(
            volume_parse.members,
            Some(clairmap_contracts::parse_cmd::MemberCounts {
                listed: 1,
                published: 0,
            }),
            "{volume_parse:?}"
        );
        assert!(children_of(session, &volume).is_empty(), "分卷不展开");

        // 两个成员都发布（同一个文档、两条出处），对象只多一个。
        assert_eq!(outcome.children_published, 2);
        assert_eq!(vault.scan_ids().count(), objects_before + 1);

        // 加密的固实 RAR5：等口令（成员清单照常列出）；补上口令后重排，四个成员都展开，口令记一次成功。
        let blocked = parse_detail(session, &secret);
        assert!(
            blocked
                .quality
                .contains(&clairmap_contracts::ir::QualityFlag::PasswordRequired),
            "{blocked:?}"
        );
        assert_eq!(blocked.members.map(|members| members.listed), Some(4));
        let added = write_tx(session, |tx| {
            crate::modules::parse::add_password(
                tx,
                &ids_of(session),
                &zeroize::Zeroizing::new(samples::rar::PASSWORD.to_string()),
            )
        });
        assert_eq!((added.added, added.requeued), (true, 1), "secret.rar 重排");
        let outcome = run_production(&bench);
        let rows = states(session);
        assert_state(&rows, &secret, "done", None);
        let secret_children = named_children(session, &secret);
        assert_eq!(
            secret_children
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["a.txt", "b.txt", "c.txt", "d.txt"]
        );
        for (_, document_id) in &secret_children {
            assert_state(&rows, document_id, "done", None);
            assert!(
                parse_detail(session, document_id).blocks > 0,
                "{document_id}"
            );
        }
        assert_eq!(outcome.children_published, 4);
        let done = parse_detail(session, &secret);
        assert_eq!(done.generation, 1, "{done:?}");
        assert_eq!(done.quality, [], "{done:?}");
        assert_eq!(
            done.members,
            Some(clairmap_contracts::parse_cmd::MemberCounts {
                listed: 4,
                published: 4,
            })
        );
        let entries: Vec<u64> = session
            .db
            .read(|view| crate::modules::parse::list_passwords(view, false))
            .expect("列出")
            .entries
            .iter()
            .map(|entry| entry.success_count)
            .collect();
        assert_eq!(entries, [1], "口令记了一次成功");
        assert_eq!(vault.scan_ids().count(), objects_before + 5);
        assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
    });
}

// REQ: SBX-006、ING-009（端到端，生产构建的 worker：成员比 worker 的输入缓存（8 段 × 1 MiB）大时，worker 在 child_data 里
//      边取数边解压边发（规范第 8.4 节的 child_reading，切片 5 第五轮）——zip（DEFLATE）、tar.gz、7z（Copy）各一个 24 MiB 的
//      不可压缩成员，展开成功，子文件的哈希与长度正确；成员自己再作为文档解析，不是失败）
#[test]
fn slow_ci_sbx_006_production_worker_streams_members_larger_than_its_input_cache() {
    use sha2::{Digest, Sha256};
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_prod_worker!();
    within(Duration::from_secs(1800), move || {
        let bench = Bench::new(&exe, true, 2, 300);
        let session = &bench.project.session;
        let size = 24usize << 20;
        // 三份内容互不相同（三个不同的子文件文档），都不可压缩。
        let members: Vec<Vec<u8>> = (0..3)
            .map(|index| samples::random_of(size, 0x5eed + index as u64))
            .collect();
        let shas: Vec<String> = members
            .iter()
            .map(|member| {
                let digest: [u8; 32] = Sha256::digest(member).into();
                digest.iter().map(|byte| format!("{byte:02x}")).collect()
            })
            .collect();
        let files = [
            ("big-deflate.zip", samples::zip_deflate_one(&members[0])),
            ("big.tar.gz", samples::tar_gz_one(&members[1])),
            ("big.7z", samples::sevenz_one(&members[2])),
        ];
        let roots = import_files(session, &files);
        drop(files);
        drop(members);
        let started = std::time::Instant::now();
        let outcome = run_production(&bench);
        eprintln!(
            "三个 24 MiB 成员的展开：{:?}，{} 个任务：{:?}",
            started.elapsed(),
            outcome.counts.taken,
            outcome.counts
        );
        let rows = states(session);
        for ((root, sha), name) in roots.iter().zip(&shas).zip(["zip", "tar.gz", "7z"]) {
            assert_state(&rows, root, "done", None);
            let children = children_of(session, root);
            assert_eq!(children.len(), 1, "{name}");
            let (child, child_sha, child_size) = &children[0];
            assert_eq!(
                (child_sha.as_str(), *child_size),
                (sha.as_str(), size as u64),
                "{name}"
            );
            assert_eq!(location_of(session, child).member_name, "member.bin");
            let detail = parse_detail(session, root);
            assert_eq!(
                detail.members,
                Some(clairmap_contracts::parse_cmd::MemberCounts {
                    listed: 1,
                    published: 1
                }),
                "{name}"
            );
            // 子文件自己是文档，也被解析了一轮（随机字节：识别得出就 done，没有能处理它的种类就 unsupported）；不是失败。
            let child_state = &rows
                .get(child)
                .unwrap_or_else(|| panic!("子文件 {child} 有任务"))
                .0;
            assert!(
                matches!(child_state.as_str(), "done" | "unsupported"),
                "{name}: {child_state}"
            );
        }
        assert_eq!(outcome.counts.failed, 0, "{:?}", outcome.counts.reasons);
        assert_eq!(outcome.children_published, 3);
        assert_eq!(outcome.held, 0);
    });
}

// REQ: ING-009、SBX-001（命令层的消费运行形态：报进度、开着长树提醒时，生产的输入规格与真实 worker 跑完一个文本与一个
//      展开出子文件的 ZIP，不卡住；每个成功的任务都记下槽位时间，且不短于尝试本身。切片 5 第四轮的卡死就出在这条路径上：
//      估算在读快照里经 `SessionInputs` 再开读快照，读连接的锁不可重入，运行在取第一个任务之前就自锁了）
#[test]
fn ing_009_production_run_with_progress_and_tree_estimates_finishes_and_records_slot_time() {
    use crate::modules::parse::ParseProgress;
    use std::sync::atomic::{AtomicU64, Ordering};
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_prod_worker!();
    within(Duration::from_secs(300), move || {
        let bench = Bench::new(&exe, true, 2, 120);
        let session = &bench.project.session;
        let files = [
            (
                "note.txt",
                "第一行
第二行
"
                .as_bytes()
                .to_vec(),
            ),
            ("pack.zip", samples::zip_many(3, 64, 7)),
        ];
        let roots = import_files(session, &files);
        let reports = AtomicU64::new(0);
        let progress = |_: ParseProgress| {
            reports.fetch_add(1, Ordering::SeqCst);
        };
        let mut request = request(&bench, None);
        request.progress = Some(&progress);
        // 阈值不为 0：容器提交子文件之后估算这棵树（三个小文件，远不到 1 分钟，不提醒）。
        request.confirm_minutes = 1;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let inputs = crate::modules::parse::SessionInputs::new(&session.db);
        let outcome = thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, production_options());
            run_parse(session, &request, &vault, &ids, &inputs, &mut broker).expect("运行")
        });
        assert_eq!(
            (
                outcome.counts.taken,
                outcome.counts.done,
                outcome.counts.failed
            ),
            (5, 5, 0),
            "文本、ZIP 与它的三个成员"
        );
        assert_eq!(outcome.children_published, 3);
        assert!(outcome.estimate.is_some(), "展开过子文件：结果带预计耗时");
        assert!(
            reports.load(Ordering::SeqCst) >= 5,
            "每个任务结束报一次进度"
        );
        let rows = states(session);
        for root in &roots {
            assert_state(&rows, root, "done", None);
        }
        for kind in ["text", "container"] {
            let samples = session
                .db
                .read(|view| jobs::recent_successful_attempts(view, kind, 50))
                .expect("样本");
            assert!(!samples.is_empty(), "{kind} 有成功的尝试");
            for sample in samples {
                let slot = sample.slot_ms.expect("提交时记下了槽位时间");
                let duration = sample.duration_ms.expect("尝试耗时");
                assert!(
                    slot >= duration,
                    "{kind}：槽位 {slot} 毫秒不短于尝试 {duration} 毫秒"
                );
            }
        }
    });
}

// REQ: ING-009（随包初值的取数：不是断言，是给 `modules/parse/estimate.rs` 的 `builtin` 打印一张耗时表）
/// 取数用（ADR-0036 D62 第 3 点的随包初值）：生产构建的 worker 处理各种类、各大小文件的尝试耗时（`job_attempt.duration_ms`）
/// 与整次运行的墙钟耗时。**不是常规测试**：`--ignored` 时才跑，需要生产构建的 worker，运行几分钟——
/// `CLAIRMAP_TEST_PROD_WORKER_EXE=<生产 worker> cargo test -p clairmap-core --lib -- --ignored --nocapture estimate_bench`。
/// 结果只打印（最小值、中位数、P90、最大值），取偏保守的值（P90 附近）写进常量，注释里写明机器、日期与 worker 的构建形态。
#[test]
#[ignore = "只取数用：需要生产构建的 worker，运行几分钟"]
fn estimate_bench_production_worker_costs() {
    use crate::infra::jobs;
    use std::time::Instant;
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_prod_worker!();
    within(Duration::from_secs(2400), move || {
        let bench = Bench::new(&exe, true, 2, 600);
        let session = &bench.project.session;
        let kib = 1usize << 10;
        let mib = 1usize << 20;
        // （组名，扩展名，输入字节，份数，内容）
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut groups: Vec<(String, usize)> = Vec::new();
        let mut add = |group: &str,
                       ext: &str,
                       bytes: usize,
                       count: usize,
                       body: &dyn Fn(usize) -> Vec<u8>| {
            for index in 0..count {
                files.push((format!("{group}-{index}.{ext}"), body(index)));
            }
            groups.push((group.to_string(), bytes));
        };
        let text = |size: usize| move |index: usize| samples::text_of(size, index);
        add("text-tiny", "txt", 200, 80, &text(200));
        add("text-64k", "txt", 64 * kib, 40, &text(64 * kib));
        add("text-1m", "txt", mib, 12, &text(mib));
        add("text-4m", "txt", 4 * mib, 6, &text(4 * mib));
        add("text-16m", "txt", 16 * mib, 3, &text(16 * mib));
        // 成员内容带上序号：各份互不相同，导入时判重不到一起（否则同一组只解析一份，表里同一行重复出现）。
        let zip =
            |size: usize| move |index: usize| samples::zip_one(&samples::text_of(size, 7 + index));
        add("zip-tiny", "zip", 200, 60, &zip(200));
        add("zip-1m", "zip", mib, 10, &zip(mib));
        add("zip-4m", "zip", 4 * mib, 5, &zip(4 * mib));
        // 16 MiB 的成员现在以 `crashed` 结束：成员比 worker 的输入缓存（8 段 × 1 MiB）大时，发出 `child` 之后还要取数，
        // 而会话状态 `child_data` 不允许 `read` 帧（sandbox.md 第 8.4 节）。保留这一组，修好之后取数用。
        add("zip-16m", "zip", 16 * mib, 2, &zip(16 * mib));
        add("zip-200tiny", "zip", 200 * 200, 5, &|index: usize| {
            samples::zip_many(200, 200, index + 1)
        });
        let named: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(name, body)| (name.as_str(), body.as_slice()))
            .collect();
        let roots = import_files(session, &named);

        let started = Instant::now();
        let outcome = run_production(&bench);
        let elapsed = started.elapsed();
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let _ = outcome;

        // 每个根文档最近一次尝试的耗时与种类。
        let mut rows: Vec<(String, u64, u64, String)> = Vec::new(); // (组, 字节, 毫秒, 种类)
        for (group, bytes) in &groups {
            for index in 0.. {
                let name = format!("{group}-{index}.");
                let Some(position) = named.iter().position(|(n, _)| n.starts_with(&name)) else {
                    break;
                };
                let records = session
                    .db
                    .read(|view| {
                        jobs::attempts_for_subject(view, &roots[position], &[jobs::JobKind::Parse])
                    })
                    .expect("尝试记录");
                let last = records
                    .iter()
                    .rev()
                    .find(|record| record.result.is_some())
                    .expect("结束的尝试");
                let result = match last.result {
                    Some(clairmap_contracts::worker::AttemptResult::Done) => String::new(),
                    other => format!(" 结果 {other:?} 原因 {:?}", last.reason),
                };
                rows.push((
                    group.clone(),
                    u64::try_from(*bytes).unwrap_or(u64::MAX),
                    last.duration_ms.unwrap_or(0),
                    format!("{}{}", last.worker_kind.clone().unwrap_or_default(), result),
                ));
            }
        }
        // 子文件：不在根文档里的任务，按种类分。
        let root_set: std::collections::BTreeSet<&str> = roots.iter().map(String::as_str).collect();
        let children = session
            .db
            .read(|view| jobs::tasks_for_tests(view, jobs::JobKind::Parse))
            .expect("任务")
            .into_iter()
            .map(|(subject, _, _, _, _)| subject)
            .filter(|subject| !root_set.contains(subject.as_str()))
            .collect::<Vec<_>>();
        let mut child_rows: Vec<(String, u64)> = Vec::new();
        for subject in children {
            let records = session
                .db
                .read(|view| jobs::attempts_for_subject(view, &subject, &[jobs::JobKind::Parse]))
                .expect("尝试记录");
            if let Some(last) = records.iter().rev().find(|record| {
                record.result == Some(clairmap_contracts::worker::AttemptResult::Done)
            }) {
                child_rows.push((
                    last.worker_kind.clone().unwrap_or_default(),
                    last.duration_ms.unwrap_or(0),
                ));
            }
        }

        let stats = |mut values: Vec<u64>| -> (usize, u64, u64, u64, u64, u64) {
            values.sort_unstable();
            let n = values.len();
            if n == 0 {
                return (0, 0, 0, 0, 0, 0);
            }
            let at = |q: f64| values[((n as f64 - 1.0) * q).round() as usize];
            (
                n,
                values[0],
                at(0.5),
                at(0.9),
                values[n - 1],
                values.iter().sum(),
            )
        };
        eprintln!("=== 耗时取数（worker：{}）===", exe.display());
        eprintln!(
            "整次运行：{} 个任务，墙钟 {} 毫秒（{} 秒），并发 {}",
            rows.len() + child_rows.len(),
            elapsed_ms,
            elapsed.as_secs(),
            2
        );
        for (group, bytes) in &groups {
            let values: Vec<u64> = rows
                .iter()
                .filter(|(g, _, _, _)| g == group)
                .map(|(_, _, ms, _)| *ms)
                .collect();
            let kind = rows
                .iter()
                .find(|(g, _, _, _)| g == group)
                .map(|(_, _, _, k)| k.clone())
                .unwrap_or_default();
            let (n, min, median, p90, max, sum) = stats(values);
            eprintln!(
                "{group:<14} 输入 {bytes:>9} 字节  种类 {kind:<40} n={n:<3} 最小 {min:>6}  中位 {median:>6}  P90 {p90:>6}  最大 {max:>6}  合计 {sum:>8} 毫秒"
            );
        }
        let text_children: Vec<u64> = child_rows
            .iter()
            .filter(|(k, _)| k == "text")
            .map(|(_, ms)| *ms)
            .collect();
        let (n, min, median, p90, max, sum) = stats(text_children);
        eprintln!(
            "{:<14} 输入 {:>9} 字节  种类 {:<9} n={n:<3} 最小 {min:>6}  中位 {median:>6}  P90 {p90:>6}  最大 {max:>6}  合计 {sum:>8} 毫秒",
            "子文件(text)", 200, "text"
        );
        let root_sum: u64 = rows.iter().map(|(_, _, ms, _)| ms).sum();
        eprintln!(
            "根文档尝试耗时合计 {root_sum} 毫秒；子文件尝试耗时合计 {sum} 毫秒；墙钟 × 并发 = {} 毫秒",
            elapsed_ms * 2
        );
    });
}
