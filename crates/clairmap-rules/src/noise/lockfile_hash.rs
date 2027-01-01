//! 依赖锁文件里的完整性哈希被当成密钥或口令哈希 → [`NoiseVerdict::Suppress`]（EXT-008）。
//!
//! 来源：detect-secrets（Apache-2.0）`detect_secrets/filters/heuristic.py` 的 `is_lock_file`（按文件名整文件跳过
//! `package-lock.json`、`yarn.lock`、`go.sum`、`Cargo.lock`…）；按本仓库写法改写，不照搬代码。
//!
//! 过滤器看不到文件名（[`NoiseContext`] 只有类型、值、行与块的种类），改按这些文件里哈希的行内写法判：
//!
//! - **SRI 完整性串**（npm、yarn、pnpm、Nix）：值是 `sha1-` / `sha256-` / `sha384-` / `sha512-` 加 base64，或紧挨在值之前
//!   的就是这个前缀（`"integrity": "sha512-…"`、`resolution: {integrity: sha512-…}`）；
//! - **go.sum**：值以 `h1:` 起头，或紧挨在值之前的是 `h1:`，且这一行是“模块 版本 h1:…”的写法；
//! - **yarn.lock 的 `resolved`**：值紧跟在下载地址的 `#` 之后（`resolved "https://…/x-1.0.0.tgz#<sha1>"`）。
//!
//! 十六进制的 `checksum = "…"`（Cargo.lock）、`--hash=sha256:…`（pip）、`sha256:…` 由 [`super::hash_like_identifier`]
//! 的摘要记法处理，这里不重复。只看凭据、访问密钥与口令哈希。

use super::hash_like_commit::is_secret_type;
use super::util::{ends_with_ignore_case, tail};
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static LOCKFILE_HASH: LockfileHash = LockfileHash;

pub(crate) const NAME: &str = "lockfile_hash";

const SRI_PREFIXES: [&str; 4] = ["sha1-", "sha256-", "sha384-", "sha512-"];

/// 值之前看的窗口（字节）：只比较前缀与 `.tgz#` 一类的收尾，不必看整行。
const BEFORE_WINDOW: usize = 64;

pub(crate) struct LockfileHash;

impl NoiseFilter for LockfileHash {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !is_secret_type(ctx.entity_type) {
            return NoiseVerdict::Keep;
        }
        let value = ctx.value.trim();
        if value.len() < 16 {
            return NoiseVerdict::Keep;
        }
        let lower = value.to_ascii_lowercase();
        let sri_value = SRI_PREFIXES
            .iter()
            .any(|prefix| lower.starts_with(prefix) && is_base64(&value[prefix.len()..]));
        let go_sum_value = lower.starts_with("h1:") && is_go_sum_line(ctx.line);
        let in_context = ctx.any_occurrence(value, |occurrence| {
            let before = tail(occurrence.before, BEFORE_WINDOW);
            (SRI_PREFIXES
                .iter()
                .any(|prefix| ends_with_ignore_case(before, prefix))
                && is_base64(value))
                || (ends_with_ignore_case(before, "h1:") && is_go_sum_line(ctx.line))
                || ((ends_with_ignore_case(before, ".tgz#")
                    || ends_with_ignore_case(before, ".tar.gz#"))
                    && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        });
        if sri_value || go_sum_value || in_context {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 标准 base64 字符（含收尾的 `=`）。
fn is_base64(text: &str) -> bool {
    text.len() >= 16
        && text
            .trim_end_matches('=')
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
}

/// go.sum 的行：`<模块> v<版本>[/go.mod] h1:<base64>`。
fn is_go_sum_line(line: &str) -> bool {
    let mut fields = line.split_whitespace();
    let (Some(module), Some(version), Some(hash), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return false;
    };
    module.contains('/') && version.starts_with('v') && hash.starts_with("h1:")
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::ontology::EntityType;

    use super::*;

    fn judge(entity_type: EntityType, value: &str, line: &str) -> NoiseVerdict {
        LOCKFILE_HASH.judge(&NoiseContext {
            occurrence: None,
            entity_type,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn ext_008_lockfile_hash_suppresses_integrity_strings() {
        // REQ: EXT-008
        let sri = "Q8xYz2Lm4Nn6Pp8Rr0Tt2Vv4Xx6Zz8Bb0Dd2Ff4Hh6Jj8Ll0Nn2Pp4Rr6Tt8Vv0Xx2Zz4Bb6Dd8Ff0Hh2Jj4Ll6Nn8Pp0==";
        let line = format!("      \"integrity\": \"sha512-{sri}\",");
        assert_eq!(
            judge(EntityType::Credential, sri, &line),
            NoiseVerdict::Suppress
        );
        let full = format!("sha512-{sri}");
        assert_eq!(
            judge(EntityType::AccessKey, &full, &line),
            NoiseVerdict::Suppress
        );
        let go = "h1:Zq3mR8xT5pL2wN9cV6bK1sD4fH7jG0aBcDeFgHiJkLm=";
        let go_line = format!("example.test/demo/module v1.2.3 {go}");
        assert_eq!(
            judge(EntityType::Credential, go, &go_line),
            NoiseVerdict::Suppress
        );
        let yarn = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
        let yarn_line =
            format!("  resolved \"https://registry.example.test/demo/-/demo-1.0.0.tgz#{yarn}\"");
        assert_eq!(
            judge(EntityType::PasswordHash, yarn, &yarn_line),
            NoiseVerdict::Suppress
        );
    }

    #[test]
    fn ext_008_lockfile_hash_keeps_secrets() {
        // REQ: EXT-008
        let secret = "bMO7vGVIDQaG46HJ1Q6thFDcOerXBg3MRr8PCrTP";
        assert_eq!(
            judge(
                EntityType::Credential,
                secret,
                &format!("aws_secret_access_key = {secret}")
            ),
            NoiseVerdict::Keep
        );
        // `h1:` 起头但不是 go.sum 的行
        assert_eq!(
            judge(
                EntityType::Credential,
                "h1:Zq3mR8xT5pL2wN9cV6bK1sD4",
                "token = h1:Zq3mR8xT5pL2wN9cV6bK1sD4"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Url, "sha512-Q8xYz2Lm4Nn6Pp8Rr0Tt", "x"),
            NoiseVerdict::Keep
        );
        // `#` 紧挨的不是 `.tgz` / `.tar.gz`：行里别处有 `.tgz#` 也不算
        let hex = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
        assert_eq!(
            judge(
                EntityType::Credential,
                hex,
                &format!("see demo-1.0.0.tgz#abc, token #{hex}")
            ),
            NoiseVerdict::Keep
        );
    }

    #[test]
    fn ext_008_lockfile_hash_edge_inputs() {
        // REQ: EXT-008
        for (value, line) in [
            ("", ""),
            ("a", "sha512-a"),
            (
                "口令口令口令口令口令口令",
                "integrity: sha512-口令口令口令口令口令口令",
            ),
        ] {
            assert_eq!(
                judge(EntityType::Credential, value, line),
                NoiseVerdict::Keep,
                "{line}"
            );
        }
    }
}
