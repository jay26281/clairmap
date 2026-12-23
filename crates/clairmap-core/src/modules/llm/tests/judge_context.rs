//! 命中判断送出的上下文只含命中所在行，并且按类型给误报说明。

use clairmap_contracts::extract_cmd::{
    ExtractStatus, ExtractSummary, MentionList, OutdatedJudgementBlock, OutdatedJudgementList,
    OutdatedJudgements,
};
use clairmap_contracts::ir::BlockKind;

use super::*;
use crate::modules::parse;

const MARKER: &str = "测试样本·虚拟数据";
const HASHES: [&str; 2] = [
    "$1$Lc2026$9HBEN48Gjc7azqsAJvt0oE",
    "$apr1$Lc2026$CJ9rS1rzCh2hhvDqVvKWm7",
];

/// 放一段正文、抽取、判断一遍。返回回执和逐次调用的（系统提示，用户消息）。
fn judge(text: &str, answer: &'static str) -> (MentionList, LlmRunReport, Vec<(String, String)>) {
    let server = FakeServer::start(move |_, _| openai_stream(answer));
    let (_env, engine) = env_and_engine();
    add_config(&engine, "judge", &server.base_url(), json!({"tier": "2A"}));
    let doc = note_with_text(&engine, text);
    let _: ExtractSummary = ok(&engine, "extract.run", json!({"doc": doc}));
    let mentions: MentionList = ok(&engine, "mention.list", json!({"doc": doc}));
    let report: LlmRunReport = ok(
        &engine,
        "llm.run",
        json!({"document": doc, "task": "hit_judge"}),
    );
    assert_eq!(report.results[0].job.state, "done");
    let sent = server
        .seen()
        .iter()
        .map(|request| (request.system(), request.user()))
        .collect();
    (mentions, report, sent)
}

fn context(user: &str) -> &str {
    user.lines()
        .find_map(|line| line.strip_prefix("上下文："))
        .expect("样例带上下文")
}

#[test]
fn llm_006_judge_context_stays_on_the_line_of_the_hit() {
    let line = format!("{} {}", HASHES[0], HASHES[1]);
    let (_, _, sent) = judge(&format!("{MARKER}\n{line}"), r#"{"j":"t"}"#);
    assert_eq!(sent.len(), 2);
    for (_, user) in &sent {
        assert!(!user.contains(MARKER), "上下文带进了上一行：{user}");
        let shape: Vec<_> = user
            .lines()
            .filter_map(|line| line.split_once('：').map(|(name, _)| name))
            .collect();
        assert_eq!(shape, ["类型", "结构", "样例", "值", "上下文"]);
        // 上下文去掉标记以后，就是第 2 行里连续的一段。
        let plain: String = context(user)
            .chars()
            .filter(|c| !matches!(c, '…' | '【' | '】'))
            .collect();
        assert!(line.contains(&plain), "上下文不在命中所在行里：{plain}");
    }
}

#[test]
fn llm_006_every_phone_line_gets_the_same_context_and_its_own_verdict() {
    let phones: Vec<String> = (0..6).map(|n| format!("1392764580{n}")).collect();
    let text = phones
        .iter()
        .map(|phone| format!("值班电话 {phone} 请勿外传"))
        .collect::<Vec<_>>()
        .join("\n");
    let (mentions, report, sent) = judge(&format!("{MARKER}\n{text}\n"), r#"{"j":"t"}"#);
    assert_eq!(mentions.items.len(), phones.len());
    assert_eq!(sent.len(), phones.len());
    let same: std::collections::BTreeSet<_> = sent
        .iter()
        .map(|(_, user)| {
            let phone = phones
                .iter()
                .find(|phone| user.contains(&format!("值：{phone}")))
                .expect("每次调用一个号码");
            context(user).replace(phone.as_str(), "")
        })
        .collect();
    assert_eq!(same.len(), 1, "各行上下文应相同：{same:?}");

    // 每个提及都拿到 true，第一处没有空缺。
    let judged = &report.results[0].candidates;
    assert_eq!(judged.len(), phones.len());
    for mention in &mentions.items {
        assert!(
            judged
                .iter()
                .any(|c| c.mention_id.as_ref() == Some(&mention.id) && c.label == "true"),
            "{} 没有判断",
            mention.id
        );
    }
}

#[test]
fn llm_006_hints_on_the_same_line_are_still_sent() {
    let (_, _, sent) = judge("说明\n示例 13927645801 占位\n正文", r#"{"j":"f"}"#);
    assert_eq!(sent.len(), 1);
    assert_eq!(context(&sent[0].1), "示例 【13927645801】 占位");
}

#[test]
fn llm_006_hash_types_do_not_list_hashes_as_a_false_positive() {
    let (_, _, sent) = judge(
        &format!("{}\n\npassword: FictionOnly7Z_Kept82", HASHES[0]),
        r#"{"j":"t"}"#,
    );
    let system = |kind: &str| {
        &sent
            .iter()
            .find(|(_, user)| user.contains(&format!("类型：{kind}\n")))
            .unwrap_or_else(|| panic!("没有 {kind} 的调用"))
            .0
    };
    let hash = system("password_hash");
    assert!(!hash.contains("哈希") && !hash.contains("密文"), "{hash}");
    assert!(hash.contains("占位符") && hash.contains("测试数据"));
    assert!(system("credential").contains("密文、哈希"));
}

/// 第 5 条的边界：换行的几种写法、块首块尾、长行、只有值、跨行的值、多字节字符。
#[test]
fn llm_006_judge_window_boundaries() {
    use crate::modules::llm::{HIT_JUDGE_CONTEXT_BYTES as MAX, judge_window};
    // 用 [ ] 标出值，返回（前文，后文，前截断，后截断）。
    let window = |marked: &str| {
        let start = marked.find('[').unwrap();
        let end = marked.find(']').unwrap() - 1;
        let text = marked.replace(['[', ']'], "");
        let w = judge_window(&text, start, end).expect("区间有效");
        (
            w.before.to_owned(),
            w.after.to_owned(),
            w.cut_before,
            w.cut_after,
        )
    };
    let plain = |before: &str, after: &str| (before.to_owned(), after.to_owned(), false, false);
    for marked in [
        "上\n前[值]后\n下",
        "上\r\n前[值]后\r\n下",
        "上\r前[值]后\r下",
        "前[值]后\n下",
        "上\n前[值]后",
    ] {
        assert_eq!(window(marked), plain("前", "后"), "{marked:?}");
    }
    for marked in ["[值]", "上\n[值]\n下", "上\r\n[值]\r\n下"] {
        assert_eq!(window(marked), plain("", ""), "{marked:?}");
    }
    // 值本身跨行：前文取起点那行，后文取终点那行。
    assert_eq!(window("上\n前[一\n二]后\n下"), plain("前", "后"));
    // 值带着行尾或行首的换行时，不取相邻行。
    assert_eq!(window("上\n前[值\n]下"), plain("前", ""));
    assert_eq!(window("上\r[\n值]后\n下"), plain("", "后"));
    // 很长的一行：各截到上限。
    let long = "x".repeat(500);
    assert_eq!(
        window(&format!("{long}[值]{long}")),
        ("x".repeat(MAX), "x".repeat(MAX), true, true)
    );
    assert_eq!(
        window(&format!("{}[值]{}", "x".repeat(MAX), "x".repeat(MAX))),
        plain(&"x".repeat(MAX), &"x".repeat(MAX))
    );
    // 三字节的字符落在上限边上：不切坏，宁可少取。
    let wide = format!("{}x", "甲".repeat(30));
    let (before, _, cut, _) = window(&format!("{wide}[值]"));
    assert_eq!((before, cut), (format!("{}x", "甲".repeat(19)), true));
    let (_, after, _, cut) = window(&format!("[值]x{}", "甲".repeat(30)));
    assert_eq!((after, cut), (format!("x{}", "甲".repeat(19)), true));
    // 区间不合块文本。
    assert_eq!(judge_window("甲乙", 1, 3), None);
    assert_eq!(judge_window("甲乙", 3, 9), None);
    assert_eq!(judge_window("甲乙", 6, 3), None);
}

// ---------------------------------------------------------------------------------------------
// 升级前留下的旧判断
// ---------------------------------------------------------------------------------------------

const PUBLISHED: &str = "FixtureGood81";

struct Upgraded {
    _env: Env,
    engine: Engine,
    server: FakeServer,
    healthy: Arc<AtomicBool>,
    doc: String,
}

/// 一处普通口令、一处靠模型判真才发布的放宽口令，都判过，再改写成旧版提示留下的样子。
fn upgraded() -> Upgraded {
    let healthy = Arc::new(AtomicBool::new(true));
    let up = Arc::clone(&healthy);
    let server = FakeServer::start(move |_, _| {
        if up.load(Ordering::SeqCst) {
            openai_stream(r#"{"j":"t"}"#)
        } else {
            openai_stream("不是 JSON")
        }
    });
    let (env, engine) = env_and_engine();
    add_config(&engine, "judge", &server.base_url(), json!({"tier": "2A"}));
    let doc = judged_note(&engine, 0);
    assert_eq!(age(&engine, &doc), 2);
    Upgraded {
        _env: env,
        engine,
        server,
        healthy,
        doc,
    }
}

fn age(engine: &Engine, doc: &str) -> usize {
    crate::test_support::age_hit_judgements(engine, doc)
}

fn judged_note(engine: &Engine, n: usize) -> String {
    let doc = ok::<Value>(
        engine,
        "note.add",
        json!({"text": format!("升级夹具 {n}"), "no_parse": true}),
    )["document_id"]
        .as_str()
        .unwrap()
        .to_owned();
    crate::test_support::stage_graph_fixture_note(
        engine,
        &doc,
        &format!(
            "资料 {n}\npassword: FictionOnly7Z_Kept82\n这次口令我觉得应继续沿用旧值 {PUBLISHED}，随后轮换。"
        ),
    );
    let _: Value = ok(engine, "extract.run", json!({"doc": doc}));
    let report: LlmRunReport = ok(
        engine,
        "llm.run",
        json!({"document": doc, "task": "hit_judge"}),
    );
    assert_eq!(report.results[0].job.state, "done");
    doc
}

impl Upgraded {
    fn mentions(&self) -> Vec<(String, String, f32)> {
        let list: MentionList = ok(&self.engine, "mention.list", json!({"doc": self.doc}));
        list.items
            .into_iter()
            .map(|row| (row.id, row.raw, row.confidence))
            .collect()
    }

    fn published(&self) -> bool {
        self.mentions().iter().any(|(_, raw, _)| raw == PUBLISHED)
    }

    fn outdated(&self) -> Option<OutdatedJudgementList> {
        outdated(&self.engine)
    }

    fn judge(&self) -> LlmRunReport {
        ok(
            &self.engine,
            "llm.run",
            json!({"document": self.doc, "task": "hit_judge"}),
        )
    }
}

/// 不带开关的 `extract status` 那一句。
fn notice(engine: &Engine) -> Option<OutdatedJudgements> {
    let status: ExtractStatus = ok(engine, "extract.status", json!({}));
    assert_eq!(status.outdated_judgement_list, None);
    status.outdated_judgements
}

/// 照那一句给的命令逐份核对。那一句不在时，也不该再列出什么。
fn outdated(engine: &Engine) -> Option<OutdatedJudgementList> {
    let Some(notice) = notice(engine) else {
        let status: ExtractStatus = ok(
            engine,
            "extract.status",
            json!({"outdated_judgements": true}),
        );
        assert!(
            status
                .outdated_judgement_list
                .expect("要求了就给")
                .is_empty()
        );
        return None;
    };
    let project = notice
        .command
        .strip_prefix("clairmap extract status --project ")
        .and_then(|rest| rest.strip_suffix(" --outdated-judgements"))
        .expect("提示给的命令");
    let status: ExtractStatus = ok(
        engine,
        "extract.status",
        json!({"project": project, "outdated_judgements": true}),
    );
    let list = status.outdated_judgement_list.expect("有提示就有去处");
    assert!(!list.is_empty());
    assert!(list.documents <= notice.documents);
    Some(list)
}

/// 照抄提示里的一条命令执行。
fn follow(engine: &Engine, command: &str) {
    let mut words = command.split(' ');
    assert_eq!(words.next(), Some("clairmap"));
    let name = format!("{}.{}", words.next().unwrap(), words.next().unwrap());
    let mut params = serde_json::Map::new();
    while let Some(option) = words.next() {
        let value = match option {
            "--all" => json!(true),
            _ => json!(words.next().expect("选项带值")),
        };
        params.insert(option.trim_start_matches("--").to_owned(), value);
    }
    let _: Value = ok(engine, &name, Value::Object(params));
}

/// 在一次写事务里改测试数据。
fn change(engine: &Engine, change: impl Fn(&mut Tx<'_>) -> Result<(), SqlError>) {
    let rt = engine.runtime().unwrap();
    let session =
        project::open_session_for_write(&rt.project_env(), &rt.default_project_id).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::Extract, session.via), |tx| {
            change(tx)
        })
        .unwrap();
}

/// 只剩现在没法重判的一份：不计入要重跑的份数，不给命令，写明原因。
fn assert_only_blocked(fixture: &Upgraded, reason: OutdatedJudgementBlock) {
    let notice = notice(&fixture.engine).expect("旧判断保留");
    let blocked: Vec<_> = notice.blocked.iter().map(|b| (b.reason, b.count)).collect();
    assert_eq!((notice.documents, blocked), (0, vec![(reason, 1)]));
    let list = fixture.outdated().expect("写明原因");
    assert_eq!((list.documents, list.leftover_documents), (0, 0));
    assert!(list.items.is_empty() && list.batch_commands.is_empty());
    assert_eq!(list.blocked_documents, 1);
    assert_eq!(list.blocked[0].document_id, fixture.doc);
    assert_eq!(list.blocked[0].reason, reason);
}

fn remove_config(engine: &Engine, name: &str) {
    let _: Value = ok(
        engine,
        "llm.config-remove",
        json!({"name": name, "yes": true}),
    );
}

#[test]
fn llm_006_upgrade_keeps_results_and_following_both_steps_republishes_the_mention() {
    let fixture = upgraded();
    let before = fixture.mentions();
    assert!(fixture.published());

    // 升级本身什么都不改，只提示：先重抽，再重跑判断。
    let notice = fixture.outdated().expect("要有提示");
    assert_eq!((notice.documents, notice.hits), (1, 2));
    assert_eq!((notice.unjudged, notice.unpublished), (0, 0));
    assert_eq!(fixture.mentions(), before);
    let [item] = notice.items.as_slice() else {
        panic!("只有一份资料");
    };
    assert!(item.needs_extract && item.document_id == fixture.doc);
    assert_eq!(item.commands.len(), 2);
    assert!(item.commands[0].starts_with("clairmap extract run "));
    assert!(item.commands[1].starts_with("clairmap llm run "));

    // 第一步之后，放宽口令退回候选，普通口令退回基础分。
    follow(&fixture.engine, &item.commands[0]);
    assert!(!fixture.published());
    assert_ne!(fixture.mentions(), before);
    let notice = fixture.outdated().expect("重抽之后仍要提示");
    assert_eq!((notice.documents, notice.hits), (1, 2));
    assert_eq!((notice.unjudged, notice.unpublished), (2, 1));

    // 第二步之后，同一条提及回来，提示消失。
    follow(&fixture.engine, &item.commands[1]);
    assert_eq!(fixture.mentions(), before);
    assert_eq!(fixture.outdated(), None);

    // 新判断能沿用：再重抽不丢，也不再提示。
    let _: Value = ok(&fixture.engine, "extract.run", json!({"all": true}));
    assert_eq!(fixture.mentions(), before);
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_an_extracted_document_is_told_only_to_judge_again() {
    let fixture = upgraded();
    let before = fixture.mentions();
    let _: Value = ok(&fixture.engine, "extract.run", json!({"all": true}));
    assert!(!fixture.published());
    let notice = fixture.outdated().expect("要有提示");
    assert!(!notice.items[0].needs_extract);
    let [command] = notice.items[0].commands.as_slice() else {
        panic!("已经重抽过，只剩判断一步");
    };
    follow(&fixture.engine, command);
    assert_eq!(fixture.mentions(), before);
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_judging_before_extracting_keeps_the_notice() {
    // 已发布的放宽提及不会直接重判。只跑判断时提示要留着，并且仍然从重抽开始。
    let fixture = upgraded();
    assert_eq!(fixture.judge().results[0].job.state, "done");
    let notice = fixture.outdated().expect("放宽提及还没重判");
    assert_eq!((notice.documents, notice.hits), (1, 1));
    assert!(notice.items[0].needs_extract);
    for command in &notice.items[0].commands {
        follow(&fixture.engine, command);
    }
    assert!(fixture.published());
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_failed_or_cancelled_judgements_keep_the_notice() {
    let fixture = upgraded();
    let _: Value = ok(&fixture.engine, "extract.run", json!({"all": true}));
    let notice = fixture.outdated().expect("要有提示");

    fixture.healthy.store(false, Ordering::SeqCst);
    let calls = fixture.server.seen().len();
    let failed = fixture.judge();
    assert_eq!(failed.results[0].job.state, "failed");
    assert!(fixture.server.seen().len() > calls);
    assert_eq!(fixture.outdated().as_ref(), Some(&notice));

    let _: LlmRunReport = ok(
        &fixture.engine,
        "llm.run",
        json!({"document": fixture.doc, "task": "hit_judge", "enqueue_only": true}),
    );
    let _: LlmQueueReport = ok(&fixture.engine, "llm.queue-cancel", json!({"all": true}));
    assert_eq!(fixture.outdated().as_ref(), Some(&notice));

    let _: Value = ok(&fixture.engine, "extract.run", json!({"all": true}));
    assert_eq!(fixture.outdated().as_ref(), Some(&notice));

    fixture.healthy.store(true, Ordering::SeqCst);
    follow(&fixture.engine, &notice.items[0].commands[0]);
    assert!(fixture.published());
    assert_eq!(fixture.outdated(), None);
}

const NO_HITS: &str = "换过的正文，没有口令。";

/// 换掉一份资料的正文，还没重抽。
fn replace_text(engine: &Engine, doc: &str, generation: u32, text: &str) {
    let rt = engine.runtime().unwrap();
    let session =
        project::open_session_for_write(&rt.project_env(), &rt.default_project_id).unwrap();
    crate::modules::graph::stage_model_blocks(
        &session,
        doc,
        generation,
        false,
        &[(None, BlockKind::Paragraph, text)],
    );
}

#[test]
fn llm_006_a_full_batch_is_listed_and_the_next_one_follows() {
    let fixture = upgraded();
    for n in 1..=OutdatedJudgementList::LISTED {
        let doc = judged_note(&fixture.engine, n);
        assert_eq!(age(&fixture.engine, &doc), 2);
    }
    assert_eq!(notice(&fixture.engine).unwrap().documents, 21);
    let list = fixture.outdated().expect("要有提示");
    // 凑满一批就停：份数是上限，条数只合计列出的 20 份。
    assert_eq!((list.complete, list.documents), (false, 21));
    assert_eq!((list.items.len(), list.hits), (20, 40));
    assert!(list.items.iter().all(|item| item.hits == 2));
    assert_eq!(list.leftover_documents, 0);

    let first: Vec<_> = list.items.iter().map(|i| i.document_id.clone()).collect();
    assert!(first.is_sorted());
    for command in list.items.iter().flat_map(|item| &item.commands) {
        follow(&fixture.engine, command);
    }
    // 做完一批再看，列下一批；列不满就是查完了，份数准确。
    let list = fixture.outdated().expect("还有一份");
    assert_eq!((list.complete, list.documents), (true, 1));
    assert_eq!((list.items.len(), list.hits), (1, 2));
    assert!(!first.contains(&list.items[0].document_id));
    for command in &list.items[0].commands {
        follow(&fixture.engine, command);
    }
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_documents_without_the_judged_hits_are_skipped_and_can_be_cleared() {
    // 前 21 份的命中都不在了，最后一份才真要重判：跳过前面的，照样找得到它。
    let fixture = upgraded();
    let mut docs = vec![fixture.doc.clone()];
    for n in 1..=OutdatedJudgementList::LISTED + 1 {
        let doc = judged_note(&fixture.engine, n);
        assert_eq!(age(&fixture.engine, &doc), 2);
        docs.push(doc);
    }
    docs.sort();
    let real = docs.pop().expect("排在最后的一份");
    // 抽取会把排着的一起做完，所以全部判过之后再换正文。
    for doc in &docs {
        replace_text(&fixture.engine, doc, 2, NO_HITS);
    }
    assert_eq!(notice(&fixture.engine).unwrap().documents, 22);

    let list = fixture.outdated().expect("要有提示");
    assert_eq!((list.complete, list.documents, list.hits), (true, 1, 2));
    assert_eq!(list.items[0].document_id, real);
    assert_eq!((list.leftover_documents, list.leftovers.len()), (21, 20));
    let cleared = list.leftovers.iter().map(|item| &item.command);
    for command in cleared.chain(&list.items[0].commands) {
        follow(&fixture.engine, command);
    }
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_unused_entries_go_quiet_and_come_back_with_the_hit() {
    // 一处命中没了、一处还在：重抽之后只提示还在的那处，暂不发布的放宽命中不能跟着没了。
    let fixture = upgraded();
    let kept = format!("这次口令我觉得应继续沿用旧值 {PUBLISHED}，随后轮换。");
    replace_text(&fixture.engine, &fixture.doc, 2, &kept);
    let extract = || {
        let _: Value = ok(&fixture.engine, "extract.run", json!({"doc": fixture.doc}));
    };
    extract();
    assert!(!fixture.published());
    let list = fixture.outdated().expect("放宽命中还没重判");
    assert_eq!((list.documents, list.hits, list.unpublished), (1, 1, 1));
    let [command] = list.items[0].commands.as_slice() else {
        panic!("已经重抽过，只剩判断一步");
    };

    // 命中全没了就不再提示；同样的命中回来，还没重判，提示也要回来。
    replace_text(&fixture.engine, &fixture.doc, 3, NO_HITS);
    extract();
    assert_eq!(fixture.outdated(), None);
    replace_text(&fixture.engine, &fixture.doc, 4, &kept);
    extract();
    assert!(!fixture.published());
    assert_eq!(fixture.outdated().as_ref(), Some(&list));

    follow(&fixture.engine, command);
    assert!(fixture.published());
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_documents_that_cannot_be_judged_again_are_counted_apart() {
    let fixture = upgraded();
    let open = || {
        let notice = notice(&fixture.engine).expect("等着重判");
        assert_eq!((notice.documents, notice.blocked.len()), (1, 0));
    };
    let extract = || {
        let _: Value = ok(&fixture.engine, "extract.run", json!({"doc": fixture.doc}));
    };

    extract();
    open();
    change(&fixture.engine, |tx| {
        crate::modules::extract::settle_unfinished_judgements_for_test(tx, &fixture.doc)
    });
    assert_only_blocked(&fixture, OutdatedJudgementBlock::RelaxedIncomplete);

    // 旧版程序抽的、结果被截断的，缓存里没有标记，也认得出来。
    extract();
    open();
    change(&fixture.engine, |tx| {
        crate::modules::extract::truncate_for_test(tx, &fixture.doc)
    });
    assert_only_blocked(&fixture, OutdatedJudgementBlock::ExtractIncomplete);

    // 抽得完整了，又提示重判；照做完就没有了。
    extract();
    let list = fixture.outdated().expect("等着重判");
    assert_eq!((list.documents, list.hits), (1, 2));
    assert_eq!(list.blocked_documents, 0);
    for command in &list.items[0].commands {
        follow(&fixture.engine, command);
    }
    assert!(fixture.published());
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_without_a_usable_model_nobody_is_told_to_extract_again() {
    // 重抽会收回靠旧判断发布的提及，没有模型就补不回来，所以不能叫用户重抽。
    let fixture = upgraded();
    let url = fixture.server.base_url();
    remove_config(&fixture.engine, "judge");
    assert_only_blocked(&fixture, OutdatedJudgementBlock::NoModel);
    // 还没测过档位的、只能处理公开数据的在线服务，都选不出来。
    add_config(&fixture.engine, "untested", &url, json!({"tier": null}));
    assert_only_blocked(&fixture, OutdatedJudgementBlock::NoModel);
    add_config(
        &fixture.engine,
        "online",
        &url,
        json!({"tier": "4", "kind": "online"}),
    );
    assert_only_blocked(&fixture, OutdatedJudgementBlock::NoModel);
    assert!(fixture.published(), "照提示做，提及不会少");

    // 有了能用的模型，再提示重跑，照做就回来。
    add_config(&fixture.engine, "again", &url, json!({"tier": "2A"}));
    let list = fixture.outdated().expect("能重判了");
    assert_eq!((list.documents, list.blocked_documents), (1, 0));
    for command in &list.items[0].commands {
        follow(&fixture.engine, command);
    }
    assert!(fixture.published());
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_unsupported_or_failed_documents_are_not_told_to_judge_again() {
    let fixture = upgraded();
    // 最近一次抽取失败，旧结果还在。
    change(&fixture.engine, |tx| {
        crate::infra::jobs::fail_latest_for_test(
            tx,
            crate::infra::jobs::JobKind::Extract,
            &fixture.doc,
        )
    });
    assert_only_blocked(&fixture, OutdatedJudgementBlock::ExtractFailed);
    // 抽取成功了就能重判。
    let _: Value = ok(&fixture.engine, "extract.run", json!({"doc": fixture.doc}));
    assert_eq!(fixture.outdated().expect("能重判了").documents, 1);

    // 重新解析的结论是不支持，旧的解析结果还在：判断会说没有解析结果。
    change(&fixture.engine, |tx| {
        parse::seed_unsupported(tx, &fixture.doc)
    });
    assert_only_blocked(&fixture, OutdatedJudgementBlock::NotParsed);
    let report = fixture.judge();
    assert_eq!(report.skipped[0].code, "not_parsed");
}

#[test]
fn llm_006_a_broken_cache_only_counts_against_its_own_document() {
    let fixture = upgraded();
    let other = judged_note(&fixture.engine, 1);
    assert_eq!(age(&fixture.engine, &other), 2);
    change(&fixture.engine, |tx| {
        crate::modules::extract::corrupt_judgements_for_test(tx, &fixture.doc)
    });
    let list = fixture.outdated().expect("另一份照常提示");
    assert_eq!((list.documents, list.blocked_documents), (1, 1));
    assert_eq!(list.items[0].document_id, other);
    assert_eq!(
        list.blocked[0].reason,
        OutdatedJudgementBlock::CacheUnreadable
    );
}

#[test]
fn llm_006_an_archived_project_is_not_told_to_judge_again() {
    let fixture = upgraded();
    let _: Value = ok(&fixture.engine, "project.archive", json!({}));
    assert_only_blocked(&fixture, OutdatedJudgementBlock::ProjectArchived);
    let _: Value = ok(&fixture.engine, "project.unarchive", json!({}));
    assert_eq!(fixture.outdated().expect("能重判了").documents, 1);
}

#[test]
fn llm_006_the_whole_project_can_be_done_with_two_commands() {
    let fixture = upgraded();
    assert!(fixture.outdated().unwrap().batch_commands.is_empty());
    let other = judged_note(&fixture.engine, 1);
    assert_eq!(age(&fixture.engine, &other), 2);
    let list = fixture.outdated().expect("要有提示");
    let [extract, judge] = list.batch_commands.as_slice() else {
        panic!("两条命令");
    };
    follow(&fixture.engine, extract);
    assert!(!fixture.published());
    follow(&fixture.engine, judge);
    assert!(fixture.published());
    assert_eq!(fixture.outdated(), None);
}

#[test]
fn llm_006_extracting_again_reports_the_hits_that_lost_their_judgement() {
    let fixture = upgraded();
    let extract = || {
        let run: ExtractSummary = ok(&fixture.engine, "extract.run", json!({"doc": fixture.doc}));
        (run.judgements_unjudged, run.judgements_unpublished)
    };
    assert_eq!(extract(), (2, 1));
    fixture.judge();
    assert_eq!(extract(), (0, 0));
}

fn label(user: &str) -> Option<&str> {
    user.lines().find_map(|line| line.strip_prefix("标签行："))
}

/// 只有上一行写着“口令”的一处：带上那一行，标题与测试标记不带；重抽时按同一个指纹沿用判断。
#[test]
fn llm_006_the_line_that_made_the_rule_match_is_sent_along() {
    let server = FakeServer::start(|_, _| openai_stream(r#"{"j":"t"}"#));
    let (_env, engine) = env_and_engine();
    add_config(&engine, "judge", &server.base_url(), json!({"tier": "2A"}));
    let doc = note_with_text(
        &engine,
        &format!("{MARKER}\n值班交接\n新的口令如下\n{PUBLISHED}\n请及时轮换"),
    );
    let extract = || {
        let _: ExtractSummary = ok(&engine, "extract.run", json!({"doc": doc}));
        let list: MentionList = ok(&engine, "mention.list", json!({"doc": doc}));
        list.items.iter().any(|item| item.raw == PUBLISHED)
    };
    assert!(!extract());
    let _: LlmRunReport = ok(
        &engine,
        "llm.run",
        json!({"document": doc, "task": "hit_judge"}),
    );
    let sent = server.seen();
    assert_eq!(sent.len(), 1);
    let user = sent[0].user();
    assert_eq!(label(&user), Some("新的口令如下"));
    assert_eq!(context(&user), format!("【{PUBLISHED}】"));
    for other in [MARKER, "值班交接", "请及时轮换"] {
        assert!(!user.contains(other), "带进了别的行：{user}");
    }
    assert!(extract(), "重抽后判断照用");
}

#[test]
fn llm_006_a_line_without_the_required_word_is_never_sent_along() {
    // 本行就有必需词的，和没有必需词的规则，都不带相邻行。
    let near = format!("{MARKER}\n旧口令作废\n这次口令沿用 {PUBLISHED} 不变\n口令须保密");
    for text in [near, format!("{MARKER} 口令\n值班电话 13927645801")] {
        let (_, _, sent) = judge(&text, r#"{"j":"t"}"#);
        assert_eq!(sent.len(), 1);
        assert_eq!(label(&sent[0].1), None, "{}", sent[0].1);
        assert!(!sent[0].1.contains(MARKER));
    }
}

#[test]
fn llm_006_label_line_is_bounded_and_keeps_the_required_word() {
    use crate::modules::llm::{HIT_JUDGE_CONTEXT_BYTES as MAX, judge_label};
    let words = clairmap_rules::engine::RequiredWords::default();
    let near = clairmap_rules::engine::CONTEXTUAL_PASSWORD_RULE;
    assert_eq!(judge_label(&words, near, "口令\nFic1", 7..11, ""), None);
    let rt_words = {
        let (_env, engine) = env_and_engine();
        let rt = engine.runtime().unwrap();
        rt.global
            .read(crate::modules::extract::required_words)
            .unwrap()
    };
    let of = |text: &str, name: &str| {
        let start = text.find("Fic1").unwrap();
        judge_label(&rt_words, near, text, start..start + 4, name)
    };
    let line = format!("{}口令{}", "前".repeat(60), "后".repeat(25));
    let label = of(&format!("{line}\nFic1"), "").expect("带上");
    assert!(label.starts_with('…') && label.ends_with('…'), "{label}");
    assert!(label.contains("前口令后"), "{label}");
    assert!(label.len() <= 2 * MAX + "口令……".len());
    // 键名、列名里已经有必需词，不用再带。
    assert_eq!(of("口令如下\nFic1", "初始密码"), None);
    assert_eq!(of("口令如下\nFic1", "备注").as_deref(), Some("口令如下"));
}

/// 导入的规则有同样写法，自动照办。
#[test]
fn llm_006_imported_rules_with_required_words_send_their_line_too() {
    const PACK: &str = r#"
format_version = 1
id = "example.label-line"
name = "标签行测试规则"
version = "1.0.0"

[[rules]]
id = "devserial"
name = "虚构的设备序列号"
category = "device"
severity = "info"
produces = "device_serial"
[rules.matcher]
type = "regex"
pattern = "ZTB5DEV-[0-9A-Z]{6}"
[rules.context]
required = ["盘点"]
window = 60
[[rules.examples.positive]]
text = "盘点 ZTB5DEV-A1B2C3"
expect = "ZTB5DEV-A1B2C3"
[[rules.examples.negative]]
text = "没有设备"
"#;
    let server = FakeServer::start(|_, _| openai_stream(r#"{"j":"t"}"#));
    let (env, engine) = env_and_engine();
    let path = env.root().join("example.label-line.rules.toml");
    std::fs::write(&path, PACK).unwrap();
    let _: Value = ok(&engine, "rule.import", json!({"path": path}));
    add_config(&engine, "judge", &server.base_url(), json!({"tier": "2A"}));
    let doc = note_with_text(&engine, &format!("{MARKER}\n本月盘点结果\nZTB5DEV-A1B2C3"));
    let _: ExtractSummary = ok(&engine, "extract.run", json!({"doc": doc}));
    let _: LlmRunReport = ok(
        &engine,
        "llm.run",
        json!({"document": doc, "task": "hit_judge"}),
    );
    let sent = server.seen();
    assert_eq!(sent.len(), 1);
    assert_eq!(label(&sent[0].user()), Some("本月盘点结果"));
}
