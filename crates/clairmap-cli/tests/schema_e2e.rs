//! PLT-009：注册表里每一条命令都用 `--json` 真实运行（真实的 `clairmap` 二进制、沙盒里的临时目录），输出按 `schemas/` 校验。
//!
//! 一条测试覆盖全部命令：命令从注册表遍历，示例参数取自命令自己登记的 `sample`（与 `cargo test` 里的一致性测试同一份），
//! 再按命令的参数形态转成命令行，所以新增的命令自动被覆盖，不需要再写测试；漏登记 `sample` 又有必填参数的命令，
//! 注册表自己的检查（`commands::validate`）已经拒绝。信封按 `cli.envelope`、`data` 按命令登记的输出契约校验，
//! 示例参数按命令登记的参数契约校验（`schemas/` 里的 Schema 是唯一的对外约定，不是代码里的类型）。
//!
//! 每个命令用一个全新的沙盒：命令之间互不影响（如 `project archive` 之后不能再导入），也不依赖遍历的次序。
//! 示例参数函数在进程内经引擎准备状态（先建项目、先导入），用完即丢弃引擎，再由二进制在同一组目录上运行命令。

mod common;

use std::fs;

use clairmap_core::commands::{self, ArgKind, CommandSpec, Effect, Scope};
use common::{Sandbox, assert_matches_schema, write_file};
use serde_json::{Value, json};

/// 示例参数里一个值的命令行文本。
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// 把命令的示例参数（JSON 形态）转成命令行参数：命令路径，再按注册表里的参数形态逐个展开。
/// 是 `clairmap-cli` 里 `tree::params_of` 的逆运算，这里按注册表的形态独立写一遍，不借用被测的代码。
fn cli_args(spec: &CommandSpec, params: &Value) -> Vec<String> {
    let mut args: Vec<String> = spec.segments().iter().map(ToString::to_string).collect();
    for arg in spec.args {
        let Some(value) = params.get(arg.name) else {
            continue;
        };
        let long = format!("--{}", arg.long());
        match (arg.kind, value) {
            (_, Value::Null) | (ArgKind::Flag, Value::Bool(false)) => {}
            (ArgKind::Flag, Value::Bool(true)) => args.push(long),
            (ArgKind::Flag, other) => panic!("{}：开关的示例值应是布尔：{other}", spec.name),
            (ArgKind::Positional, Value::Array(items)) => args.extend(items.iter().map(text_of)),
            (ArgKind::Positional, other) => args.push(text_of(other)),
            (ArgKind::Option, Value::Array(items)) => {
                for item in items {
                    args.push(long.clone());
                    args.push(text_of(item));
                }
            }
            (ArgKind::Option, other) => {
                args.push(long);
                args.push(text_of(other));
            }
        }
    }
    args
}

/// 没有登记示例参数、又不带任何参数就能运行的项目命令（`batch list`、`doc list` 一类）要有数据才看得出输出的形状：
/// 先导入一小棵资料树、记一条笔记。
fn seed(sandbox: &Sandbox) {
    let root = sandbox.src().join("种子资料");
    write_file(&root, "甲.txt", "种子文件甲".as_bytes());
    write_file(&root, "子目录/乙.txt", "种子文件乙".as_bytes());
    write_file(&root, "子目录/乙副本.txt", "种子文件乙".as_bytes());
    sandbox
        .import(
            &[&root],
            &["--recursive", "--source", "种子来源", "--quiet"],
        )
        .success();
    sandbox
        .run_stdin(
            &[
                "note",
                "add",
                "--text",
                "-",
                "--source",
                "种子笔记",
                "--quiet",
            ],
            "种子笔记的正文".as_bytes(),
        )
        .success();
}

/// `key import` 的示例参数（`CommandSpec::sample`，只在测试构建里有：本测试经 clairmap-cli 开发依赖里的 `test-support` 特性拿到它）：
/// 不是 clairmap-core 自己的测试构建时，它绝不把已安装的主密钥移出密钥目录（只有 clairmap-core 自己的一致性测试才需要那样“装回”）。
#[test]
fn sec_014_the_key_import_sample_never_moves_an_installed_master_key() {
    let sandbox = Sandbox::new("sample-import");
    sandbox.init();
    let master = sandbox.keys().join("master.key");
    let before = fs::read(&master).expect("已安装的主密钥");
    let scratch = sandbox.root().join("scratch");
    fs::create_dir_all(&scratch).expect("建示例目录");
    let sample = commands::find("key.import")
        .expect("已登记")
        .sample
        .expect("有示例参数");
    let params = sample(&sandbox.engine(), &scratch);
    assert_eq!(
        fs::read(&master).expect("主密钥仍在密钥目录里"),
        before,
        "示例参数不得移动或改动真实的主密钥"
    );
    assert!(params["file"].as_str().is_some(), "{params}");
}

#[test]
fn grf_008_entity_show_notice_is_in_the_schema() {
    let value = json!({
        "entity": {
            "id": "ent_0123456789abcdef0123456789abcdef",
            "type": "account",
            "identity_kind": "deterministic",
            "label": "admin",
            "state": "confirmed",
            "sources": ["human"],
            "confidence": 1.0,
            "evidence_count": 1,
            "retired": false
        },
        "evidence": [],
        "aliases": [],
        "members": [],
        "notices": ["这一处另有判断认为是口令，已照你的决定保留为账号。"],
        "projection": {"state": "current"}
    });
    assert_matches_schema("cli.entity-show", &value);
}

#[test]
fn slow_ci_plt_009_every_registered_command_prints_json_that_matches_its_schema() {
    let mut checked: Vec<&str> = Vec::new();
    // 没有示例参数又有必填参数的命令：不知道怎么运行。注册表的检查不允许这种命令存在，所以应当为空。
    let mut cannot_run: Vec<&str> = Vec::new();

    for spec in commands::registry() {
        let sandbox = Sandbox::new("schema-all");
        let params = match spec.sample {
            Some(sample) => {
                // 只读且不自动初始化的项目命令仍需要已有项目才能输出成功信封。
                if spec.scope == Scope::Project
                    && spec.effect == Effect::ReadOnly
                    && !spec.needs_state
                {
                    sandbox.init();
                }
                let scratch = sandbox.root().join("scratch");
                fs::create_dir_all(&scratch).expect("建示例目录");
                let engine = sandbox.engine();
                // 引擎用完即丢：二进制随后在同一组目录上运行，不与它抢文件。
                sample(&engine, &scratch)
            }
            None if spec.args.iter().any(|arg| arg.required) => {
                cannot_run.push(spec.name);
                continue;
            }
            None => {
                if spec.scope == Scope::Project {
                    seed(&sandbox);
                }
                json!({})
            }
        };
        if let Some(contract) = spec.params {
            assert_matches_schema(contract, &params);
        }

        let args = cli_args(spec, &params);
        let mut argv: Vec<&str> = args.iter().map(String::as_str).collect();
        argv.push("--json");
        // `password add` 的口令不经命令行参数（红线 8、LLM-001）：它的示例参数声明了 `--stdin`，这里就从标准输入喂一行。
        let run = if spec.name == "password.add" {
            sandbox.run_stdin(&argv, "示例口令\n".as_bytes())
        } else if spec.name == "qa.ask" {
            argv.push("--stdin");
            sandbox.run_stdin(
                &argv,
                params["question"].as_str().expect("示例问题").as_bytes(),
            )
        } else {
            sandbox.run(&argv)
        };
        // `--json` 时标准输出恰好是一行信封；带结果的失败（PARTIAL、CHECK_FAILED）也有 data。
        let envelope = run.envelope();
        assert_matches_schema("cli.envelope", &envelope);
        // 需要人亲自确认的命令必须拒绝非交互调用。成功的输出契约用相同参数经确认入口再校验。
        if spec.name == "llm.template-save" {
            assert_eq!(run.code, 2);
            assert_eq!(envelope["ok"], false);
            assert_eq!(envelope["error"]["code"], "USAGE");
            assert!(
                envelope["error"]["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("没有交互终端"))
            );
            assert!(envelope.get("data").is_none());
            let engine = sandbox.engine();
            let confirmation = engine
                .human_confirmation(spec.name, &params)
                .expect("准备确认")
                .expect("必须亲自确认");
            let reply = engine
                .run_command_confirmed_by_human(spec.name, confirmation.params)
                .expect("已确认");
            assert!(reply.error.is_none());
            assert_matches_schema(spec.output.expect("登记了输出契约"), &reply.data);
            checked.push(spec.name);
            continue;
        }
        // 空库的示例 ID 不存在；校验错误信封，不伪造成功详情。
        if matches!(spec.name, "entity.show" | "relation.show" | "qa.cite") {
            assert_eq!(run.code, 3, "{}", spec.name);
            assert_eq!(envelope["ok"], false);
            assert_eq!(envelope["error"]["code"], "NOT_FOUND");
            assert!(envelope.get("data").is_none());
            checked.push(spec.name);
            continue;
        }
        // 问答的离线样例走真实登记与审计，以独立终态契约报告连接失败。
        if spec.name == "qa.ask" {
            assert_eq!(run.code, 12);
            assert_eq!(envelope["ok"], false);
            assert_eq!(envelope["error"]["code"], "QA_MODEL_FAILED");
            assert_matches_schema("cli.qa-terminal", &envelope["data"]);
            checked.push(spec.name);
            continue;
        }
        // 解析命令依赖沙箱（ADR-0035 D55、sandbox.md 第 14.3 节）：二进制旁没有 worker 时以 SANDBOX_UNAVAILABLE（7）带结果数据失败，
        // `doc reparse` 在队列没被消费时以 CONFLICT（4）带结果数据失败。其余命令只允许 0 / 10 / 11。
        // 切片 5 第 0 步冻结、命令体仍是占位的命令以 INTERNAL（1）带空结果失败（第一波接入后从这份清单里去掉）。
        const NOT_IMPLEMENTED: &[&str] = &[];
        let sandbox_dependent = matches!(spec.name, "parse.run" | "doc.reparse");
        let placeholder = NOT_IMPLEMENTED.contains(&spec.name);
        let allowed = matches!(run.code, 0 | 10 | 11)
            || (sandbox_dependent && matches!(run.code, 4 | 7))
            || (placeholder && run.code == 1);
        assert!(
            allowed,
            "{}：退出码 {}：{}\n{}",
            spec.name, run.code, run.stdout, run.stderr
        );
        assert_eq!(
            envelope["ok"] == true,
            run.code == 0,
            "{}：ok 与退出码不符：{envelope}",
            spec.name
        );
        let data = &envelope["data"];
        assert!(
            !data.is_null(),
            "{}：信封里没有 data：{envelope}",
            spec.name
        );
        let output = spec
            .output
            .unwrap_or_else(|| panic!("{} 没有登记输出契约", spec.name));
        assert_matches_schema(output, data);
        checked.push(spec.name);
    }

    assert!(
        cannot_run.is_empty(),
        "这些命令没有示例参数而有必填参数，没有被校验：{cannot_run:?}"
    );
    assert_eq!(
        checked.len(),
        commands::registry().len(),
        "注册表里的每一条命令（含 CLI 自己执行的 help）都要被运行并校验：{checked:?}"
    );
    // 新增的写命令、项目命令在其中：至少包含本阶段的命令。
    for name in [
        "init",
        "project.create",
        "import",
        "batch.list",
        "batch.show",
        "doc.list",
        "doc.show",
        "doc.provenance",
        "note.add",
        "config.set",
        "doctor",
        "key.path",
        "version",
        "help",
    ] {
        assert!(checked.contains(&name), "{name} 没有被校验：{checked:?}");
    }
}
