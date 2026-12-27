//! 有一处没答好时：答好的怎么算，没答好的怎么说，模型服务用不了时什么时候停。

use super::super::client::IMPATIENT;
use super::*;

const HASH: &str = "$1$Lc2026$9HBEN48Gjc7azqsAJvt0oE";
const BAD: &str = "不合规";
const T: &str = r#"{"j":"t"}"#;
const F: &str = r#"{"j":"f"}"#;
const NAMES: [&str; 10] = [
    "张三",
    "李四",
    "王五",
    "赵六",
    "钱多多",
    "孙小八",
    "周小九",
    "吴小十",
    "郑小一",
    "冯小二",
];

type Scores = Vec<(String, String, f64)>;

/// 提及 ID、类型与分数。
fn scores(engine: &Engine, doc: &str) -> Scores {
    let list: Value = ok(engine, "mention.list", json!({"doc": doc}));
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["id"].as_str().unwrap().to_owned(),
                m["type"].as_str().unwrap().to_owned(),
                m["confidence"].as_f64().unwrap(),
            )
        })
        .collect()
}

fn judge(engine: &Engine, doc: &str) -> Value {
    ok(
        engine,
        "llm.run",
        json!({"document": doc, "task": "hit_judge"}),
    )
}

fn is_hash(user: &str) -> bool {
    user.contains("password_hash")
}

/// 回执里的每个判断逐条核：判真的分数上去，疑似误报的分数下来，三个数和逐条列的对得上。
fn check_receipt(before: &Scores, after: &Scores, report: &Value) {
    let result = &report["results"][0];
    let mut counts = [0u64; 3];
    for c in result["candidates"].as_array().unwrap() {
        let id = c["mention_id"].as_str().unwrap();
        let of = |list: &Scores| list.iter().find(|m| m.0 == id).unwrap().2;
        let (old, new) = (of(before), of(after));
        match c["label"].as_str().unwrap() {
            "true" => {
                counts[0] += 1;
                assert!(new > old, "回执写通过，分数没动：{old} {new}");
            }
            "false" => {
                counts[1] += 1;
                assert!(new < old, "回执写疑似误报，分数没动：{old} {new}");
            }
            _ => counts[2] += 1,
        }
    }
    assert_eq!(json!(counts[0]), result["accepted"]);
    assert_eq!(json!(counts[1]), result["rejected"]);
    assert_eq!(json!(counts[2]), result["uncertain"]);
    if let Some(judged) = result["job"]["gaps"]["judged"].as_u64() {
        assert_eq!(judged, counts.iter().sum::<u64>());
    }
}

fn escalated(answer: &'static str) {
    // 直接判的分数。
    let direct = {
        let server = FakeServer::start(move |_, _| openai_stream(answer));
        let (_env, engine) = env_and_engine();
        add_config(&engine, "only", &server.base_url(), json!({"tier": 2}));
        let doc = note_with_text(&engine, HASH);
        let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
        judge(&engine, &doc);
        scores(&engine, &doc)[0].2
    };
    let low = FakeServer::start(|_, _| openai_stream(BAD));
    let high = FakeServer::start(move |_, _| openai_stream(answer));
    let (_env, engine) = env_and_engine();
    add_config(&engine, "low", &low.base_url(), json!({"tier": 2}));
    add_config(&engine, "high", &high.base_url(), json!({"tier": 3}));
    let doc = note_with_text(&engine, HASH);
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    let before = scores(&engine, &doc);
    let report = judge(&engine, &doc);
    let job = &report["results"][0]["job"];
    assert_eq!(job["state"], "done");
    assert!(job.get("gaps").is_none());
    // 写明是哪个模型答的。
    assert_eq!(report["results"][0]["candidates"][0]["config"], "high");
    let after = scores(&engine, &doc);
    check_receipt(&before, &after, &report);
    assert_eq!(after[0].2, direct, "换高档答的和直接判的分数一样");
    let asked = (low.seen().len(), high.seen().len());
    judge(&engine, &doc);
    assert_eq!(
        (low.seen().len(), high.seen().len()),
        asked,
        "判过的又问了一遍"
    );
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    assert_eq!(scores(&engine, &doc)[0].2, direct, "重抽后还在");
}

// REQ: LLM-006、LLM-009
#[test]
fn llm_006_escalated_true_reaches_the_score_and_the_cache() {
    escalated(T);
}

// REQ: LLM-006、LLM-009
#[test]
fn llm_006_escalated_false_reaches_the_score_and_the_cache() {
    escalated(F);
}

// REQ: LLM-006、LLM-009
#[test]
fn llm_006_good_judgements_survive_a_bad_group_and_only_it_is_asked_again() {
    let broken = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&broken);
    let low = FakeServer::start(move |r, _| {
        let bad = is_hash(&r.user()) && flag.load(Ordering::SeqCst);
        openai_stream(if bad { BAD } else { T })
    });
    let (_env, engine) = env_and_engine();
    add_config(&engine, "low", &low.base_url(), json!({"tier": 2}));
    let doc = note_with_text(
        &engine,
        &format!("{HASH}\n\npassword: FictionOnly7Z_Kept82"),
    );
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    let before = scores(&engine, &doc);
    let mut asked = 0;
    let mut round = |message: &str| {
        let report = judge(&engine, &doc);
        let after = scores(&engine, &doc);
        check_receipt(&before, &after, &report);
        let of = |list: &Scores| list.iter().find(|m| m.1 == "password_hash").unwrap().2;
        assert_eq!(of(&before), of(&after), "没判成的分数不该动");
        let job = &report["results"][0]["job"];
        assert!(
            job["gaps"]["message"].as_str().unwrap().contains(message),
            "{job}"
        );
        let seen = low.seen();
        let users: Vec<_> = seen[asked..].iter().map(|r| is_hash(&r.user())).collect();
        asked = seen.len();
        (job.clone(), users)
    };
    let (job, _) = round("判了 1 处，1 处没判成，保持原样");
    assert_eq!(job["state"], "partial");
    assert!(job.get("error").is_none());
    assert_eq!(
        (&job["gaps"]["judged"], &job["gaps"]["unjudged"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(
        job["gaps"]["reasons"],
        json!([{"reason": "invalid_output", "count": 1}])
    );
    assert!(
        job["gaps"]["message"]
            .as_str()
            .unwrap()
            .contains("再跑一次只补没判成的")
    );

    // 再跑只问没判成的那一处；试过两轮就不再劝人重跑。
    let (job, users) = round("已试过 2 轮");
    assert_eq!(users, [true, true], "判好的又问了一遍");
    assert_eq!(job["state"], "failed", "这一轮一处也没判成");
    assert!(
        !job["gaps"]["message"]
            .as_str()
            .unwrap()
            .contains("再跑一次只补")
    );

    // 队列、候选清单与流水线状态认得它，判好的那一处还列得出来。
    let queue: Value = ok(&engine, "llm.queue", json!({"all": true}));
    let states: Vec<_> = queue["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| &j["state"])
        .collect();
    assert_eq!(states, ["failed", "partial"]);
    assert_eq!(queue["jobs"][1]["gaps"]["unjudged"], 1);
    let listed: Value = ok(&engine, "llm.candidates", json!({"document": doc}));
    assert_eq!(listed["candidates"].as_array().unwrap().len(), 1);
    let row = llm_segment(&engine);
    assert_eq!((&row["partial"], &row["done"]), (&json!(1), &json!(1)));

    // 模型好了以后补上，状态才是完成。
    broken.store(false, Ordering::SeqCst);
    let report = judge(&engine, &doc);
    assert_eq!(report["results"][0]["job"]["state"], "done");
    // 补齐以后，流水线不再说只判好一部分；两次判好的都还列得出来。
    assert_eq!(llm_segment(&engine).get("partial"), None);
    let listed: Value = ok(&engine, "llm.candidates", json!({"document": doc}));
    assert_eq!(listed["candidates"].as_array().unwrap().len(), 2);
    let after = scores(&engine, &doc);
    assert!(before.iter().zip(&after).all(|(old, new)| new.2 > old.2));
}

fn llm_segment(engine: &Engine) -> Value {
    let status: Value = ok(engine, "pipeline.status", json!({}));
    let segments = status["segments"].as_array().unwrap();
    let row = segments.iter().find(|s| s["segment"] == "llm").unwrap();
    row.clone()
}

/// 判好一部分以后、写入之前资料被重新解析：整份作废，不把旧判断落到新内容上。
// REQ: LLM-006
#[test]
fn llm_006_partial_judgements_are_dropped_when_the_document_is_reparsed_midway() {
    let slot: Arc<Mutex<Option<(Engine, String)>>> = Arc::default();
    let inner = Arc::clone(&slot);
    let low = FakeServer::start(move |r, _| {
        if !is_hash(&r.user()) {
            return openai_stream(T);
        }
        // 最后问到的是哈希那一组：答之前换掉资料。
        if let Some((engine, doc)) = inner.lock().unwrap().take() {
            seed_text(&engine, &doc, &[("paragraph", None, "换过的正文", None)]);
        }
        openai_stream(BAD)
    });
    let (env, engine) = env_and_engine();
    add_config(&engine, "low", &low.base_url(), json!({"tier": 2}));
    let doc = note_with_text(
        &engine,
        &format!("{HASH}\n\npassword: FictionOnly7Z_Kept82"),
    );
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    *slot.lock().unwrap() = Some((env.engine(), doc.clone()));
    let report = judge(&engine, &doc);
    let result = &report["results"][0];
    assert!(
        result["job"]["state"] != "partial" && result["job"]["state"] != "done",
        "{result}"
    );
    assert!(result["job"].get("gaps").is_none());
    assert_eq!(
        (&result["accepted"], &result["rejected"]),
        (&json!(0), &json!(0))
    );
    let runtime = engine.runtime().unwrap();
    let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id).unwrap();
    let cached = db
        .read(|view| crate::infra::db::meta_get(view, &format!("ext_hit_judgement_cache_v1:{doc}")))
        .unwrap();
    assert_eq!(cached, None);
}

/// 十块一份。`answer` 按块号（从 1 起）和这一块第几次问决定怎么答，空表示答好。
fn ten_blocks(
    answer: impl Fn(usize, usize) -> Option<Answer> + Send + Sync + 'static,
) -> (FakeServer, Env, Engine, String) {
    let counts = Mutex::new([0usize; 11]);
    let server = FakeServer::start_with_concurrency(true, move |r, _| {
        let at = block_of(&r.user());
        let nth = {
            let mut counts = counts.lock().unwrap();
            counts[at] += 1;
            counts[at]
        };
        answer(at, nth).unwrap_or_else(|| {
            openai_stream(&json!({"entities":[{"type":"person","text":NAMES[at - 1]}]}).to_string())
        })
    });
    let (env, engine) = env_and_engine();
    add_config(
        &engine,
        "low",
        &server.base_url(),
        json!({"tier": 1, "model": format!("{IMPATIENT}-fixture")}),
    );
    let doc = seeded(&engine, "抽取夹具");
    (server, env, engine, doc)
}

fn seeded(engine: &Engine, note: &str) -> String {
    let doc = note_with_text(engine, note);
    let texts: Vec<String> = NAMES
        .iter()
        .map(|n| format!("{n}负责运维。{}", "示例".repeat(500)))
        .collect();
    let blocks: Vec<_> = texts
        .iter()
        .map(|t| ("paragraph", None, t.as_str(), None))
        .collect();
    seed_text(engine, &doc, &blocks);
    doc
}

fn block_of(user: &str) -> usize {
    NAMES.iter().position(|n| user.contains(n)).unwrap() + 1
}

fn asked(server: &FakeServer) -> Vec<usize> {
    server.seen().iter().map(|r| block_of(&r.user())).collect()
}

fn extract(engine: &Engine, doc: &str) -> Value {
    ok(
        engine,
        "llm.run",
        json!({"document": doc, "task": "block_extract"}),
    )
}

fn people(engine: &Engine, doc: &str) -> usize {
    let list: Value = ok(engine, "mention.list", json!({"doc": doc}));
    list["items"].as_array().unwrap().len()
}

fn hang_up() -> Answer {
    Answer::Raw(Vec::new())
}

fn silent() -> Answer {
    Answer::Silent(Duration::from_secs(5))
}

// REQ: LLM-009
#[test]
fn llm_009_one_failed_call_is_asked_again() {
    for answer in [
        || status(500, ""),
        || status(408, ""),
        || status(429, "Retry-After: 0\r\n"),
        hang_up,
        silent,
    ] {
        let (server, _env, engine, doc) =
            ten_blocks(move |at, nth| (at == 7 && nth == 1).then(answer));
        let report = extract(&engine, &doc);
        let asked = asked(&server);
        assert_eq!(
            report["results"][0]["job"]["state"], "done",
            "依次问 {asked:?}"
        );
        assert_eq!(asked, [1, 2, 3, 4, 5, 6, 7, 7, 8, 9, 10]);
        assert_eq!(people(&engine, &doc), 10);
    }
}

/// 第 7 块一直坏：后面的照问，整份不发布，以前抽到的一条不少，三处都说清坏了几块、为什么。
fn lasting(answer: fn() -> Answer, times: usize, reason: &str, text: &str) {
    let broken = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&broken);
    let (server, _env, engine, doc) =
        ten_blocks(move |at, _| (at == 7 && flag.load(Ordering::SeqCst)).then(answer));
    extract(&engine, &doc);
    assert_eq!(people(&engine, &doc), 10);
    let before = server.seen().len();
    broken.store(true, Ordering::SeqCst);
    let report = extract(&engine, &doc);
    let mut expected = vec![1, 2, 3, 4, 5, 6];
    expected.extend(std::iter::repeat_n(7, times));
    expected.extend([8, 9, 10]);
    assert_eq!(asked(&server)[before..], expected);
    assert!(report.get("stopped").is_none());
    let result = &report["results"][0];
    assert_eq!(result["job"]["state"], "failed");
    assert_eq!(result["accepted"], 0, "没生效的不许写成通过");
    assert!(result["candidates"].as_array().unwrap().is_empty());
    let gaps = &result["job"]["gaps"];
    assert_eq!(
        (&gaps["answered"], &gaps["unanswered"]),
        (&json!(9), &json!(1))
    );
    assert_eq!(gaps["reasons"], json!([{"reason": reason, "count": 1}]));
    let message = gaps["message"].as_str().unwrap();
    assert!(
        message.contains("答好 9 块，因为有 1 块没答好，这次都没生效"),
        "{message}"
    );
    assert!(message.contains(&format!("{text} 1 块")), "{message}");
    let failures: Value = ok(&engine, "pipeline.failures", json!({"segment": "llm"}));
    assert_eq!(failures["items"][0]["reason_text"], message);
    assert_eq!(people(&engine, &doc), 10, "旧提及不退役");
}

// REQ: LLM-009
#[test]
fn llm_009_a_block_that_keeps_failing_costs_only_itself() {
    lasting(|| status(500, ""), 3, "server_error", "服务报错");
    lasting(hang_up, 3, "unreachable", "连不上或断开");
    lasting(silent, 3, "timeout", "超时");
    lasting(|| status(413, ""), 1, "too_long", "这一块太长，服务不收");
    lasting(|| openai_stream(BAD), 2, "invalid_output", "答得不合规");
}

/// 从第 5 块起一直坏。两份在排队：第一份停下，第二份一块也不问，留在队列里。
fn down(answer: fn() -> Answer, expected: &[usize], reason: &str, text: &str) {
    let (server, _env, engine, first) = ten_blocks(move |at, _| (at >= 5).then(answer));
    let second = seeded(&engine, "第二份抽取夹具");
    for doc in [&first, &second] {
        let _: Value = ok(
            &engine,
            "llm.run",
            json!({"document": doc, "task": "block_extract", "enqueue_only": true}),
        );
    }
    let report: Value = ok(&engine, "llm.queue-resume", json!({}));
    assert_eq!(asked(&server), expected);
    let stopped = &report["stopped"];
    assert_eq!(
        (&stopped["reason"], &stopped["document_id"]),
        (&json!(reason), &json!(first))
    );
    let message = stopped["message"].as_str().unwrap();
    assert!(
        message.contains(text) && message.contains("还有 1 份在排队"),
        "{message}"
    );
    let queue: Value = ok(&engine, "llm.queue", json!({"all": true}));
    let states: Vec<_> = queue["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| &j["state"])
        .collect();
    assert_eq!(states, ["queued", "failed"]);
    let gaps = &queue["jobs"][1]["gaps"];
    assert!(gaps["unasked"].as_u64().unwrap() > 0);
}

// REQ: LLM-009
#[test]
fn llm_009_an_unusable_service_stops_the_whole_queue() {
    let three = [1, 2, 3, 4, 5, 5, 5, 6, 6, 6, 7, 7, 7];
    down(hang_up, &three, "unreachable", "模型服务连不上");
    down(
        || status(500, ""),
        &three,
        "server_error",
        "模型服务一直报错",
    );
    down(|| status(429, ""), &three, "busy", "模型服务太忙");
    down(silent, &three[..10], "timeout", "可能太慢或停了");
    down(|| status(401, ""), &three[..5], "auth", "检查 API Key");
    down(
        || status(404, ""),
        &three[..5],
        "not_found",
        "检查模型名和地址",
    );
}

/// 小资料一份只有一块：连着几份都连不上，也要停。
// REQ: LLM-009
#[test]
fn llm_009_the_count_runs_across_documents() {
    let server = FakeServer::start(|_, _| hang_up());
    let (_env, engine) = env_and_engine();
    let model = json!({"tier": 1, "model": format!("{IMPATIENT}-fixture")});
    add_config(&engine, "low", &server.base_url(), model);
    for n in 0..5 {
        let doc = note_with_text(&engine, &format!("第 {n} 份。{NOTE}"));
        let _: Value = ok(
            &engine,
            "llm.run",
            json!({"document": doc, "task": "note_extract", "enqueue_only": true}),
        );
    }
    let report: Value = ok(&engine, "llm.queue-resume", json!({}));
    assert_eq!(server.seen().len(), 9);
    assert_eq!(report["jobs"].as_array().unwrap().len(), 2);
}

/// 服务中途停了，判好的那几处照样生效，没问到的算没判成。
// REQ: LLM-006、LLM-009
#[test]
fn llm_006_judgements_made_before_the_service_stopped_are_kept() {
    let low = FakeServer::start(|_, index| {
        if index == 0 {
            openai_stream(T)
        } else {
            hang_up()
        }
    });
    let (_env, engine) = env_and_engine();
    let model = json!({"tier": 2, "model": format!("{IMPATIENT}-fixture")});
    add_config(&engine, "low", &low.base_url(), model);
    let lines: Vec<_> = (0..6).map(|n| format!("值班电话 1392764580{n}")).collect();
    let doc = note_with_text(&engine, &lines.join("\n"));
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    let before = scores(&engine, &doc);
    assert_eq!(before.len(), 6);
    let report = judge(&engine, &doc);
    check_receipt(&before, &scores(&engine, &doc), &report);
    let job = &report["results"][0]["job"];
    assert_eq!(job["state"], "partial");
    let gaps = &job["gaps"];
    assert_eq!(
        (&gaps["judged"], &gaps["unjudged"], &gaps["unasked"]),
        (&json!(1), &json!(5), &json!(2))
    );
    assert_eq!(report["stopped"]["reason"], "unreachable");
}

/// 表头映射同一套：坏一张表，别的照问；整份不发布。
// REQ: LLM-009
#[test]
fn llm_009_header_maps_report_the_failed_table() {
    let server = FakeServer::start_with_concurrency(true, |r, _| {
        if r.user().contains("联系人") {
            openai_stream(BAD)
        } else {
            openai_stream(
                r#"{"columns":[{"index":0,"type":"person"},{"index":1,"type":"department"}]}"#,
            )
        }
    });
    let (_env, engine) = env_and_engine();
    add_config(&engine, "low", &server.base_url(), json!({"tier": 1}));
    let doc = note_with_text(&engine, "表格夹具");
    seed_tables(
        &engine,
        &doc,
        &[
            ("姓名", "赵小明"),
            ("联系人", "李思文"),
            ("负责人", "王建国"),
        ],
    );
    let report: Value = ok(
        &engine,
        "llm.run",
        json!({"document": doc, "task": "header_map"}),
    );
    let result = &report["results"][0];
    assert_eq!(
        (&result["job"]["state"], &result["accepted"]),
        (&json!("failed"), &json!(0))
    );
    let message = result["job"]["gaps"]["message"].as_str().unwrap();
    assert!(
        message.contains("答好 2 张表，因为有 1 张表没答好"),
        "{message}"
    );
    assert_eq!(people(&engine, &doc), 0);
}

/// 每张表两行两列，第二列是部门。
fn seed_tables(engine: &Engine, doc: &str, tables: &[(&str, &str)]) {
    let cell = |r: u32, c: u32| format!(r#"{{"row":{r},"column":{c},"row_span":1,"col_span":1}}"#);
    let attrs = [cell(0, 0), cell(0, 1), cell(1, 0), cell(1, 1)];
    let mut blocks: Vec<(&str, Option<&str>, &str, Option<u32>)> = Vec::new();
    for (head, value) in tables {
        let at = u32::try_from(blocks.len()).unwrap();
        blocks.push(("table", Some(r#"{"rows":2,"columns":2}"#), "", None));
        for (attr, text) in attrs.iter().zip([head, &"部门", value, &"财务部"]) {
            blocks.push(("table_cell", Some(attr.as_str()), text, Some(at)));
        }
    }
    seed_text(engine, doc, &blocks);
}

// REQ: LLM-009
#[test]
fn llm_009_retry_after_is_followed_up_to_a_minute() {
    use super::super::client::CallError;
    use super::super::gaps::{Fault, Recovery};
    use super::super::net::http::HttpError;
    let recovery = |error| {
        CallError::Http {
            error,
            address: clairmap_contracts::llm_cmd::AddressClass::Loopback,
        }
        .recovery()
    };
    let busy = |status, retry_after| {
        recovery(HttpError::Busy {
            status,
            retry_after,
        })
    };
    let wait = |secs| Recovery::Retry(Fault::Busy, Some(Duration::from_secs(secs)));
    assert_eq!(busy(429, Some(7)), wait(7));
    assert_eq!(busy(408, Some(3600)), wait(60));
    assert_eq!(busy(429, None), Recovery::Retry(Fault::Busy, None));
    assert_eq!(
        recovery(HttpError::Status(404)),
        Recovery::Stop(Fault::NotFound)
    );
}

/// 一处答不合规试满两轮，另一处是断开：再跑还有用，不劝人放弃。
// REQ: LLM-006
#[test]
fn llm_006_nobody_is_told_to_give_up_while_other_hits_were_not_answered() {
    let low = FakeServer::start(|r, _| {
        if is_hash(&r.user()) {
            openai_stream(BAD)
        } else {
            hang_up()
        }
    });
    let (_env, engine) = env_and_engine();
    let model = json!({"tier": 2, "model": format!("{IMPATIENT}-fixture")});
    add_config(&engine, "low", &low.base_url(), model);
    let doc = note_with_text(
        &engine,
        &format!("{HASH}\n\npassword: FictionOnly7Z_Kept82"),
    );
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    judge(&engine, &doc);
    let report = judge(&engine, &doc);
    let gaps = &report["results"][0]["job"]["gaps"];
    assert_eq!((&gaps["tries"], gaps.get("exhausted")), (&json!(2), None));
    let message = gaps["message"].as_str().unwrap();
    assert!(
        message.contains("再跑一次只补没判成的") && !message.contains("就这样用"),
        "{message}"
    );
}

/// 高档没答上来，不写成答得不合规，也不算试过一轮；停着的高档一个任务里只等一次。
// REQ: LLM-006、LLM-009
#[test]
fn llm_009_a_higher_model_that_is_down_is_not_blamed_on_the_answer() {
    let low = FakeServer::start(|_, _| openai_stream(BAD));
    let high = FakeServer::start(|_, _| status(500, ""));
    let (_env, engine) = env_and_engine();
    add_config(&engine, "low", &low.base_url(), json!({"tier": 2}));
    add_config(&engine, "high", &high.base_url(), json!({"tier": 3}));
    let doc = note_with_text(
        &engine,
        &format!("{HASH}\n\npassword: FictionOnly7Z_Kept82"),
    );
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    let report = judge(&engine, &doc);
    let gaps = &report["results"][0]["job"]["gaps"];
    assert_eq!(
        gaps["reasons"],
        json!([{"reason": "higher_unavailable", "count": 2}])
    );
    assert_eq!(gaps.get("tries"), None);
    assert_eq!((low.seen().len(), high.seen().len()), (4, 1));
}

/// 高档不支持结构化输出，退回普通解析再问一次，和低档一样。
// REQ: LLM-003、LLM-006
#[test]
fn llm_003_a_higher_model_without_structured_output_is_asked_in_plain_form() {
    let low = FakeServer::start(|_, _| openai_stream(BAD));
    let high = FakeServer::start(|r, _| {
        if r.body.get("response_format").is_some() {
            status(400, "")
        } else {
            openai_stream(T)
        }
    });
    let (_env, engine) = env_and_engine();
    add_config(&engine, "low", &low.base_url(), json!({"tier": 2}));
    add_config(&engine, "high", &high.base_url(), json!({"tier": 3}));
    let doc = note_with_text(&engine, HASH);
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    assert_eq!(judge(&engine, &doc)["results"][0]["job"]["state"], "done");
    assert_eq!(high.seen().len(), 2);
}

/// 评测里服务断开不能算完成，成绩会少几块；答得不合规的照旧容忍。
// REQ: LLM-010
#[test]
fn llm_010_an_evaluation_fails_when_the_service_did_not_answer() {
    for (answer, state) in [
        (hang_up as fn() -> Answer, "failed"),
        (|| openai_stream(BAD), "done"),
    ] {
        let (_server, _env, engine, doc) = ten_blocks(move |at, _| {
            let good = json!({
                "entities": [{"type": "person", "text": NAMES[at - 1]}], "relations": []
            });
            Some(if at == 7 {
                answer()
            } else {
                openai_stream(&good.to_string())
            })
        });
        let report: Value = ok(
            &engine,
            "llm.run",
            json!({"document": doc, "task": "block_extract", "config": "low", "relation_eval": true}),
        );
        assert_eq!(report["results"][0]["job"]["state"], state);
    }
}

/// 模型名写错、每块都回 400：不逐块问到底。
// REQ: LLM-009
#[test]
fn llm_009_a_service_that_takes_nothing_is_stopped_early() {
    let (server, _env, engine, doc) = ten_blocks(|at, nth| {
        if at == 1 && nth == 1 {
            std::thread::sleep(Duration::from_millis(1_100));
        }
        Some(status(422, ""))
    });
    let report = extract(&engine, &doc);
    assert_eq!(report["stopped"]["reason"], "rejected");
    let mut blocks = asked(&server);
    blocks.sort_unstable();
    blocks.dedup();
    assert_eq!(blocks, vec![1, 2, 3], "{:?}", asked(&server));
}

/// 等着重试时按暂停，马上退回排队，不等重试做完。
// REQ: LLM-009
#[test]
fn llm_009_pausing_takes_effect_while_waiting_to_retry() {
    let slot: Arc<Mutex<Option<Engine>>> = Arc::default();
    let inner = Arc::clone(&slot);
    let server = FakeServer::start(move |_, _| {
        if let Some(engine) = inner.lock().unwrap().take() {
            let _: Value = ok(&engine, "llm.queue-pause", json!({}));
        }
        status(429, "Retry-After: 50\r\n")
    });
    let (env, engine) = env_and_engine();
    add_config(&engine, "low", &server.base_url(), json!({"tier": 1}));
    note_with_text(&engine, NOTE);
    *slot.lock().unwrap() = Some(env.engine());
    let start = Instant::now();
    let report: Value = ok(
        &engine,
        "llm.run",
        json!({"notes": true, "task": "note_extract"}),
    );
    assert!(start.elapsed() < Duration::from_secs(30));
    assert_eq!(
        (&report["paused"], &report["remaining"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(server.seen().len(), 1);
}

/// 开了后台自动处理、模型测过的项目，`documents` 份各五块的资料在排队，块号接着数。`answer` 同 [`ten_blocks`]。
fn background(
    documents: usize,
    answer: impl Fn(usize, usize) -> Option<Answer> + Send + Sync + 'static,
) -> (FakeServer, Env, Engine) {
    let ready = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&ready);
    let counts = Mutex::new([0usize; 11]);
    let server = FakeServer::start_with_concurrency(true, move |r, _| {
        if !flag.load(Ordering::SeqCst) {
            return openai_stream(&obedient(r));
        }
        // 0 是连通测试的虚构样例，里面没有这些名字。
        let user = r.user();
        let at = NAMES
            .iter()
            .position(|n| user.contains(n))
            .map_or(0, |at| at + 1);
        let nth = {
            let mut counts = counts.lock().unwrap();
            counts[at] += 1;
            counts[at]
        };
        answer(at, nth).unwrap_or_else(|| {
            if at == 0 {
                return openai_stream(&obedient(r));
            }
            openai_stream(&json!({"entities": [], "relations": []}).to_string())
        })
    });
    let (env, engine) = env_and_engine();
    let model = json!({"tier": 2, "model": format!("{IMPATIENT}-fixture")});
    add_config(&engine, "low", &server.base_url(), model);
    let _: Value = ok(
        &engine,
        "config.set",
        json!({"key": "pipeline.llm_auto", "value": "true"}),
    );
    let _: Value = ok(&engine, "llm.test", json!({"quick": true, "tier": 2}));
    for (note, names) in [("后台夹具一", &NAMES[..5]), ("后台夹具二", &NAMES[5..])]
        .into_iter()
        .take(documents)
    {
        let doc = note_with_text(&engine, note);
        let texts: Vec<String> = names
            .iter()
            .map(|n| format!("{n}负责运维。{}", "示例".repeat(2500)))
            .collect();
        let blocks: Vec<_> = texts
            .iter()
            .map(|t| ("paragraph", None, t.as_str(), None))
            .collect();
        seed_text(&engine, &doc, &blocks);
    }
    let _: Value = ok(&engine, "extract.run", json!({"all": true}));
    ready.store(true, Ordering::SeqCst);
    (server, env, engine)
}

fn background_asked(server: &FakeServer) -> Vec<usize> {
    server
        .seen()
        .iter()
        .filter(|r| NAMES.iter().any(|n| r.user().contains(n)))
        .map(|r| block_of(&r.user()))
        .collect()
}

/// 后台问到一半被限流：等过退避再问同一块，不退回排队从头重问。
// REQ: LLM-009、PLT-019
#[test]
fn llm_009_background_waits_out_a_rate_limit_instead_of_starting_over() {
    let (server, _env, engine) =
        background(1, |at, nth| (at == 3 && nth == 1).then(|| status(429, "")));
    let _: Value = ok(&engine, "pipeline.run", json!({"segment": ["llm"]}));
    assert_eq!(background_asked(&server), [1, 2, 3, 3, 4, 5]);
    let row = llm_segment(&engine);
    assert_eq!(
        (&row["done"], &row["failed"], &row["pending"]),
        (&json!(1), &json!(0), &json!(0))
    );
}

/// 换一个进程：本进程记的停机情况都没有了。
fn next_process(engine: &Engine) {
    let runtime = engine.runtime().unwrap();
    let configs = runtime
        .global
        .read(super::super::store::global::list)
        .unwrap();
    super::super::run::forget_automatic_outage(&configs[0].config_id);
}

fn run_llm(engine: &Engine) {
    let _: Value = ok(engine, "pipeline.run", json!({"segment": ["llm"]}));
}

/// 后台碰到服务停了：只有停在的那一份记失败，别的留着。没恢复时再推进只测连通，不动任何一份；恢复了接着做。
// REQ: LLM-009、PLT-019
#[test]
fn llm_009_background_stops_with_one_failure_and_waits_until_the_service_answers() {
    let down = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&down);
    let (server, _env, engine) =
        background(2, move |_, _| flag.load(Ordering::SeqCst).then(hang_up));
    let state = || {
        let row = llm_segment(&engine);
        (
            row["done"].clone(),
            row["failed"].clone(),
            row["pending"].clone(),
            row.get("waiting").cloned(),
        )
    };
    let stopped = || {
        let waiting = json!([{"condition": "llm_stopped", "count": 1}]);
        (json!(0), json!(1), json!(0), Some(waiting))
    };
    run_llm(&engine);
    assert_eq!(background_asked(&server).len(), 9);
    assert_eq!(state(), stopped());

    // 同一个进程里先歇着，什么也不发。
    let sent = server.seen().len();
    run_llm(&engine);
    assert_eq!(server.seen().len(), sent);
    // 服务停一夜，反复起新进程：每次只测一次，不发资料，不多记失败。
    for round in 1..=3 {
        next_process(&engine);
        run_llm(&engine);
        assert_eq!(server.seen().len(), sent + round);
        assert_eq!(background_asked(&server).len(), 9, "没通之前不发资料");
        assert_eq!(state(), stopped());
    }

    down.store(false, Ordering::SeqCst);
    next_process(&engine);
    run_llm(&engine);
    assert_eq!(state(), (json!(1), json!(1), json!(0), None));
}

/// 密钥、模型名不对的，写明要改什么，不写会自动再试。
// REQ: LLM-009、PLT-019
#[test]
fn llm_009_background_says_what_to_fix_when_the_service_refuses() {
    for (code, fix) in [(401, "检查 API Key"), (404, "检查模型名和地址")] {
        let (_server, _env, engine) = background(1, move |_, _| Some(status(code, "")));
        run_llm(&engine);
        assert_eq!(llm_segment(&engine)["failed"], 1);
        let failures: Value = ok(&engine, "pipeline.failures", json!({"segment": "llm"}));
        let reason = failures["items"][0]["reason_text"].as_str().unwrap();
        assert!(reason.contains(fix) && !reason.contains("自动"), "{reason}");
    }
}

/// 一份资料总是超时，别的都正常。每次都是新进程，也要轮得到别的资料。
// REQ: LLM-009、PLT-019
#[test]
fn llm_009_a_document_that_always_times_out_does_not_starve_the_others() {
    // 先问到的那一份当作总超时的。
    let first = Mutex::new(None);
    let (server, _env, engine) = background(2, move |at, _| {
        if at == 0 {
            return None;
        }
        let group = (at - 1) / 5;
        let slow = *first.lock().unwrap().get_or_insert(group);
        (group == slow).then(silent)
    });
    for _ in 0..2 {
        run_llm(&engine);
        next_process(&engine);
    }
    let row = llm_segment(&engine);
    assert_eq!(
        (&row["done"], &row["failed"]),
        (&json!(1), &json!(1)),
        "依次问 {:?}",
        background_asked(&server)
    );
}

/// 只判好一部分的资料注销以后，流水线不再一直说它没判全。
// REQ: LLM-006、PLT-019
#[test]
fn llm_006_deleted_documents_are_not_counted_as_partly_judged() {
    let low = FakeServer::start(|r, _| openai_stream(if is_hash(&r.user()) { BAD } else { T }));
    let (_env, engine) = env_and_engine();
    add_config(&engine, "low", &low.base_url(), json!({"tier": 2}));
    let text = format!("{HASH}\n\npassword: FictionOnly7Z_Kept82");
    let added: Value = ok(&engine, "note.add", json!({"text": text}));
    let doc = added["document_id"].as_str().unwrap().to_owned();
    seed_text(&engine, &doc, &[("paragraph", None, &text, None)]);
    let _: Value = ok(&engine, "extract.run", json!({"doc": doc}));
    judge(&engine, &doc);
    let row = llm_segment(&engine);
    assert_eq!((&row["partial"], &row["done"]), (&json!(1), &json!(1)));
    let gone = json!({"note": added["note_id"], "yes": true});
    let _: Value = ok(&engine, "note.delete", gone);
    assert_eq!(llm_segment(&engine).get("partial"), None);
}

/// 停下以后用户改好、自己跑通了：同一个进程的后台接着做新来的，不再说服务用不了。
// REQ: LLM-009、PLT-019
#[test]
fn llm_009_after_background_stops_with_one_failure_a_manual_run_clears_it() {
    let down = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&down);
    let (_server, _env, engine) =
        background(2, move |_, _| flag.load(Ordering::SeqCst).then(hang_up));
    run_llm(&engine);
    down.store(false, Ordering::SeqCst);
    let _: Value = ok(&engine, "llm.queue-resume", json!({}));
    let doc = note_with_text(&engine, "后来加的一份");
    let text = format!("{}负责运维。{}", NAMES[0], "示例".repeat(1500));
    seed_text(&engine, &doc, &[("paragraph", None, &text, None)]);
    let _: Value = ok(&engine, "extract.run", json!({"all": true}));
    assert_eq!(llm_segment(&engine)["pending"], 1);
    run_llm(&engine);
    let row = llm_segment(&engine);
    assert_eq!(
        (&row["done"], &row["failed"], row.get("waiting")),
        (&json!(2), &json!(1), None)
    );
}

/// 隔夜来看，仍然写着停过、还有几份没做；另外标明可以再推进。
// REQ: LLM-009、PLT-019
#[test]
fn llm_009_background_stops_with_one_failure_and_still_says_so_the_next_day() {
    let (_server, _env, engine) = background(2, |_, _| Some(hang_up()));
    run_llm(&engine);
    let waiting = json!([{"condition": "llm_stopped", "count": 1}]);
    let row = llm_segment(&engine);
    assert_eq!((&row["waiting"], row.get("resumable")), (&waiting, None));
    let runtime = engine.runtime().unwrap();
    let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id).unwrap();
    db.write(
        OpSpec::new(AuditAction::LlmQueueChange, Via::Cli)
            .target(runtime.default_project_id.clone())
            .detail(AuditDetail::new().label("op", "test_seed")),
        |tx| crate::infra::db::meta_set(tx, "llm_stopped_until_ms", "1").map(drop),
    )
    .unwrap();
    let row = llm_segment(&engine);
    assert_eq!(
        (&row["waiting"], &row["resumable"]),
        (&waiting, &json!(true))
    );
}
