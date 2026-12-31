//! 随发行版分发的内置规则摘要。检查当前内嵌材料，生成时按核心装配的口径编译。

use std::collections::BTreeSet;
use std::fmt::Write;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry, Vocabulary};
use clairmap_contracts::rulepack::RelaxLevel;
use clairmap_rules::builtin;
use clairmap_rules::engine::{RulesetInput, compile_with_contextual_passwords};
use clairmap_rules::pack::{LoadLimits, PackOrigin, parse_pack};
use sha2::{Digest, Sha256};

const OUTPUT: &str = "crates/clairmap-core/src/modules/extract/builtin-status.txt";

fn input_digest() -> String {
    let mut hash = Sha256::new();
    // 装配的语义输入也参与校验；内嵌材料本身始终逐字节核对。
    for revision in [
        clairmap_rules::ENGINE_VERSION,
        clairmap_rules::ENGINE_REVISION,
        clairmap_contracts::ontology::CANON_VERSION,
        clairmap_contracts::ontology::ONTOLOGY_REVISION,
    ] {
        hash.update(revision.to_be_bytes());
    }
    let mut feed = |text: &str| {
        hash.update((text.len() as u64).to_be_bytes());
        hash.update(text.as_bytes());
    };
    for (name, text) in builtin::packs().iter().chain(builtin::dictionaries()) {
        feed(name);
        feed(text);
    }
    feed(builtin::registry());
    feed(builtin::vocabulary());
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn check_inputs(root: &Path) -> Result<()> {
    let current = fs::read_to_string(root.join(OUTPUT)).context("读取随程序分发的内置规则摘要")?;
    if current.lines().next() != Some(input_digest().as_str()) {
        bail!("内置规则、词典或词表已变，请运行 cargo xtask builtin-status 重新生成摘要");
    }
    Ok(())
}

fn generate() -> Result<String> {
    let packs = builtin::packs()
        .iter()
        .map(|(file, text)| {
            let pack = parse_pack(text, &LoadLimits::BUILTIN)
                .map_err(|_| anyhow::anyhow!("内置包 {file} 不能按契约解析"))?;
            Ok((pack, PackOrigin::Builtin))
        })
        .collect::<Result<Vec<_>>>()?;
    let dictionaries = builtin::dictionaries()
        .iter()
        .map(|(file, text)| {
            toml::from_str::<Dictionary>(text)
                .map_err(|_| anyhow::anyhow!("内置词典 {file} 不能按契约解析"))
        })
        .collect::<Result<Vec<_>>>()?;
    let registry: PlatformRegistry = toml::from_str(builtin::registry())
        .map_err(|_| anyhow::anyhow!("平台注册表不能按契约解析"))?;
    let vocabulary: Vocabulary = toml::from_str(builtin::vocabulary())
        .map_err(|_| anyhow::anyhow!("内置词表不能按契约解析"))?;
    let mut output = input_digest();
    output.push('\n');
    for level in [RelaxLevel::L0, RelaxLevel::L1, RelaxLevel::L2] {
        let (rules, report) = compile_with_contextual_passwords(
            RulesetInput {
                packs: packs.clone(),
                disabled: &BTreeSet::new(),
                dictionaries: dictionaries.clone(),
                registry: Some(registry.clone()),
                vocabulary: &vocabulary,
                limits_user: LoadLimits::USER,
            },
            level,
        );
        if !report.errors.is_empty() {
            bail!(
                "档位 {} 的内置规则有 {} 条编译错误",
                u8::from(level),
                report.errors.len()
            );
        }
        for byte in rules.fingerprint() {
            write!(output, "{byte:02x}")?;
        }
        writeln!(output, " {}", rules.yara_rules().len())?;
    }
    Ok(output)
}

pub(crate) fn run(root: &Path, args: &[String]) -> Result<()> {
    match args {
        [] => fs::write(root.join(OUTPUT), generate()?).context("写入随程序分发的内置规则摘要"),
        [flag] if flag == "--check" => {
            check_inputs(root)?;
            if fs::read_to_string(root.join(OUTPUT))? != generate()? {
                bail!("内置规则摘要不同于完整装配，请运行 cargo xtask builtin-status");
            }
            Ok(())
        }
        _ => bail!("用法：cargo xtask builtin-status [--check]"),
    }
}
