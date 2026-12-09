//! worker 种类的行为（规范第 7.1 节）。正式种类有 `selfcheck`（行为在 [`crate::session::run_selfcheck`]）、`text`
//! （切片 4，ADR-0035 D51：[`text`]）、`container`（切片 5，ADR-0036 D60：[`container`]）、`image`（切片 6，ADR-0037 D71：[`image`]）、`pdf`（切片 7，ADR-0038 D81 第 2 点：[`pdf`]）与 `yara`（切片 8，ADR-0039 D92：[`yara`]，YARA 分类，不产出 IR），以后的生产种类随各自的切片登记。
//! 测试种类只在 `test-kinds` 特性下存在。

pub(crate) mod container;
pub(crate) mod image;
pub(crate) mod pdf;
pub(crate) mod text;
pub(crate) mod yara;

#[cfg(feature = "test-kinds")]
pub(crate) mod test;
