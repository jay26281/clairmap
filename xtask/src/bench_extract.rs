//! `cargo xtask bench-extract`：抽取吞吐基准（ADR-0039 D100 第 4 点、D101 第 6 点；EXT-001）。
//!
//! 生成合成文本（日志行、配置键值、表格行、自由文本，按比例埋入各类型的**虚构值**；关键词词典的词条由
//! 随机中文与英文词组成），单线程跑全部内置规则包加一个 K 词的关键词词典，报 MiB/s、候选数与各包的耗时占比。
//!
//! 目标（ADR-0039 D101 第 6 点，★ 待用户定）：Linux 测试机单核 ≥ 10 MiB/s（IR 文本，全部内置包加 1 万词的关键词词典）。
//! 达不到只在报告里标出，不让命令失败。
//!
//! 生成是确定性的（同一种子生成同样的文本与词典，[`generate`]）；文本里的值全部是文档保留段、
//! 官方示例值或 RFC 7042 文档 MAC 段这类虚构值，不含任何真实资料。
//!
//! `--corpus <目录>` 改读本机的一个日志语料目录（只在本机读入，排查真实日志形态的吞吐用）：目录下的普通文件
//! （`manifest.json` 除外）按日志形态切块（连续的行凑到 32 行或 8 KiB 一块 `paragraph`，与 worker 的日志模式一致），
//! 每个文件一份文档，不带基准关键词词典。输出只有数量与耗时，不含任何文本内容。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clairmap_contracts::dictionary::{DICTIONARY_VERSION, DictEntry, Dictionary, DictionaryKind};
use clairmap_contracts::ir::{BlockKind, Locator, TextOrigin};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rulepack::RuleCategory;
use clairmap_rules::builtin;
use clairmap_rules::engine::{
    BlockInput, Budget, DocInput, ExtractError, ExtractStats, Extraction, Ruleset,
};
use clairmap_rules::pack::LoadLimits;

use crate::eval_extract::{self, compile_builtin_disabled, entity_type_name};

/// 缺省生成的文本量（MiB）。
const DEFAULT_MB: u64 = 64;
/// 缺省的关键词词典词条数。
const DEFAULT_DICT_TERMS: u64 = 10_000;
/// 关键词词典的上限（与规则包的词典限额一致）。
const MAX_DICT_TERMS: u64 = 100_000;
/// `--mb` 的上限（3.3 GB 的测试机上没必要更大；避免把内存吃光）。
const MAX_MB: u64 = 1024;
/// 单核吞吐目标（MiB/s，★ 待用户定）。
pub(crate) const TARGET_MIB_PER_SEC: f64 = 10.0;
/// 一个合成块的大致字节数（与解析器切块的量级一致）。
const BLOCK_BYTES: usize = 8 * 1024;
/// `--by-pack` 时每个包只跑样本的前这么多字节。
const PER_PACK_SAMPLE_BYTES: usize = 4 * 1024 * 1024;
/// 固定的随机种子（基准可重复；不提供 `--seed`）。
const SEED: u64 = 0x5EED_5EED_2026_1206;

pub const USAGE: &str = "用法：cargo xtask bench-extract [选项]

  --mb <N>           生成的合成文本量（MiB），缺省 64，1 到 1024
  --dict-terms <K>   关键词词典的词条数，缺省 10000，0 到 100000
  --threads <N>      线程数；只支持 1（基准是单线程的，缺省 1）
  --by-pack          另给各内置包的耗时占比（每个包只跑前 4 MiB 样本，不是整段）
  --single-doc       整段文本作为一份文档喂入（缺省按每份 4 MiB 分文档）
  --by-rule          另给逐条规则的耗时（同一份 4 MiB 样本，每次只启用一条规则；找热点用）
  --corpus <目录>    改读本机的一个日志语料目录（按日志形态切块，每个文件一份文档，不带基准词典；
                     只输出数量与耗时，不输出文本；不与 --by-pack、--by-rule 同用）

生成日志行、配置键值、表格行与自由文本（按比例埋入各类型的虚构值），单线程跑全部内置规则包加一个
K 词的关键词词典，报 MiB/s、候选数与（--by-pack 时）各包的耗时占比。目标（ADR-0039 D101 第 6 点，
★ 待用户定）：单核 ≥ 10 MiB/s，达不到只在报告里标出。";

// ---------------------------------------------------------------------------------------------
// 参数
// ---------------------------------------------------------------------------------------------

/// `cargo xtask bench-extract` 的参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub mb: u64,
    pub dict_terms: u64,
    pub threads: u32,
    pub by_pack: bool,
    /// 逐条规则单独计时（找热点）。
    pub by_rule: bool,
    pub single_doc: bool,
    /// 改读本机的日志语料目录（排查真实日志形态的吞吐用）。
    pub corpus: Option<PathBuf>,
}

/// 解析参数（不含子命令名）。
pub fn parse(args: &[String]) -> Result<Options> {
    const FLAGS_WITH_VALUE: [&str; 4] = ["--mb", "--dict-terms", "--threads", "--corpus"];
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if FLAGS_WITH_VALUE.contains(&arg) {
            if index + 1 >= args.len() {
                bail!("{arg} 后面缺少值\n\n{USAGE}");
            }
            index += 2;
        } else if arg == "--by-pack" || arg == "--by-rule" || arg == "--single-doc" {
            index += 1;
        } else {
            bail!("未知参数：{arg}\n\n{USAGE}");
        }
    }
    let number = |flag: &str, default: u64| -> Result<u64> {
        let Some(index) = args.iter().position(|arg| arg == flag) else {
            return Ok(default);
        };
        let text = args
            .get(index + 1)
            .with_context(|| format!("{flag} 后面缺少数值\n\n{USAGE}"))?;
        text.parse::<u64>()
            .with_context(|| format!("{flag} 要写非负整数：{text}\n\n{USAGE}"))
    };
    let mb = number("--mb", DEFAULT_MB)?;
    if !(1..=MAX_MB).contains(&mb) {
        bail!("--mb 应在 1 到 {MAX_MB} 之间：{mb}");
    }
    let dict_terms = number("--dict-terms", DEFAULT_DICT_TERMS)?;
    if dict_terms > MAX_DICT_TERMS {
        bail!("--dict-terms 至多 {MAX_DICT_TERMS}：{dict_terms}");
    }
    let threads = number("--threads", 1)?;
    if threads != 1 {
        bail!("--threads 只支持 1（基准是单线程的）：{threads}");
    }
    let by_pack = args.iter().any(|arg| arg == "--by-pack");
    let by_rule = args.iter().any(|arg| arg == "--by-rule");
    let corpus = args
        .iter()
        .position(|arg| arg == "--corpus")
        .map(|index| PathBuf::from(args.get(index + 1).expect("--corpus 后面的值已在上面查过")));
    if corpus.is_some() && by_pack {
        bail!("--corpus 不与 --by-pack 同用\n\n{USAGE}");
    }
    if corpus.is_some() && by_rule {
        bail!("--corpus 不与 --by-rule 同用\n\n{USAGE}");
    }
    Ok(Options {
        mb,
        dict_terms,
        threads: 1,
        by_pack,
        by_rule,
        single_doc: args.iter().any(|arg| arg == "--single-doc"),
        corpus,
    })
}

/// 命令入口。
pub fn run_command(_root: &Path, args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    run(&parse(args)?)
}

// ---------------------------------------------------------------------------------------------
// 合成文本
// ---------------------------------------------------------------------------------------------

/// 一个合成块（喂给引擎的 IR 形态）。
pub(crate) struct SynthBlock {
    pub(crate) kind: BlockKind,
    pub(crate) text: String,
    /// 父块的下标（表格单元格指向表格容器）。
    pub(crate) parent: Option<u32>,
}

/// 一次生成的结果。
pub(crate) struct Generated {
    pub(crate) blocks: Vec<SynthBlock>,
    pub(crate) dictionary: Dictionary,
    pub(crate) terms: Vec<String>,
    pub(crate) bytes: usize,
}

/// SplitMix64：小而确定的伪随机数（不引入新依赖）。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

/// 埋进合成文本的虚构值（按类型）。全部是文档保留段、官方示例值或公开测试值。
const SAMPLE_VALUES: &[(&str, &[&str])] = &[
    (
        "ip",
        &[
            "192.0.2.10",
            "198.51.100.20",
            "203.0.113.30",
            "10.0.0.5",
            "172.16.8.9",
            "192.168.1.10",
        ],
    ),
    (
        "cidr",
        &[
            "192.0.2.0/24",
            "198.51.100.0/24",
            "10.0.0.0/8",
            "172.16.0.0/12",
        ],
    ),
    (
        "domain",
        &[
            "example.com",
            "service.example",
            "lanchuan-bank.example",
            "intranet.test",
        ],
    ),
    (
        "url",
        &[
            "https://example.com/login",
            "http://192.0.2.10:8080/admin",
            "ftp://files.example/pub/",
        ],
    ),
    ("mac", &["00:00:5e:00:53:01", "00-00-5e-00-53-02"]),
    (
        "email",
        &[
            "admin@example.com",
            "ops@example.org",
            "service@lanchuan-bank.example",
        ],
    ),
    ("phone", &["13800138000", "13900139000", "010-66551234"]),
    ("id_card", &["11010519491231002X", "110101199003070011"]),
    ("bank_card", &["4111111111111111", "5555555555554444"]),
    ("uscc", &["91350100M000100Y43"]),
    (
        "credential",
        &["Lc#Core2026", "P@ssw0rd!2026", "Admin@123456"],
    ),
    (
        "private_key",
        &[
            "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj0Dl1wOa2bP8qR3sT5uV7xY9zA1B3C5D7E9F0G2H4I6J8K\nlMnOpQrStUvWxYz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefgh\n-----END RSA PRIVATE KEY-----",
        ],
    ),
    (
        "access_key",
        &["AKIAIOSFODNN7EXAMPLE", "LTAI5tM1eWrP3uIZ35wyVp"],
    ),
    (
        "connection_string",
        &[
            "jdbc:mysql://app:LcPass2026@192.0.2.10:3306/appdb",
            "redis://:LcPass2026@192.0.2.11:6379/0",
            "Server=192.0.2.12;Database=app;User Id=app;Password=LcApp2026;",
        ],
    ),
    (
        "password_hash",
        &[
            "$2b$12$y0Z/Qn/MYRWxN.QokpADOnEMQkbR/AsAUC4XXz7/lvtI4prnp8DV9",
            "$5$Lc2026$Iq6k75ds8nAFQZqdg9OvwkCBrgweJlOp7vZiUMCOHZy",
        ],
    ),
];

/// 单行的值类型（日志行与表格单元格不放 PEM 这种多行值）。
const SINGLE_LINE_TYPES: &[&str] = &[
    "ip",
    "cidr",
    "domain",
    "url",
    "mac",
    "email",
    "phone",
    "id_card",
    "bank_card",
    "uscc",
    "credential",
    "access_key",
    "connection_string",
    "password_hash",
];

/// 生成用的中文与英文词素。
const HAN_CHARS: &[char] = &[
    '澜', '川', '云', '枢', '衡', '钧', '声', '翼', '临', '九', '域', '坤', '舆', '恒', '岳', '澄',
    '观', '芃', '屿', '泱', '穹', '窗', '栈', '桥', '帆', '汀', '岚', '岩', '松', '柏', '桐', '杉',
];
const LATIN_SYLLABLES: &[&str] = &[
    "al", "be", "co", "da", "el", "fa", "gi", "hu", "in", "jo", "ka", "lu", "mi", "no", "or", "pi",
    "qu", "ra", "su", "ta", "ur", "vi", "wo", "xi", "ya", "ze",
];

/// 生成 K 个互不相同的关键词（随机中文与英文词）。
fn generate_terms(rng: &mut Rng, count: u64) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut attempts = 0_u64;
    while terms.len() < count as usize {
        attempts += 1;
        if attempts > count.saturating_mul(64).max(1024) {
            break;
        }
        let word = if rng.below(2) == 0 {
            let len = 2 + rng.below(3) as usize;
            (0..len).map(|_| *rng.pick(HAN_CHARS)).collect::<String>()
        } else {
            let syllables = 2 + rng.below(2);
            let mut word = String::new();
            for _ in 0..syllables {
                word.push_str(rng.pick(LATIN_SYLLABLES));
            }
            if rng.below(4) == 0 {
                word.push_str(&(10 + rng.below(90)).to_string());
            }
            word
        };
        if seen.insert(word.clone()) {
            terms.push(word);
        }
    }
    terms
}

/// 合成关键词词典（`dict/bench.keywords`，产出 `product`）。
fn keyword_dictionary(terms: &[String]) -> Dictionary {
    Dictionary {
        format_version: DICTIONARY_VERSION,
        id: "bench.keywords".to_string(),
        name: "基准关键词".to_string(),
        version: "1.0.0".to_string(),
        kind: DictionaryKind::Keywords,
        description: None,
        produces: Some(EntityType::Product),
        category: Some(RuleCategory::System),
        case_insensitive: true,
        whole_word: false,
        entries: terms
            .iter()
            .map(|key| DictEntry {
                key: key.clone(),
                value: None,
                attributes: Vec::new(),
            })
            .collect(),
        signature: None,
    }
}

/// 一条日志行（`value` 是埋进去的虚构值，`term` 是关键词词典的一个词条）。
fn log_line(rng: &mut Rng, value: &str, term: &str) -> String {
    let level = rng.pick(&["INFO", "WARN", "ERROR", "DEBUG"]);
    let service = rng.pick(&[
        "gateway",
        "auth",
        "billing",
        "scheduler",
        "storage",
        "report",
    ]);
    let elapsed = 1 + rng.below(900);
    format!(
        "2026-09-28T10:{:02}:{:02}+08:00 {level} [{service}] 请求处理完成 target={value} 主题={term} elapsed={elapsed}ms\n",
        rng.below(60),
        rng.below(60)
    )
}

/// 一条配置键值行：返回键路径与值（值里埋虚构值）。
fn config_entry(rng: &mut Rng, entity_type: &str, value: &str) -> (String, String) {
    let key = match entity_type {
        "credential" => rng.pick(&[
            "spring.datasource.password",
            "db.password",
            "app.secret",
            "auth.token",
        ]),
        "access_key" => "cloud.access_key_id",
        "connection_string" => {
            rng.pick(&["spring.datasource.url", "cache.redis.url", "report.odbc"])
        }
        "password_hash" => "auth.password_hash",
        _ => rng.pick(&[
            "server.host",
            "client.address",
            "owner.email",
            "contact.phone",
            "backup.target",
        ]),
    };
    (key.to_string(), value.to_string())
}

/// 一条自由文本里的句子。
fn prose_line(rng: &mut Rng, value: &str, term: &str) -> String {
    let template = rng.pick(&[
        "运维记录显示目标 {value} 已纳入本季度巡检，相关配置见 {term}。\n",
        "请核对 {value} 的归属部门，并在 {term} 中登记变更。\n",
        "审计抽样发现 {value} 出现在交接材料里，涉及 {term} 的约定。\n",
        "值班同学注意：{value} 的证书即将到期，续期流程见 {term}。\n",
    ]);
    template.replace("{value}", value).replace("{term}", term)
}

/// 按比例生成合成文本（日志 40%、配置 20%、表格 20%、自由文本 20%）与关键词词典。
///
/// 同一种子、同样的目标字节数与词条数生成完全相同的块与词典（[`arc_012_bench_generator_is_deterministic`]）。
pub(crate) fn generate(seed: u64, target_bytes: usize, dict_terms: u64) -> Generated {
    let mut rng = Rng(seed);
    let terms = generate_terms(&mut rng, dict_terms);
    let dictionary = keyword_dictionary(&terms);
    let mut blocks: Vec<SynthBlock> = Vec::new();
    let mut bytes = 0_usize;
    let mut value_index = 0_usize;
    let push =
        |blocks: &mut Vec<SynthBlock>, kind: BlockKind, text: String, parent: Option<u32>| {
            blocks.push(SynthBlock { kind, text, parent });
        };
    while bytes < target_bytes {
        let mode = rng.below(100);
        // 每轮取一个虚构值与一个词条，轮流覆盖全部类型。
        let (_, value) = {
            let (entity_type, values) = SAMPLE_VALUES[value_index % SAMPLE_VALUES.len()];
            let value = values[(value_index / SAMPLE_VALUES.len()) % values.len()];
            value_index += 1;
            (entity_type, value)
        };
        let term = if terms.is_empty() {
            "巡检"
        } else {
            terms[rng.below(terms.len() as u64) as usize].as_str()
        };
        match mode {
            // 日志：一段约 BLOCK_BYTES 的日志行，代码块。
            0..=39 => {
                let mut text = String::new();
                let mut index = value_index;
                while text.len() < BLOCK_BYTES {
                    let (entity_type, values) = SAMPLE_VALUES[index % SAMPLE_VALUES.len()];
                    if !SINGLE_LINE_TYPES.contains(&entity_type) {
                        index += 1;
                        continue;
                    }
                    let value = values[(index / SAMPLE_VALUES.len()) % values.len()];
                    let term = if terms.is_empty() {
                        "巡检"
                    } else {
                        terms[rng.below(terms.len() as u64) as usize].as_str()
                    };
                    text.push_str(&log_line(&mut rng, value, term));
                    index += 1;
                }
                bytes += text.len();
                push(
                    &mut blocks,
                    BlockKind::Code {
                        language: Some("log".to_string()),
                    },
                    text,
                    None,
                );
            }
            // 配置：每条一个 KeyValue 块（`text` 是值，键在块类型里）。
            40..=59 => {
                let mut entry_bytes = 0;
                while entry_bytes < BLOCK_BYTES {
                    let index = value_index;
                    let (entity_type, values) = SAMPLE_VALUES[index % SAMPLE_VALUES.len()];
                    let value = values[(index / SAMPLE_VALUES.len()) % values.len()];
                    value_index += 1;
                    let (key, text) = config_entry(&mut rng, entity_type, value);
                    entry_bytes += text.len();
                    push(&mut blocks, BlockKind::KeyValue { key }, text, None);
                }
                bytes += entry_bytes;
            }
            // 表格：一个表格容器加一行行单元格（行内上下文由父块与行号建立）。
            60..=79 => {
                let rows = 24_u32;
                let columns = 4_u32;
                let table = blocks.len() as u32;
                push(
                    &mut blocks,
                    BlockKind::Table { rows, columns },
                    String::new(),
                    None,
                );
                let mut table_bytes = 0;
                for row in 0..rows {
                    for column in 0..columns {
                        let index = value_index;
                        let (entity_type, values) = SAMPLE_VALUES[index % SAMPLE_VALUES.len()];
                        let value = if SINGLE_LINE_TYPES.contains(&entity_type) {
                            values[(index / SAMPLE_VALUES.len()) % values.len()]
                        } else {
                            "详见附件"
                        };
                        value_index += 1;
                        let text = match rng.below(3) {
                            0 => value.to_string(),
                            _ => format!("{value} "),
                        };
                        table_bytes += text.len();
                        push(
                            &mut blocks,
                            BlockKind::TableCell {
                                row,
                                column,
                                row_span: 1,
                                col_span: 1,
                            },
                            text,
                            Some(table),
                        );
                    }
                }
                bytes += table_bytes;
            }
            // 自由文本：段落。
            _ => {
                let mut text = String::new();
                while text.len() < BLOCK_BYTES {
                    text.push_str(&prose_line(&mut rng, value, term));
                }
                bytes += text.len();
                push(&mut blocks, BlockKind::Paragraph, text, None);
            }
        }
    }
    Generated {
        blocks,
        dictionary,
        terms,
        bytes,
    }
}

// ---------------------------------------------------------------------------------------------
// 跑基准
// ---------------------------------------------------------------------------------------------

/// 一次喂给引擎的文档至多这么多文本字节。
///
/// 产品按文档逐份抽取；基准缺省把合成文本切成多份文档喂入（拼接跨文档时只看块类型，不影响吞吐量级）。
/// `--single-doc` 把整段作为一份文档喂入，用来验证超过 32 MiB 后缓冲压缩的那条路径。
const DOC_CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// 用一份规则集扫一遍块，返回合并的抽取结果与耗时。缺省按 [`DOC_CHUNK_BYTES`] 分成多份文档，
/// `single_doc` 时整段一份。
fn scan(
    ruleset: &Ruleset,
    blocks: &[SynthBlock],
    single_doc: bool,
) -> Result<(Extraction, Duration)> {
    let start = Instant::now();
    let mut mentions = Vec::new();
    let mut stats = ExtractStats::default();
    let mut truncated = false;
    let mut chunk_start = 0_usize;
    let mut chunk_bytes = 0_usize;
    let mut documents = 0_usize;
    let mut scan_chunk = |chunk_start: usize, end: usize, documents: &mut usize| -> Result<()> {
        let chunk = &blocks[chunk_start..end];
        *documents += 1;
        let whole = chunk_start == 0 && end == blocks.len();
        let mut session = ruleset.begin(
            DocInput {
                document_id: format!("bench-{documents}"),
            },
            Budget {
                deadline: None,
                max_mentions: u32::MAX,
            },
        );
        let fed = (|| -> std::result::Result<(), ExtractError> {
            for (offset, block) in chunk.iter().enumerate() {
                let seq = offset as u32;
                let block_id = format!("blk_{seq:032x}");
                // 父块落在上一份文档里时不带（分份边界切开的表格行按无父块处理）；整段一份时直接用原下标。
                let parent = if whole {
                    block.parent
                } else {
                    block
                        .parent
                        .filter(|parent| *parent as usize >= chunk_start)
                        .map(|parent| parent - chunk_start as u32)
                };
                session.feed(&BlockInput {
                    seq,
                    block_id: &block_id,
                    parent_seq: parent,
                    kind: &block.kind,
                    text: &block.text,
                    locator: &Locator::default(),
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                })?;
            }
            Ok(())
        })();
        let extraction = fed
            .and_then(|()| session.finish())
            .map_err(|error| anyhow::anyhow!("抽取失败：{error:?}"))?;
        mentions.extend(extraction.mentions);
        stats.blocks += extraction.stats.blocks;
        stats.bytes += extraction.stats.bytes;
        stats.candidates += extraction.stats.candidates;
        stats.suppressed += extraction.stats.suppressed;
        stats.dropped_oversize += extraction.stats.dropped_oversize;
        stats.dropped_invalid += extraction.stats.dropped_invalid;
        stats.duplicates += extraction.stats.duplicates;
        truncated |= extraction.truncated;
        Ok(())
    };
    if single_doc {
        scan_chunk(0, blocks.len(), &mut documents)?;
        return Ok((
            Extraction {
                mentions,
                tags: Vec::new(),
                stats,
                truncated,
            },
            start.elapsed(),
        ));
    }
    for (index, block) in blocks.iter().enumerate() {
        chunk_bytes += block.text.len();
        if chunk_bytes >= DOC_CHUNK_BYTES {
            scan_chunk(chunk_start, index + 1, &mut documents)?;
            chunk_start = index + 1;
            chunk_bytes = 0;
        }
    }
    if chunk_start < blocks.len() {
        scan_chunk(chunk_start, blocks.len(), &mut documents)?;
    }
    Ok((
        Extraction {
            mentions,
            tags: Vec::new(),
            stats,
            truncated,
        },
        start.elapsed(),
    ))
}

/// 日志形态的切块参数（与 worker 的日志模式一致）：连续的行凑到这么多行或这么多字节一块。
const CORPUS_LINES_PER_BLOCK: usize = 32;
const CORPUS_BYTES_PER_BLOCK: usize = 8 * 1024;

/// 带行结束符的行：`\n` 结尾的行（含 `\r\n`），末尾没有 `\n` 的部分再按单独的 `\r` 切。
fn lines_with_terminator(text: &str) -> impl Iterator<Item = &str> {
    let (head, tail) = match text.rfind('\n') {
        Some(at) => (&text[..at + 1], &text[at + 1..]),
        None => ("", text),
    };
    head.split_inclusive('\n')
        .filter(|line| !line.is_empty())
        .chain(tail.split_inclusive('\r'))
}

/// 一段文本按日志形态切块：连续的行（含行结束符）凑到 32 行或 8 KiB 一块 `paragraph`，凑满时在行尾收块。
pub(crate) fn corpus_blocks(text: &str) -> Vec<SynthBlock> {
    let mut blocks = Vec::new();
    let mut current = String::new();
    let mut lines = 0_usize;
    for line in lines_with_terminator(text) {
        current.push_str(line);
        lines += 1;
        if lines >= CORPUS_LINES_PER_BLOCK || current.len() >= CORPUS_BYTES_PER_BLOCK {
            blocks.push(SynthBlock {
                kind: BlockKind::Paragraph,
                text: std::mem::take(&mut current),
                parent: None,
            });
            lines = 0;
        }
    }
    if !current.is_empty() {
        blocks.push(SynthBlock {
            kind: BlockKind::Paragraph,
            text: current,
            parent: None,
        });
    }
    blocks
}

/// 读语料目录：目录下的普通文件（递归、按路径排序，`manifest.json` 除外）各成一份文档的块。
/// 文本只在本机读入内存，不进任何输出。
fn load_corpus(dir: &Path) -> Result<(Vec<Vec<SynthBlock>>, usize)> {
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("读目录 {} 失败", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            for sub in std::fs::read_dir(&path)
                .with_context(|| format!("读目录 {} 失败", path.display()))?
            {
                let sub = sub?;
                if sub.path().is_file() && sub.file_name() != "manifest.json" {
                    paths.push(sub.path());
                }
            }
        } else if path.is_file() && entry.file_name() != "manifest.json" {
            paths.push(path);
        }
    }
    paths.sort();
    let mut documents = Vec::new();
    let mut bytes = 0_usize;
    for path in &paths {
        let data = std::fs::read(path).with_context(|| {
            format!(
                "读文件 {} 失败",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        })?;
        let text = String::from_utf8_lossy(&data);
        let blocks = corpus_blocks(&text);
        bytes += blocks.iter().map(|block| block.text.len()).sum::<usize>();
        documents.push(blocks);
    }
    Ok((documents, bytes))
}

/// 语料模式：每个文件的块各成一份文档，合计抽取结果与耗时。
fn scan_documents(
    ruleset: &Ruleset,
    documents: &[Vec<SynthBlock>],
) -> Result<(Extraction, Duration)> {
    let start = Instant::now();
    let mut mentions = Vec::new();
    let mut stats = ExtractStats::default();
    let mut truncated = false;
    for blocks in documents {
        let (extraction, _) = scan(ruleset, blocks, true)?;
        mentions.extend(extraction.mentions);
        stats.blocks += extraction.stats.blocks;
        stats.bytes += extraction.stats.bytes;
        stats.candidates += extraction.stats.candidates;
        stats.suppressed += extraction.stats.suppressed;
        stats.dropped_oversize += extraction.stats.dropped_oversize;
        stats.dropped_invalid += extraction.stats.dropped_invalid;
        stats.duplicates += extraction.stats.duplicates;
        truncated |= extraction.truncated;
    }
    Ok((
        Extraction {
            mentions,
            tags: Vec::new(),
            stats,
            truncated,
        },
        start.elapsed(),
    ))
}

/// 跑基准并打印报告。
fn run(options: &Options) -> Result<()> {
    let (blocks, dictionary, text_bytes, source_line, dictionary_line) = match &options.corpus {
        Some(dir) => {
            let (documents, bytes) = load_corpus(dir)?;
            let files = documents.len();
            let block_count: usize = documents.iter().map(Vec::len).sum();
            let builtin = eval_extract::compile_builtin(Vec::new())?;
            let (extraction, elapsed) = scan_documents(&builtin.ruleset, &documents)?;
            return report(
                &format!(
                    "- 语料：{} 个文件、{} 个块（日志形态：连续的行凑到 {CORPUS_LINES_PER_BLOCK} 行或 {} KiB 一块，每个文件一份文档；文本只在本机读入，不进任何输出）",
                    files,
                    block_count,
                    CORPUS_BYTES_PER_BLOCK / 1024
                ),
                "- 关键词词典：无（语料模式不带基准词典）",
                Some("- 分份：每个文件一份文档（`--corpus`）"),
                extraction,
                elapsed,
                bytes,
            );
        }
        None => {
            let target_bytes = usize::try_from(options.mb.saturating_mul(1024 * 1024))
                .context("--mb 太大，本机放不下")?;
            let generated = generate(SEED, target_bytes, options.dict_terms);
            let line = format!(
                "- 合成文本：{:.1} MiB（{} 个块；日志 40%、配置 20%、表格 20%、自由文本 20%），种子 `{SEED:#x}`",
                generated.bytes as f64 / (1024.0 * 1024.0),
                generated.blocks.len()
            );
            let dictionary_line = format!(
                "- 关键词词典：{} 词条（`dict/bench.keywords`）",
                generated.terms.len()
            );
            (
                generated.blocks,
                generated.dictionary,
                generated.bytes,
                line,
                dictionary_line,
            )
        }
    };
    let builtin = eval_extract::compile_builtin(vec![dictionary.clone()])?;
    let (extraction, elapsed) = scan(&builtin.ruleset, &blocks, options.single_doc)?;
    let split_line = if options.single_doc {
        "- 分份：整段作为一份文档喂入（`--single-doc`）".to_string()
    } else {
        format!(
            "- 分份：每份至多 {} MiB 文本（按文档逐份抽取，共 {} 份）",
            DOC_CHUNK_BYTES / (1024 * 1024),
            text_bytes.div_ceil(DOC_CHUNK_BYTES).max(1)
        )
    };
    report(
        &source_line,
        &dictionary_line,
        Some(split_line.as_str()),
        extraction,
        elapsed,
        text_bytes,
    )?;
    if options.by_pack || options.by_rule {
        let generated = Generated {
            blocks,
            dictionary,
            terms: Vec::new(),
            bytes: text_bytes,
        };
        if options.by_pack {
            run_by_pack(&generated)?;
        }
        if options.by_rule {
            run_by_rule(&generated)?;
        }
    }
    Ok(())
}

/// `--by-rule`：逐条规则单独计时。同一份 4 MiB 样本，每次只启用一条规则（其余规则与关键词词典都停用），
/// 按耗时从大到小列出，并给出“全部停用”的固定开销作对照。单条规则单独跑的耗时与它在整包里的边际耗时不同
/// （门控与预筛按整包算），只用来找热点。
fn run_by_rule(generated: &Generated) -> Result<()> {
    println!("\n## 逐条规则的耗时（--by-rule）\n");
    println!(
        "同一份 {:.2} MiB 样本，每次只启用一条规则（其余规则与关键词词典都停用）；按耗时从大到小排列，只列耗时 ≥ 1 ms 的规则。",
        PER_PACK_SAMPLE_BYTES as f64 / (1024.0 * 1024.0)
    );
    let mut sample_bytes = 0_usize;
    let mut sample_end = 0_usize;
    for (index, block) in generated.blocks.iter().enumerate() {
        sample_bytes += block.text.len();
        sample_end = index + 1;
        if sample_bytes >= PER_PACK_SAMPLE_BYTES {
            break;
        }
    }
    let sample = &generated.blocks[..sample_end];
    let sample_mib = sample_bytes as f64 / (1024.0 * 1024.0);
    let mut all_packs: Vec<String> = Vec::new();
    let mut rules: Vec<(String, String)> = Vec::new();
    for (file, text) in builtin::packs() {
        let pack_id = file.trim_end_matches(".rules.toml").to_string();
        let parsed = clairmap_rules::pack::parse_pack(text, &LoadLimits::BUILTIN)
            .map_err(|issue| anyhow::anyhow!("内置包 {file} 不能按契约解析：{issue:?}"))?;
        all_packs.push(pack_id.clone());
        for rule in &parsed.rules {
            if rule.enabled {
                rules.push((pack_id.clone(), rule.id.clone()));
            }
        }
    }
    let all_rules: Vec<String> = rules
        .iter()
        .map(|(pack_id, rule_id)| format!("{pack_id}/{rule_id}"))
        .collect();
    let mut rows: Vec<(String, Duration, u64)> = Vec::new();
    for (pack_id, full_id) in rules.iter().map(|(pack_id, _)| pack_id).zip(&all_rules) {
        let mut disabled: std::collections::BTreeSet<String> = all_packs
            .iter()
            .filter(|id| *id != pack_id)
            .cloned()
            .collect();
        disabled.extend(all_rules.iter().filter(|id| *id != full_id).cloned());
        disabled.insert("dict/bench.keywords".to_string());
        let compiled = compile_builtin_disabled(vec![generated.dictionary.clone()], &disabled)?;
        let (extraction, elapsed) = scan(&compiled.ruleset, sample, false)?;
        rows.push((full_id.clone(), elapsed, extraction.mentions.len() as u64));
    }
    // 固定开销：全部规则与关键词词典都停用。
    let mut disabled: std::collections::BTreeSet<String> = all_packs.iter().cloned().collect();
    disabled.extend(all_rules.iter().cloned());
    disabled.insert("dict/bench.keywords".to_string());
    let compiled = compile_builtin_disabled(vec![generated.dictionary.clone()], &disabled)?;
    let (_, fixed) = scan(&compiled.ruleset, sample, false)?;
    rows.push(("（固定开销：全部规则停用）".to_string(), fixed, 0));
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let rules_total: Duration = rows
        .iter()
        .filter(|(name, _, _)| !name.starts_with('（'))
        .map(|(_, elapsed, _)| *elapsed)
        .sum();
    println!(
        "启用规则 {} 条，逐条单独计时的合计 {:.0} ms；固定开销 {:.0} ms（{:.1} MiB/s）。\n",
        rules.len(),
        rules_total.as_secs_f64() * 1000.0,
        fixed.as_secs_f64() * 1000.0,
        sample_mib / fixed.as_secs_f64().max(1e-9)
    );
    println!("| 规则 | 耗时 ms | MiB/s | 提及 |\n|---|---:|---:|---:|");
    for (name, elapsed, mentions) in &rows {
        if elapsed.as_secs_f64() * 1000.0 < 1.0 && !name.starts_with('（') {
            continue;
        }
        let speed = if elapsed.is_zero() {
            0.0
        } else {
            sample_mib / elapsed.as_secs_f64()
        };
        println!(
            "| `{name}` | {:.1} | {speed:.2} | {mentions} |",
            elapsed.as_secs_f64() * 1000.0
        );
    }
    Ok(())
}

/// 打印报告（数字之外不输出任何文本内容）。
#[allow(clippy::too_many_arguments)]
fn report(
    source_line: &str,
    dictionary_line: &str,
    split_line: Option<&str>,
    extraction: Extraction,
    elapsed: Duration,
    text_bytes: usize,
) -> Result<()> {
    let mib = text_bytes as f64 / (1024.0 * 1024.0);
    let throughput = if elapsed.is_zero() {
        0.0
    } else {
        mib / elapsed.as_secs_f64()
    };

    println!("# 抽取吞吐基准（cargo xtask bench-extract）\n");
    println!("{source_line}");
    if let Some(line) = split_line {
        println!("{line}");
    }
    println!("{dictionary_line}");
    println!("- 线程：1");
    if cfg!(debug_assertions) {
        println!(
            "- 构建：**调试构建**（依赖未优化，数字不能与目标比较；测吞吐用 `cargo run --release -p xtask -- bench-extract`）"
        );
    }
    println!(
        "- 扫描耗时：{:.2} 秒；吞吐：{:.2} MiB/s；候选：{} 条（未截断）",
        elapsed.as_secs_f64(),
        throughput,
        extraction.mentions.len()
    );
    println!(
        "- 目标（ADR-0039 D101 第 6 点，★ 待用户定）：单核 ≥ {TARGET_MIB_PER_SEC:.0} MiB/s：{}\n",
        if throughput >= TARGET_MIB_PER_SEC {
            "达标"
        } else {
            "未达标"
        }
    );
    println!("## 按类型（候选数）\n");
    println!("| 类型 | 候选 |\n|---|---:|");
    let mut by_type: BTreeMap<String, u64> = BTreeMap::new();
    for mention in &extraction.mentions {
        *by_type
            .entry(entity_type_name(mention.entity_type))
            .or_insert(0) += 1;
    }
    for (entity_type, count) in &by_type {
        println!("| `{entity_type}` | {count} |");
    }
    println!("\n| 合计 | {} |", extraction.mentions.len());
    Ok(())
}

/// `--by-pack`：各包只跑前 4 MiB 样本（按包的规则集单独编译），占比按各包耗时求和算；关键词词典单列。
fn run_by_pack(generated: &Generated) -> Result<()> {
    println!("\n## 各包耗时占比（--by-pack）\n");
    println!(
        "每个包只跑前 {} MiB 样本（按包的规则集单独编译），占比按各包耗时求和算；关键词词典单列。",
        PER_PACK_SAMPLE_BYTES / (1024 * 1024)
    );
    // 样本：前 PER_PACK_SAMPLE_BYTES 字节的块。
    let mut sample_bytes = 0_usize;
    let mut sample_end = 0_usize;
    for (index, block) in generated.blocks.iter().enumerate() {
        sample_bytes += block.text.len();
        sample_end = index + 1;
        if sample_bytes >= PER_PACK_SAMPLE_BYTES {
            break;
        }
    }
    let sample = &generated.blocks[..sample_end];
    let sample_mib = sample_bytes as f64 / (1024.0 * 1024.0);
    let mut pack_ids: Vec<String> = Vec::new();
    for (file, text) in builtin::packs() {
        let pack_id = file.trim_end_matches(".rules.toml").to_string();
        let parsed = clairmap_rules::pack::parse_pack(text, &LoadLimits::BUILTIN)
            .map_err(|issue| anyhow::anyhow!("内置包 {file} 不能按契约解析：{issue:?}"))?;
        if !parsed.rules.is_empty() {
            pack_ids.push(pack_id);
        }
    }
    let all_packs: Vec<String> = builtin::packs()
        .iter()
        .map(|(file, _)| file.trim_end_matches(".rules.toml").to_string())
        .collect();
    let mut rows: Vec<(String, Duration, u64)> = Vec::new();
    for pack_id in &pack_ids {
        let mut disabled: std::collections::BTreeSet<String> = all_packs
            .iter()
            .filter(|id| *id != pack_id)
            .cloned()
            .collect();
        disabled.insert("dict/bench.keywords".to_string());
        let rules = compile_builtin_disabled(vec![generated.dictionary.clone()], &disabled)?;
        let (extraction, elapsed) = scan(&rules.ruleset, sample, false)?;
        rows.push((pack_id.clone(), elapsed, extraction.mentions.len() as u64));
    }
    // 关键词词典单独一行：停用全部内置包。
    let disabled: std::collections::BTreeSet<String> = all_packs.iter().cloned().collect();
    let rules = compile_builtin_disabled(vec![generated.dictionary.clone()], &disabled)?;
    let (extraction, elapsed) = scan(&rules.ruleset, sample, false)?;
    rows.push((
        "dict/bench.keywords".to_string(),
        elapsed,
        extraction.mentions.len() as u64,
    ));
    let total: Duration = rows.iter().map(|(_, elapsed, _)| *elapsed).sum();
    println!(
        "| 包 | 样本 MiB | 扫描耗时 ms | 吞吐 MiB/s | 候选 | 占比 |\n|---|---:|---:|---:|---:|---:|"
    );
    for (name, elapsed, candidates) in &rows {
        let share = if total.is_zero() {
            0.0
        } else {
            elapsed.as_secs_f64() * 100.0 / total.as_secs_f64()
        };
        let speed = if elapsed.is_zero() {
            0.0
        } else {
            sample_mib / elapsed.as_secs_f64()
        };
        println!(
            "| `{name}` | {sample_mib:.2} | {:.1} | {speed:.2} | {candidates} | {share:.1}% |",
            elapsed.as_secs_f64() * 1000.0
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// EXT-001：同一种子生成同样的文本与词典（基准可重复）。
    // REQ: EXT-001
    #[test]
    fn ext_001_bench_generator_is_deterministic() {
        let first = generate(42, 64 * 1024, 200);
        let second = generate(42, 64 * 1024, 200);
        assert_eq!(first.bytes, second.bytes);
        assert_eq!(first.blocks.len(), second.blocks.len());
        for (left, right) in first.blocks.iter().zip(&second.blocks) {
            assert!(left.kind == right.kind, "块类型不同");
            assert_eq!(left.text, right.text);
            assert_eq!(left.parent, right.parent);
        }
        assert_eq!(first.terms, second.terms);
        assert!(first.dictionary == second.dictionary, "两本词典应相同");
        // 另一个种子不一样。
        let other = generate(43, 64 * 1024, 200);
        assert!(
            first
                .blocks
                .iter()
                .zip(&other.blocks)
                .any(|(a, b)| a.text != b.text)
        );
    }

    /// EXT-001：生成器真的按比例产生了四种块，且埋进了各类型的值。
    // REQ: EXT-001
    #[test]
    fn ext_001_bench_generator_covers_modes_and_types() {
        let generated = generate(7, 256 * 1024, 100);
        let mut code = 0;
        let mut key_value = 0;
        let mut table_cell = 0;
        let mut paragraph = 0;
        for block in &generated.blocks {
            match block.kind {
                BlockKind::Code { .. } => code += 1,
                BlockKind::KeyValue { .. } => key_value += 1,
                BlockKind::TableCell { .. } => table_cell += 1,
                BlockKind::Paragraph => paragraph += 1,
                _ => {}
            }
        }
        for (name, count) in [
            ("code", code),
            ("key_value", key_value),
            ("table_cell", table_cell),
            ("paragraph", paragraph),
        ] {
            assert!(count > 0, "生成器没有产出 {name} 块");
        }
        // 表格单元格都指向前面的表格容器。
        for (index, block) in generated.blocks.iter().enumerate() {
            if let BlockKind::TableCell { .. } = block.kind {
                let parent = block.parent.expect("单元格有父块") as usize;
                assert!(parent < index);
                assert!(matches!(
                    generated.blocks[parent].kind,
                    BlockKind::Table { .. }
                ));
            }
        }
        // 关键词词典的词条数与要求一致（生成器能产出这么多互不相同的词）。
        assert_eq!(generated.terms.len(), 100);
        assert_eq!(generated.dictionary.entries.len(), 100);
        // 文本里有各类型的样例值（抽查几个）。
        let all: String = generated
            .blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for value in ["192.0.2.10", "AKIAIOSFODNN7EXAMPLE", "11010519491231002X"] {
            assert!(all.contains(value), "合成文本里没有 {value}");
        }
    }

    /// EXT-001：参数的上限与 `--threads` 只支持 1。
    // REQ: EXT-001
    #[test]
    fn ext_001_bench_flags_are_bounded() {
        let parse_ok =
            |args: &[&str]| parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let options = parse_ok(&[]).expect("缺省参数");
        assert_eq!(
            options,
            Options {
                mb: DEFAULT_MB,
                dict_terms: DEFAULT_DICT_TERMS,
                threads: 1,
                by_pack: false,
                by_rule: false,
                single_doc: false,
                corpus: None
            }
        );
        assert!(parse_ok(&["--mb", "0"]).is_err());
        assert!(parse_ok(&["--mb", "1025"]).is_err());
        assert!(parse_ok(&["--dict-terms", "100001"]).is_err());
        assert!(parse_ok(&["--threads", "2"]).is_err());
        assert!(parse_ok(&["--mb"]).is_err());
        assert!(parse_ok(&["--by-pack"]).is_ok());
        assert!(parse_ok(&["--by-rule"]).is_ok());
        assert!(parse_ok(&["--single-doc"]).is_ok());
        let corpus = parse_ok(&["--corpus", "logs"]).expect("--corpus 带目录");
        assert_eq!(corpus.corpus.as_deref(), Some(Path::new("logs")));
        assert!(parse_ok(&["--corpus"]).is_err());
        assert!(parse_ok(&["--corpus", "logs", "--by-pack"]).is_err());
        assert!(
            parse_ok(&["--corpus", "logs", "--by-rule"]).is_err(),
            "--corpus 不与 --by-rule 同用"
        );
    }

    /// 语料模式按日志形态切块：连续的行凑到 32 行或 8 KiB 一块，凑满时在行尾收块，行结束符留在块里。
    #[test]
    fn ext_001_corpus_blocks_group_lines_like_the_worker_log_mode() {
        let line = "0123456789abcdef\n";
        let text = line.repeat(CORPUS_LINES_PER_BLOCK * 2 + 3);
        let blocks = corpus_blocks(&text);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].text, line.repeat(CORPUS_LINES_PER_BLOCK));
        assert_eq!(blocks[1].text, line.repeat(CORPUS_LINES_PER_BLOCK));
        assert_eq!(blocks[2].text, line.repeat(3));
        assert!(
            blocks
                .iter()
                .all(|block| block.kind == BlockKind::Paragraph)
        );
        // 一行就超过 8 KiB：到这一行末尾就收块，下一行另起一块。
        let long = format!("{}\n{}", "x".repeat(CORPUS_BYTES_PER_BLOCK), "y".repeat(10));
        let blocks = corpus_blocks(&long);
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            blocks[0].text,
            format!("{}\n", "x".repeat(CORPUS_BYTES_PER_BLOCK))
        );
        assert_eq!(blocks[1].text, "y".repeat(10));
        // `\r\n` 与单独的 `\r` 都算行结束符；末尾没有行结束符的残行也成块。
        let blocks = corpus_blocks("a\r\nb\rc");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "a\r\nb\rc");
        assert!(corpus_blocks("").is_empty());
    }
}
