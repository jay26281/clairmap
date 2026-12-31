//! 校验层的测试：控制帧的严格解析（未知字段、重复字段、超深嵌套、非法 UTF-8）、hello、IR 的逐帧校验与累计限额、
//! 身份字段、到达序号引用、done 的计数核对、块 ID 与定位的 JCS、内存纪律。

use clairmap_contracts::ir::{BBox, BBoxUnit, ChildRelation, IR_VERSION, Locator, ParserInfo};
use clairmap_contracts::worker::{
    ChildHeader, Done, DoneStats, Hello, IrBlocks, IrRefs, MAX_FRAME_BYTES, MAX_READ_BYTES,
    NetCheck, ProbeResult, ReadRequest, Reason, SelfApplied, Task, TaskKind, TaskLimits,
    WorkerKind,
};
use clairmap_platform::sandbox::Platform;
use serde_json::{Value, json};

use super::*;

const SHA_BYTES: [u8; 32] = [0xAB; 32];

fn sha_hex() -> String {
    hex_lower(&SHA_BYTES)
}

fn other_sha_hex() -> String {
    hex_lower(&[0xCD; 32])
}

fn limits() -> TaskLimits {
    TaskLimits {
        max_blocks: 1000,
        max_block_text: 64,
        max_depth: 4,
        max_string: 16,
        max_child_refs: 3,
        max_external_refs: 5,
        max_output: 1 << 20,
        output_stop: (1 << 20) / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: MAX_READ_BYTES,
        read_quota: 1 << 20,
        max_children: 3,
        max_child_bytes: 1 << 20,
    }
}

fn parsers() -> Vec<ParserInfo> {
    vec![
        ParserInfo {
            id: "clairmap.test".into(),
            version: "1.0.0".into(),
        },
        ParserInfo {
            id: "clairmap.other".into(),
            version: "2.0.0".into(),
        },
    ]
}

fn identity(parsers: &[ParserInfo]) -> Identity<'_> {
    Identity {
        sha256: SHA_BYTES,
        size: 42,
        parsers,
        declared_extension: Some("txt"),
    }
}

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).expect("序列化")
}

fn head_json() -> Value {
    json!({
        "ir_version": IR_VERSION,
        "sha256": sha_hex(),
        "size": 42,
        "format": { "detected": "text", "extension_mismatch": false },
        "parser": { "id": "clairmap.test", "version": "1.0.0" }
    })
}

/// 只记录收到了什么、不保留内容的落库替身。
#[derive(Default)]
struct Recorder {
    heads: u32,
    blocks: Vec<(u32, String, Option<u32>)>,
    child_refs: u32,
    external_refs: Vec<Option<u32>>,
    finished: bool,
    keep: bool,
}

impl IrSink for Recorder {
    fn head(&mut self, _: AcceptedHead) -> Result<(), Reason> {
        self.heads += 1;
        Ok(())
    }
    fn block(&mut self, block: AcceptedBlock) -> Result<(), Reason> {
        if self.keep {
            self.blocks.push((block.index, block.id, block.parent));
        }
        Ok(())
    }
    fn child_ref(&mut self, _: ChildRef) -> Result<(), Reason> {
        self.child_refs += 1;
        Ok(())
    }
    fn external_ref(&mut self, reference: AcceptedExternalRef) -> Result<(), Reason> {
        if self.keep {
            self.external_refs.push(reference.block);
        }
        Ok(())
    }
    fn finish(&mut self, _: &[QualityFlag]) -> Result<(), Reason> {
        self.finished = true;
        Ok(())
    }
}

fn recorder() -> Recorder {
    Recorder {
        keep: true,
        ..Recorder::default()
    }
}

fn checker<'a>(parsers: &'a [ParserInfo]) -> IrChecker<'a> {
    IrChecker::new(identity(parsers), limits())
}

fn with_head<'a>(parsers: &'a [ParserInfo], sink: &mut Recorder) -> IrChecker<'a> {
    let mut checker = checker(parsers);
    checker
        .head(&bytes(&head_json()), sink)
        .expect("合格的 ir-head");
    checker
}

fn blocks_payload(first: u32, blocks: Value) -> Vec<u8> {
    bytes(&json!({ "first": first, "blocks": blocks }))
}

// ---------------------------------------------------------------------------
// 控制帧的严格解析
// ---------------------------------------------------------------------------

#[test]
fn sbx_006_prescan_accepts_every_contract_shape_at_its_widest() {
    let samples: Vec<Value> = vec![
        serde_json::to_value(Hello {
            protocol: 1,
            worker_kind: WorkerKind::Selfcheck,
            worker_version: "0.1.0".into(),
            locked: true,
            self_applied: vec![SelfApplied::Landlock, SelfApplied::Seccomp],
            landlock_abi: 6,
            net_check: NetCheck::SocketDenied,
        })
        .unwrap(),
        serde_json::to_value(Task {
            task_id: "t".into(),
            task_kind: TaskKind::Parse,
            input_len: 1,
            input_sha256: sha_hex(),
            format_hint: Some("txt".into()),
            read_block: 65536,
            limits: limits(),
            passwords: None,
            ocr: None,
            yara: None,
        })
        .unwrap(),
        serde_json::to_value(ReadRequest { offset: 1, len: 2 }).unwrap(),
        serde_json::to_value(ChildHeader {
            index: 0,
            size: 1,
            sha256: Some(sha_hex()),
        })
        .unwrap(),
        head_json(),
        json!({ "first": 0, "blocks": [{
            "kind": { "type": "table_cell", "row": 1, "column": 2, "row_span": 1, "col_span": 1 },
            "text": "x",
            "locator": { "page": 1, "bbox": { "x": 0.5, "y": 1, "width": 2, "height": 3, "unit": "pt" },
                         "sheet": "s", "cell": "A1", "slide": 1, "line_start": 1, "line_end": 2,
                         "member": "m", "source_span": { "start": 0, "end": 1 } },
            "parent": 0, "hidden": "row", "origin": "ocr", "confidence": 0.5
        }]}),
        json!({ "children": [{ "name": "a", "sha256": sha_hex(), "size": 1, "relation": "archive_member" }],
                "external_refs": [{ "kind": "hyperlink", "target": "x", "block": 0 }] }),
        serde_json::to_value(Done {
            status: DoneStatus::Redirect,
            redirect_to: Some(clairmap_contracts::worker::MagicFamily::Zip),
            quality: vec![QualityFlag::Truncated],
            stats: DoneStats::default(),
            warnings: Default::default(),
            password_index: None,
        })
        .unwrap(),
        serde_json::to_value(ProbeResult {
            results: vec![clairmap_contracts::worker::RootAccess::Opened],
        })
        .unwrap(),
    ];
    for sample in samples {
        assert_eq!(prescan(&bytes(&sample)), Ok(()), "{sample}");
    }
}

#[test]
fn sbx_006_prescan_rejects_deep_wide_and_misplaced_structures() {
    // 超深嵌套：对象套对象。
    let deep = format!("{}{}", "{\"a\":".repeat(6), "1}}}}}}");
    assert_eq!(prescan(deep.as_bytes()), Err(DecodeError::Contract));
    // 极深的数组（内部标签枚举会缓冲它）：数组只能是根对象的字段值。
    let nested = format!(
        "{{\"kind\":{{\"type\":\"paragraph\",\"x\":{}}}}}",
        "[".repeat(100_000)
    );
    assert_eq!(prescan(nested.as_bytes()), Err(DecodeError::Contract));
    assert_eq!(prescan(b"[1,2,3]"), Err(DecodeError::Contract));
    assert_eq!(prescan(b"{\"blocks\":[[1]]}"), Err(DecodeError::Contract));
    // 键太多的对象。
    let wide: Vec<String> = (0..17).map(|n| format!("\"k{n}\":0")).collect();
    let wide = format!("{{{}}}", wide.join(","));
    assert_eq!(prescan(wide.as_bytes()), Err(DecodeError::Contract));
    // 字符串里的结构字符不算。
    assert_eq!(prescan(br#"{"a":"[[[[{{{{\"]]]"}"#), Ok(()));
    // 字符串没有闭合。
    assert_eq!(prescan(br#"{"a":"abc"#), Err(DecodeError::Syntax));
    assert_eq!(prescan(br#"{"a":"abc\"#), Err(DecodeError::Syntax));
    assert_eq!(prescan(b"}"), Err(DecodeError::Syntax));
}

#[test]
fn sbx_006_decode_control_rejects_unknown_duplicate_and_malformed_input() {
    // 未知字段。
    let unknown = br#"{"offset":1,"len":2,"extra":true}"#;
    assert_eq!(
        decode_control::<ReadRequest>(unknown),
        Err(DecodeError::Contract)
    );
    // 重复字段。
    let duplicate = br#"{"offset":1,"len":2,"len":3}"#;
    assert_eq!(
        decode_control::<ReadRequest>(duplicate),
        Err(DecodeError::Contract)
    );
    // 缺字段、类型不符、超出整数范围。
    assert_eq!(
        decode_control::<ReadRequest>(br#"{"offset":1}"#),
        Err(DecodeError::Contract)
    );
    assert_eq!(
        decode_control::<ReadRequest>(br#"{"offset":"1","len":2}"#),
        Err(DecodeError::Contract)
    );
    assert_eq!(
        decode_control::<ReadRequest>(br#"{"offset":1,"len":4294967296}"#),
        Err(DecodeError::Contract)
    );
    // 非法 UTF-8、截断、尾随内容、空载荷。
    let mut invalid = br#"{"index":0,"size":1,"sha256":""#.to_vec();
    invalid.extend_from_slice(&[0xFF, 0xFE, b'"', b'}']);
    assert_eq!(
        decode_control::<ChildHeader>(&invalid),
        Err(DecodeError::Syntax)
    );
    assert_eq!(
        decode_control::<ReadRequest>(br#"{"offset":1,"len"#),
        Err(DecodeError::Syntax)
    );
    assert_eq!(
        decode_control::<ReadRequest>(br#"{"offset":1,"len":2} {}"#),
        Err(DecodeError::Syntax)
    );
    assert_eq!(decode_control::<ReadRequest>(b""), Err(DecodeError::Syntax));
    // 结构体不能写成数组（serde 对结构体的宽松路径被预检挡住）。
    assert_eq!(
        decode_control::<ReadRequest>(b"[1,2]"),
        Err(DecodeError::Contract)
    );
    assert_eq!(
        decode_control::<ReadRequest>(br#"{"offset":1,"len":2}"#),
        Ok(ReadRequest { offset: 1, len: 2 })
    );
}

#[test]
fn sec_006_decode_errors_and_rejections_carry_no_worker_bytes() {
    // REQ: LOG-004
    let marker = "CANARY-7f3a";
    let payload = format!(r#"{{"offset":1,"len":2,"{marker}":true}}"#);
    let error = decode_control::<ReadRequest>(payload.as_bytes()).unwrap_err();
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains(marker), "{shown}");
    let parsers = parsers();
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    let bad = blocks_payload(0, json!([{ "kind": { "type": "paragraph", marker: 1 } }]));
    let reason = checker.blocks_frame(&bad, &mut sink).unwrap_err();
    assert!(!format!("{reason:?}").contains(marker));
    for reject in [
        HelloReject::Malformed,
        HelloReject::Kind,
        HelloReject::SelfApplied,
    ] {
        assert!(!format!("{reject} {reject:?}").contains(marker));
    }
}

// ---------------------------------------------------------------------------
// hello
// ---------------------------------------------------------------------------

fn hello_json() -> Value {
    json!({
        "protocol": 1,
        "worker_kind": "test_echo",
        "worker_version": "0.1.0",
        "locked": true,
        "self_applied": ["landlock", "landlock_net", "seccomp", "no_dump"],
        "landlock_abi": 4,
        "net_check": "socket_denied"
    })
}

fn check(value: &Value, platform: Platform) -> Result<Hello, HelloReject> {
    let kind = WorkerKind::Test(clairmap_contracts::worker::TestKind::new("test_echo").unwrap());
    let expect = HelloExpect {
        kind: &kind,
        version: "0.1.0",
        platform,
    };
    check_hello(&bytes(value), &expect)
}

#[test]
fn sbx_006_hello_fields_are_checked_one_by_one() {
    assert!(check(&hello_json(), Platform::Linux).is_ok());
    let cases: Vec<(&str, Value, HelloReject)> = vec![
        ("protocol", json!(2), HelloReject::Protocol),
        ("worker_kind", json!("test_other"), HelloReject::Kind),
        ("worker_kind", json!("selfcheck"), HelloReject::Kind),
        ("worker_kind", json!("parse_pdf"), HelloReject::Malformed),
        ("worker_version", json!("0.1.1"), HelloReject::Version),
        ("locked", json!(false), HelloReject::NotLocked),
        (
            "self_applied",
            json!(["landlock", "landlock"]),
            HelloReject::SelfApplied,
        ),
        (
            "self_applied",
            json!(["seatbelt"]),
            HelloReject::SelfApplied,
        ),
        ("self_applied", json!(["unknown"]), HelloReject::Malformed),
        ("landlock_abi", json!(3), HelloReject::SelfApplied),
        ("landlock_abi", json!(256), HelloReject::Malformed),
        (
            "net_check",
            json!("afd_endpoint_denied"),
            HelloReject::NetCheck,
        ),
        ("net_check", json!("passed"), HelloReject::Malformed),
    ];
    for (field, value, expected) in cases {
        let mut hello = hello_json();
        hello[field] = value.clone();
        assert_eq!(
            check(&hello, Platform::Linux).unwrap_err(),
            expected,
            "{field}={value}"
        );
    }
    // 未知字段、缺字段。
    let mut extra = hello_json();
    extra["extra"] = json!(1);
    assert_eq!(
        check(&extra, Platform::Linux).unwrap_err(),
        HelloReject::Malformed
    );
    let mut missing = hello_json();
    missing.as_object_mut().unwrap().remove("locked");
    assert_eq!(
        check(&missing, Platform::Linux).unwrap_err(),
        HelloReject::Malformed
    );
}

#[test]
fn sbx_006_hello_self_report_must_be_consistent_with_the_platform() {
    // L1：没有 Landlock，ABI 必须为 0。
    let mut l1 = hello_json();
    l1["self_applied"] = json!(["seccomp", "no_dump"]);
    l1["landlock_abi"] = json!(0);
    assert!(check(&l1, Platform::Linux).is_ok());
    l1["landlock_abi"] = json!(3);
    assert_eq!(
        check(&l1, Platform::Linux).unwrap_err(),
        HelloReject::SelfApplied
    );
    // landlock_scope 要求 ABI ≥ 6；landlock_net 不能单独出现。
    let mut scope = hello_json();
    scope["self_applied"] = json!(["landlock", "landlock_scope"]);
    scope["landlock_abi"] = json!(5);
    assert_eq!(
        check(&scope, Platform::Linux).unwrap_err(),
        HelloReject::SelfApplied
    );
    scope["landlock_abi"] = json!(6);
    assert!(check(&scope, Platform::Linux).is_ok());
    let mut lone = hello_json();
    lone["self_applied"] = json!(["landlock_net"]);
    lone["landlock_abi"] = json!(4);
    assert_eq!(
        check(&lone, Platform::Linux).unwrap_err(),
        HelloReject::SelfApplied
    );
    // Windows：没有 Landlock 与 seccomp，ABI 为 0，网络自检是 AFD 的两种之一。
    let mut windows = hello_json();
    windows["self_applied"] = json!([]);
    windows["landlock_abi"] = json!(0);
    windows["net_check"] = json!("afd_connect_denied");
    assert!(check(&windows, Platform::Windows).is_ok());
    windows["net_check"] = json!("socket_denied");
    assert_eq!(
        check(&windows, Platform::Windows).unwrap_err(),
        HelloReject::NetCheck
    );
    windows["net_check"] = json!("afd_endpoint_denied");
    windows["self_applied"] = json!(["seccomp"]);
    assert_eq!(
        check(&windows, Platform::Windows).unwrap_err(),
        HelloReject::SelfApplied
    );
}

// ---------------------------------------------------------------------------
// ir-head 与身份字段
// ---------------------------------------------------------------------------

#[test]
fn sbx_006_ir_head_identity_fields_must_match_the_core_record() {
    let parsers = parsers();
    let run = |change: &dyn Fn(&mut Value)| {
        let mut head = head_json();
        change(&mut head);
        let mut sink = recorder();
        checker(&parsers).head(&bytes(&head), &mut sink)
    };
    assert_eq!(run(&|_| {}), Ok(()));
    // 填了别的文档的哈希或长度：协议违规（规范第 11.3 节）。
    assert_eq!(
        run(&|h| h["sha256"] = json!(other_sha_hex())),
        Err(Reason::ProtocolViolation)
    );
    assert_eq!(
        run(&|h| h["sha256"] = json!(sha_hex().to_uppercase())),
        Err(Reason::ProtocolViolation)
    );
    assert_eq!(
        run(&|h| h["size"] = json!(43)),
        Err(Reason::ProtocolViolation)
    );
    // 没登记的解析器、登记过的解析器配错版本。
    assert_eq!(
        run(&|h| h["parser"] = json!({ "id": "evil", "version": "1.0.0" })),
        Err(Reason::ProtocolViolation)
    );
    assert_eq!(
        run(&|h| h["parser"] = json!({ "id": "clairmap.test", "version": "2.0.0" })),
        Err(Reason::ProtocolViolation)
    );
    // IR 版本、识别结果的字符串规则、未知字段：不合 Schema。
    assert_eq!(
        run(&|h| h["ir_version"] = json!(2)),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        run(&|h| h["format"]["detected"] = json!("")),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        run(&|h| h["format"]["detected"] = json!("a\u{0}b")),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        run(&|h| h["format"]["detected"] = json!("x".repeat(17))),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        run(&|h| h["declared_extension"] = json!("txt")),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        run(&|h| h["quality"] = json!([])),
        Err(Reason::SchemaInvalid)
    );
    // 不是 JSON：帧层的协议违规。
    let mut sink = recorder();
    assert_eq!(
        checker(&parsers).head(b"{\"ir_ver", &mut sink),
        Err(Reason::ProtocolViolation)
    );
}

#[test]
fn sbx_006_accepted_head_takes_identity_from_the_core() {
    struct Capture(Option<AcceptedHead>);
    impl IrSink for Capture {
        fn head(&mut self, head: AcceptedHead) -> Result<(), Reason> {
            self.0 = Some(head);
            Ok(())
        }
        fn block(&mut self, _: AcceptedBlock) -> Result<(), Reason> {
            Ok(())
        }
        fn child_ref(&mut self, _: ChildRef) -> Result<(), Reason> {
            Ok(())
        }
        fn external_ref(&mut self, _: AcceptedExternalRef) -> Result<(), Reason> {
            Ok(())
        }
        fn finish(&mut self, _: &[QualityFlag]) -> Result<(), Reason> {
            Ok(())
        }
    }
    let parsers = parsers();
    let mut capture = Capture(None);
    let mut checker = checker(&parsers);
    checker
        .head(&bytes(&head_json()), &mut capture)
        .expect("合格");
    let head = capture.0.expect("交给了落库接口");
    assert_eq!(head.sha256, sha_hex());
    assert_eq!(head.size, 42);
    assert_eq!(head.declared_extension.as_deref(), Some("txt"));
    assert_eq!(head.parser, parsers[0]);
    assert_eq!(checker.parser(), Some(&parsers[0]));
}

// ---------------------------------------------------------------------------
// ir-blocks
// ---------------------------------------------------------------------------

#[test]
fn sbx_006_structure_refs_are_bounded_and_versioned() {
    let parsers = [ParserInfo {
        id: "clairmap.config".into(),
        version: "1.0.0".into(),
    }];
    let mut head = head_json();
    head["parser"]["id"] = json!("clairmap.config");
    let mut frame = json!({
        "kind": {"type": "key_value", "key": "account"},
        "locator": {
            "source_span": {"start": 10, "end": 20},
            "structure": {
                "version": 1,
                "path": [{"kind": "key", "name": "account"}],
                "record": {"kind": "object", "start": 4},
            }
        }
    });
    let run = |frame: &Value, enabled| {
        let mut sink = recorder();
        let mut check = checker(&parsers).with_structure(enabled);
        check.head(&bytes(&head), &mut sink).expect("配置文档头");
        check.blocks_frame(&blocks_payload(0, json!([frame])), &mut sink)?;
        Ok(sink.blocks.pop().expect("块").1)
    };
    let structured_id = run(&frame, true).expect("启用后接收合法结构");
    assert_eq!(run(&frame, false), Err(Reason::SchemaInvalid));
    let mut legacy = frame.clone();
    legacy["locator"]
        .as_object_mut()
        .unwrap()
        .remove("structure");
    assert_eq!(run(&legacy, false), Ok(structured_id.clone()));
    assert_eq!(run(&legacy, true), Ok(structured_id));
    for (pointer, bad) in [
        ("/locator/structure/version", json!(2)),
        ("/locator/structure/record/start", json!(11)),
        ("/locator/source_span/end", json!(169)),
        ("/locator/structure/path/0/name", json!("a".repeat(17))),
        ("/locator/structure/path/0/name", json!("bad\u{0000}name")),
        (
            "/locator/structure/path",
            json!(vec![json!({"kind": "index", "index": 0}); 65]),
        ),
        (
            "/locator/structure/path",
            json!([{"kind": "index", "index": 169}]),
        ),
        (
            "/locator/structure/record",
            json!({"kind": "object", "start": 1, "extra": 1}),
        ),
    ] {
        let mut invalid = frame.clone();
        *invalid.pointer_mut(pointer).unwrap() = bad;
        assert_eq!(run(&invalid, true), Err(Reason::SchemaInvalid));
    }
    frame["locator"]["structure"]["label"] = json!("username");
    assert_eq!(run(&frame, true), Err(Reason::SchemaInvalid));
}

#[test]
fn sbx_006_blocks_use_arrival_order_and_reject_forward_parents() {
    let parsers = parsers();
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    let frame = blocks_payload(
        0,
        json!([
            { "kind": { "type": "table", "rows": 1, "columns": 1 } },
            { "kind": { "type": "table_cell", "row": 0, "column": 0, "row_span": 1, "col_span": 1 },
              "text": "v", "parent": 0 }
        ]),
    );
    checker.blocks_frame(&frame, &mut sink).expect("合格");
    assert_eq!(checker.blocks(), 2);
    assert_eq!(sink.blocks[1].2, Some(0));
    // first 写在 blocks 之后也一样核对。
    let late_first = br#"{"blocks":[{"kind":{"type":"paragraph"},"parent":1}],"first":2}"#;
    checker.blocks_frame(late_first, &mut sink).expect("合格");
    assert_eq!(checker.blocks(), 3);

    // 失败的帧会终止整个会话，所以每个失败用例都从一个新的、已收到 2 块的状态开始。
    let fresh = |sink: &mut Recorder| {
        let mut checker = with_head(&parsers, sink);
        let two = json!([{ "kind": { "type": "paragraph" } }, { "kind": { "type": "paragraph" } }]);
        checker.blocks_frame(&blocks_payload(0, two), sink).unwrap();
        checker
    };
    // first 必须等于此前已收到的块数（first 在前、在后两种写法）。
    for first in [0, 1, 3] {
        let block = r#"{"kind":{"type":"paragraph"}}"#;
        for frame in [
            format!(r#"{{"first":{first},"blocks":[{block}]}}"#),
            format!(r#"{{"blocks":[{block}],"first":{first}}}"#),
        ] {
            let mut sink = recorder();
            let mut checker = fresh(&mut sink);
            assert_eq!(
                checker.blocks_frame(frame.as_bytes(), &mut sink),
                Err(Reason::SchemaInvalid),
                "{frame}"
            );
        }
    }
    // parent 前向引用、指向自己。
    for parent in [2, 3, 100, u32::MAX] {
        let mut sink = recorder();
        let mut checker = fresh(&mut sink);
        let frame = blocks_payload(
            2,
            json!([{ "kind": { "type": "paragraph" }, "parent": parent }]),
        );
        assert_eq!(
            checker.blocks_frame(&frame, &mut sink),
            Err(Reason::SchemaInvalid),
            "parent={parent}"
        );
    }
}

#[test]
fn sbx_006_unit_block_kinds_reject_unknown_fields_that_the_contract_type_lets_through() {
    // 契约类型 `WireBlock` 的缺口：内部标签枚举的单元变体不执行 deny_unknown_fields。
    let lenient = br#"{"first":0,"blocks":[{"kind":{"type":"paragraph","x":1}}]}"#;
    assert!(
        decode_control::<IrBlocks>(lenient).is_ok(),
        "契约类型的缺口仍在（修好后这一行改为 is_err）"
    );
    let parsers = parsers();
    for kind in [
        r#"{"type":"paragraph","x":1}"#,
        r#"{"type":"text_line","level":1}"#,
        r#"{"type":"notes","type":"notes"}"#,
        r#"{"type":"heading","level":1,"x":2}"#,
        r#"{"type":"heading","level":1,"level":2}"#,
        r#"{"level":1}"#,
        r#"{"type":"nope"}"#,
    ] {
        let frame = format!(r#"{{"first":0,"blocks":[{{"kind":{kind}}}]}}"#);
        let mut sink = recorder();
        let mut checker = with_head(&parsers, &mut sink);
        assert_eq!(
            checker.blocks_frame(frame.as_bytes(), &mut sink),
            Err(Reason::SchemaInvalid),
            "{kind}"
        );
    }
    // 块本身的重复字段。
    let duplicate = br#"{"first":0,"blocks":[{"kind":{"type":"notes"},"text":"a","text":"b"}]}"#;
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    assert_eq!(
        checker.blocks_frame(duplicate, &mut sink),
        Err(Reason::SchemaInvalid)
    );
    // 合格的各种写法照常接受。
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    let ok = json!([
        { "kind": { "type": "notes" } },
        { "kind": { "type": "code", "language": null }, "parent": null, "hidden": null, "confidence": null },
        { "kind": { "type": "revision", "change": "deleted", "author": "a" }, "origin": "strings" }
    ]);
    checker
        .blocks_frame(&blocks_payload(0, ok), &mut sink)
        .expect("合格");
    assert_eq!(checker.blocks(), 3);
}

#[test]
fn sbx_005_block_limits_are_cumulative_across_frames() {
    let parsers = parsers();
    let mut sink = Recorder::default();
    let mut checker = IrChecker::new(
        identity(&parsers),
        TaskLimits {
            max_blocks: 5,
            ..limits()
        },
    );
    checker.head(&bytes(&head_json()), &mut sink).unwrap();
    let three = json!([{ "kind": { "type": "paragraph" } }, { "kind": { "type": "paragraph" } },
                       { "kind": { "type": "paragraph" } }]);
    checker
        .blocks_frame(&blocks_payload(0, three.clone()), &mut sink)
        .unwrap();
    assert_eq!(
        checker.blocks_frame(&blocks_payload(3, three), &mut sink),
        Err(Reason::SchemaInvalid)
    );
}

#[test]
fn sbx_005_block_depth_text_and_string_limits() {
    let parsers = parsers();
    // 嵌套深度上限 4：0 ← 1 ← 2 ← 3 合格，第 5 层不合格。
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    let chain = json!([
        { "kind": { "type": "paragraph" } },
        { "kind": { "type": "paragraph" }, "parent": 0 },
        { "kind": { "type": "paragraph" }, "parent": 1 },
        { "kind": { "type": "paragraph" }, "parent": 2 }
    ]);
    checker
        .blocks_frame(&blocks_payload(0, chain), &mut sink)
        .unwrap();
    let too_deep = json!([{ "kind": { "type": "paragraph" }, "parent": 3 }]);
    assert_eq!(
        checker.blocks_frame(&blocks_payload(4, too_deep), &mut sink),
        Err(Reason::SchemaInvalid)
    );
    let sibling = json!([{ "kind": { "type": "paragraph" }, "parent": 2 }]);
    checker
        .blocks_frame(&blocks_payload(4, sibling), &mut sink)
        .unwrap();

    let reject = |block: Value| {
        let mut sink = recorder();
        let mut checker = with_head(&parsers, &mut sink);
        checker.blocks_frame(&blocks_payload(0, json!([block])), &mut sink)
    };
    // 正文上限 64 字节，非正文字符串上限 16 字节；按字节计。
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph" }, "text": "a".repeat(64) })),
        Ok(())
    );
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph" }, "text": "a".repeat(65) })),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph" }, "text": "中".repeat(22) })),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(json!({ "kind": { "type": "key_value", "key": "k".repeat(17) } })),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(
            json!({ "kind": { "type": "metadata", "name": "n" }, "locator": { "sheet": "s".repeat(17) } })
        ),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(json!({ "kind": { "type": "comment", "author": "a".repeat(17) } })),
        Err(Reason::SchemaInvalid)
    );
    // NUL（JSON 转义写法）：拒收（ir.md 第 7 节）。
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph" }, "text": "a\u{0}b" })),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph" }, "locator": { "member": "\u{0}" } })),
        Err(Reason::SchemaInvalid)
    );
    // 零宽与双向控制字符原样保留，不拒收。
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph" }, "text": "a\u{200B}\u{202E}b" })),
        Ok(())
    );
    // 数值：置信度 0–1、坐标有限、区间起点不大于终点。
    assert_eq!(
        reject(json!({ "kind": { "type": "text_line" }, "confidence": 1.5 })),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(
            json!({ "kind": { "type": "text_line" }, "locator": { "source_span": { "start": 5, "end": 4 } } })
        ),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(
            json!({ "kind": { "type": "image" }, "locator": { "bbox": { "x": 1e39, "y": 0, "width": 1, "height": 1, "unit": "px" } } })
        ),
        Err(Reason::SchemaInvalid)
    );
    // 未知字段（块、kind、locator 三处）与非法 JSON。
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph" }, "id": "blk_x" })),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph", "level": 1 } })),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        reject(json!({ "kind": { "type": "paragraph" }, "locator": { "row": 1 } })),
        Err(Reason::SchemaInvalid)
    );
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    let mut invalid_utf8 =
        br#"{"first":0,"blocks":[{"kind":{"type":"paragraph"},"text":""#.to_vec();
    invalid_utf8.extend_from_slice(&[0xC3, 0x28, b'"', b'}', b']', b'}']);
    assert_eq!(
        checker.blocks_frame(&invalid_utf8, &mut sink),
        Err(Reason::ProtocolViolation)
    );
}

#[test]
fn sbx_006_streaming_decoders_accept_exactly_what_the_contract_types_accept() {
    let block = json!({ "kind": { "type": "paragraph" }, "text": "x" });
    let blocks_samples = vec![
        json!({ "first": 0, "blocks": [] }),
        json!({ "first": 0, "blocks": [block.clone()] }),
        json!({ "blocks": [block.clone()], "first": 0 }),
        json!({ "first": 0 }),
        json!({ "blocks": [] }),
        json!({ "first": 0, "blocks": [], "extra": 1 }),
        json!({ "first": "0", "blocks": [] }),
        json!({ "first": 0, "blocks": {} }),
        json!({ "first": 0, "blocks": [1] }),
        json!({}),
    ];
    let raw_blocks: Vec<&[u8]> = vec![
        br#"{"first":0,"first":0,"blocks":[]}"#,
        br#"{"first":0,"blocks":[],"blocks":[]}"#,
        br#"{"first":0,"blocks":[]"#,
        b"[0,[]]",
    ];
    let parsers = parsers();
    let mut payloads: Vec<Vec<u8>> = blocks_samples.iter().map(bytes).collect();
    payloads.extend(raw_blocks.iter().map(|raw| raw.to_vec()));
    for payload in &payloads {
        let contract = decode_control::<IrBlocks>(payload).is_ok();
        let mut sink = recorder();
        let mut checker = with_head(&parsers, &mut sink);
        let streamed = checker.blocks_frame(payload, &mut sink).is_ok();
        assert_eq!(streamed, contract, "{}", String::from_utf8_lossy(payload));
    }

    let child = json!({ "name": "a", "sha256": sha_hex(), "size": 1, "relation": "attachment" });
    let refs_samples = [
        json!({}),
        json!({ "children": [child.clone()] }),
        json!({ "external_refs": [{ "kind": "other", "target": "" }] }),
        json!({ "external_refs": [], "children": [] }),
        json!({ "children": [child.clone()], "extra": [] }),
        json!({ "children": [{ "name": "a" }] }),
        json!({ "external_refs": [{ "kind": "nope", "target": "" }] }),
        json!({ "external_refs": "x" }),
    ];
    let raw_refs: Vec<&[u8]> = vec![
        br#"{"children":[],"children":[]}"#,
        br#"{"external_refs":[],"external_refs":[]}"#,
        b"[[],[]]",
    ];
    let mut payloads: Vec<Vec<u8>> = refs_samples.iter().map(bytes).collect();
    payloads.extend(raw_refs.iter().map(|raw| raw.to_vec()));
    let digests = [ChildDigest {
        sha256: SHA_BYTES,
        size: 1,
    }];
    for payload in &payloads {
        let contract = decode_control::<IrRefs>(payload).is_ok();
        let mut sink = recorder();
        let mut checker = with_head(&parsers, &mut sink);
        let streamed = checker.refs_frame(payload, &digests, &mut sink).is_ok();
        assert_eq!(streamed, contract, "{}", String::from_utf8_lossy(payload));
    }
}

// ---------------------------------------------------------------------------
// ir-refs
// ---------------------------------------------------------------------------

#[test]
fn sbx_006_child_refs_must_match_child_frames_in_order() {
    let parsers = parsers();
    let digests = [
        ChildDigest {
            sha256: SHA_BYTES,
            size: 3,
        },
        ChildDigest {
            sha256: [0xCD; 32],
            size: 5,
        },
    ];
    let child = |sha: String, size: u64| json!({ "name": "member.txt", "sha256": sha, "size": size, "relation": "archive_member" });
    let run = |children: Value| {
        let mut sink = recorder();
        let mut checker = with_head(&parsers, &mut sink);
        checker.refs_frame(
            &bytes(&json!({ "children": children })),
            &digests,
            &mut sink,
        )
    };
    assert_eq!(
        run(json!([child(sha_hex(), 3), child(other_sha_hex(), 5)])),
        Ok(())
    );
    // 顺序颠倒、哈希不同、长度不同、比 child 帧多。
    assert_eq!(
        run(json!([child(other_sha_hex(), 5)])),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        run(json!([child(other_sha_hex(), 3)])),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        run(json!([child(sha_hex(), 4)])),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        run(json!([
            child(sha_hex(), 3),
            child(other_sha_hex(), 5),
            child(sha_hex(), 3)
        ])),
        Err(Reason::SchemaInvalid)
    );
    // 名字超长或含 NUL。
    assert_eq!(
        run(
            json!([{ "name": "n".repeat(17), "sha256": sha_hex(), "size": 3, "relation": "attachment" }])
        ),
        Err(Reason::SchemaInvalid)
    );
    // 跨帧累计：两帧各一个，合起来与 child 帧一一对应；子文件引用数上限 3。
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    for (sha, size) in [(sha_hex(), 3), (other_sha_hex(), 5)] {
        checker
            .refs_frame(
                &bytes(&json!({ "children": [child(sha, size)] })),
                &digests,
                &mut sink,
            )
            .unwrap();
    }
    assert_eq!(checker.child_refs(), 2);
}

#[test]
fn sbx_006_external_refs_are_bounded_and_point_only_at_received_blocks() {
    let parsers = parsers();
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    let two = json!([{ "kind": { "type": "paragraph" } }, { "kind": { "type": "paragraph" } }]);
    checker
        .blocks_frame(&blocks_payload(0, two), &mut sink)
        .unwrap();
    let ext = |block: Option<u32>| match block {
        Some(block) => json!({ "kind": "unc_path", "target": "\\\\h\\s", "block": block }),
        None => json!({ "kind": "unc_path", "target": "\\\\h\\s" }),
    };
    let refs = |items: Vec<Value>| bytes(&json!({ "external_refs": items }));
    checker
        .refs_frame(
            &refs(vec![ext(Some(0)), ext(Some(1)), ext(None)]),
            &[],
            &mut sink,
        )
        .unwrap();
    assert_eq!(sink.external_refs, vec![Some(0), Some(1), None]);
    // 越界引用。
    assert_eq!(
        checker.refs_frame(&refs(vec![ext(Some(2))]), &[], &mut sink),
        Err(Reason::SchemaInvalid)
    );
    // 目标超长、含 NUL。
    assert_eq!(
        checker.refs_frame(
            &refs(vec![
                json!({ "kind": "hyperlink", "target": "h".repeat(17) })
            ]),
            &[],
            &mut sink
        ),
        Err(Reason::SchemaInvalid)
    );
    // 外部引用数上限 5：已有 3 个，再来 3 个超限。
    assert_eq!(
        checker.refs_frame(&refs(vec![ext(None), ext(None), ext(None)]), &[], &mut sink),
        Err(Reason::SchemaInvalid)
    );
}

// ---------------------------------------------------------------------------
// done
// ---------------------------------------------------------------------------

fn done(status: DoneStatus, stats: DoneStats, quality: Vec<QualityFlag>) -> Done {
    Done {
        status,
        redirect_to: None,
        quality,
        stats,
        warnings: Default::default(),
        password_index: None,
    }
}

#[test]
fn sbx_006_done_stats_must_equal_the_core_counts() {
    let parsers = parsers();
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    checker
        .blocks_frame(
            &blocks_payload(0, json!([{ "kind": { "type": "paragraph" } }])),
            &mut sink,
        )
        .unwrap();
    let right = DoneStats {
        blocks: 1,
        ..DoneStats::default()
    };
    assert_eq!(
        checker.check_done(&done(DoneStatus::Ok, right, vec![]), 0),
        Ok(())
    );
    for wrong in [
        DoneStats { blocks: 2, ..right },
        DoneStats {
            children: 1,
            ..right
        },
        DoneStats {
            external_refs: 1,
            ..right
        },
    ] {
        assert_eq!(
            checker.check_done(&done(DoneStatus::Ok, wrong, vec![]), 0),
            Err(Reason::ProtocolViolation)
        );
        assert_eq!(
            checker.check_done(&done(DoneStatus::Failed, wrong, vec![]), 0),
            Err(Reason::ProtocolViolation)
        );
    }
    // 略去而不标 truncated。
    for omitted in [
        DoneStats {
            omitted_blocks: 1,
            ..right
        },
        DoneStats {
            omitted_children: 1,
            ..right
        },
        DoneStats {
            omitted_bytes: 1,
            ..right
        },
        DoneStats {
            truncated_texts: 1,
            ..right
        },
    ] {
        assert_eq!(
            checker.check_done(&done(DoneStatus::Ok, omitted, vec![]), 0),
            Err(Reason::SchemaInvalid)
        );
        assert_eq!(
            checker.check_done(
                &done(DoneStatus::Ok, omitted, vec![QualityFlag::Truncated]),
                0
            ),
            Ok(())
        );
    }
    // ok 时子文件引用数必须等于 child 帧数；失败状态下不要求。
    let with_child = DoneStats {
        children: 1,
        ..right
    };
    assert_eq!(
        checker.check_done(&done(DoneStatus::Ok, with_child, vec![]), 1),
        Err(Reason::SchemaInvalid)
    );
    assert_eq!(
        checker.check_done(&done(DoneStatus::Failed, with_child, vec![]), 1),
        Ok(())
    );
    // redirect_to 当且仅当 redirect；quality 至多 16 项。
    let mut stray = done(DoneStatus::Ok, right, vec![]);
    stray.redirect_to = Some(clairmap_contracts::worker::MagicFamily::Pdf);
    assert_eq!(
        checker.check_done(&stray, 0),
        Err(Reason::ProtocolViolation)
    );
    let bare_redirect = done(DoneStatus::Redirect, right, vec![]);
    assert_eq!(
        checker.check_done(&bare_redirect, 0),
        Err(Reason::ProtocolViolation)
    );
    let many = done(DoneStatus::Ok, right, vec![QualityFlag::OcrApplied; 17]);
    assert_eq!(checker.check_done(&many, 0), Err(Reason::ProtocolViolation));
}

// ---------------------------------------------------------------------------
// 块 ID 与定位的 JCS
// ---------------------------------------------------------------------------

#[test]
fn prs_001_block_ids_follow_the_formula_and_count_same_locator_ordinals() {
    let parsers = parsers();
    let mut sink = recorder();
    let mut checker = with_head(&parsers, &mut sink);
    let line = |n: u32| json!({ "kind": { "type": "text_line" }, "locator": { "line_start": n, "line_end": n } });
    checker
        .blocks_frame(
            &blocks_payload(0, json!([line(1), line(1), line(2)])),
            &mut sink,
        )
        .unwrap();
    // 同定位序号跨帧继续计数。
    checker
        .blocks_frame(&blocks_payload(3, json!([line(1)])), &mut sink)
        .unwrap();
    let jcs = r#"{"line_end":1,"line_start":1}"#;
    let expected = |ordinal: u32| block_id(&sha_hex(), "clairmap.test@1.0.0", jcs, ordinal);
    assert_eq!(sink.blocks[0].1, expected(0));
    assert_eq!(sink.blocks[1].1, expected(1));
    assert_eq!(sink.blocks[3].1, expected(2));
    assert_eq!(
        sink.blocks[2].1,
        block_id(
            &sha_hex(),
            "clairmap.test@1.0.0",
            r#"{"line_end":2,"line_start":2}"#,
            0
        )
    );
    let ids: std::collections::HashSet<&String> = sink.blocks.iter().map(|b| &b.1).collect();
    assert_eq!(ids.len(), 4);
    // 公式本身：blk_ + SHA-256 的前 16 字节的十六进制。
    let mut hasher = Sha256::new();
    hasher.update(format!("{}\u{0}clairmap.test@1.0.0\u{0}{jcs}\u{0}0", sha_hex()).as_bytes());
    let digest = hasher.finalize();
    assert_eq!(expected(0), format!("blk_{}", hex_lower(&digest[..16])));
    assert_eq!(expected(0).len(), 36);
    // 换一个登记的解析器，ID 随之变化。
    let mut other_sink = recorder();
    let mut other = checker_with_parser(&parsers, "clairmap.other", "2.0.0", &mut other_sink);
    other
        .blocks_frame(&blocks_payload(0, json!([line(1)])), &mut other_sink)
        .unwrap();
    assert_ne!(other_sink.blocks[0].1, expected(0));
}

fn checker_with_parser<'a>(
    parsers: &'a [ParserInfo],
    id: &str,
    version: &str,
    sink: &mut Recorder,
) -> IrChecker<'a> {
    let mut head = head_json();
    head["parser"] = json!({ "id": id, "version": version });
    let mut checker = checker(parsers);
    checker.head(&bytes(&head), sink).expect("合格");
    checker
}

#[test]
fn prs_001_locator_jcs_sorts_keys_and_formats_numbers_like_ecmascript() {
    assert_eq!(locator_jcs(&Locator::default()), "{}");
    let locator = Locator {
        page: Some(3),
        bbox: Some(BBox {
            x: 0.1,
            y: 100.0,
            width: 1.5,
            height: 1e-7,
            unit: BBoxUnit::Pt,
        }),
        sheet: Some("表\"1\\\n".into()),
        cell: Some("B3:C4".into()),
        slide: Some(2),
        line_start: Some(10),
        line_end: Some(12),
        member: Some("a/\u{1}b".into()),
        source_span: Some(clairmap_contracts::common::Span { start: 4, end: 9 }),
        record: Some(7),
        structure: None,
    };
    assert_eq!(
        locator_jcs(&locator),
        concat!(
            r#"{"bbox":{"height":1e-7,"unit":"pt","width":1.5,"x":0.1,"y":100},"cell":"B3:C4","#,
            r#""line_end":12,"line_start":10,"member":"a/\u0001b","page":3,"record":7,"#,
            r#""sheet":"表\"1\\\n","slide":2,"source_span":{"end":9,"start":4}}"#
        )
    );
    let number = |value: f32| {
        let mut out = String::new();
        push_f32(&mut out, value);
        out
    };
    assert_eq!(number(0.0), "0");
    assert_eq!(number(-0.0), "0");
    assert_eq!(number(-2.5), "-2.5");
    assert_eq!(number(1e21), "1e+21");
    assert_eq!(number(1e20), "100000000000000000000");
    assert_eq!(number(0.000001), "0.000001");
    assert_eq!(number(1.25e-7), "1.25e-7");
    assert_eq!(number(123.456), "123.456");
    assert_eq!(number(f32::MAX), "3.4028235e+38");
    // f32 的最短往返十进制与 serde_json 写出的一致。
    for value in [0.1f32, 1.5, 100.0, 123.456, 3.3333333] {
        assert_eq!(
            number(value),
            serde_json::to_string(&value)
                .unwrap()
                .trim_end_matches(".0")
        );
    }
}

// ---------------------------------------------------------------------------
// 内存纪律
// ---------------------------------------------------------------------------

#[test]
fn sbx_005_many_empty_references_do_not_grow_core_memory() {
    let parsers = parsers();
    let mut sink = Recorder::default();
    let mut checker = IrChecker::new(
        identity(&parsers),
        TaskLimits {
            max_blocks: 200_000,
            max_external_refs: 200_000,
            ..limits()
        },
    );
    checker.head(&bytes(&head_json()), &mut sink).unwrap();
    let baseline = checker.retained_bytes();
    // 20 万个空的外部引用，分 10 帧：只计数，不保留。
    let empty = r#"{"kind":"other","target":""}"#;
    for _ in 0..10 {
        let items = vec![empty; 20_000].join(",");
        let frame = format!(r#"{{"external_refs":[{items}]}}"#);
        assert!(frame.len() < MAX_FRAME_BYTES as usize);
        checker
            .refs_frame(frame.as_bytes(), &[], &mut sink)
            .unwrap();
    }
    assert_eq!(checker.external_refs(), 200_000);
    assert_eq!(
        checker.retained_bytes(),
        baseline,
        "外部引用不得占用核心内存"
    );

    // 20 万个空块（同一个缺省定位）：每块只留深度与序号表，序号表只有一项。
    let mut output = 0usize;
    for frame_index in 0..10u32 {
        let items = vec![r#"{"kind":{"type":"paragraph"}}"#; 20_000].join(",");
        let frame = format!(r#"{{"first":{},"blocks":[{items}]}}"#, frame_index * 20_000);
        output += frame.len();
        checker.blocks_frame(frame.as_bytes(), &mut sink).unwrap();
    }
    assert_eq!(checker.blocks(), 200_000);
    let retained = checker.retained_bytes();
    assert!(retained <= 2 * 2 * 200_000 + 4096, "{retained}");
    assert!(
        retained < output / 4,
        "核心保留的内存远小于收到的输出：{retained} / {output}"
    );
}

#[test]
fn sbx_005_distinct_locators_cost_a_bounded_amount_per_block() {
    let parsers = parsers();
    let mut sink = Recorder::default();
    let mut checker = IrChecker::new(
        identity(&parsers),
        TaskLimits {
            max_blocks: 100_000,
            ..limits()
        },
    );
    checker.head(&bytes(&head_json()), &mut sink).unwrap();
    let items: Vec<String> = (1..=100_000u32)
        .map(|n| format!(r#"{{"kind":{{"type":"text_line"}},"locator":{{"line_start":{n}}}}}"#))
        .collect();
    let frame = format!(r#"{{"first":0,"blocks":[{}]}}"#, items.join(","));
    checker.blocks_frame(frame.as_bytes(), &mut sink).unwrap();
    let per_block = checker.retained_bytes() / 100_000;
    // 深度 2 字节 + 序号表一项（8 + 4 字节加控制字节，按容量的 2 次幂取整）。
    assert!(per_block <= 64, "{per_block}");
    assert!(checker.retained_bytes() < frame.len());
}

// ---------------------------------------------------------------------------
// DocumentSink
// ---------------------------------------------------------------------------

#[test]
fn prs_001_document_sink_assembles_ids_parents_and_external_ref_blocks() {
    let parsers = parsers();
    let mut sink = DocumentSink::new(1 << 20);
    let mut checker = checker(&parsers);
    checker.head(&bytes(&head_json()), &mut sink).unwrap();
    let blocks = json!([
        { "kind": { "type": "image", "width": 10 } },
        { "kind": { "type": "text_line" }, "text": "OCR", "parent": 0, "origin": "ocr", "confidence": 0.9 }
    ]);
    checker
        .blocks_frame(&blocks_payload(0, blocks), &mut sink)
        .unwrap();
    let digests = [ChildDigest {
        sha256: SHA_BYTES,
        size: 7,
    }];
    let refs = json!({
        "children": [{ "name": "x.png", "sha256": sha_hex(), "size": 7, "relation": "embedded_image" }],
        "external_refs": [{ "kind": "external_image", "target": "http://t", "block": 1 }]
    });
    checker
        .refs_frame(&bytes(&refs), &digests, &mut sink)
        .unwrap();
    assert!(sink.take().is_none(), "finish 之前没有文档");
    sink.finish(&[QualityFlag::OcrApplied]).unwrap();
    let document = sink.take().expect("拼好的文档");
    assert_eq!(document.sha256, sha_hex());
    assert_eq!(document.size, 42);
    assert_eq!(document.format.declared_extension.as_deref(), Some("txt"));
    assert_eq!(document.parser, parsers[0]);
    assert_eq!(document.quality, vec![QualityFlag::OcrApplied]);
    assert_eq!(document.blocks.len(), 2);
    assert_eq!(
        document.blocks[1].parent.as_deref(),
        Some(document.blocks[0].id.as_str())
    );
    assert_eq!(document.children[0].relation, ChildRelation::EmbeddedImage);
    assert_eq!(
        document.external_refs[0].block_id.as_deref(),
        Some(document.blocks[1].id.as_str())
    );
    // 拼好的文档能按契约往返。
    let text = serde_json::to_string(&document).unwrap();
    let back: clairmap_contracts::ir::Document = serde_json::from_str(&text).unwrap();
    assert!(back == document);
}

#[test]
fn sbx_005_document_sink_enforces_its_memory_budget() {
    let parsers = parsers();
    let mut sink = DocumentSink::new(4096);
    let mut checker = IrChecker::new(
        identity(&parsers),
        TaskLimits {
            max_block_text: 1 << 20,
            ..limits()
        },
    );
    checker.head(&bytes(&head_json()), &mut sink).unwrap();
    let big = json!([{ "kind": { "type": "paragraph" }, "text": "x".repeat(8192) }]);
    assert_eq!(
        checker.blocks_frame(&blocks_payload(0, big), &mut sink),
        Err(Reason::OutputLimit)
    );
}

#[test]
fn sbx_006_hex_helpers_accept_only_lowercase_sha256() {
    assert_eq!(parse_sha256(&sha_hex()), Some(SHA_BYTES));
    assert_eq!(parse_sha256(&sha_hex().to_uppercase()), None);
    assert_eq!(parse_sha256(&sha_hex()[..63]), None);
    assert_eq!(parse_sha256(&format!("{}0", sha_hex())), None);
    assert_eq!(parse_sha256(&"g".repeat(64)), None);
    assert_eq!(
        parse_sha256("中中中中中中中中中中中中中中中中中中中中中中"),
        None
    );
}

#[test]
fn sbx_006_markdown_notice_array_is_limited_to_its_head_path() {
    use super::{ControlShape, prescan_shape};

    let valid = br#"{"format":{"markdown_tables":{"skipped_lines":[1,2,3]}}}"#;
    assert!(prescan_shape(valid, ControlShape::IrHead).is_ok());
    assert!(prescan(valid).is_err());
    for input in [
        br#"{"format":{"other":{"skipped_lines":[1,2,3]}}}"#.as_slice(),
        br#"{"format":{"markdown_tables":{"skipped_lines":[1,2,3,4,5,6,7,8,9,10,11]}}}"#,
        br#"{"format":{"markdown_tables":{"skipped_lines":[{"line":1}]}}}"#,
    ] {
        assert!(prescan_shape(input, ControlShape::IrHead).is_err());
    }
}
