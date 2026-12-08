# UTS-46 官方测试向量

`IdnaTestV2.txt` 原样取自 `idna` 1.1.0 源码包的 `tests/` 目录（与 Unicode 发布的
`Public/idna/16.0.0/IdnaTestV2.txt` 是同一份文件）：Unicode 16.0.0，文件头标注的日期是 2024-07-03。
SHA-256：`ffcf59f6e97d765caa5ac8315e9511ba3b42955a554cbc431e4c016f20d25ca9`。

许可是 Unicode 数据许可（`<https://www.unicode.org/license.txt>`，© Unicode®, Inc.）；
文件头的版权与许可声明原样保留，文件内容不做任何修改。

`tests/uts46.rs` 按 ontology.md 2.2 的域名处理选项跑其中的 `toAsciiN` 列。升级 `idna` 时
如果新源码包里的文件有变化，一并替换本文件与测试注释里的行数。
