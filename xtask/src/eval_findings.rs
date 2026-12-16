//! 通过公开 CLI 跑风险评测。报告只写标注、预测、命中计数和相对夹具路径。

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use clairmap_contracts::{
    common::Severity,
    finding::{AnchorKind, EvidenceRef, FindingExportRow, FindingType},
};
use serde_json::{Value, json};

const BASELINE: &str = "testdata/eval/findings-baseline.json";
const SETS: &[&str] = &["samples", "corpus", "noise"];
const VERSION: u64 = 1;
const CORPUS_TYPES: &[FindingType] = &[
    FindingType::PlaintextCredential,
    FindingType::PasswordReuse,
    FindingType::PrivilegedAccountExposure,
    FindingType::DefaultOrWeakPassword,
    FindingType::BulkPiiExposure,
    FindingType::SensitiveHiddenContent,
    FindingType::ExternalReferenceHoneytoken,
];

struct Options {
    cli: PathBuf,
    worker: PathBuf,
    set: String,
    industry: Option<String>,
    check: bool,
    write: bool,
    no_ocr: bool,
    out: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Options> {
    let mut opts = Options {
        cli: PathBuf::new(),
        worker: PathBuf::new(),
        set: "samples".into(),
        industry: None,
        check: false,
        write: false,
        no_ocr: false,
        out: None,
    };
    let mut it = args.iter().map(String::as_str);
    let mut flags = BTreeSet::new();
    while let Some(flag) = it.next() {
        ensure!(flags.insert(flag), "评测参数重复");
        let mut argument = || {
            it.next()
                .filter(|s| !s.starts_with("--"))
                .context("评测选项缺少值")
        };
        match flag {
            "--cli" => opts.cli = PathBuf::from(argument()?),
            "--worker" => opts.worker = PathBuf::from(argument()?),
            "--set" => opts.set = argument()?.into(),
            "--industry" => opts.industry = Some(argument()?.into()),
            "--out" => opts.out = Some(PathBuf::from(argument()?)),
            "--check" => opts.check = true,
            "--write-baseline" => opts.write = true,
            "--no-ocr" => opts.no_ocr = true,
            _ => bail!("未知评测选项"),
        }
    }
    ensure!(
        opts.cli.is_file() && opts.worker.is_file(),
        "需要 --cli 与 --worker 指向构建好的程序"
    );
    ensure!(
        SETS.contains(&opts.set.as_str()) || opts.set == "all",
        "未知评测集合"
    );
    ensure!(!(opts.check && opts.write), "请分别运行基线写入与基线检查");
    ensure!(
        opts.industry.is_none() || (opts.set != "samples" && !opts.check && !opts.write),
        "单行业报告需要包含行业语料或噪声集合"
    );
    Ok(opts)
}

struct Installation {
    root: PathBuf,
    cli: PathBuf,
}

impl Installation {
    fn create(root: &Path, options: &Options) -> Result<Self> {
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("target"));
        fs::create_dir_all(&target).context("无法创建评测父目录")?;
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root = target.join(format!("eval-findings-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).context("无法创建独立评测目录")?;
        let install = Self {
            cli: root
                .join("install")
                .join(format!("clairmap{}", std::env::consts::EXE_SUFFIX)),
            root,
        };
        let runtime = install.root.join("install/runtime");
        fs::create_dir_all(&runtime).context("无法创建评测运行时目录")?;
        fs::create_dir(install.root.join("tmp")).context("无法创建评测临时目录")?;
        fs::copy(&options.cli, &install.cli).context("无法复制评测 CLI")?;
        fs::copy(
            &options.worker,
            runtime.join(format!("clairmap-worker{}", std::env::consts::EXE_SUFFIX)),
        )
        .context("无法复制生产 worker")?;
        install.call("init", &[])?;
        Ok(install)
    }

    fn call(&self, command: &'static str, args: &[OsString]) -> Result<Value> {
        let mut process = Command::new(&self.cli);
        for (name, _) in std::env::vars_os() {
            if name
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("CLAIRMAP_")
            {
                process.env_remove(name);
            }
        }
        let tmp = self.root.join("tmp");
        let output = process
            .args(command.split_ascii_whitespace())
            .args(args)
            .args(["--json", "--quiet"])
            .env("CLAIRMAP_DATA_DIR", self.root.join("data"))
            .env("CLAIRMAP_KEY_DIR", self.root.join("keys"))
            .env("TMP", &tmp)
            .env("TEMP", &tmp)
            .env("TMPDIR", &tmp)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| anyhow::anyhow!("评测步骤 {command} 无法运行"))?;
        let envelope: Value = serde_json::from_slice(&output.stdout)
            .map_err(|_| anyhow::anyhow!("评测步骤 {command} 没有返回 JSON 信封"))?;
        ensure!(
            output.status.success() && envelope["ok"] == true,
            "评测步骤 {command} 失败（退出码 {:?}）",
            output.status.code()
        );
        Ok(envelope["data"].clone())
    }

    fn project(&self, name: &str) -> Result<String> {
        let project = self.call(
            "project create",
            &[
                "--company-name".into(),
                "风险评测虚构资料".into(),
                "--short-name".into(),
                "风险评测".into(),
                "--project-name".into(),
                name.into(),
            ],
        )?;
        Ok(string(project.get("id").or_else(|| project.pointer("/project/id")))?.to_owned())
    }

    fn import(
        &self,
        project: &str,
        paths: &[PathBuf],
        no_ocr: bool,
        exact: bool,
    ) -> Result<BTreeMap<String, String>> {
        let mut docs = BTreeMap::new();
        let allow_short = !exact;
        for chunk in paths.chunks(64) {
            let mut args = args(&[
                "--project",
                project,
                "--until",
                "graph",
                "--max-items",
                "10000",
            ]);
            if no_ocr {
                args.push("--no-ocr".into());
            }
            args.extend(chunk.iter().map(|file| file.as_os_str().to_owned()));
            let result = self.call("import", &args)?;
            if exact {
                ensure!(
                    result.pointer("/parse/done").and_then(Value::as_u64)
                        == Some(chunk.len() as u64),
                    "样本没有全部由生产 worker 成功解析"
                );
            }
            for item in array(&result["items"])? {
                let Some(id) = item["document_id"].as_str() else {
                    ensure!(allow_short, "样本导入漏收资料");
                    continue;
                };
                let path = Path::new(string(item.get("path"))?);
                let matched = chunk
                    .iter()
                    .find(|full| path == *full)
                    .or_else(|| {
                        let mut candidates = chunk
                            .iter()
                            .filter(|full| path.ends_with(full.file_name().unwrap_or_default()));
                        let first = candidates.next()?;
                        candidates.next().is_none().then_some(first)
                    })
                    .context("无法将导入结果唯一对应到样本")?;
                docs.insert(matched.to_string_lossy().into_owned(), id.to_owned());
            }
        }
        Ok(docs)
    }

    fn findings(&self, project: &str, mode: &str) -> Result<Vec<FindingExportRow>> {
        let status = self.call("finding run", &args(&["--project", project, mode]))?;
        ensure!(status["caught_up"] == true, "风险分析未追平");
        let output = self.root.join("findings.json");
        let mut args = args(&[
            "--project",
            project,
            "--format",
            "json",
            "--rows",
            "evidence",
            "--without-values",
            "--out",
        ]);
        args.push(output.as_os_str().to_owned());
        self.call("finding export", &args)?;
        let rows = fs::read(&output).context("无法读取风险证据导出")?;
        fs::remove_file(output).context("无法清理风险证据导出")?;
        serde_json::from_slice(&rows).map_err(|_| anyhow::anyhow!("风险证据导出结构无效"))
    }

    fn locate(&self, project: &str, reference: &EvidenceRef) -> Result<Option<String>> {
        let EvidenceRef::Mention {
            mention_id,
            document_id,
            span,
            revision,
            ..
        } = reference
        else {
            return Ok(None);
        };
        let hlc = format!("{}:{}", revision.hlc.wall_ms, revision.hlc.counter);
        let located = self.call(
            "doc locate",
            &args(&[
                document_id,
                "--project",
                project,
                "--mention",
                mention_id,
                "--expect-mention-hlc",
                &hlc,
                "--expect-mention-by",
                &revision.client_id,
            ]),
        )?;
        if located["state"] != "exact" {
            return Ok(None);
        }
        for window in array(&located["windows"])? {
            let start = window
                .pointer("/excerpt/start")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let Some(text) = window.pointer("/excerpt/text").and_then(Value::as_str) else {
                continue;
            };
            let Some(from) = (span.start as usize).checked_sub(start) else {
                continue;
            };
            let Some(to) = (span.end as usize).checked_sub(start) else {
                continue;
            };
            if let Some(value) = text.get(from..to) {
                return Ok(Some(value.to_owned()));
            }
        }
        Ok(None)
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn args(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

fn string(value: Option<&Value>) -> Result<&str> {
    value
        .and_then(Value::as_str)
        .context("评测输入缺少文本字段")
}

fn array(value: &Value) -> Result<&[Value]> {
    Ok(value.as_array().context("评测输入缺少数组字段")?)
}

fn parse_json(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).map_err(|_| anyhow::anyhow!("无法读取评测清单或基线"))?;
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("评测清单或基线格式有误"))
}

#[derive(Default)]
struct Measure {
    expected: u64,
    predicted: u64,
    matched: u64,
    example_only: u64,
}

impl Measure {
    fn json(&self) -> Value {
        let ratio = |denominator| {
            if denominator == 0 {
                1.0
            } else {
                self.matched as f64 / denominator as f64
            }
        };
        json!({"expected":self.expected,"predicted":self.predicted,"matched":self.matched,
            "example_only":self.example_only,
            "recall":ratio(self.expected),"precision":ratio(self.predicted)})
    }
}

#[derive(Default)]
struct Report {
    types: BTreeMap<FindingType, Measure>,
    issues: Vec<String>,
    material_bytes: u64,
}

impl Report {
    fn json(&self, no_ocr: bool) -> Value {
        let mut total = Measure::default();
        let types: BTreeMap<_, _> = self
            .types
            .iter()
            .map(|(kind, measure)| {
                total.expected += measure.expected;
                total.predicted += measure.predicted;
                total.matched += measure.matched;
                total.example_only += measure.example_only;
                (kind.as_str(), measure.json())
            })
            .collect();
        let mut info = json!({"no_ocr":no_ocr,"total":total.json(),"types":types});
        if self.material_bytes != 0 {
            info["per_10_kib"] =
                json!(total.predicted as f64 * 10240.0 / self.material_bytes as f64);
        }
        info
    }
}

fn document(reference: &EvidenceRef) -> Option<&str> {
    match reference {
        EvidenceRef::Mention { document_id, .. }
        | EvidenceRef::ExternalReference { document_id, .. }
        | EvidenceRef::Document { document_id } => Some(document_id),
        EvidenceRef::Relation { .. } => None,
    }
}

struct Expectation<'a> {
    path: &'a str,
    doc: &'a str,
    label: &'a Value,
}

impl Expectation<'_> {
    fn candidate(&self, row: &FindingExportRow) -> bool {
        let anchor = self.label["anchor"].as_str();
        let project = row.anchor.kind == AnchorKind::Project;
        let located = row.evidence.as_ref().is_some_and(|e| {
            !e.unavailable
                && !e.retired
                && (anchor == Some("project") || document(&e.reference) == Some(self.doc))
        });
        let example = self.label["example_only"]
            .as_bool()
            .or((self.label["present"] == true).then_some(false));
        located
            && project == (anchor == Some("project"))
            && example.is_none_or(|example| row.example_only == example)
            && self.label["subkind"]
                .as_str()
                .is_none_or(|subkind| subkind == row.subkind)
            && serde_json::from_value::<Severity>(self.label["minimum_severity"].clone())
                .is_ok_and(|severity| row.severity >= severity)
            && (self.label["severity"].is_null()
                || serde_json::from_value::<Severity>(self.label["severity"].clone())
                    .is_ok_and(|severity| row.severity == severity))
    }
}

fn sample_quota(data: &Value) -> Result<()> {
    let mut counts = BTreeMap::new();
    for file in array(&data["files"])? {
        for label in array(&file["findings"])? {
            let kind: FindingType =
                serde_json::from_value(label["type"].clone()).context("样本清单有未知发现类型")?;
            let present = label["present"].as_bool().context("样本缺少正反例标记")?;
            *counts.entry((kind, present)).or_insert(0u64) += 1;
        }
    }
    for &kind in FindingType::ALL {
        ensure!(
            counts.get(&(kind, true)).copied().unwrap_or_default() >= 6
                && counts.get(&(kind, false)).copied().unwrap_or_default() >= 6,
            "样本类型 {} 的正例或反例少于 6 条",
            kind.as_str()
        );
    }
    Ok(())
}

fn samples(install: &Installation, root: &Path) -> Result<Report> {
    let base = root.join("testdata/risk-samples");
    let data = parse_json(&base.join("manifest.json"))?;
    ensure!(data["version"] == 1, "样本清单版本无效");
    sample_quota(&data)?;
    let manifest = array(&data["files"])?
        .iter()
        .map(|row| Ok((string(row.get("path"))?, row)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let mut report = Report::default();
    for group in array(&data["projects"])? {
        let name = string(group.get("id"))?;
        eprintln!("正在评测样本组 {name}");
        let kind: FindingType =
            serde_json::from_value(group["type"].clone()).context("样本项目类型无效")?;
        let paths = array(&group["files"])?
            .iter()
            .map(|row| Ok(base.join(string(Some(row))?)))
            .collect::<Result<Vec<_>>>()?;
        let project = install.project(name)?;
        let docs = install.import(&project, &paths, true, true)?;
        let rows = install.findings(&project, "--all")?;
        let mut findings = BTreeMap::<_, Vec<_>>::new();
        for row in rows.iter().filter(|r| r.finding_type == kind) {
            findings.entry(row.id.as_str()).or_default().push(row);
        }
        let mut seen = BTreeSet::new();
        let mut located_values = BTreeMap::<String, Option<String>>::new();
        let mut target_values = BTreeMap::<String, Option<String>>::new();
        let mut matched = 0;
        let mut expected = 0;
        for path in array(&group["files"])? {
            let path = string(Some(path))?;
            let labels = manifest.get(path).context("样本未登记")?;
            let full = base.join(path).to_string_lossy().into_owned();
            let doc = docs.get(&full).context("缺少已导入的样本 ID")?;
            for label in array(&labels["findings"])? {
                let expectation = Expectation { path, doc, label };
                if label["present"] == false {
                    if findings
                        .values()
                        .flatten()
                        .any(|row| expectation.candidate(row))
                    {
                        report.issues.push(format!(
                            "{} 反例产生 {} / {}",
                            expectation.path,
                            kind.as_str(),
                            label["subkind"].as_str().unwrap_or("*")
                        ));
                    }
                    continue;
                }
                expected += 1;
                let mut found = None;
                for (id, rows) in &findings {
                    if seen.contains(id) {
                        continue;
                    }
                    for row in rows
                        .iter()
                        .copied()
                        .filter(|row| expectation.candidate(row))
                    {
                        let evidence = row.evidence.as_ref().context("发现无证据")?;
                        let wanted = &label["key_evidence"];
                        let matches = |value: &str| {
                            if let Some(values) = wanted.as_array() {
                                values.iter().any(|want| {
                                    want.as_str()
                                        .is_some_and(|want| value.eq_ignore_ascii_case(want))
                                })
                            } else {
                                wanted
                                    .as_str()
                                    .is_none_or(|want| value.eq_ignore_ascii_case(want))
                            }
                        };
                        let qualifies = match &evidence.reference {
                            EvidenceRef::Mention { mention_id, .. } => {
                                if !located_values.contains_key(mention_id) {
                                    located_values.insert(
                                        mention_id.clone(),
                                        install.locate(&project, &evidence.reference)?,
                                    );
                                }
                                located_values[mention_id].as_deref().is_some_and(&matches)
                            }
                            EvidenceRef::ExternalReference { .. } => {
                                if !target_values.contains_key(*id) {
                                    let show = install.call(
                                        "finding show",
                                        &args(&[id, "--project", &project]),
                                    )?;
                                    target_values.insert(
                                        (*id).to_owned(),
                                        show.pointer("/finding/subject/label")
                                            .and_then(Value::as_str)
                                            .map(str::to_owned),
                                    );
                                }
                                target_values[*id].as_deref().is_some_and(matches)
                            }
                            _ => false,
                        };
                        if qualifies {
                            found = Some(*id);
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                }
                if let Some(id) = found {
                    seen.insert(id);
                    matched += 1;
                } else {
                    report.issues.push(format!(
                        "{} 缺少 {} / {} 或关键证据不可定位",
                        expectation.path,
                        kind.as_str(),
                        label["subkind"].as_str().unwrap_or("*")
                    ));
                }
            }
        }
        if seen.len() != findings.len() {
            let mut extra = BTreeMap::new();
            for (id, rows) in &findings {
                if !seen.contains(id) {
                    *extra.entry(rows[0].subkind.as_str()).or_insert(0) += 1;
                }
            }
            for (subkind, count) in extra {
                report.issues.push(format!(
                    "{name} 多出 {count} 条 {} / {subkind}",
                    kind.as_str()
                ));
            }
        }
        let measure = report.types.entry(kind).or_default();
        measure.expected += expected;
        measure.predicted += findings.len() as u64;
        measure.matched += matched;
        measure.example_only += findings
            .values()
            .filter(|rows| rows[0].example_only)
            .count() as u64;
    }
    Ok(report)
}

fn industry_dirs(root: &Path, industry: Option<&str>) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    for entry in fs::read_dir(root).context("评测集合目录不可读")? {
        let path = entry?.path();
        if path.is_dir() && industry.is_none_or(|name| path.file_name() == Some(OsStr::new(name))) {
            dirs.push(path);
        }
    }
    dirs.sort_unstable();
    ensure!(!dirs.is_empty(), "指定的评测集合为空");
    Ok(dirs)
}

fn corpus(install: &Installation, root: &Path, options: &Options) -> Result<Report> {
    let dirs = industry_dirs(&root.join("testdata/corpus"), options.industry.as_deref())?;
    let mut report = Report::default();
    for base in dirs {
        let name = base
            .file_name()
            .and_then(OsStr::to_str)
            .context("行业编码无效")?;
        println!("正在评测行业 {name}");
        let manifest = parse_json(&base.join("manifest.json"))?;
        let files = array(&manifest["files"])?;
        let paths = files
            .iter()
            .map(|file| Ok(base.join(string(file.get("path"))?)))
            .collect::<Result<Vec<_>>>()?;
        let project = install.project(&format!("行业-{name}"))?;
        let docs = install.import(&project, &paths, options.no_ocr, false)?;
        let rows = install.findings(&project, "--all")?;
        let mut predicted = BTreeSet::new();
        let mut examples = BTreeSet::new();
        for row in rows.iter().filter(|r| r.anchor.kind != AnchorKind::Project) {
            if let Some(doc) = row
                .evidence
                .as_ref()
                .filter(|e| !e.unavailable && !e.retired)
                .and_then(|e| document(&e.reference))
            {
                if row.example_only {
                    examples.insert((row.finding_type, row.id.as_str()));
                } else {
                    predicted.insert((row.finding_type, doc));
                }
            }
        }
        for (kind, _) in examples {
            report.types.entry(kind).or_default().example_only += 1;
        }
        for (file, path) in files.iter().zip(paths) {
            let doc = docs.get(path.to_string_lossy().as_ref());
            let labels = array(&file["risks"])?;
            for kind in CORPUS_TYPES {
                let expected = labels
                    .iter()
                    .any(|label| label.as_str() == Some(kind.as_str()));
                let found = doc.is_some_and(|doc| predicted.contains(&(*kind, doc.as_str())));
                let measure = report.types.entry(*kind).or_default();
                measure.expected += u64::from(expected);
                measure.predicted += u64::from(found);
                measure.matched += u64::from(expected && found);
            }
        }
    }
    Ok(report)
}

fn nested_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).context("噪声集合不可读")? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            nested_files(&entry.path(), files)?;
        } else if entry.file_type()?.is_file() && entry.file_name() != "manifest.json" {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn credential_control<'a>(
    root: &Path,
    industry: Option<&str>,
    files: &'a [PathBuf],
) -> Result<Option<&'a Path>> {
    if industry.is_some_and(|name| name != "internet") {
        return Ok(None);
    }
    let expected = root.join("internet/ci/credential_controls.log");
    files
        .iter()
        .find(|path| **path == expected)
        .map(|p| Some(p.as_path()))
        .context("缺少凭据噪声夹具 internet/ci/credential_controls.log")
}

fn noise(install: &Installation, root: &Path, options: &Options) -> Result<Report> {
    let root = root.join("testdata/eval/noise");
    let dirs = industry_dirs(&root, options.industry.as_deref())?;
    let mut files = Vec::new();
    for dir in dirs {
        nested_files(&dir, &mut files)?;
    }
    files.sort_unstable();
    let control = credential_control(&root, options.industry.as_deref(), &files)?;
    let project = install.project("噪声")?;
    let docs = install.import(&project, &files, true, false)?;
    let rows = install.findings(&project, "--all")?;
    let mut report = Report::default();
    if let Some(path) = control {
        let doc = docs
            .get(path.to_string_lossy().as_ref())
            .context("凭据噪声夹具没有导入")?;
        let controls: BTreeSet<_> = rows
            .iter()
            .filter(|row| {
                row.evidence.as_ref().and_then(|e| document(&e.reference)) == Some(doc.as_str())
            })
            .map(|row| (&row.id, row.example_only))
            .collect();
        let examples = controls.iter().filter(|(_, example)| *example).count();
        let normal = controls.len() - examples;
        println!("凭据噪声夹具：非示例 {normal} 项，示例 {examples} 项");
        if normal != 0 {
            report.issues.push("凭据噪声夹具出现非示例发现".into());
        }
    }
    let findings: BTreeSet<_> = rows
        .into_iter()
        .map(|r| (r.finding_type, r.id, r.example_only))
        .collect();
    for (kind, _, example) in findings {
        let measure = report.types.entry(kind).or_default();
        if example {
            measure.example_only += 1;
        } else {
            measure.predicted += 1;
        }
    }
    report.material_bytes = files
        .iter()
        .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
        .sum();
    for kind in [
        FindingType::PlaintextCredential,
        FindingType::PasswordReuse,
        FindingType::DefaultOrWeakPassword,
        FindingType::PasswordHashExposure,
        FindingType::BulkCredentialExposure,
    ] {
        if report.types.get(&kind).is_some_and(|m| m.predicted != 0) {
            report
                .issues
                .push(format!("噪声出现秘密类发现 {}", kind.as_str()));
        }
    }
    Ok(report)
}

fn regression(set: &str, current: &Value, baseline: &Value) -> Result<()> {
    ensure!(
        baseline["no_ocr"].is_boolean() && baseline["no_ocr"] == current["no_ocr"],
        "{set} 缺少同 OCR 口径的基线"
    );
    let metric = |row: &Value, key: &str| row[key].as_f64().context("基线指标格式无效");
    for key in ["recall", "precision"] {
        ensure!(
            metric(&baseline["total"], key)? - metric(&current["total"], key)? <= 0.01 + 1e-12,
            "{set} 合计 {key} 回归超过 1 个百分点"
        );
    }
    let types = baseline["types"]
        .as_object()
        .context("基线缺少按类型指标")?;
    for (kind, old) in types {
        if old["expected"].as_u64().unwrap_or_default() < 30 {
            continue;
        }
        let new = current["types"]
            .get(kind)
            .and_then(|v| v["recall"].as_f64())
            .unwrap_or(0.0);
        ensure!(
            metric(old, "recall")? - new <= 0.03 + 1e-12,
            "{set} {kind} 召回回归超过 3 个百分点"
        );
    }
    Ok(())
}

pub(crate) fn build_cli(root: &Path, locked: bool) -> Result<PathBuf> {
    use crate::crt_static::{executables_from_build_messages, run_cargo_capture};

    let mut build = vec![
        "build",
        "--message-format=json-render-diagnostics",
        "-p",
        "clairmap-cli",
        "--bin",
        "clairmap",
    ];
    if locked {
        build.push("--locked");
    }
    let messages = run_cargo_capture(root, &build)?;
    let executables = executables_from_build_messages(&messages, &[("clairmap-cli", "clairmap")])?;
    let (_, cli) = executables
        .into_iter()
        .next()
        .context("没有 clairmap 的构建产物")?;
    Ok(cli)
}

/// 与抽取回归共用刚构建的生产 worker。快档跑样本集，全档加行业语料与噪声。
pub(crate) fn run_ci(root: &Path, cli: &Path, worker: &Path, full: bool) -> Result<()> {
    let set = if full { "all" } else { "samples" };
    println!(
        "> cargo xtask eval-findings --cli <CLI> --worker <生产 worker> --set {set} --no-ocr --check"
    );
    run_command(
        root,
        &[
            "--cli".into(),
            cli.to_str().context("CLI 路径不是 UTF-8")?.into(),
            "--worker".into(),
            worker.to_str().context("worker 路径不是 UTF-8")?.into(),
            "--set".into(),
            set.into(),
            "--no-ocr".into(),
            "--check".into(),
        ],
    )
}

pub fn run_command(root: &Path, args: &[String]) -> Result<()> {
    let options = parse(args)?;
    let install = Installation::create(root, &options)?;
    let mut result = BTreeMap::new();
    let mut issues = Vec::new();
    for &set in SETS
        .iter()
        .filter(|&&s| options.set == "all" || options.set == s)
    {
        let started = std::time::Instant::now();
        let report = match set {
            "samples" => samples(&install, root)?,
            "corpus" => corpus(&install, root, &options)?,
            _ => noise(&install, root, &options)?,
        };
        let stats = report.json(options.no_ocr || set != "corpus");
        for (kind, m) in &report.types {
            let row = m.json();
            println!(
                "{set:7} {:32}  标注 {:5}  预测 {:5}  命中 {:5}  示例 {:5}  召回 {:6.2}%  精确率 {:6.2}%",
                kind.as_str(),
                m.expected,
                m.predicted,
                m.matched,
                m.example_only,
                row["recall"].as_f64().unwrap_or_default() * 100.0,
                row["precision"].as_f64().unwrap_or_default() * 100.0
            );
        }
        println!(
            "风险评测 {set} 用时 {:.1} 秒",
            started.elapsed().as_secs_f64()
        );
        issues.extend(report.issues);
        result.insert(set, stats);
    }
    if let Some(path) = &options.out {
        fs::write(
            path,
            serde_json::to_vec_pretty(&json!({"version":VERSION, "sets":result, "issues":issues}))?,
        )
        .context("无法写入评测报告")?;
    }
    for issue in &issues {
        eprintln!("{issue}");
    }
    ensure!(issues.is_empty(), "风险评测有 {} 项偏差", issues.len());
    let path = root.join(BASELINE);
    if options.write || options.check {
        let mut baseline = if path.is_file() {
            parse_json(&path)?
        } else {
            json!({"version": VERSION, "sets":{}})
        };
        ensure!(baseline["version"] == VERSION, "风险基线版本无效");
        for (set, stats) in result {
            if options.check {
                regression(set, &stats, &baseline["sets"][set])?;
            } else {
                baseline["sets"][set] = stats;
            }
        }
        if options.write {
            fs::write(
                path,
                format!("{}\n", serde_json::to_string_pretty(&baseline)?),
            )
            .context("无法写入风险基线")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grf_002_manifest_covers_every_type_with_positive_and_negative_examples() {
        let fixture = include_str!("../../testdata/risk-samples/manifest.json");
        let mut fixture: Value = serde_json::from_str(fixture).unwrap();
        assert!(sample_quota(&fixture).is_ok());
        fixture["files"] = json!([]);
        assert!(sample_quota(&fixture).is_err());
    }

    #[test]
    fn grf_002_full_noise_requires_the_credential_control_fixture() {
        let root = Path::new("noise");
        let files = [root.join("internet/ci/credential_controls.log")];
        assert_eq!(
            credential_control(root, None, &files).unwrap(),
            Some(files[0].as_path())
        );
        assert!(credential_control(root, None, &[]).is_err());
        assert!(credential_control(root, Some("internet"), &[]).is_err());
        assert_eq!(
            credential_control(root, Some("healthcare"), &[]).unwrap(),
            None
        );
    }

    #[test]
    fn arc_012_grf_002_ci_findings_propagates_failed_cli() {
        let invalid_cli = std::env::current_exe().unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let error = run_ci(root, &invalid_cli, &invalid_cli, true).unwrap_err();
        assert!(
            format!("{error:#}").contains("评测步骤 init 没有返回 JSON 信封"),
            "{error:#}"
        );
    }

    #[test]
    fn grf_002_regression_uses_the_same_tolerance_as_extraction() {
        let measure = |recall, precision| {
            json!({"no_ocr":true,"total":{"recall":recall,"precision":precision},
            "types":{"bulk_pii_exposure":{"expected":30,"recall":recall}}})
        };
        let base = measure(0.90, 0.80);
        assert!(regression("samples", &measure(0.89, 0.79), &base).is_ok());
        assert!(regression("samples", &measure(0.889, 0.80), &base).is_err());
        assert!(regression("samples", &measure(0.91, 0.81), &base).is_ok());
    }
}
