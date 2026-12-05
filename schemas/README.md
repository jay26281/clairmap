# schemas

本目录的 JSON Schema（2020-12）由 `cargo xtask schema` 根据 `crates/clairmap-contracts` 中的类型生成，请勿手工修改。CI 用 `cargo xtask schema --check` 校验其与代码一致（ARC-006）。

- 文件名：`<契约名>.v<主版本>.schema.json`
- `$id`：`urn:clairmap:schema:<契约名>:v<主版本>`

首次安装 Rust 工具链后运行 `cargo xtask schema` 生成，并提交到仓库。
