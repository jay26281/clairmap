//! `doctor` 的本地 OCR 检查（PRS-009；ADR-0037 实施要点第 3 条，ADR-0038 D89 第 3 点）：模型文件在不在、哈希对不对、`image`
//! 与 `pdf` 两个种类能不能在沙箱里预加载并锁死、OCR 配置标识。只读：读三份模型算 SHA-256，各起一个 `image`、`pdf` 种类的
//! worker 到 `hello` 为止（不发 `task`）。
//!
//! - 模型的清单与哈希来自 `clairmap_contracts::ocr`，与 worker 预加载时核对的是同一张表；
//! - 模型的问题只让 OCR 不可用（图片照常解析、不识别文字），所以是警告；`image` 种类起不来会让图片解析失败，是错误
//!   （`OCR_KIND_UNAVAILABLE`）；`pdf` 种类起不来会让 PDF 解析失败，也是错误（`PDF_KIND_UNAVAILABLE`），它不改报告里
//!   `ocr.kind_trial` 与 `ocr.status`（那两项说的是图片的 OCR）；
//! - 沙箱的 `selfcheck` 试启动已经失败时（`SANDBOX_*` 报了原因），不再试 `image`、`pdf` 种类，免得同一个原因报两遍；
//! - 配置关掉 OCR 时不报模型问题（用不到），`image` 种类照样试（图片的元数据与二维码仍由它解析）。

use std::io::Read as _;
use std::path::Path;

use clairmap_contracts::config::SandboxConfig;
use clairmap_contracts::ocr::{MAX_MODEL_BYTES, MODEL_DIR, MODELS, ModelFile, PROFILE};
use clairmap_contracts::system::{
    DoctorFinding, DoctorOcr, FindingLevel, OcrKindTrial, OcrModelCheck, OcrModelState, OcrStatus,
};
use sha2::{Digest, Sha256};

use super::codes;
use crate::infra::sandbox::{ProductPaths, TrialError};

/// OCR 检查用到的探测。生产代码接真函数，测试注入假的。
pub(crate) struct OcrProbes<'a> {
    /// 一份模型的状态（给模型目录，即运行时目录下的 `ocr` 子目录）。
    pub(crate) model_state: &'a dyn Fn(&Path, &ModelFile) -> OcrModelState,
    /// `image` 种类的试启动（`crate::infra::sandbox::trial_image_kind`）。
    pub(crate) kind_trial: &'a dyn Fn(&ProductPaths<'_>, &SandboxConfig) -> Result<(), TrialError>,
    /// `pdf` 种类的试启动（`crate::infra::sandbox::trial_pdf_kind`）。
    pub(crate) pdf_trial: &'a dyn Fn(&ProductPaths<'_>, &SandboxConfig) -> Result<(), TrialError>,
}

/// OCR 检查的输入。
pub(crate) struct OcrInput<'a> {
    /// 产品位置；取不到程序目录时为 `None`（`SANDBOX_WORKER_MISSING` 已报）。
    pub(crate) paths: Option<ProductPaths<'a>>,
    /// 试启动用的沙箱配置（与 `selfcheck` 的试启动相同）。
    pub(crate) sandbox: &'a SandboxConfig,
    /// 全局配置文件里的 `ocr.enabled`。
    pub(crate) enabled: bool,
    /// 沙箱的 `selfcheck` 试启动成功了（失败或没做时不试 `image` 种类）。
    pub(crate) sandbox_trial_ok: bool,
}

/// 生产代码的模型检查：普通文件、不超过大小上限、SHA-256 与清单相符。
pub(crate) fn model_state(dir: &Path, model: &ModelFile) -> OcrModelState {
    let path = dir.join(model.file);
    let Ok(meta) = std::fs::metadata(&path) else {
        return OcrModelState::Missing;
    };
    if !meta.is_file() {
        return OcrModelState::Missing;
    }
    if meta.len() > MAX_MODEL_BYTES {
        return OcrModelState::Mismatch;
    }
    let Ok(mut file) = std::fs::File::open(&path) else {
        return OcrModelState::Unreadable;
    };
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                total += read as u64;
                if total > MAX_MODEL_BYTES {
                    return OcrModelState::Mismatch;
                }
                hasher.update(&buffer[..read]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return OcrModelState::Unreadable,
        }
    }
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    if hex == model.sha256 {
        OcrModelState::Ok
    } else {
        OcrModelState::Mismatch
    }
}

/// OCR 检查：返回发现项（未排序）与报告里的 `ocr` 字段。
pub(crate) fn check(
    input: &OcrInput<'_>,
    probes: &OcrProbes<'_>,
) -> (Vec<DoctorFinding>, DoctorOcr) {
    let mut findings = Vec::new();
    let model_dir = input
        .paths
        .as_ref()
        .map(|paths| paths.runtime_dir.join(MODEL_DIR));
    let models: Vec<OcrModelCheck> = match &model_dir {
        Some(dir) => MODELS
            .iter()
            .map(|model| OcrModelCheck {
                role: model.role.to_string(),
                file: model.file.to_string(),
                state: (probes.model_state)(dir, model),
            })
            .collect(),
        None => Vec::new(),
    };

    let trial =
        |probe: &dyn Fn(&ProductPaths<'_>, &SandboxConfig) -> Result<(), TrialError>| match &input
            .paths
        {
            Some(paths) if input.sandbox_trial_ok => match probe(paths, input.sandbox) {
                Ok(()) => OcrKindTrial::Ok,
                Err(TrialError::Unsupported | TrialError::WorkerMissing) => OcrKindTrial::Skipped,
                Err(_) => OcrKindTrial::Failed,
            },
            _ => OcrKindTrial::Skipped,
        };
    let kind_trial = trial(probes.kind_trial);
    let pdf_trial = trial(probes.pdf_trial);

    let models_ok = !models.is_empty() && models.iter().all(|m| m.state == OcrModelState::Ok);
    let status = if kind_trial == OcrKindTrial::Failed {
        OcrStatus::KindUnavailable
    } else if !input.enabled {
        OcrStatus::Disabled
    } else if model_dir.is_none() {
        OcrStatus::Unknown
    } else if !models_ok {
        OcrStatus::ModelsUnavailable
    } else if kind_trial == OcrKindTrial::Ok {
        OcrStatus::Ready
    } else {
        OcrStatus::Unknown
    };

    let dir_text = model_dir
        .as_ref()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    if input.enabled
        && let Some(dir) = &model_dir
    {
        let pick = |state: OcrModelState| -> Vec<&str> {
            models
                .iter()
                .filter(|m| m.state == state)
                .map(|m| m.file.as_str())
                .collect()
        };
        let missing = pick(OcrModelState::Missing);
        if !missing.is_empty() {
            findings.push(DoctorFinding {
                code: codes::OCR_MODEL_MISSING.to_string(),
                level: FindingLevel::Warning,
                message: format!(
                    "本地 OCR 的模型文件缺失（{}）：图片照常解析，但不识别图片里的文字",
                    missing.join("、")
                ),
                fix: Some(MODEL_FIX.to_string()),
                path: Some(dir.display().to_string()),
            });
        }
        let mut bad = pick(OcrModelState::Mismatch);
        bad.extend(pick(OcrModelState::Unreadable));
        if !bad.is_empty() {
            findings.push(DoctorFinding {
                code: codes::OCR_MODEL_MISMATCH.to_string(),
                level: FindingLevel::Warning,
                message: format!(
                    "本地 OCR 的模型文件读不出或与产品登记的不符（{}）：worker 不会加载它，图片里的文字不识别",
                    bad.join("、")
                ),
                fix: Some(MODEL_FIX.to_string()),
                path: Some(dir.display().to_string()),
            });
        }
    }
    if kind_trial == OcrKindTrial::Failed {
        findings.push(DoctorFinding {
            code: codes::OCR_KIND_UNAVAILABLE.to_string(),
            level: FindingLevel::Error,
            message: "沙箱的自检通过了，但解析图片的 worker 种类（image）在沙箱里没有正常启动：图片文件会解析失败".to_string(),
            fix: Some(
                "重新安装或解压完整的产品包；仍然失败时把本次 doctor 的输出（--json）附在问题报告里".to_string(),
            ),
            path: None,
        });
    }
    if pdf_trial == OcrKindTrial::Failed {
        findings.push(DoctorFinding {
            code: codes::PDF_KIND_UNAVAILABLE.to_string(),
            level: FindingLevel::Error,
            message: "沙箱的自检通过了，但解析 PDF 的 worker 种类（pdf）在沙箱里没有正常启动：PDF 文件会解析失败".to_string(),
            fix: Some(
                "重新安装或解压完整的产品包；仍然失败时把本次 doctor 的输出（--json）附在问题报告里".to_string(),
            ),
            path: None,
        });
    }
    findings.push(DoctorFinding {
        code: codes::OCR_STATUS.to_string(),
        level: FindingLevel::Info,
        message: status_message(status, kind_trial, &dir_text),
        fix: (status == OcrStatus::Disabled)
            .then(|| "需要识别图片里的文字时运行 clairmap config set ocr.enabled true".to_string()),
        path: None,
    });

    let report = DoctorOcr {
        profile: PROFILE.to_string(),
        enabled: input.enabled,
        status,
        models,
        kind_trial,
    };
    (findings, report)
}

const MODEL_FIX: &str = "重新安装或解压完整的产品包（模型在 runtime 子目录的 ocr 文件夹里）；开发环境运行 .github/scripts/install-ocr-models.sh <目录> 下载并核对后放进去。\
                        补齐模型后用 clairmap parse run --ocr-pending 补做 OCR，无需重新导入。";

fn status_message(status: OcrStatus, trial: OcrKindTrial, dir: &str) -> String {
    let trial_text = match trial {
        OcrKindTrial::Ok => "image 种类在沙箱里能预加载并锁死",
        OcrKindTrial::Failed => "image 种类在沙箱里没有正常启动",
        OcrKindTrial::Skipped => {
            "没有试启动 image 种类（找不到 worker、本平台不支持沙箱启动或沙箱自检没有通过）"
        }
    };
    match status {
        OcrStatus::Ready => {
            format!("本地 OCR 可用：配置标识 {PROFILE}，三份模型齐全、哈希相符，{trial_text}")
        }
        OcrStatus::Disabled => {
            format!(
                "本地 OCR 已由配置关掉（ocr.enabled = false）：图片只记元数据与二维码；{trial_text}"
            )
        }
        OcrStatus::ModelsUnavailable => format!(
            "本地 OCR 不可用：模型目录 {dir} 里的模型缺失或不符（配置标识 {PROFILE}）；{trial_text}"
        ),
        OcrStatus::KindUnavailable => {
            format!("本地 OCR 不可用：{trial_text}（配置标识 {PROFILE}）")
        }
        OcrStatus::Unknown => {
            format!("本地 OCR 的状态没能确定（配置标识 {PROFILE}）：{trial_text}")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn paths(root: &Path) -> ProductPaths<'_> {
        ProductPaths {
            program_dir: root,
            runtime_dir: root,
            data_dir: root,
            key_dir: root,
        }
    }

    fn run(
        root: Option<&Path>,
        enabled: bool,
        sandbox_ok: bool,
        state: OcrModelState,
        trial: Result<(), TrialError>,
    ) -> (Vec<DoctorFinding>, DoctorOcr, u32) {
        run_with_pdf(root, enabled, sandbox_ok, state, trial, Ok(()))
    }

    fn run_with_pdf(
        root: Option<&Path>,
        enabled: bool,
        sandbox_ok: bool,
        state: OcrModelState,
        trial: Result<(), TrialError>,
        pdf: Result<(), TrialError>,
    ) -> (Vec<DoctorFinding>, DoctorOcr, u32) {
        let calls = Cell::new(0u32);
        let config = SandboxConfig::default();
        let model_state = |_: &Path, _: &ModelFile| state;
        let kind_trial = |_: &ProductPaths<'_>, _: &SandboxConfig| {
            calls.set(calls.get() + 1);
            trial.clone()
        };
        let pdf_trial = |_: &ProductPaths<'_>, _: &SandboxConfig| pdf.clone();
        let (findings, report) = check(
            &OcrInput {
                paths: root.map(paths),
                sandbox: &config,
                enabled,
                sandbox_trial_ok: sandbox_ok,
            },
            &OcrProbes {
                model_state: &model_state,
                kind_trial: &kind_trial,
                pdf_trial: &pdf_trial,
            },
        );
        (findings, report, calls.get())
    }

    fn codes_of(findings: &[DoctorFinding]) -> Vec<&str> {
        findings.iter().map(|f| f.code.as_str()).collect()
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_doctor_reports_ready_ocr_with_profile() {
        let dir = tempfile::tempdir().expect("临时目录");
        let (findings, report, calls) =
            run(Some(dir.path()), true, true, OcrModelState::Ok, Ok(()));
        assert_eq!(calls, 1);
        assert_eq!(report.status, OcrStatus::Ready);
        assert_eq!(report.profile, "ppocrv6s-1");
        assert_eq!(report.models.len(), 3);
        assert_eq!(report.kind_trial, OcrKindTrial::Ok);
        assert_eq!(codes_of(&findings), [codes::OCR_STATUS]);
        assert!(findings[0].message.contains("ppocrv6s-1"), "{findings:?}");
    }

    #[test]
    fn prs_009_doctor_missing_model_fix_suggests_ocr_pending() {
        let dir = tempfile::tempdir().expect("临时目录");
        let (findings, _, _) = run(Some(dir.path()), true, true, OcrModelState::Missing, Ok(()));
        let finding = findings
            .iter()
            .find(|finding| finding.code == codes::OCR_MODEL_MISSING)
            .expect("缺模型时应报告 OCR_MODEL_MISSING");
        let fix = finding.fix.as_deref().expect("缺模型时应给出修复建议");
        assert!(fix.contains("clairmap parse run --ocr-pending"));
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_doctor_warns_about_missing_or_mismatched_models_only_when_enabled() {
        let dir = tempfile::tempdir().expect("临时目录");
        let (findings, report, _) =
            run(Some(dir.path()), true, true, OcrModelState::Missing, Ok(()));
        assert_eq!(report.status, OcrStatus::ModelsUnavailable);
        assert_eq!(
            codes_of(&findings),
            [codes::OCR_MODEL_MISSING, codes::OCR_STATUS]
        );
        assert_eq!(findings[0].level, FindingLevel::Warning);
        assert!(findings[0].fix.is_some());
        let (findings, _, _) = run(
            Some(dir.path()),
            true,
            true,
            OcrModelState::Mismatch,
            Ok(()),
        );
        assert_eq!(
            codes_of(&findings),
            [codes::OCR_MODEL_MISMATCH, codes::OCR_STATUS]
        );
        // 关掉 OCR：模型的问题不报，image 种类照样试
        let (findings, report, calls) = run(
            Some(dir.path()),
            false,
            true,
            OcrModelState::Missing,
            Ok(()),
        );
        assert_eq!(calls, 1);
        assert_eq!(report.status, OcrStatus::Disabled);
        assert_eq!(codes_of(&findings), [codes::OCR_STATUS]);
        assert!(
            findings[0]
                .fix
                .as_deref()
                .unwrap()
                .contains("ocr.enabled true")
        );
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_doctor_reports_image_kind_failure_but_not_twice_with_the_sandbox() {
        let dir = tempfile::tempdir().expect("临时目录");
        let (findings, report, _) = run(
            Some(dir.path()),
            true,
            true,
            OcrModelState::Ok,
            Err(TrialError::WorkerFailed {
                self_check_code: None,
            }),
        );
        assert_eq!(report.status, OcrStatus::KindUnavailable);
        assert_eq!(
            codes_of(&findings),
            [codes::OCR_KIND_UNAVAILABLE, codes::OCR_STATUS]
        );
        assert_eq!(findings[0].level, FindingLevel::Error);
        // 沙箱的自检没有通过：不试 image 种类
        let (findings, report, calls) =
            run(Some(dir.path()), true, false, OcrModelState::Ok, Ok(()));
        assert_eq!(calls, 0);
        assert_eq!(report.kind_trial, OcrKindTrial::Skipped);
        assert_eq!(report.status, OcrStatus::Unknown);
        assert_eq!(codes_of(&findings), [codes::OCR_STATUS]);
        // 取不到程序目录
        let (_, report, calls) = run(None, true, true, OcrModelState::Ok, Ok(()));
        assert_eq!(calls, 0);
        assert!(report.models.is_empty());
        assert_eq!(report.status, OcrStatus::Unknown);
    }

    // REQ: PRS-009（ADR-0038 D89 第 3 点：`pdf` 种类的试启动失败报 PDF_KIND_UNAVAILABLE，不改图片 OCR 的状态；
    // 沙箱自检没过时不试）
    #[test]
    fn prs_009_doctor_reports_pdf_kind_failure_separately() {
        let dir = tempfile::tempdir().expect("临时目录");
        let failed = || {
            Err(TrialError::WorkerFailed {
                self_check_code: None,
            })
        };
        let (findings, report, _) = run_with_pdf(
            Some(dir.path()),
            true,
            true,
            OcrModelState::Ok,
            Ok(()),
            failed(),
        );
        assert_eq!(report.status, OcrStatus::Ready);
        assert_eq!(report.kind_trial, OcrKindTrial::Ok);
        assert_eq!(
            codes_of(&findings),
            [codes::PDF_KIND_UNAVAILABLE, codes::OCR_STATUS]
        );
        assert_eq!(findings[0].level, FindingLevel::Error);
        assert!(findings[0].message.contains("pdf"), "{findings:?}");
        // 两个种类都起不来：各报一条
        let (findings, _, _) = run_with_pdf(
            Some(dir.path()),
            true,
            true,
            OcrModelState::Ok,
            failed(),
            failed(),
        );
        assert_eq!(
            codes_of(&findings),
            [
                codes::OCR_KIND_UNAVAILABLE,
                codes::PDF_KIND_UNAVAILABLE,
                codes::OCR_STATUS
            ]
        );
        // 找不到 worker、沙箱自检没过：不报
        for (sandbox_ok, pdf) in [(true, Err(TrialError::WorkerMissing)), (false, failed())] {
            let (findings, _, _) = run_with_pdf(
                Some(dir.path()),
                true,
                sandbox_ok,
                OcrModelState::Ok,
                Ok(()),
                pdf,
            );
            assert!(
                !codes_of(&findings).contains(&codes::PDF_KIND_UNAVAILABLE),
                "{findings:?}"
            );
        }
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_model_state_checks_presence_and_hash() {
        let dir = tempfile::tempdir().expect("临时目录");
        let fake = ModelFile {
            role: "det",
            file: "m.onnx",
            // SHA-256("abc")
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        assert_eq!(model_state(dir.path(), &fake), OcrModelState::Missing);
        std::fs::write(dir.path().join("m.onnx"), b"abd").unwrap();
        assert_eq!(model_state(dir.path(), &fake), OcrModelState::Mismatch);
        std::fs::write(dir.path().join("m.onnx"), b"abc").unwrap();
        assert_eq!(model_state(dir.path(), &fake), OcrModelState::Ok);
        std::fs::create_dir(dir.path().join("d.onnx")).unwrap();
        let as_dir = ModelFile {
            file: "d.onnx",
            ..fake
        };
        assert_eq!(model_state(dir.path(), &as_dir), OcrModelState::Missing);
    }
}
