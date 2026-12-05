//! 本地 OCR 模型的来源登记（ADR-0037 D73 第 2、4 点）：RapidOCR 3.10.0 的 wheel（Apache-2.0）的下载地址与 SHA-256。
//!
//! 三份模型的文件名与哈希在 `clairmap_contracts::ocr::MODELS`（worker 预加载、`doctor` 检查都用它）；
//! `.github/scripts/install-ocr-models.sh` 下载 wheel、核对、取出三份模型。下面的测试核对脚本与两处登记一致，
//! 改模型时三处一起改（还要改 `clairmap_contracts::ocr::PROFILE`）。

/// 模型所在 wheel 的下载地址与 SHA-256（登记在这里，由测试核对安装脚本；构建不下载任何东西）。
#[cfg(test)]
pub(crate) const WHEEL: (&str, &str) = (
    "https://files.pythonhosted.org/packages/59/07/203065283bba0c5e9c10af3602dc25ab3e59ee54dc2d1d22c8faeabf5ed8/rapidocr-3.10.0-py3-none-any.whl",
    "2fc34e26cd0f48514804a94f8832283039c7334076bff60768b1fed9ad068050",
);

/// wheel 里模型所在的目录。
#[cfg(test)]
pub(crate) const WHEEL_MODEL_DIR: &str = "rapidocr/models/";

/// 真模型测试读的环境变量：三份模型所在目录（worker 的识别样本测试与 Linux 沙箱的 image 种类用例）。
pub(crate) const MODELS_ENV: &str = "CLAIRMAP_OCR_MODELS";

/// 安装脚本（相对仓库根）。
pub(crate) const SCRIPT: &str = ".github/scripts/install-ocr-models.sh";

/// `cargo xtask ci` 在跑测试前调用：设了 [`MODELS_ENV`] 时核对目录里的三份模型（缺文件或哈希不符就失败，免得真模型
/// 测试报出难懂的错）；没设时打印一行说明真模型测试会跳过、怎么准备。
pub(crate) fn check_env() -> anyhow::Result<()> {
    let Some(dir) = std::env::var_os(MODELS_ENV) else {
        println!(
            "没有设置 {MODELS_ENV}：真模型的 OCR 测试跳过（运行 {SCRIPT} 准备模型；CI 的 Linux 任务会装）"
        );
        return Ok(());
    };
    let dir = std::path::PathBuf::from(dir);
    for model in clairmap_contracts::ocr::MODELS {
        let path = dir.join(model.file);
        let bytes = std::fs::read(&path).map_err(|error| {
            anyhow::anyhow!("{MODELS_ENV} 里缺模型 {}：{error}", path.display())
        })?;
        use sha2::Digest as _;
        let digest: String = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        anyhow::ensure!(
            digest == model.sha256,
            "{} 的 SHA-256 与登记的不一致（重新运行 {SCRIPT}）",
            path.display()
        );
    }
    println!("{MODELS_ENV} 里的三份 OCR 模型已核对：{}", dir.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("仓库根")
            .to_path_buf()
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_install_script_matches_registered_models() {
        let script = std::fs::read_to_string(root().join(SCRIPT)).expect("读取安装脚本");
        let (url, sha256) = WHEEL;
        assert!(url.starts_with("https://files.pythonhosted.org/"));
        assert!(url.contains("rapidocr-3.10.0-"), "{url}");
        assert!(
            script.contains(&format!("wheel_url={url}")),
            "脚本的 wheel 地址与登记的不一致"
        );
        assert!(
            script.contains(&format!("wheel_sha256={sha256}")),
            "脚本的 wheel SHA-256 与登记的不一致"
        );
        assert!(script.contains(WHEEL_MODEL_DIR));
        assert!(script.contains("sha256sum -c -"));
        assert!(script.contains(MODELS_ENV));
        // 三份模型的文件名与哈希逐个对上契约里的表，顺序也一致
        let mut last = 0;
        for model in clairmap_contracts::ocr::MODELS {
            let line = format!("\"{} {}\"", model.file, model.sha256);
            let at = script
                .find(&line)
                .unwrap_or_else(|| panic!("脚本里缺 {line}"));
            assert!(at > last, "脚本里模型的顺序应与契约一致：{line}");
            last = at;
        }
        // 只取模型、不运行 wheel 里的代码
        for forbidden in ["pip install", "python3 ", "python -"] {
            assert!(!script.contains(forbidden), "安装脚本不应含 {forbidden}");
        }
    }
}
