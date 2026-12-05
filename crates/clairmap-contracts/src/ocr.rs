//! 本地 OCR 的模型清单（ADR-0037 D73 第 2、4 点）：worker 预加载时核对、`doctor` 检查、xtask 准备模型都用这一张表。
//!
//! 三份模型取自 RapidOCR 3.10.0 的 wheel（Apache-2.0），放在运行时目录（`runtime` 子目录）的 [`MODEL_DIR`] 里；
//! 下载地址与 wheel 的哈希在 xtask 的 `ocr_models.rs`（那里有测试核对它与本表一致）。

/// 模型所在的子目录（相对于运行时目录；worker 的工作目录就是运行时目录）。
pub const MODEL_DIR: &str = "ocr";

/// 一份模型：用途、文件名与 SHA-256（小写十六进制）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    /// 用途：`det`（文字检测）、`cls`（方向分类）、`rec`（文字识别）。
    pub role: &'static str,
    /// 文件名。
    pub file: &'static str,
    /// SHA-256（小写十六进制，64 个字符）。
    pub sha256: &'static str,
}

/// 三份模型，按检测、方向分类、识别的顺序。
pub const MODELS: [ModelFile; 3] = [
    ModelFile {
        role: "det",
        file: "PP-OCRv6_det_small.onnx",
        sha256: "090f04abcd9d9a7498bc4ebf677e4cb9bdce1fe4197ddb7e529f1ef44e1ff94f",
    },
    ModelFile {
        role: "cls",
        file: "ch_ppocr_mobile_v2.0_cls_mobile.onnx",
        sha256: "e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c",
    },
    ModelFile {
        role: "rec",
        file: "PP-OCRv6_rec_small.onnx",
        sha256: "6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884",
    },
];

/// OCR 配置标识（D73 第 4 点）：模型与预处理、后处理参数的版本。换模型或改 worker 里的任何 OCR 参数都要改标识；
/// 解析结果的 `ocr_profile` 记的就是它。
pub const PROFILE: &str = "ppocrv6s-1";

/// 模型文件的大小上限（读文件前先看长度；三份模型都在 25 MB 以内）。
pub const MAX_MODEL_BYTES: u64 = 64 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-009
    #[test]
    fn prs_009_model_table_is_well_formed() {
        assert_eq!(PROFILE, "ppocrv6s-1");
        let roles: Vec<&str> = MODELS.iter().map(|model| model.role).collect();
        assert_eq!(roles, ["det", "cls", "rec"]);
        for model in MODELS {
            assert_eq!(model.sha256.len(), 64, "{model:?}");
            assert!(
                model
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{model:?}"
            );
            assert!(model.file.ends_with(".onnx"), "{model:?}");
        }
    }
}
