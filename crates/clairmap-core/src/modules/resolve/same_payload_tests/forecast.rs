//! 事前名单的规矩（EXT-010、NTE-003）：重新解析做完，少了任何一个人工决定的人，一定在用户确认过的名单里列过。
//! 查得比这更严：换代之前，凡是在这份资料上有证据的、人工处理过的人，都要列过，不等他真的没了。
//!
//! 随机组合：登记、自动认出、模型认出、合并、拆分、别名，一到三份资料，逐份做、整批做、排着做、改读法、识别开关，
//! 看名单与确认之间、排着没做完的时候又登记、合并、注销、改笔记、重抽、停用再恢复词条；每一步随机决定图谱追不追平。
//! 命令都走真的，只有沙箱里的解析由夹具代做。
//! `CLAIRMAP_FORECAST_GROUPS` 改组数，`CLAIRMAP_FORECAST_SEED` 改起始编号；缺省只跑很短的一段
//! （调试构建一组约半分钟）；撞出过的情形另有固定的测试，改了预告的算法要另跑长的。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::ir::{QualityFlag, TextOrigin};

use super::*;

mod listed;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            Some(&items[self.below(items.len())])
        }
    }
}

/// 一行：名字，旁边那格（手机号或备注），是不是文字识别读出来的。
struct Line {
    name: &'static str,
    beside: String,
    ocr: bool,
}

struct Doc {
    id: String,
    lines: Vec<Line>,
    /// 用户选的读法。
    table: bool,
    deleted: bool,
    /// 这一代有识别没做的字，等着补做。
    skipped: bool,
    /// 是笔记的给笔记编号。
    note: Option<String>,
}

/// 名单里的程度。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Said {
    Will,
    May,
}

#[derive(Default, Debug)]
struct Tally {
    groups: usize,
    /// 换代的次数、其中整个失效的人。
    redone: usize,
    lost: usize,
    /// 写过“会”/“可能”的人，和其中做完还在的。
    will: usize,
    will_kept: usize,
    may: usize,
    may_kept: usize,
    /// 旧代号被拒、重新列过的次数。
    relisted: usize,
    /// 每种情形真的走到过几次：测试造得不够要看得出来。
    seen: BTreeMap<&'static str, usize>,
    broken: Vec<String>,
}

impl Tally {
    fn saw(&mut self, what: &'static str) {
        *self.seen.entry(what).or_default() += 1;
    }

    fn add(&mut self, other: Self) {
        self.groups += other.groups;
        self.redone += other.redone;
        self.lost += other.lost;
        self.will += other.will;
        self.will_kept += other.will_kept;
        self.may += other.may;
        self.may_kept += other.may_kept;
        self.relisted += other.relisted;
        for (what, count) in other.seen {
            *self.seen.entry(what).or_default() += count;
        }
        self.broken.extend(other.broken);
    }
}

struct World {
    rng: Rng,
    project: TestProject,
    engine: Engine,
    kind: EntityType,
    docs: Vec<Doc>,
    ocr: bool,
    /// 词典里还有第一个名字没有。
    listed: bool,
    /// 确认过的名单里写过的人，按人加资料记：为甲列过的，乙没列就不算。那份资料做完就清掉。
    said: BTreeMap<(String, usize), Said>,
    /// 排上的时候暂时没显示的候选选择，按提及加资料记：再次重新解析时不列，是写明的已知限制，单独数。
    hidden: BTreeSet<(String, usize)>,
    /// 清掉的里面，等都做完了数还在几个。
    settled: BTreeMap<String, Said>,
    /// 用户做过决定的人的全部成员。
    touched: BTreeSet<String>,
    story: String,
    tally: Tally,
}

/// 命令出了意料之外的错，把这一组做过什么打出来。
impl Drop for World {
    fn drop(&mut self) {
        if std::thread::panicking() {
            println!("出错的一组\n{}", self.story);
        }
    }
}

/// 前两个的主机靠旁边那格，最后一个自己写明了。
const ACCOUNTS: [&str; 3] = ["oracle", "svcbackup", "deploy@192.0.2.60"];
const HOSTS: [&str; 3] = ["ebankdb51", "ebankdb52", "ebankdb53"];

impl World {
    fn new(seed: u64) -> Self {
        let mut rng = Rng(seed);
        let kind = match rng.below(5) {
            0 | 1 => EntityType::Person,
            2 | 3 => EntityType::Host,
            _ => EntityType::Account,
        };
        let mut world = Self::empty(rng, kind);
        let _ = writeln!(world.story, "seed {seed} {kind:?}");
        let count = 1 + world.rng.below(3);
        for n in 0..count {
            world.random_document(n);
        }
        if world.rng.chance(50) {
            world.random_note();
        }
        world.publish();
        world
    }

    fn names(kind: EntityType) -> [&'static str; 3] {
        match kind {
            EntityType::Person => NAMES,
            EntityType::Account => ACCOUNTS,
            _ => HOSTS,
        }
    }

    fn empty(rng: Rng, kind: EntityType) -> Self {
        let project = TestProject::new();
        let engine = project.env.engine();
        let names = Self::names(kind);
        // 词典只收两个：剩下那个只能靠表头认出来。
        let mut dict = format!(
            "format_version = 1\nid = \"example.names\"\nname = \"虚构名字\"\nversion = \"1.0.0\"\n\
             kind = \"keywords\"\nproduces = \"{}\"\n",
            code(kind)
        );
        for name in &names[..2] {
            let _ = write!(dict, "\n[[entries]]\nkey = \"{name}\"\n");
        }
        let path = project.env.root().join("names.dict.toml");
        std::fs::write(&path, dict).unwrap();
        ok(
            &engine,
            "dict.import",
            json!({"path":path,"to_project":true}),
        );
        crate::commands::set_test_ocr(true);
        Self {
            rng,
            project,
            engine,
            kind,
            docs: Vec::new(),
            ocr: true,
            listed: true,
            said: BTreeMap::new(),
            hidden: BTreeSet::new(),
            settled: BTreeMap::new(),
            touched: BTreeSet::new(),
            story: String::new(),
            tally: Tally::default(),
        }
    }

    fn random_note(&mut self) {
        let name = Self::names(self.kind)[0];
        let text = format!("【测试样本·虚拟数据】第0版 {name}");
        let note = ok(
            &self.engine,
            "note.add",
            json!({"text":text,"no_parse":true}),
        );
        let n = self.docs.len();
        let _ = writeln!(self.story, "资料{n} 笔记 [{name}]");
        self.docs.push(Doc {
            id: note["document_id"].as_str().unwrap().into(),
            lines: vec![Line {
                name,
                beside: String::new(),
                ocr: false,
            }],
            table: false,
            deleted: false,
            skipped: false,
            note: Some(note["note_id"].as_str().unwrap().into()),
        });
        self.stage(n, true);
    }

    fn random_document(&mut self, n: usize) {
        let names = Self::names(self.kind);
        let count = 2 + self.rng.below(3);
        let lines: Vec<_> = (0..count)
            .map(|at| {
                let beside = match (self.kind, self.rng.chance(50)) {
                    (EntityType::Person, true) => format!("1380013{n}{at}{at}{at}"),
                    (EntityType::Account, true) => format!("192.0.2.{}", 10 + n * 4 + at),
                    (_, false) => String::new(),
                    _ => "正常".into(),
                };
                Line {
                    // 主机靠模型认出表头：那一格空着、名字写在备注里的，才只有词典认得。
                    name: names[self.rng.below(3)],
                    beside,
                    ocr: self.rng.chance(40),
                }
            })
            .collect();
        let table = self.rng.chance(75);
        self.import(n, lines, table);
    }

    fn import(&mut self, n: usize, lines: Vec<Line>, table: bool) {
        let path = self.project.env.root().join(format!("{n}.txt"));
        std::fs::write(&path, format!("【测试样本·虚拟数据】{n}\n")).unwrap();
        let report = ok(
            &self.engine,
            "import",
            json!({"paths":[path],"no_parse":true}),
        );
        let id = report["items"][0]["document_id"]
            .as_str()
            .unwrap()
            .to_owned();
        if table {
            ok(
                &self.engine,
                "doc.reparse",
                json!({"document":id,"read_as":"table","until":"none"}),
            );
        }
        let _ = writeln!(
            self.story,
            "资料{n} {} {}",
            if table { "表格" } else { "文本" },
            lines
                .iter()
                .map(|l| format!(
                    "[{}|{}{}]",
                    l.name,
                    l.beside,
                    if l.ocr { "|识别" } else { "" }
                ))
                .collect::<String>()
        );
        self.docs.push(Doc {
            id,
            lines,
            table,
            deleted: false,
            skipped: false,
            note: None,
        });
        self.stage(n, true);
    }

    /// 排着的代次；没有排着的为空。
    fn queued(&self, n: usize) -> Option<u32> {
        self.project
            .session
            .db
            .read(|view| {
                Ok(
                    crate::infra::jobs::latest_task(view, &self.docs[n].id)?.and_then(|task| {
                        (task.state == crate::infra::jobs::TaskState::Queued)
                            .then_some(task.generation)
                    }),
                )
            })
            .unwrap()
    }

    /// 夹具代替沙箱：把排着的那一代做完。识别不能用时没有识别的字。
    fn stage(&mut self, n: usize, headers: bool) {
        let generation = self.queued(n).expect("要有排着的一代");
        let doc = &self.docs[n];
        let (ocr, table, person) = (self.ocr, doc.table, self.kind != EntityType::Host);
        let mut blocks: Vec<(Option<u32>, BlockKind, String, TextOrigin)> = Vec::new();
        let mut cells = Vec::new();
        let mut quality = Vec::new();
        if !ocr && doc.lines.iter().any(|line| line.ocr) {
            quality.push(QualityFlag::OcrSkipped);
        }
        let cell = |row: usize, column| BlockKind::TableCell {
            row: row as u32,
            column,
            row_span: 1,
            col_span: 1,
        };
        if table {
            let native = TextOrigin::Native;
            blocks.push((
                None,
                BlockKind::Table {
                    rows: doc.lines.len() as u32 + 1,
                    columns: 2,
                },
                String::new(),
                native,
            ));
            let titles = match self.kind {
                EntityType::Person => ["姓名", "手机号"],
                EntityType::Account => ["账号", "地址"],
                _ => ["所在机子", "备注"],
            };
            for (column, title) in titles.into_iter().enumerate() {
                blocks.push((Some(0), cell(0, column as u32), title.into(), native));
            }
        }
        for (row, line) in doc.lines.iter().enumerate() {
            if line.ocr && !ocr {
                continue;
            }
            let origin = if line.ocr {
                TextOrigin::Ocr
            } else {
                TextOrigin::Native
            };
            // 主机：备注那格空着的行，名字写在备注里，只有词典认得。
            let (first, second) = if person || !line.beside.is_empty() {
                (line.name.to_owned(), line.beside.clone())
            } else {
                (String::new(), format!("{} 已下架", line.name))
            };
            if table {
                cells.push((blocks.len(), first.clone()));
                blocks.push((Some(0), cell(row + 1, 0), first, origin));
                blocks.push((Some(0), cell(row + 1, 1), second, origin));
            } else {
                blocks.push((
                    None,
                    BlockKind::Paragraph,
                    format!("{first}\t{second}"),
                    origin,
                ));
            }
        }
        let borrowed: Vec<_> = blocks
            .iter()
            .map(|(parent, kind, text, origin)| (*parent, kind.clone(), text.as_str(), *origin))
            .collect();
        graph::stage_sourced_blocks(
            &self.project.session,
            &doc.id,
            generation,
            &doc.id,
            quality,
            table,
            &borrowed,
        );
        if headers && table && !person {
            self.model(n);
        }
        self.docs[n].skipped = !ocr && self.docs[n].lines.iter().any(|line| line.ocr);
    }

    /// 模型重跑完：表头“所在机子”认作主机。
    fn model(&self, n: usize) {
        let doc = &self.docs[n];
        let (generation, blocks) = self
            .project
            .session
            .db
            .read(|view| {
                let generation = parse::current_ir(view, &doc.id)?.unwrap().generation;
                Ok((
                    generation,
                    parse::ir_blocks_after(view, &doc.id, generation, None, 100)?,
                ))
            })
            .unwrap();
        if !matches!(blocks.first(), Some(b) if matches!(b.kind, BlockKind::Table { .. })) {
            return;
        }
        let header = blocks[1].block_id.clone();
        let mentions: Vec<_> = blocks
            .iter()
            .filter(|b| {
                matches!(b.kind, BlockKind::TableCell { row, column: 0, .. } if row > 0)
                    && !b.text.is_empty()
            })
            .map(|b| SourceMention {
                block_seq: b.seq,
                block_id: b.block_id.clone(),
                span: clairmap_contracts::common::Span {
                    start: 0,
                    end: b.text.len() as u32,
                },
                kind: self.kind,
                column: Some(ColumnSource {
                    header_id: header.clone(),
                    label: code(self.kind),
                    signals: ModelColumnSignals::default(),
                }),
                template: "header_map.columns".into(),
                template_version: 1,
                model: "fixture".into(),
                tier: "1A".into(),
            })
            .collect();
        write_tx(&self.project.session, |tx| {
            extract::replace_source_mentions(
                tx,
                SourceReplacement {
                    document_id: &doc.id,
                    parse_generation: generation,
                    partition: ModelPartition::Header,
                    mentions: &mentions,
                    collect_terms: false,
                    column_hints: &[],
                },
                Some(&graph::invalidate_document),
            )?;
            Ok::<_, SqlError>(())
        });
    }

    fn publish(&self) {
        ok(&self.engine, "extract.run", json!({}));
    }

    /// 随机决定追到哪一步：全追平、只抽取不更新图谱、什么都不做。
    fn settle(&mut self) {
        match self.rng.below(100) {
            0..50 => self.publish_checked(json!({})),
            50..75 => {
                graph_behind(|| self.publish_checked(json!({})));
                self.tally.saw("抽了没更新图谱");
                self.story.push_str("只抽取，图谱没跟上\n");
            }
            _ => {
                self.tally.saw("什么都没追");
                self.story.push_str("什么都没追\n");
            }
        }
    }

    /// 笔记换一版正文，或名字还在、或没有了；旧版本随之退出。
    fn edit_note(&mut self, n: usize) {
        let note = self.docs[n].note.clone().unwrap();
        let keep = self.rng.chance(40);
        let history = ok(&self.engine, "note.history", json!({"note":note}));
        let base = history["versions"][0]["version_id"].clone();
        let name = Self::names(self.kind)[0];
        let round = self.docs.len();
        let text = if keep {
            format!("【测试样本·虚拟数据】第{round}版 {name}")
        } else {
            format!("【测试样本·虚拟数据】第{round}版，没有名字")
        };
        let edited = graph_behind(|| {
            ok(
                &self.engine,
                "note.edit",
                json!({"note":note,"base_version":base,"text":text,"no_parse":true}),
            )
        });
        let _ = writeln!(self.story, "改笔记{n} -> 资料{round} 名字还在={keep}");
        self.docs[n].deleted = true;
        self.docs.push(Doc {
            id: edited["document_id"].as_str().unwrap().into(),
            lines: if keep {
                vec![Line {
                    name,
                    beside: String::new(),
                    ocr: false,
                }]
            } else {
                Vec::new()
            },
            table: false,
            deleted: false,
            skipped: false,
            note: Some(note),
        });
        self.stage(round, true);
        self.tally.saw("改笔记");
    }

    /// 从词典里拿掉第一个名字，或放回去，再重抽一份或全部。
    fn toggle_dictionary(&mut self) {
        self.listed = !self.listed;
        let path = self.project.env.root().join("names.dict.toml");
        let name = Self::names(self.kind)[0];
        let gone = "ebankdb99-欧阳若水";
        let text = std::fs::read_to_string(&path).unwrap();
        let text = if self.listed {
            text.replace(gone, name)
        } else {
            text.replace(name, gone)
        };
        std::fs::write(&path, text).unwrap();
        let docs = self.live();
        let only = self
            .rng
            .pick(&docs)
            .copied()
            .filter(|_| self.rng.chance(50));
        let args = match only {
            Some(n) => json!({"doc":self.docs[n].id}),
            None => json!({"stale":true}),
        };
        graph_behind(|| {
            ok(
                &self.engine,
                "dict.import",
                json!({"path":path,"to_project":true}),
            );
        });
        // 有时图谱当场跟上：重抽和换代碰在同一次里。
        if self.rng.chance(50) {
            self.publish_checked(args);
        } else {
            graph_behind(|| self.publish_checked(args));
        }
        let _ = writeln!(
            self.story,
            "词典里有第一个名字={} 重抽 {only:?}",
            self.listed
        );
        self.tally.saw(if self.listed {
            "恢复词条"
        } else {
            "停用词条"
        });
    }

    /// 重新解析之外的变动：排着、没做完的时候也会来。
    fn disturb(&mut self) {
        let notes: Vec<_> = self
            .live()
            .into_iter()
            .filter(|n| self.docs[*n].note.is_some() && self.queued(*n).is_none())
            .collect();
        match self.rng.pick(&notes).copied() {
            Some(n) if self.rng.chance(50) => self.edit_note(n),
            _ => self.toggle_dictionary(),
        }
        self.settle();
    }

    /// 决定日志里的全部决定，连同现在还算不算数。直接读表，不经被测的代码。
    /// 被后来的盖掉的、清掉的、提及或别名已经不在的不算；其余的种类一律算。
    fn log(&self) -> Vec<Logged> {
        let rows = self
            .project
            .session
            .db
            .read(|view| {
                view.query_all(
                    "SELECT d.id,d.kind,CAST(d.envelope_jcs AS TEXT),d.target_entity_id,d.target_mention_id,d.target_document_id,\
                       EXISTS(SELECT 1 FROM ers_alias a WHERE a.id=json_extract(CAST(d.envelope_jcs AS TEXT),'$.payload.alias_id') AND a.deleted=0) \
                     FROM ers_decision d ORDER BY d.hlc,d.id",
                    &[],
                    |row| {
                        Ok((
                            row.get_text(1)?,
                            row.get_text(2)?,
                            row.get_opt_text(3)?,
                            row.get_opt_text(4)?,
                            row.get_opt_text(5)?,
                            row.get_i64(6)? != 0,
                        ))
                    },
                )
            })
            .unwrap();
        let mut latest = BTreeMap::new();
        let mut log = Vec::new();
        for (kind, text, entity, mention, document, aliased) in rows {
            let payload = serde_json::from_str::<Value>(&text).unwrap()["payload"].clone();
            let place = match kind.as_str() {
                "alias_add" | "alias_remove" => payload["alias_id"].to_string(),
                "select_candidate" | "clear_candidate_selection" => payload["key"].to_string(),
                _ => String::new(),
            };
            if !place.is_empty() {
                latest.insert(place.clone(), log.len());
            }
            let counts = match kind.as_str() {
                "alias_add" => aliased,
                "alias_remove" | "select_candidate" => self.shown(mention.as_ref().unwrap()),
                "clear_candidate_selection" => false,
                _ => true,
            };
            log.push((
                place,
                Logged {
                    kind,
                    payload,
                    entity,
                    mention,
                    document,
                    counts,
                    latest: true,
                },
            ));
        }
        log.into_iter()
            .enumerate()
            .map(|(at, (place, mut logged))| {
                logged.latest = place.is_empty() || latest[&place] == at;
                logged.counts &= logged.latest;
                logged
            })
            .collect()
    }

    /// 重新解析这份资料要列的：算数的决定写到这份资料的（没有实体的给提及编号），和算数的决定里写到的人现在在这份上有证据的。
    fn decided_on(&self, n: usize) -> Vec<(String, &'static str)> {
        let doc = self.docs[n].id.clone();
        let mut found = Vec::new();
        for logged in self.log().iter().filter(|logged| logged.counts) {
            let written = logged.document.as_deref() == Some(doc.as_str());
            match logged.kind.as_str() {
                "alias_add" | "alias_remove" if written => {
                    let entity = logged.entity.as_ref().unwrap();
                    if !self.now(entity).1 {
                        found.push((entity.clone(), "别名的出处在这份上"));
                    }
                }
                // 选候选只记提及：有人就列人，没有就列提及。换过读法以后，之前选的不算了。
                "select_candidate" if written && self.selection_stands(logged) => {
                    let mention = logged.mention.clone().unwrap();
                    if self.hidden.contains(&(mention.clone(), n)) {
                        continue;
                    }
                    let owners = self.owner_of(&mention);
                    if owners.is_empty() {
                        found.push((mention, "选定的候选在这份上，没有实体"));
                    }
                    found.extend(owners.into_iter().map(|id| (id, "选定的候选在这份上")));
                }
                _ => {}
            }
            let mut ids = Vec::new();
            entity_ids(&logged.payload, &mut ids);
            found.extend(
                ids.into_iter()
                    .filter(|id| self.evidence_on(&self.now(id).0, n))
                    .map(|id| (id, "人工处理过，在这份上有证据")),
            );
        }
        found.sort();
        found.dedup();
        found
    }

    /// 刚排上：暂时没显示的人要列过；早已失效的（失效那次回执点过名）与没显示的候选不要求列，各自单独数。
    fn note_hidden(&mut self, n: usize) {
        let doc = self.docs[n].id.clone();
        let mut decided = Vec::new();
        for logged in self.log().iter().filter(|logged| logged.counts) {
            entity_ids(&logged.payload, &mut decided);
        }
        decided.sort();
        decided.dedup();
        for id in decided {
            let current = self.now(&id).0;
            if self.dormant_on(&current, n) {
                self.tally.saw("暂时没显示的人");
                self.require_listed(&current, n, "暂时没显示，内容还在");
                continue;
            }
            // 在这份上以前有过、现在一处都不在了的各方；合并着的人只看这一方。
            let graph = self.snapshot();
            let mut parties = BTreeMap::<&str, bool>::new();
            for row in &graph.rows {
                if row.document == doc && self.now(&row.basis).0 == current {
                    *parties.entry(&row.basis).or_default() |= row.live;
                }
            }
            for (basis, live) in parties {
                if !live {
                    self.hidden.insert((basis.to_owned(), n));
                }
            }
        }
        for logged in self.log() {
            if logged.kind == "select_candidate"
                && logged.document.as_deref() == Some(doc.as_str())
                && let Some(mention) = logged.mention
                && !self.shown(&mention)
            {
                self.tally.saw("候选暂时没显示时排上（已知限制）");
                self.hidden.insert((mention, n));
            }
        }
    }

    /// 别名的出处、选定的候选只是暂时没显示，资料没换过代：恢复以后还管用，列了不算多。
    fn hidden_for_now(&self, logged: &Logged) -> bool {
        let evidence = match logged.kind.as_str() {
            "alias_add" | "alias_remove" => &logged.payload["basis"]["evidence"],
            "select_candidate" => &logged.payload["interpretation"]["evidence"],
            _ => return false,
        };
        let document = evidence["document_id"].as_str().unwrap();
        let settled = self
            .project
            .session
            .db
            .read(|view| parse::settled_generation(view, document))
            .unwrap();
        logged.latest && evidence["generation"].as_u64() == settled.map(u64::from)
    }

    /// 在这份资料现行一代上有证据，只是暂时没显示；直接查表。
    fn dormant_on(&self, id: &str, n: usize) -> bool {
        let doc = &self.docs[n].id;
        let found = self
            .project
            .session
            .db
            .read(|view| {
                let Some(settled) = parse::settled_generation(view, doc)? else {
                    return Ok(Vec::new());
                };
                view.query_all(
                    "SELECT s.mention_id FROM ers_entity e JOIN ers_entity_mention s \
                       ON coalesce(s.effective_entity_id,s.partition_entity_id,s.basis_entity_id)=e.id \
                     WHERE e.canonical_id=?1 AND s.document_id=?2 AND s.deleted=1 \
                     AND s.evidence_generation=?3",
                    &[id.into(), doc.as_str().into(), i64::from(settled).into()],
                    |row| row.get_text(0),
                )
            })
            .unwrap();
        found.iter().any(|mention| !self.shown(mention))
    }

    /// 图谱里现在的样子，核对回执用；直接查表，不经被测的代码。
    fn snapshot(&self) -> Graph {
        let mut decided = BTreeMap::<String, BTreeSet<String>>::new();
        for logged in self.log() {
            let mut ids = Vec::new();
            entity_ids(&logged.payload, &mut ids);
            ids.extend(logged.entity.clone());
            // 选候选只记提及，算到它现在归的人头上。
            if logged.kind == "select_candidate" {
                ids.extend(self.owner_of(logged.mention.as_ref().unwrap()));
            }
            for id in ids {
                decided
                    .entry(self.now(&id).0)
                    .or_default()
                    .insert(logged.kind.clone());
            }
        }
        let (rows, generations, states) = self
            .project
            .session
            .db
            .read(|view| {
                let rows = view.query_all(
                    "SELECT c.canonical_id,coalesce(s.partition_entity_id,s.basis_entity_id),s.document_id,\
                       s.partition_entity_id IS NOT NULL OR b.identity_kind='manual_soft',s.deleted,s.evidence_generation \
                     FROM ers_entity_mention s JOIN ers_entity b ON b.id=s.basis_entity_id \
                     JOIN ers_entity c ON c.id=coalesce(s.effective_entity_id,s.partition_entity_id,s.basis_entity_id)",
                    &[],
                    |row| {
                        Ok(Row {
                            entity: row.get_text(0)?,
                            basis: row.get_text(1)?,
                            document: row.get_text(2)?,
                            manual: row.get_i64(3)? != 0,
                            live: row.get_i64(4)? == 0,
                            generation: row.get_i64(5)?,
                        })
                    },
                )?;
                let generations = graph::published_generations(view)?;
                let states = view.query_all("SELECT id,state FROM ers_entity", &[], |row| {
                    Ok((row.get_text(0)?, row.get_text(1)?))
                })?;
                Ok((rows, generations, states))
            })
            .unwrap();
        Graph {
            rows,
            generations: generations
                .into_iter()
                .map(|(doc, generation)| (doc, generation.into()))
                .collect(),
            states: states.into_iter().collect(),
            decided,
        }
    }

    /// 重抽并推进图谱，拿命令给的回执和前后两张表对：这一次少了的都说到，没少的都不说。
    fn publish_checked(&mut self, args: Value) {
        let before = self.snapshot();
        // 还没有解析结果的不能单独重抽。
        let Ok(reply) = self.engine.run_command("extract.run", args) else {
            return;
        };
        let loss = reply.data["registered_loss"].clone();
        let after = self.snapshot();
        let redone: BTreeSet<&str> = after
            .generations
            .iter()
            .filter(|(doc, now)| before.generations.get(*doc).is_some_and(|was| was < *now))
            .map(|(doc, _)| doc.as_str())
            .collect();
        let live: BTreeSet<_> = after
            .rows
            .iter()
            .filter(|row| row.live)
            .map(|row| (row.basis.as_str(), row.document.as_str()))
            .collect();
        let people = |graph: &Graph, id: &str| -> BTreeSet<String> {
            graph
                .rows
                .iter()
                .filter(|row| row.live && row.entity == id)
                .map(|row| row.basis.clone())
                .collect()
        };
        let removed: BTreeSet<_> = self
            .docs
            .iter()
            .filter(|doc| doc.deleted)
            .map(|doc| doc.id.as_str())
            .collect();
        // 应该说到的：人与资料。`maybe` 是说了也不算错的：处理前就暂时没显示、这次换代以后真找不回来的；
        // 用户自己注销、改掉的那份上的；只加过撤过别名、选过候选的人（那一样早没了就不算处理过，由固定测试看住）。
        let mut must = BTreeMap::<String, BTreeSet<String>>::new();
        let mut maybe = BTreeMap::<String, BTreeSet<String>>::new();
        for row in &before.rows {
            let stays = live.contains(&(row.basis.as_str(), row.document.as_str()));
            let entity = self.now(&row.basis).0;
            let kinds = before.decided.get(&row.entity);
            let hidden = !row.live
                && redone.contains(row.document.as_str())
                && before.generations[&row.document] == row.generation;
            if removed.contains(row.document.as_str()) || (kinds.is_some() && hidden) {
                maybe
                    .entry(entity.clone())
                    .or_default()
                    .insert(row.document.clone());
            }
            if removed.contains(row.document.as_str()) {
                continue;
            }
            if row.manual && !stays {
                if row.live {
                    must.entry(entity.clone())
                        .or_default()
                        .insert(row.document.clone());
                } else if hidden {
                    maybe
                        .entry(entity.clone())
                        .or_default()
                        .insert(row.document.clone());
                }
            }
            let Some(kinds) = kinds else {
                continue;
            };
            let aliased_only = kinds
                .iter()
                .all(|kind| kind.starts_with("alias") || kind == "select_candidate");
            if !row.live || !redone.contains(row.document.as_str()) {
                continue;
            }
            let (was, now) = (people(&before, &row.entity), people(&after, &entity));
            let state = &before.states[&row.entity];
            let lost = now.is_empty()
                || (kinds.contains("merge") && !was.is_subset(&now))
                || ((kinds.contains("confirm") || kinds.contains("reject"))
                    && state != "candidate"
                    && after.states.get(&entity) != Some(state));
            if lost {
                let expected = if aliased_only { &mut maybe } else { &mut must };
                expected
                    .entry(entity)
                    .or_default()
                    .insert(row.document.clone());
            }
        }
        // 别名的出处那份换了代，别名没了也写那份资料。
        for logged in self.log() {
            if let (true, Some(entity), Some(document)) = (
                logged.kind.starts_with("alias"),
                logged.entity,
                logged.document,
            ) && redone.contains(document.as_str())
            {
                maybe
                    .entry(self.now(&entity).0)
                    .or_default()
                    .insert(document);
            }
        }
        let mut told = BTreeMap::<String, BTreeSet<String>>::new();
        for entry in loss["entities"].as_array().into_iter().flatten() {
            // 只少了别名、候选的由固定测试看住，这里不核。
            let others: Vec<_> = entry["lost"].as_array().into_iter().flatten().collect();
            let id = entry["entity_id"].as_str().unwrap().to_owned();
            if !others.is_empty()
                && others
                    .iter()
                    .all(|kind| *kind != "state" && *kind != "merge")
                && !must.contains_key(&id)
            {
                continue;
            }
            let retired = entry["impact"] == "retired";
            if retired != people(&after, &id).is_empty() {
                self.wrong_receipt(&format!("{id} 写成 {}", entry["impact"]), &loss);
            }
            told.entry(id).or_default().extend(
                entry["documents"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|doc| doc.as_str().unwrap().to_owned()),
            );
        }
        for (id, documents) in &must {
            self.tally.saw("回执该点名");
            if documents.len() > 1 {
                self.tally.saw("回执该点名，几份资料一起少");
            }
            if !told.get(id).is_some_and(|told| documents.is_subset(told)) {
                self.wrong_receipt(&format!("{id} 在 {documents:?} 上少了，回执没说全"), &loss);
            }
        }
        for (id, documents) in &told {
            let none = BTreeSet::new();
            let (must, maybe) = (must.get(id), maybe.get(id));
            // 整个失效的写的是他原来靠着的全部换代资料，别名的出处也在内。
            let gone = people(&after, id).is_empty();
            let known = must.is_some() || maybe.is_some();
            let extra = documents.iter().any(|doc| {
                !must.unwrap_or(&none).contains(doc) && !maybe.unwrap_or(&none).contains(doc)
            });
            if !known || (extra && !gone) {
                self.wrong_receipt(&format!("{id} 在 {documents:?} 上没少，回执却说了"), &loss);
            }
        }
    }

    fn wrong_receipt(&mut self, what: &str, loss: &Value) {
        let _ = writeln!(self.story, "!! 回执：{what}\n    {loss}");
        self.tally.broken.push(format!("回执不对\n{}", self.story));
    }

    /// 提及还在。
    fn shown(&self, mention: &str) -> bool {
        self.project
            .session
            .db
            .read(|view| extract::graph_mention(view, mention))
            .unwrap()
            .is_some_and(|fact| !fact.retired)
    }

    fn selection_stands(&self, logged: &Logged) -> bool {
        let evidence = &logged.payload["interpretation"]["evidence"];
        let boundary = self
            .project
            .session
            .db
            .read(|view| parse::read_as::boundary(view, evidence["document_id"].as_str().unwrap()))
            .unwrap();
        boundary.is_none_or(|from| evidence["generation"].as_u64().unwrap() >= u64::from(from))
    }

    /// 名单里的人至少要有一个还算数的决定；从没处理过的、决定都不算数了的不该列。
    fn require_decided(&mut self, listed: &[String]) {
        let mut decided = BTreeSet::new();
        for logged in self
            .log()
            .iter()
            .filter(|logged| logged.counts || self.hidden_for_now(logged))
        {
            let mut ids = Vec::new();
            entity_ids(&logged.payload, &mut ids);
            // 拆分、登记新生的那一方只记在索引列里。
            ids.extend(logged.entity.clone());
            decided.extend(ids.iter().map(|id| self.now(id).0));
            if logged.kind == "select_candidate" && self.selection_stands(logged) {
                let mention = logged.mention.clone().unwrap();
                decided.extend(self.owner_of(&mention));
                decided.insert(mention);
            }
        }
        for id in listed {
            if !decided.contains(id) {
                let _ = writeln!(self.story, "!! {id} 没有算数的决定，却列了");
                self.tally
                    .broken
                    .push(format!("多列了 {id}\n{}", self.story));
            }
        }
    }

    fn alive(&self) -> Vec<String> {
        ok(
            &self.engine,
            "entity.list",
            json!({"type":code(self.kind),"limit":1000}),
        )["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect()
    }

    /// 现在归的实体与是不是已经失效：全部成员都没有活着的证据。
    fn now(&self, id: &str) -> (String, bool) {
        self.project
            .session
            .db
            .read(|view| {
                let current = view
                    .query_opt(
                        "SELECT canonical_id FROM ers_entity WHERE id=?1",
                        &[id.into()],
                        |row| row.get_text(0),
                    )?
                    .unwrap_or_else(|| id.to_owned());
                let alive = view.query_i64(
                    "SELECT EXISTS(SELECT 1 FROM ers_entity e JOIN ers_entity_mention s \
                     ON s.effective_entity_id=e.id WHERE e.canonical_id=?1 AND s.deleted=0)",
                    &[current.as_str().into()],
                )?;
                Ok((current, alive == 0))
            })
            .unwrap()
    }

    /// 用户做过决定的人，连同当时同一个人的全部成员：按故事记，不向被测的代码打听。
    fn touch(&mut self, ids: impl IntoIterator<Item = String>) {
        for id in ids {
            let members = self.members(&id);
            self.touched.extend(members);
            self.touched.insert(id);
        }
    }

    /// 与它现在归在一起的全部成员。
    fn members(&self, id: &str) -> Vec<String> {
        self.project
            .session
            .db
            .read(|view| {
                view.query_all(
                    "SELECT id FROM ers_entity WHERE canonical_id=(SELECT canonical_id FROM ers_entity WHERE id=?1)",
                    &[id.into()],
                    |row| row.get_text(0),
                )
            })
            .unwrap()
    }

    /// 图谱里这条提及算在谁名下；直接查表。
    fn owner_of(&self, mention: &str) -> Vec<String> {
        self.project
            .session
            .db
            .read(|view| {
                view.query_all(
                    "SELECT effective_entity_id FROM ers_entity_mention WHERE mention_id=?1 AND deleted=0",
                    &[mention.into()],
                    |row| row.get_text(0),
                )
            })
            .unwrap()
    }

    fn manual(&self, id: &str) -> bool {
        self.members(id).iter().any(|id| self.touched.contains(id))
    }

    /// 故事里记下每个处理过的人现在靠什么活着；直接查表。
    fn note_people(&mut self) {
        let rows = self
            .project
            .session
            .db
            .read(|view| {
                view.query_all(
                    "SELECT m.canonical_id,s.document_id,coalesce(s.partition_entity_id,s.basis_entity_id),s.evidence_generation \
                     FROM ers_entity m JOIN ers_entity_mention s ON s.effective_entity_id=m.id AND s.deleted=0 ORDER BY 1,2,3",
                    &[],
                    |row| {
                        Ok((
                            row.get_text(0)?,
                            row.get_text(1)?,
                            row.get_text(2)?,
                            row.get_i64(3)?,
                        ))
                    },
                )
            })
            .unwrap();
        let mut last = String::new();
        for (entity, document, basis, generation) in rows {
            if !self.manual(&entity) {
                continue;
            }
            if entity != last {
                let _ = write!(self.story, "\n    {entity} 靠");
                last = entity;
            }
            let n = self.docs.iter().position(|d| d.id == document);
            let _ = write!(self.story, " [资料{n:?} {basis} 第{generation}代]");
        }
        self.story.push('\n');
    }

    fn live(&self) -> Vec<usize> {
        (0..self.docs.len())
            .filter(|n| !self.docs[*n].deleted)
            .collect()
    }

    fn attempt(&mut self, command: &str, args: Value) -> Option<Value> {
        let done = match crate::commands::with_test_read_budget(None, || {
            self.engine.run_command(command, args.clone())
        }) {
            Ok(reply) if reply.error.is_none() => Some(reply.data),
            _ => None,
        };
        let _ = writeln!(
            self.story,
            "{command} {args} -> {}",
            match &done {
                Some(done) => format!("成 {}", done["canonical_entity_ids"]),
                None => "拒".into(),
            }
        );
        if let Some(done) = &done {
            if command.starts_with("entity.") {
                let named = [&args["id"], &args["a"], &args["b"]];
                let ids: Vec<_> = named
                    .into_iter()
                    .chain(done["basis_entity_ids"].as_array().into_iter().flatten())
                    .chain(
                        done["canonical_entity_ids"]
                            .as_array()
                            .into_iter()
                            .flatten(),
                    )
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .collect();
                // 拆出来的一方是列过的那个人的一部分。
                if command == "entity.split" {
                    let origin = args["id"].as_str().unwrap();
                    let docs: Vec<_> = (0..self.docs.len())
                        .filter_map(|n| Some((n, *self.said.get(&(origin.to_owned(), n))?)))
                        .collect();
                    for (n, said) in docs {
                        self.said
                            .extend(ids.iter().map(|id| ((id.clone(), n), said)));
                    }
                }
                self.touch(ids);
            }
            self.note_people();
        }
        done
    }

    fn mentions(&self, n: usize) -> Vec<extract::GraphMention> {
        self.project
            .session
            .db
            .read(|view| extract::graph_mentions(view, &self.docs[n].id, 5000))
            .unwrap()
            .into_iter()
            .filter(|m| m.entity_type == self.kind && !m.retired)
            .collect()
    }

    /// 登记的人和自动认出的合成一个：做完还在不在，全看能不能再认出来。
    fn merge_recognized(&mut self) {
        let (own, recognized): (Vec<_>, Vec<_>) =
            self.alive().into_iter().partition(|id| self.manual(id));
        let Some(auto) = self.rng.pick(&recognized).cloned() else {
            return;
        };
        let shown = ok(&self.engine, "entity.show", json!({"id":auto}));
        let evidence = shown["evidence"].as_array().unwrap();
        let docs = self.live();
        let Some(&n) = self.rng.pick(&docs) else {
            return;
        };
        let others: Vec<_> = self
            .mentions(n)
            .into_iter()
            .map(|m| m.id)
            .filter(|id| evidence.iter().all(|e| e["mention_id"] != id.as_str()))
            .collect();
        let created = self
            .rng
            .pick(&others)
            .cloned()
            .and_then(|mention| self.attempt("entity.create", json!({"mention":mention})))
            .map(|done| done["canonical_entity_ids"][0].as_str().unwrap().to_owned());
        let Some(one) = created.or_else(|| self.rng.pick(&own).cloned()) else {
            return;
        };
        if self
            .attempt("entity.merge", json!({"a":one,"b":auto,"current":true}))
            .is_some()
        {
            self.tally.saw("和自动认出的合并");
        }
    }

    /// 用户随手做的一个决定；被拒也算走过。
    fn decide(&mut self) {
        if self.rng.chance(35) {
            return self.merge_recognized();
        }
        let docs = self.live();
        let Some(&n) = self.rng.pick(&docs) else {
            return;
        };
        let mentions: Vec<_> = self.mentions(n).into_iter().map(|m| m.id).collect();
        let alive = self.alive();
        let mention = self.rng.pick(&mentions).cloned();
        let (one, other) = (
            self.rng.pick(&alive).cloned(),
            self.rng.pick(&alive).cloned(),
        );
        match self.rng.below(100) {
            0..30 => {
                let Some(mention) = mention else { return };
                if self
                    .attempt("entity.create", json!({"mention":mention}))
                    .is_some()
                {
                    self.tally.saw("登记");
                }
            }
            30..60 => {
                let (Some(one), Some(other)) = (one, other) else {
                    return;
                };
                if one != other
                    && self
                        .attempt("entity.merge", json!({"a":one,"b":other,"current":true}))
                        .is_some()
                {
                    self.tally.saw("合并");
                }
            }
            60..75 => {
                let Some(one) = one else { return };
                let shown = ok(&self.engine, "entity.show", json!({"id":one}));
                let own: Vec<_> = shown["evidence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|e| e["retired"] == false)
                    .filter_map(|e| e["mention_id"].as_str().map(str::to_owned))
                    .collect();
                if let Some(mention) = self.rng.pick(&own).cloned()
                    && self
                        .attempt(
                            "entity.split",
                            json!({"id":one,"mention":[mention],"current":true}),
                        )
                        .is_some()
                {
                    self.tally.saw("拆分");
                }
            }
            75..83 => {
                if let Some(one) = one
                    && self
                        .attempt("entity.confirm", json!({"id":one,"current":true}))
                        .is_some()
                {
                    self.tally.saw("确认");
                }
            }
            83..88 => {
                if let Some(one) = one
                    && self
                        .attempt("entity.reject", json!({"id":one,"current":true}))
                        .is_some()
                {
                    self.tally.saw("驳回");
                }
            }
            88..91 => {
                if let Some(mention) = mention
                    && self
                        .attempt("entity.select-mention", json!({"mention":mention}))
                        .is_some()
                {
                    let owner = self.owner_of(&mention);
                    if owner.is_empty() {
                        self.tally.saw("选候选，没有实体");
                    }
                    self.touch(owner);
                    self.tally.saw("选候选");
                }
            }
            91..94 => {
                let Some(one) = one else { return };
                let shown = ok(&self.engine, "entity.show", json!({"id":one}));
                let aliases: Vec<_> = shown["aliases"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|alias| alias["id"].as_str().unwrap().to_owned())
                    .collect();
                if let Some(alias) = self.rng.pick(&aliases).cloned()
                    && self
                        .attempt(
                            "entity.alias-remove",
                            json!({"id":one,"alias":alias,"current":true}),
                        )
                        .is_some()
                {
                    self.tally.saw("撤别名");
                }
            }
            94..97 => {
                if let (Some(one), Some(other)) = (one, other)
                    && one != other
                    && self
                        .attempt(
                            "entity.cannot-link",
                            json!({"a":one,"b":other,"current":true}),
                        )
                        .is_some()
                {
                    self.tally.saw("不得合并");
                }
            }
            _ => {
                let owner = one.clone().unwrap_or_default();
                if let (Some(one), Some(mention)) = (one, mention)
                    && self
                        .attempt("entity.alias-add", json!({"id":one,"mention":mention}))
                        .is_some()
                {
                    self.tally.saw("别名");
                    if !self.evidence_on(&self.now(&owner).0, n) {
                        self.tally.saw("别名的出处在别的资料上");
                    }
                }
            }
        }
    }

    /// 名单里写过的人，连同是为哪份资料写的。
    fn told(&self, held: &Value) -> Vec<(String, usize, Said)> {
        let mut told = Vec::new();
        for item in held["items"].as_array().into_iter().flatten() {
            let n = self
                .docs
                .iter()
                .position(|doc| item["document_id"] == doc.id.as_str())
                .unwrap();
            for selection in item["selections"].as_array().into_iter().flatten() {
                let mention = selection["mention_id"].as_str().unwrap().to_owned();
                told.push((mention, n, Said::May));
            }
            for entity in item["entities"].as_array().unwrap() {
                assert_eq!(entity["impact"], "possible", "{held}");
                told.push((
                    entity["entity_id"].as_str().unwrap().to_owned(),
                    n,
                    Said::May,
                ));
            }
        }
        told
    }

    /// 看名单与确认之间，别处又动了一下。
    fn meanwhile(&mut self, target: usize) {
        match self.rng.below(100) {
            0..45 => {}
            45..70 => {
                self.tally.saw("中途又做决定");
                self.decide();
            }
            70..80 => {
                self.disturb();
                self.tally.saw("中途改了别的");
            }
            80..90 => {
                self.ocr = !self.ocr;
                crate::commands::set_test_ocr(self.ocr);
                let _ = writeln!(self.story, "中途识别能用={}", self.ocr);
                self.tally.saw("中途开关识别");
            }
            _ => {
                let others: Vec<_> = self.live().into_iter().filter(|n| *n != target).collect();
                if let Some(&n) = self.rng.pick(&others) {
                    self.delete(n);
                    self.tally.saw("中途注销");
                }
            }
        }
    }

    fn delete(&mut self, n: usize) {
        // 确认框里列出的人也算写过：注销以后只剩正在重做的资料撑着的。
        let (command, args) = match &self.docs[n].note {
            Some(note) => ("note.delete", json!({"note":note})),
            None => ("doc.delete", json!({"document":self.docs[n].id})),
        };
        let shown = crate::commands::confirmation(&self.engine, command, &args)
            .unwrap()
            .unwrap();
        let told: Vec<_> = self
            .alive()
            .into_iter()
            .filter(|id| shown.text.contains(id.as_str()))
            .collect();
        if !told.is_empty() {
            self.tally.saw("注销前列出会失效的");
        }
        let _ = writeln!(self.story, "注销资料{n} 列出 {told:?}");
        if self.attempt(command, agreed(shown)).is_some() {
            // 点过名的，是说排着的这几份做完他就没了。
            let queued: Vec<_> = (0..self.docs.len())
                .filter(|n| self.queued(*n).is_some())
                .collect();
            let told = told
                .iter()
                .flat_map(|id| queued.iter().map(|n| (id.clone(), *n, Said::Will)))
                .collect();
            self.agree(told);
            self.docs[n].deleted = true;
            self.settle();
        }
    }

    /// 确认过的名单：写到的是当时合并着的整个人，之后规范编号换成别的成员也还是他。
    fn agree(&mut self, told: Vec<(String, usize, Said)>) {
        for (id, n, said) in told {
            let members = self
                .project
                .session
                .db
                .read(|view| {
                    view.query_all(
                        "SELECT id FROM ers_entity WHERE canonical_id=?1",
                        &[id.as_str().into()],
                        |row| row.get_text(0),
                    )
                })
                .unwrap();
            self.said
                .extend(members.into_iter().map(|member| ((member, n), said)));
            self.said.insert((id, n), said);
        }
    }

    /// 重新解析一份：先看名单，照名单上的代号确认；代号不算数就按新列的再来。返回有没有排上。
    fn one(&mut self, n: usize) -> bool {
        let id = self.docs[n].id.clone();
        let read_as = self
            .rng
            .chance(35)
            .then_some(self.docs[n].note.is_none())
            .filter(|file| *file)
            .map(|_| if self.docs[n].table { "auto" } else { "table" });
        let mut args = json!({"document":id,"until":"none"});
        if let Some(read_as) = read_as {
            args["read_as"] = read_as.into();
            self.tally.saw("改读法");
        }
        let mut look = args.clone();
        look["list_registered"] = true.into();
        look.as_object_mut().unwrap().remove("until");
        let listed = ok(&self.engine, "doc.reparse", look);
        let mut held = listed["registered_loss"]["held"].clone();
        let named: Vec<_> = self.told(&held).into_iter().map(|told| told.0).collect();
        self.require_decided(&named);
        self.meanwhile(n);
        // 中途改了这条笔记，旧版本已经退出。
        if self.docs[n].deleted {
            return false;
        }
        for round in 0..4 {
            args["registered_confirmation"] = held["confirmation"].clone();
            let told = self.told(&held);
            let reply = self
                .engine
                .run_command("doc.reparse", args.clone())
                .unwrap();
            let _ = writeln!(
                self.story,
                "重做资料{n} {read_as:?} 名单 {told:?} -> {:?}",
                reply.error.as_ref().map(|e| e.code)
            );
            self.note_people();
            if reply.error.is_none() {
                self.agree(told);
                self.note_hidden(n);
                if let Some(read_as) = read_as {
                    self.docs[n].table = read_as == "table";
                }
                return true;
            }
            let again = reply.data["registered_loss"]["held"].clone();
            if again.is_null() {
                return false;
            }
            if round == 0 && !held.is_null() {
                self.tally.relisted += 1;
            }
            held = again;
        }
        panic!("名单一直对不上\n{}", self.story);
    }

    /// 整批补做识别：看名单，照整批的代号确认。
    fn batch(&mut self) {
        let mut code = Value::Null;
        let mut held = Value::Null;
        for round in 0..3 {
            let mut args = json!({"ocr_pending":true,"until":"none"});
            if !code.is_null() {
                args["invalidate_registered"] = true.into();
                args["registered_confirmation"] = code.clone();
            }
            let before: Vec<_> = (0..self.docs.len()).map(|n| self.queued(n)).collect();
            let reply = self.engine.run_command("parse.run", args).unwrap();
            let took: Vec<_> = (0..self.docs.len())
                .filter(|n| before[*n].is_none() && self.queued(*n).is_some())
                .collect();
            let again = reply.data["registered_loss"]["held"].clone();
            let _ = writeln!(
                self.story,
                "整批补做 第{round}次 排上 {took:?} 名单 {:?} 又留下 {:?}",
                self.told(&held),
                self.told(&again)
            );
            if !took.is_empty() {
                self.tally.saw("整批补做排上");
                // 先记下确认过的名单，再查暂时没显示的列过没有。
                let mut told = self.told(&held);
                told.retain(|(_, n, _)| took.contains(n));
                self.agree(told);
                for &n in &took {
                    self.note_hidden(n);
                }
            }
            if again.is_null() {
                if round > 0 {
                    self.tally.saw("整批确认");
                }
                return;
            }
            held = again;
            code = held["confirmation"].clone();
            if code.is_null() {
                return;
            }
            self.meanwhile(usize::MAX);
        }
    }

    /// 做完一份排着的：换代之前先看谁在这份上，每一个都要列过；换代之后数真没了几个。
    fn finish(&mut self, n: usize) {
        let before: Vec<_> = self
            .alive()
            .into_iter()
            .filter(|id| self.manual(id))
            .collect();
        // 决定都不算数了的（比如改过读法之前选定的候选）不要求列。
        let mut decided = BTreeSet::new();
        for (id, why) in self.decided_on(n) {
            self.require_listed(&id, n, why);
            decided.insert(self.now(&id).0);
        }
        let affected: Vec<_> = before
            .iter()
            .filter(|id| decided.contains(*id) && self.evidence_on(id, n))
            .cloned()
            .collect();
        for id in &affected {
            self.require_listed(id, n, "图谱里在这份上有证据、人工处理过");
        }
        let headers = self.rng.chance(50);
        self.stage(n, headers);
        self.publish_checked(json!({}));
        self.tally.redone += 1;
        let _ = writeln!(self.story, "做完资料{n} 模型重跑={headers}");
        self.note_people();
        for id in affected {
            if self.now(&id).1 {
                self.tally.lost += 1;
                self.require_listed(&id, n, "整个失效");
            }
        }
        if !headers {
            self.tally.saw("模型还没重跑");
            // “账号”这个表头规则本来就认得，不收模型对它的结果。
            if self.kind != EntityType::Account {
                self.model(n);
                self.publish_checked(json!({}));
            }
        }
        let told: Vec<_> = self
            .said
            .iter()
            .filter(|((_, doc), _)| *doc == n)
            .map(|((id, _), said)| (id.clone(), *said))
            .collect();
        self.settled.extend(told);
        self.said.retain(|(_, doc), _| *doc != n);
        self.hidden.retain(|(_, doc)| *doc != n);
        if (0..self.docs.len()).any(|n| self.queued(n).is_some()) {
            return;
        }
        // 都做完了：写过的人里有几个其实还在。
        let mut counted = BTreeSet::new();
        for (id, said) in std::mem::take(&mut self.settled) {
            let (current, retired) = self.now(&id);
            if !counted.insert(current) {
                continue;
            }
            let (total, kept) = match said {
                Said::Will => (&mut self.tally.will, &mut self.tally.will_kept),
                Said::May => (&mut self.tally.may, &mut self.tally.may_kept),
            };
            *total += 1;
            *kept += usize::from(!retired);
        }
    }

    /// 图谱里他在这份资料上有没有活着的证据；直接查表，不经被测的代码。
    fn evidence_on(&self, id: &str, n: usize) -> bool {
        self.project
            .session
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT EXISTS(SELECT 1 FROM ers_entity e JOIN ers_entity_mention s ON s.effective_entity_id=e.id \
                     WHERE e.canonical_id=?1 AND s.document_id=?2 AND s.deleted=0)",
                    &[id.into(), self.docs[n].id.as_str().into()],
                )
            })
            .unwrap()
            != 0
    }

    fn require_listed(&mut self, id: &str, n: usize, why: &str) {
        let mut ids = self.members(id);
        ids.push(id.to_owned());
        if ids
            .iter()
            .any(|id| self.said.contains_key(&(id.clone(), n)))
        {
            return;
        }
        // 现在靠着这份资料的各方，排上的时候都早已不在。
        let here: BTreeSet<_> = self
            .snapshot()
            .rows
            .into_iter()
            .filter(|row| row.live && row.document == self.docs[n].id && ids.contains(&row.entity))
            .map(|row| row.basis)
            .collect();
        let known = |id: &String| self.hidden.contains(&(id.clone(), n));
        if (here.is_empty() && ids.iter().any(known))
            || (!here.is_empty() && here.iter().all(known))
        {
            self.tally.saw("排上时早已失效，后来又回来的（已知限制）");
            return;
        }
        let _ = writeln!(self.story, "!! {id} {why}，名单里没写过");
        self.tally
            .broken
            .push(format!("做完资料{n}\n{}", self.story));
    }

    fn run(mut self) -> Tally {
        self.tally.groups = 1;
        for _ in 0..4 + self.rng.below(7) {
            self.decide();
        }
        for _ in 0..2 + self.rng.below(4) {
            if self.rng.chance(35) {
                self.ocr = !self.ocr;
                crate::commands::set_test_ocr(self.ocr);
                let _ = writeln!(self.story, "识别能用={}", self.ocr);
            }
            let skipped = self.live().iter().any(|n| self.docs[*n].skipped);
            if self.ocr && self.rng.chance(if skipped { 75 } else { 10 }) {
                self.batch();
            } else {
                let docs = self.live();
                for _ in 0..1 + self.rng.below(2) {
                    if let Some(&n) = self.rng.pick(&docs)
                        && !self.docs[n].deleted
                    {
                        self.one(n);
                    }
                }
            }
            if self.rng.chance(30) {
                self.decide();
            }
            if self.rng.chance(40) {
                self.disturb();
            }
            // 排着的有时先不做，和下一轮的混在一起。
            let mut queued: Vec<_> = self
                .live()
                .into_iter()
                .filter(|n| self.queued(*n).is_some())
                .collect();
            if queued.len() > 1 {
                self.tally.saw("几份一起排着");
            }
            while !queued.is_empty() && !self.rng.chance(20) {
                let at = self.rng.below(queued.len());
                self.finish(queued.swap_remove(at));
            }
            if self.rng.chance(40) {
                self.decide();
            }
        }
        for n in self.live() {
            if self.queued(n).is_some() {
                self.finish(n);
            }
        }
        std::mem::take(&mut self.tally)
    }
}

/// 一条证据在图谱里的样子。
struct Row {
    entity: String,
    basis: String,
    document: String,
    manual: bool,
    live: bool,
    generation: i64,
}

struct Graph {
    rows: Vec<Row>,
    generations: BTreeMap<String, i64>,
    states: BTreeMap<String, String>,
    /// 做过决定的人，和做过的是哪几种。
    decided: BTreeMap<String, BTreeSet<String>>,
}

/// 决定日志里的一条。
struct Logged {
    kind: String,
    payload: Value,
    entity: Option<String>,
    mention: Option<String>,
    document: Option<String>,
    counts: bool,
    /// 没被后来的盖掉。
    latest: bool,
}

/// 决定原文里写到的全部实体。
fn entity_ids(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                match value.as_str() {
                    Some(id) if key == "id" && id.starts_with("ent_") => out.push(id.to_owned()),
                    _ => entity_ids(value, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| entity_ids(item, out)),
        _ => {}
    }
}

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

#[test]
fn ext_010_nte_003_whoever_is_lost_was_listed_before() {
    let began = std::time::Instant::now();
    let groups = setting("CLAIRMAP_FORECAST_GROUPS", 4);
    let first = setting("CLAIRMAP_FORECAST_SEED", 1);
    let workers = setting("CLAIRMAP_FORECAST_THREADS", 2);
    let mut total = Tally::default();
    std::thread::scope(|scope| {
        let running: Vec<_> = (0..workers)
            .map(|worker| {
                scope.spawn(move || {
                    let mut tally = Tally::default();
                    for seed in (first + worker..first + groups).step_by(workers as usize) {
                        let start = std::time::Instant::now();
                        // 一组出错不耽误后面的组。
                        let one = std::panic::catch_unwind(|| {
                            let world = World::new(seed);
                            (start.elapsed(), world.run())
                        });
                        let Ok((built, one)) = one else {
                            tally.broken.push(format!("组 {seed} 出错，见前面的输出"));
                            continue;
                        };
                        println!(
                            "组 {seed} 搭建 {built:?} 共 {:?} 没列过 {}",
                            start.elapsed(),
                            one.broken.len()
                        );
                        tally.add(one);
                    }
                    tally
                })
            })
            .collect();
        for tally in running {
            total.add(tally.join().unwrap());
        }
    });
    let broken = std::mem::take(&mut total.broken);
    println!(
        "{total:#?}\n漏列、多列或出错的 {}，用时 {:?}",
        broken.len(),
        began.elapsed()
    );
    for story in broken.iter().take(6) {
        println!("----\n{story}");
    }
    assert!(broken.is_empty(), "漏列、多列或出错 {} 处", broken.len());
    assert!(total.lost > 0 && total.redone > 0);
}

/// 登记第二行那个名字，再和第一行自动认出的合并：登记的人全部证据都在这一份里。
fn merged_with_recognized(kind: EntityType, ocr: bool) -> (World, String) {
    let mut world = World::empty(Rng(1), kind);
    let person = kind == EntityType::Person;
    let line = |name, beside: &str, ocr| Line {
        name,
        beside: beside.into(),
        ocr,
    };
    let lines = if person {
        vec![
            line(NAMES[0], "13800138001", false),
            line(NAMES[0], "", false),
        ]
    } else {
        // 第三个不在词典里，只有模型认出表头才有；第一个写在备注里，只有词典认得。
        // 识别读出来的字规则不自动认成实体，只有表头这一路。
        vec![line(HOSTS[2], "正常", ocr), line(HOSTS[0], "", false)]
    };
    world.import(0, lines, true);
    world.publish();
    let auto = world.alive();
    assert_eq!(auto.len(), 1, "自动认出一个");
    let mut mentions = world.mentions(0);
    let shown = ok(&world.engine, "entity.show", json!({"id":auto[0]}));
    let own = shown["evidence"].as_array().unwrap();
    mentions.retain(|m| {
        m.raw == if person { NAMES[0] } else { HOSTS[0] }
            && own.iter().all(|e| e["mention_id"] != m.id.as_str())
    });
    let created = mentions
        .iter()
        .find_map(|m| world.attempt("entity.create", json!({"mention":m.id})))
        .unwrap();
    let merged = ok(
        &world.engine,
        "entity.merge",
        json!({"a":created["canonical_entity_ids"][0],"b":auto[0],"current":true}),
    );
    let whole = merged["canonical_entity_ids"][0].as_str().unwrap().into();
    (world, whole)
}

fn held(world: &World, args: Value) -> Value {
    let mut args = args;
    args["document"] = world.docs[0].id.clone().into();
    args["list_registered"] = true.into();
    ok(&world.engine, "doc.reparse", args)["registered_loss"]["held"].clone()
}

fn redo(world: &World, mut args: Value, code: &Value) -> Option<ErrorCode> {
    args["document"] = world.docs[0].id.clone().into();
    args["registered_confirmation"] = code.clone();
    args["until"] = "none".into();
    let reply = world.engine.run_command("doc.reparse", args).unwrap();
    reply.error.map(|error| error.code)
}

/// 改读法以后整个失效的，名单里列过；换一种读法，代号不能混用。
#[test]
fn ext_010_changing_the_reading_loses_a_person_merged_with_a_recognized_one() {
    let (mut world, whole) = merged_with_recognized(EntityType::Person, false);
    let same = held(&world, json!({}));
    let changed = held(&world, json!({"read_as":"auto"}));
    let impact = |held: &Value| held["items"][0]["entities"][0]["impact"].clone();
    assert_eq!(
        (impact(&same), impact(&changed)),
        ("possible".into(), "possible".into())
    );
    assert_eq!(
        (&changed["possible"], &same["possible"]),
        (&1.into(), &1.into())
    );
    // 两种读法影响不同，代号不能混用；识别能不能用也一样。
    let args = json!({"read_as":"auto"});
    assert_eq!(
        redo(&world, args.clone(), &same["confirmation"]),
        Some(ErrorCode::Usage)
    );
    crate::commands::set_test_ocr(false);
    assert_eq!(
        redo(&world, args.clone(), &changed["confirmation"]),
        Some(ErrorCode::Usage)
    );
    crate::commands::set_test_ocr(true);
    assert_eq!(redo(&world, args, &changed["confirmation"]), None);
    world.docs[0].table = false;
    world.stage(0, true);
    world.publish();
    assert!(world.now(&whole).1, "改读法之后整个失效");
}

/// 不改读法，重新认出来就还在：写“可能失效”，做完说一句都还在。
#[test]
fn ext_010_same_reading_brings_a_recognized_person_back() {
    let (mut world, whole) = merged_with_recognized(EntityType::Person, false);
    let list = held(&world, json!({}));
    let row = &list["items"][0]["entities"][0];
    assert_eq!(row["impact"], "possible", "{list}");
    assert!(row.get("needs_model").is_none(), "{list}");
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    world.stage(0, true);
    let done = ok(&world.engine, "extract.run", json!({}));
    assert!(!world.now(&whole).1);
    // 人还在，登记的那处没了：点名并写怎么接回，不再另数进“都还在”。
    let loss = &done["registered_loss"];
    assert_eq!(loss["entities"][0]["impact"], "partial", "{done}");
    assert!(loss.get("kept").is_none(), "{done}");
    // 说过一次就不再说。
    let again = ok(&world.engine, "extract.run", json!({}));
    assert!(again.get("registered_loss").is_none(), "{again}");
}

/// 靠模型认出表头才有的：模型重跑完以前先是失效的，事前要写明。
#[test]
fn ext_010_model_recognized_person_is_gone_until_the_model_reruns() {
    let (mut world, whole) = merged_with_recognized(EntityType::Host, false);
    let list = held(&world, json!({}));
    let row = &list["items"][0]["entities"][0];
    assert_eq!(
        (&row["impact"], &row["needs_model"]),
        (&"possible".into(), &true.into()),
        "{list}"
    );
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    world.stage(0, false);
    world.publish();
    assert!(world.now(&whole).1, "模型还没重跑");
    world.model(0);
    world.publish();
    assert!(!world.now(&whole).1, "模型重跑完就回来");
}

/// 识别从开到关：靠识别读出来的字认出的，不能指望再认出来。
#[test]
fn ext_010_ocr_turned_off_loses_a_person_recognized_from_a_picture() {
    let (mut world, whole) = merged_with_recognized(EntityType::Host, true);
    let on = held(&world, json!({}));
    world.ocr = false;
    crate::commands::set_test_ocr(false);
    let off = held(&world, json!({}));
    let rows = [&on, &off].map(|list| list["items"][0]["entities"][0].clone());
    assert_eq!(
        (&rows[0]["impact"], &rows[1]["impact"]),
        (&"possible".into(), &"possible".into())
    );
    assert_eq!(rows[1]["needs_ocr"], true, "{off}");
    assert_eq!(redo(&world, json!({}), &off["confirmation"]), None);
    world.stage(0, true);
    world.publish();
    assert!(world.now(&whole).1);
}

/// 登记早就失效、只靠自动认出的证据活着的人，再改读法同样要先列出来。
#[test]
fn ext_010_a_person_whose_registration_is_already_gone_is_still_listed() {
    let (mut world, whole) = merged_with_recognized(EntityType::Person, false);
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    world.stage(0, true);
    world.publish();
    assert!(!world.now(&whole).1);
    let list = held(&world, json!({"read_as":"auto"}));
    assert_eq!(
        list["items"][0]["entities"][0]["impact"], "possible",
        "{list}"
    );
}

/// 真做会被拒的，只列也照样拒，不给用不上的名单与代号。
#[test]
fn ext_010_listing_is_refused_when_reparsing_would_be() {
    let (world, _) = merged_with_recognized(EntityType::Person, false);
    write_tx(&world.project.session, |tx| {
        parse::requeue_document(tx, &world.docs[0].id)?;
        let task = crate::infra::jobs::latest_task(&tx.query_view(), &world.docs[0].id)?.unwrap();
        crate::infra::jobs::claim(tx, &task.task_id, "fixture-parse")
    });
    let reply = world
        .engine
        .run_command(
            "doc.reparse",
            json!({"document":world.docs[0].id,"list_registered":true}),
        )
        .unwrap();
    assert_eq!(
        reply.error.map(|error| error.code),
        Some(ErrorCode::Conflict)
    );
    assert!(reply.data.get("registered_loss").is_none());
}

/// 比的是现在这一代怎么读的、下一代要怎么读：选的读法和现在一样不算改；已经排着改读法的，再排一次也还是改。
#[test]
fn ext_010_prs_008_reading_is_compared_with_the_one_in_use() {
    let (world, _) = merged_with_recognized(EntityType::Person, false);
    let impact = |args| held(&world, args)["items"][0]["entities"][0]["impact"].clone();
    assert_eq!(impact(json!({"read_as":"table"})), "possible");
    assert_eq!(impact(json!({"read_as":"auto"})), "possible");
    let list = held(&world, json!({"read_as":"auto"}));
    assert_eq!(
        redo(&world, json!({"read_as":"auto"}), &list["confirmation"]),
        None
    );
    assert_eq!(impact(json!({})), "possible", "改读法还排着");
    assert_eq!(impact(json!({"read_as":"table"})), "possible", "又改回来了");
}

/// 编号没变、内容变了的登记，重放时核对不上：回执和 `entity show` 照样写明怎么找回，不当成库坏了。
#[test]
fn ext_010_a_registration_whose_place_changed_its_text_still_tells_how_to_recover() {
    let mut world = World::empty(Rng(1), EntityType::Person);
    let lines = (0..5).map(|_| Line {
        name: NAMES[0],
        beside: String::new(),
        ocr: false,
    });
    world.import(0, lines.collect(), true);
    world.publish();
    let made: Vec<_> = world
        .mentions(0)
        .iter()
        .map(|m| ok(&world.engine, "entity.create", json!({"mention":m.id})))
        .map(|done| done["canonical_entity_ids"][0].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(made.len(), 5);
    let list = held(&world, json!({"read_as":"auto"}));
    assert_eq!(
        redo(&world, json!({"read_as":"auto"}), &list["confirmation"]),
        None
    );
    world.docs[0].table = false;
    world.stage(0, true);
    let done = ok(&world.engine, "extract.run", json!({}));
    let loss = &done["registered_loss"];
    assert_eq!(loss["total"], 5, "{done}");
    for entity in loss["entities"].as_array().unwrap() {
        assert!(entity["next"][0]["action"].is_string(), "{entity}");
    }
    for id in made {
        let shown = ok(&world.engine, "entity.show", json!({"id":id}));
        assert!(shown["recovery"][0]["action"].is_string(), "{shown}");
    }
}

/// 看过确认内容以后照做的参数。
fn agreed(shown: crate::commands::Confirmation) -> Value {
    let mut params = shown.params;
    params["yes"] = true.into();
    params
}

/// 几份资料各写一处同一个人，都登记并合成一个；返回合成后的编号与各处提及。
fn one_on_each(documents: usize, table: bool) -> (World, String, Vec<String>) {
    let mut world = World::empty(Rng(1), EntityType::Person);
    for n in 0..documents {
        let line = |beside: String| Line {
            name: NAMES[0],
            beside,
            ocr: false,
        };
        // 第一行带手机号，程序自动认出；第二行只有名字，留给人登记。
        world.import(
            n,
            vec![line(format!("1380013{n}000")), line(String::new())],
            table,
        );
    }
    world.publish();
    let own: Vec<_> = world
        .alive()
        .iter()
        .map(|id| ok(&world.engine, "entity.show", json!({"id":id}))["evidence"].to_string())
        .collect();
    let mentions: Vec<_> = (0..documents)
        .map(|n| {
            let mut all = world.mentions(n).into_iter();
            all.find(|m| m.raw == NAMES[0] && own.iter().all(|e| !e.contains(&m.id)))
                .unwrap()
                .id
        })
        .collect();
    let mut whole = String::new();
    for mention in &mentions {
        let made = ok(&world.engine, "entity.create", json!({"mention":mention}));
        let one = made["canonical_entity_ids"][0].as_str().unwrap().to_owned();
        whole = if whole.is_empty() {
            one
        } else {
            let merged = ok(
                &world.engine,
                "entity.merge",
                json!({"a":whole,"b":one,"current":true}),
            );
            merged["canonical_entity_ids"][0].as_str().unwrap().into()
        };
    }
    (world, whole, mentions)
}

/// 图谱积压或被别的进程占着：命令照常提交，图谱一份也没轮到。
fn graph_behind<T>(then: impl FnOnce() -> T) -> T {
    graph::with_test_run_budget(std::time::Duration::ZERO, then)
}

/// 同一个人登记在两份资料上。`disturb` 动了第二份、图谱还没跟上，这时重新解析第一份：做完整个失效的，名单里要写过。
fn listed_while_the_graph_is_behind(world: &mut World, whole: &str, disturb: impl FnOnce(&World)) {
    graph_behind(|| disturb(world));
    assert!(!world.now(whole).1, "图谱还没跟上，他看起来还在");
    let list = held(world, json!({}));
    assert_eq!(redo(world, json!({}), &list["confirmation"]), None);
    world.stage(0, true);
    world.publish();
    assert!(world.now(whole).1, "两份都靠不住了，他整个失效");
    let said = world.told(&list);
    assert!(
        !said.is_empty(),
        "整个失效了，名单里写的是 {}",
        list["items"][0]["entities"]
    );
}

#[test]
fn ext_010_nte_003_a_deleted_document_does_not_hold_a_person() {
    let (mut world, whole, _) = one_on_each(2, true);
    listed_while_the_graph_is_behind(&mut world, &whole, |world| {
        ok(
            &world.engine,
            "doc.delete",
            json!({"document":world.docs[1].id,"yes":true}),
        );
    });
}

#[test]
fn ext_010_nte_003_an_edited_note_does_not_hold_a_person() {
    let (mut world, one, _) = one_on_each(1, true);
    let note = ok(
        &world.engine,
        "note.add",
        json!({"text":"【测试样本·虚拟数据】值班人林知遥","no_parse":true}),
    );
    let line = Line {
        name: NAMES[0],
        beside: String::new(),
        ocr: false,
    };
    world.docs.push(Doc {
        id: note["document_id"].as_str().unwrap().into(),
        lines: vec![line],
        table: false,
        deleted: false,
        skipped: false,
        note: Some(note["note_id"].as_str().unwrap().into()),
    });
    world.stage(1, true);
    world.publish();
    let mention = world.mentions(1)[0].id.clone();
    let made = ok(&world.engine, "entity.create", json!({"mention":mention}));
    let merged = ok(
        &world.engine,
        "entity.merge",
        json!({"a":one,"b":made["canonical_entity_ids"][0],"current":true}),
    );
    let whole = merged["canonical_entity_ids"][0].as_str().unwrap();
    listed_while_the_graph_is_behind(&mut world, whole, |world| {
        let history = ok(
            &world.engine,
            "note.history",
            json!({"note":note["note_id"]}),
        );
        let base = &history["versions"][0]["version_id"];
        let text = "【测试样本·虚拟数据】改过了，没有人名";
        ok(
            &world.engine,
            "note.edit",
            json!({"note":note["note_id"],"base_version":base,"text":text,"no_parse":true}),
        );
    });
}

#[test]
fn ext_010_nte_003_a_reextracted_document_does_not_hold_a_person() {
    let (mut world, whole, _) = one_on_each(2, false);
    listed_while_the_graph_is_behind(&mut world, &whole, |world| {
        // 纯文本里的名字只有词典认得。词典里去掉这个名字，只重抽第二份。
        let path = world.project.env.root().join("names.dict.toml");
        let kept = std::fs::read_to_string(&path)
            .unwrap()
            .replace(NAMES[0], "欧阳若水")
            .replace("1.0.0", "1.0.1");
        std::fs::write(&path, kept).unwrap();
        ok(
            &world.engine,
            "dict.import",
            json!({"path":path,"to_project":true}),
        );
        ok(
            &world.engine,
            "extract.run",
            json!({"doc":world.docs[1].id}),
        );
        assert!(world.mentions(1).is_empty(), "重抽以后认不出了");
    });
}

/// 排着重做的时候不许把只靠它的一方拆出来：拆出来的人做完就没了，谁也没看过他会失效。
#[test]
fn ext_010_ers_005_no_split_that_the_queued_reparse_would_lose() {
    let (mut world, whole, mentions) = one_on_each(3, true);
    let list = held(&world, json!({}));
    assert_eq!(list["items"][0]["entities"][0]["impact"], "possible");
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    let split = |mentions: Vec<&String>| {
        world.engine.run_command(
            "entity.split",
            json!({"id":whole,"mention":mentions,"current":true}),
        )
    };
    // 拆出来的一方、留下的一方，哪边只剩排着的那份都不行。
    for side in [vec![&mentions[0]], vec![&mentions[1], &mentions[2]]] {
        let error = split(side).map(|_| ()).expect_err("要拒绝");
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message.contains("还在等重新解析"), "{error:?}");
    }
    // 两边都还有别的撑着的，照常能拆。
    split(vec![&mentions[1]]).unwrap();
    world.stage(0, true);
    world.publish();
    assert!(!world.now(&whole).1);
}

/// 名单说“还在”是因为另一份资料撑着；做完之前要注销那一份，确认框里先写明他会失效。
#[test]
fn ext_010_nte_003_deleting_the_last_other_document_names_who_will_be_lost() {
    let (world, whole, _) = one_on_each(2, true);
    let ask = || {
        crate::commands::confirmation(
            &world.engine,
            "doc.delete",
            &json!({"document":world.docs[1].id}),
        )
        .unwrap()
        .unwrap()
    };
    let before = ask();
    assert!(!before.text.contains(&whole), "{}", before.text);
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    let after = ask();
    assert!(
        after.text.contains(&whole) && after.text.contains("注销后会整个失效"),
        "{}",
        after.text
    );
    // 没看过这一段的确认不算数。
    let stale = world.engine.run_command("doc.delete", agreed(before));
    assert_eq!(stale.err().map(|e| e.code), Some(ErrorCode::Conflict));
    ok(&world.engine, "doc.delete", agreed(after));
}

/// 重新解析以后又认回来的那一处仍归合并着的那个人：另行登记要被拒，不然他仅有的证据就被接走了。
#[test]
fn ext_010_ers_005_a_place_recognized_again_cannot_be_registered_away() {
    let (mut world, whole) = merged_with_recognized(EntityType::Person, false);
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    world.stage(0, true);
    world.publish();
    let (person, retired) = world.now(&whole);
    assert!(!retired);
    let shown = ok(&world.engine, "entity.show", json!({"id":person}));
    let mention = shown["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["retired"] == false)
        .unwrap()["mention_id"]
        .clone();
    let error = world
        .engine
        .run_command("entity.create", json!({"mention":mention}))
        .map(|_| ())
        .expect_err("这一处已经有归属");
    assert_eq!(error.code, ErrorCode::Conflict, "{error:?}");
    assert!(error.message.contains(&person), "{error:?}");
    assert!(!world.now(&whole).1);
}
