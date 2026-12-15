//! 匹配后端接缝（ADR-0039 D91 第 1 点）。
//!
//! 抽取管线只经 [`MatchBackend`] / [`DocMatch`] 调匹配，不直接碰 `clairmap-rules` 的会话类型：生产实现
//! [`RulesetBackend`] 包一层 `clairmap_rules::engine::Ruleset`；将来把匹配搬进沙箱 worker（或第三方抽取器走
//! plugin.md 的同一路径）只换后端，规则、样例与管线都不动。
//!
//! 匹配线程只读库里的 IR 文本（[`BlockInput`]），喂给 [`DocMatch`]，结束时拿一份 [`Extraction`] 交给写线程；
//! 后端不做 I/O、不碰数据库与密钥，也不实现带值类型的 `Debug`。

use clairmap_contracts::rulepack::RelaxLevel;
use clairmap_rules::engine::{
    BlockInput, Budget, CandidateMention, DocInput, ExternalRefInput, ExtractError, ExtractSession,
    Extraction, RelaxedExtraction, RelaxedSession, Ruleset, YaraRuleRef,
};

/// 匹配后端：一份编译好的规则集（或等价的匹配器）。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) trait MatchBackend: Send + Sync {
    /// 规则集指纹（SHA-256；写进 `ext_ruleset` 与每份文档的 `ext_doc_state`，D93 第 6 点）。
    fn fingerprint(&self) -> [u8; 32];

    /// 规则集指纹之外的组成（写进 `ext_ruleset` 的两个 JSON 列）。
    fn composition(&self) -> &RulesetComposition;

    /// YARA 规则集的摘要；没有启用的 YARA 规则时为 `None`（交给 `classify::after_extract`）。
    fn yara_digest(&self) -> Option<[u8; 32]> {
        None
    }

    /// 启用的 YARA 规则（按引用排序）：`classify::drain` 据它组装 `task.yara`（ADR-0039 D92）。没有时为空。
    fn yara_rules(&self) -> Vec<YaraRuleRef> {
        Vec::new()
    }

    /// 开一份文档的匹配会话。`budget` 是这份文档的时限与候选上限（D101 第 4 点）。
    fn begin(
        &self,
        document_id: &str,
        parser_id: Option<&str>,
        budget: Budget,
    ) -> Box<dyn DocMatch + '_>;

    /// 开独立的放宽会话；没有启用放宽规则时不做第二遍扫描（D122）。
    fn begin_relaxed(
        &self,
        _document_id: &str,
        _budget: Budget,
    ) -> Option<Box<dyn RelaxedDocMatch + '_>> {
        None
    }
}

/// 一份文档的匹配会话：逐块喂入，结束时产出候选。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) trait DocMatch {
    /// 喂一块 IR（按到达顺序）。
    fn feed(&mut self, block: &BlockInput<'_>) -> Result<(), ExtractError>;

    /// 喂一条外部引用（解析器记录的 `prs_external_ref`，只识别不访问）。
    fn feed_external_ref(&mut self, r: &ExternalRefInput<'_>) -> Result<(), ExtractError>;

    /// 结束会话，产出候选提及、文档标签与统计。超时（[`ExtractError::Timeout`]）时整份不提交。
    fn finish(self: Box<Self>) -> Result<Extraction, ExtractError>;
}

/// 放宽会话不接外部引用，结束时用原样的 L0 提及去重。
pub(crate) trait RelaxedDocMatch {
    fn feed(&mut self, block: &BlockInput<'_>) -> Result<(), ExtractError>;

    fn finish(
        self: Box<Self>,
        strict: &[CandidateMention],
    ) -> Result<RelaxedExtraction, ExtractError>;
}

/// 规则集的组成（[`MatchBackend::composition`]）：写进 `ext_ruleset`（L 类），不含任何规则内容。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RulesetComposition {
    /// 引擎版本（`clairmap_rules::ENGINE_VERSION`）。
    pub(crate) engine_version: String,
    /// 参与编译的规则包，按包 ID 升序。
    pub(crate) packs: Vec<PackInfo>,
    /// 参与编译的词典，按词典 ID 升序。
    pub(crate) dictionaries: Vec<DictInfo>,
}

/// 组成里的一个规则包（序列化后写进 `ext_ruleset.packs`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PackInfo {
    /// 包 ID。
    pub(crate) id: String,
    /// 包版本。
    pub(crate) version: String,
    /// 包文本的 SHA-256（64 位小写十六进制）。
    pub(crate) digest: String,
    /// 是否随程序内嵌（内置包不需要签名）。
    pub(crate) builtin: bool,
    /// 是否带有效的官方签名（内置包恒为真；导入的包没有签名或签名无效时为假，只提醒）。
    pub(crate) signed: bool,
}

/// 组成里的一个词典（序列化后写进 `ext_ruleset.dictionaries`）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct DictInfo {
    /// 词典 ID。
    pub(crate) id: String,
    /// 词典版本。
    pub(crate) version: String,
    /// 词典文本的 SHA-256（64 位小写十六进制）。
    pub(crate) digest: String,
}

/// 生产后端：`clairmap-rules` 的规则集（核心进程里对 IR 文本匹配，D91 第 1 点）。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) struct RulesetBackend {
    ruleset: Ruleset,
    composition: RulesetComposition,
    yara_digest: Option<[u8; 32]>,
    relax_level: RelaxLevel,
}

impl RulesetBackend {
    /// 包一层编译好的规则集。
    #[allow(
        dead_code,
        reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
    )]
    pub(crate) fn new(
        ruleset: Ruleset,
        composition: RulesetComposition,
        relax_level: RelaxLevel,
    ) -> Self {
        let yara_digest = ruleset.yara_digest();
        Self {
            ruleset,
            composition,
            yara_digest,
            relax_level,
        }
    }

    /// 里面的规则集（`classify` 等需要直接问它的调用方用）。
    #[allow(
        dead_code,
        reason = "规则集本身只经后端接口使用；s8-b4 的 YARA 分类接入时用"
    )]
    pub(crate) fn ruleset(&self) -> &Ruleset {
        &self.ruleset
    }
}

impl MatchBackend for RulesetBackend {
    fn fingerprint(&self) -> [u8; 32] {
        self.ruleset.fingerprint()
    }

    fn composition(&self) -> &RulesetComposition {
        &self.composition
    }

    fn yara_digest(&self) -> Option<[u8; 32]> {
        self.yara_digest
    }

    fn yara_rules(&self) -> Vec<YaraRuleRef> {
        self.ruleset.yara_rules()
    }

    fn begin(
        &self,
        document_id: &str,
        parser_id: Option<&str>,
        budget: Budget,
    ) -> Box<dyn DocMatch + '_> {
        Box::new(RulesetDoc {
            session: self
                .ruleset
                .begin(
                    DocInput {
                        document_id: document_id.to_string(),
                    },
                    budget,
                )
                .with_parser_id(parser_id),
        })
    }

    fn begin_relaxed(
        &self,
        document_id: &str,
        budget: Budget,
    ) -> Option<Box<dyn RelaxedDocMatch + '_>> {
        let doc = DocInput {
            document_id: document_id.to_string(),
        };
        let session = if self.relax_level == RelaxLevel::L0 {
            self.ruleset.begin_contextual_passwords(doc, budget)
        } else {
            self.ruleset.begin_relaxed(doc, budget)
        };
        session.map(|session| Box::new(RulesetRelaxedDoc { session }) as Box<dyn RelaxedDocMatch>)
    }
}

/// 规则集的一份文档会话。
struct RulesetDoc<'r> {
    session: ExtractSession<'r>,
}

impl DocMatch for RulesetDoc<'_> {
    fn feed(&mut self, block: &BlockInput<'_>) -> Result<(), ExtractError> {
        self.session.feed(block)
    }

    fn feed_external_ref(&mut self, r: &ExternalRefInput<'_>) -> Result<(), ExtractError> {
        self.session.feed_external_ref(r)
    }

    fn finish(self: Box<Self>) -> Result<Extraction, ExtractError> {
        self.session.finish()
    }
}

struct RulesetRelaxedDoc<'r> {
    session: RelaxedSession<'r>,
}

impl RelaxedDocMatch for RulesetRelaxedDoc<'_> {
    fn feed(&mut self, block: &BlockInput<'_>) -> Result<(), ExtractError> {
        self.session.feed(block)
    }

    fn finish(
        self: Box<Self>,
        strict: &[CandidateMention],
    ) -> Result<RelaxedExtraction, ExtractError> {
        self.session.finish(strict)
    }
}

// ---------------------------------------------------------------------------------------------
// 测试用的假后端：按脚本产出确定的候选，不依赖规则引擎的实现（s8-a2）
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod fake {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use clairmap_contracts::common::Span;
    use clairmap_contracts::ontology::{AttributePair, EntityType, MentionPart};
    use clairmap_rules::engine::{CandidateMention, DocTagHit, ExtractStats};
    use sha2::{Digest, Sha256};

    use super::*;

    /// 脚本对一块的回答：这一块产出的候选与标签，或者喂这一块时的失败。
    #[derive(Default)]
    pub(crate) struct FakeReply {
        /// 这一块产出的候选提及（ID 由 [`mention`] 按身份字段算出）。
        pub(crate) mentions: Vec<CandidateMention>,
        /// 这一块产出的文档标签。
        pub(crate) tags: Vec<DocTagHit>,
        /// 喂这一块时返回的失败（超时 / 内部错误）。
        pub(crate) error: Option<ExtractError>,
        /// 喂完这一块后置起中断标志（模拟 Ctrl-C 在文档中途到来）。
        pub(crate) interrupt: bool,
    }

    /// 假后端的脚本：按（文档 ID，块）给出回答。
    pub(crate) type FakeScript = Arc<dyn Fn(&str, &BlockInput<'_>) -> FakeReply + Send + Sync>;

    /// 假后端：指纹固定，候选由脚本决定；候选数达到 `Budget::max_mentions` 时像真引擎一样截断。
    pub(crate) struct FakeBackend {
        /// 规则集指纹。
        pub(crate) fingerprint: [u8; 32],
        /// 脚本。
        pub(crate) script: FakeScript,
        /// 脚本要求置起的中断标志（与 `ExtractRequest::interrupt` 是同一个）。
        pub(crate) interrupt: Option<Arc<AtomicBool>>,
        /// 组成（写进 `ext_ruleset`）。
        pub(crate) composition: RulesetComposition,
        /// 喂入的块数（各线程累计）。
        pub(crate) fed: Arc<AtomicU64>,
        /// 喂入的文本字节数（各线程累计）。
        pub(crate) bytes: Arc<AtomicU64>,
        /// 喂过的外部引用数（各线程累计）。
        pub(crate) refs: Arc<AtomicU64>,
    }

    impl FakeBackend {
        /// 指纹为 `fp`、按 `script` 产候选的假后端。
        pub(crate) fn new(
            fp: u8,
            script: impl Fn(&str, &BlockInput<'_>) -> FakeReply + Send + Sync + 'static,
        ) -> Self {
            Self {
                fingerprint: [fp; 32],
                script: Arc::new(script),
                interrupt: None,
                composition: RulesetComposition {
                    engine_version: "1".to_string(),
                    packs: vec![PackInfo {
                        id: "test.fake".to_string(),
                        version: "1.0.0".to_string(),
                        digest: "ab".repeat(32),
                        builtin: false,
                        signed: false,
                    }],
                    dictionaries: Vec::new(),
                },
                fed: Arc::new(AtomicU64::new(0)),
                bytes: Arc::new(AtomicU64::new(0)),
                refs: Arc::new(AtomicU64::new(0)),
            }
        }

        /// 脚本里的 `interrupt` 置起这个标志。
        pub(crate) fn interrupting(mut self, flag: Arc<AtomicBool>) -> Self {
            self.interrupt = Some(flag);
            self
        }
    }

    struct FakeDoc<'b> {
        backend: &'b FakeBackend,
        document_id: String,
        max_mentions: usize,
        mentions: Vec<CandidateMention>,
        tags: Vec<DocTagHit>,
        stats: ExtractStats,
        truncated: bool,
    }

    impl MatchBackend for FakeBackend {
        fn fingerprint(&self) -> [u8; 32] {
            self.fingerprint
        }

        fn composition(&self) -> &RulesetComposition {
            &self.composition
        }

        fn begin(
            &self,
            document_id: &str,
            _parser_id: Option<&str>,
            budget: Budget,
        ) -> Box<dyn DocMatch + '_> {
            Box::new(FakeDoc {
                backend: self,
                document_id: document_id.to_string(),
                max_mentions: budget.max_mentions as usize,
                mentions: Vec::new(),
                tags: Vec::new(),
                stats: ExtractStats::default(),
                truncated: false,
            })
        }
    }

    impl DocMatch for FakeDoc<'_> {
        fn feed(&mut self, block: &BlockInput<'_>) -> Result<(), ExtractError> {
            self.stats.blocks += 1;
            self.stats.bytes += block.text.len() as u64;
            self.backend.fed.fetch_add(1, Ordering::Relaxed);
            self.backend
                .bytes
                .fetch_add(block.text.len() as u64, Ordering::Relaxed);
            let reply = (self.backend.script)(&self.document_id, block);
            if let Some(error) = reply.error {
                return Err(error);
            }
            for mention in reply.mentions {
                self.stats.candidates += 1;
                if self.mentions.len() >= self.max_mentions {
                    self.truncated = true;
                    continue;
                }
                self.mentions.push(mention);
            }
            self.tags.extend(reply.tags);
            if reply.interrupt
                && let Some(flag) = &self.backend.interrupt
            {
                flag.store(true, Ordering::SeqCst);
            }
            Ok(())
        }

        fn feed_external_ref(&mut self, _r: &ExternalRefInput<'_>) -> Result<(), ExtractError> {
            self.backend.refs.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn finish(self: Box<Self>) -> Result<Extraction, ExtractError> {
            Ok(Extraction {
                mentions: self.mentions,
                tags: self.tags,
                stats: self.stats,
                truncated: self.truncated,
            })
        }
    }

    /// 假后端的提及 ID：`men_` 加 32 位十六进制，由块 ID、区间、附加区间、抽取器与类型派生，不含值
    /// （与真引擎同一形状；公式是 s8-a2 的，这里只要确定且不含值）。
    pub(crate) fn mention_id(
        block_id: &str,
        span: Span,
        parts: &[MentionPart],
        entity_type: EntityType,
    ) -> String {
        let mut hasher = Sha256::new();
        for part in [block_id, &span.start.to_string(), &span.end.to_string()] {
            hasher.update(part.as_bytes());
            hasher.update([0]);
        }
        for part in parts {
            for field in [
                part.block_id.as_str(),
                &part.span.start.to_string(),
                &part.span.end.to_string(),
            ] {
                hasher.update(field.as_bytes());
                hasher.update([0]);
            }
        }
        hasher.update(b"clairmap.rules@1\0");
        hasher.update(serde_json::to_vec(&entity_type).unwrap_or_default());
        format!("men_{}", hex16(&hasher.finalize()))
    }

    /// 假后端的文档标签 ID：`dtg_` 加 32 位十六进制。
    pub(crate) fn tag_id(document_id: &str, rule: &str, tag: &str) -> String {
        let mut hasher = Sha256::new();
        for part in [document_id, "rule", rule, tag] {
            hasher.update(part.as_bytes());
            hasher.update([0]);
        }
        format!("dtg_{}", hex16(&hasher.finalize()))
    }

    fn hex16(digest: &[u8]) -> String {
        digest[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// 一条候选提及（`document_id` 不进候选，由写线程按任务填）。
    #[allow(
        clippy::too_many_arguments,
        reason = "测试夹具：一条候选的全部字段逐一给出"
    )]
    pub(crate) fn mention(
        block_id: &str,
        span: Span,
        parts: Vec<MentionPart>,
        entity_type: EntityType,
        raw: &str,
        normalized: Option<&str>,
        rule: &str,
        confidence: f32,
    ) -> CandidateMention {
        CandidateMention {
            description: None,
            id: mention_id(block_id, span, &parts, entity_type),
            block_id: block_id.to_string(),
            span,
            parts,
            entity_type,
            raw: raw.to_string(),
            normalized: normalized.map(str::to_string),
            canon_v: normalized.map(|_| clairmap_contracts::ontology::CANON_VERSION),
            rule: rule.to_string(),
            pack_version: "1.0.0".to_string(),
            confidence,
            attributes: Vec::new(),
            example: false,
            partial: false,
            unbound: false,
            parent: None,
        }
    }

    /// 给候选加上属性与保留标记（`example` / `partial` / `unbound` 同时进属性）。
    pub(crate) fn with_attributes(
        mut mention: CandidateMention,
        attributes: &[(&str, &str)],
        example: bool,
        partial: bool,
        unbound: bool,
    ) -> CandidateMention {
        mention.attributes = attributes
            .iter()
            .map(|(name, value)| AttributePair {
                name: name.to_string(),
                value: value.to_string(),
            })
            .collect();
        for (name, on) in [
            ("example", example),
            ("partial", partial),
            ("unbound", unbound),
        ] {
            if on {
                mention.attributes.push(AttributePair {
                    name: name.to_string(),
                    value: "true".to_string(),
                });
            }
        }
        mention.example = example;
        mention.partial = partial;
        mention.unbound = unbound;
        mention
    }

    /// 一个文档标签。
    pub(crate) fn tag(document_id: &str, tag: &str, rule: &str) -> DocTagHit {
        DocTagHit {
            id: tag_id(document_id, rule, tag),
            tag: tag.to_string(),
            rule: rule.to_string(),
            pack_version: "1.0.0".to_string(),
        }
    }
}
