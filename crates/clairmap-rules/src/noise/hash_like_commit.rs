//! git 上下文里的 40 位十六进制与 UUID 被当成口令哈希或密钥 → [`NoiseVerdict::Suppress`]
//! （ADR-0039 D98 第 2 点；无格式密钥在日志上的误中，裁决 V15）。
//!
//! 提交号与 40 位的秘密（AWS SecretAccessKey 的形态、`cred.secret-aws`）、40 位的 SHA-1 口令哈希形态相同；
//! 仓库、投递、合并请求的 UUID 与 32 位的秘密形态相近。行里（值的前后各一段窗口内）有 git 的语境词
//! （`commit`、`git`、`HEAD`、`rev`、`branch`、`merge`、`checkout`、`tag`…，中文的“提交”“合并请求”“分支”且行里没有
//! 口令语境词）时，这种形态的值是提交号或标识，不是秘密。

use clairmap_contracts::ontology::EntityType;

use super::tables::{GIT_WORDS, GIT_WORDS_CJK, PASSWORD_WORDS};
use super::util::{has_word, head, is_hex, is_uuid, tail};
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static HASH_LIKE_COMMIT: HashLikeCommit = HashLikeCommit;

pub(crate) const NAME: &str = "hash_like_commit";

/// git 语境词的查找窗口：值之前 192 字节、之后 64 字节（同一行内）。
const BEFORE: usize = 192;
const AFTER: usize = 64;

pub(crate) struct HashLikeCommit;

impl NoiseFilter for HashLikeCommit {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !is_secret_type(ctx.entity_type) {
            return NoiseVerdict::Keep;
        }
        let value = ctx.value;
        if !(value.len() == 40 && is_hex(value) || is_uuid(value)) {
            return NoiseVerdict::Keep;
        }
        let cjk_git = !has_word(ctx.line, PASSWORD_WORDS)
            && GIT_WORDS_CJK.iter().any(|word| ctx.line.contains(word));
        let git_context = cjk_git
            || ctx.any_occurrence(value, |at| {
                has_word(tail(at.before, BEFORE), GIT_WORDS)
                    || has_word(head(at.after, AFTER), GIT_WORDS)
            });
        if git_context {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 过滤器只看的类型：口令哈希、凭据、访问密钥与私钥。
pub(crate) fn is_secret_type(entity_type: EntityType) -> bool {
    matches!(
        entity_type,
        EntityType::PasswordHash
            | EntityType::Credential
            | EntityType::AccessKey
            | EntityType::PrivateKey
    )
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    const COMMIT: &str = "9f3c1a7b2d4e6f8a0b1c2d3e4f5061728394a5b6";

    fn judge(entity_type: EntityType, value: &str, line: &str) -> NoiseVerdict {
        HASH_LIKE_COMMIT.judge(&NoiseContext {
            occurrence: None,
            entity_type,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn hash_like_commit_contexts() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                EntityType::Credential,
                COMMIT,
                &format!("Checking out Revision {COMMIT} (refs/remotes/origin/master)")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                COMMIT,
                &format!("commit {COMMIT}"),
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                COMMIT,
                &format!("SecretAccessKey 已脱敏；git rev-parse HEAD = {COMMIT}")
            ),
            NoiseVerdict::Suppress
        );
        // 没有 git 语境的不压
        assert_eq!(
            judge(
                EntityType::Credential,
                COMMIT,
                "AWS SecretAccessKey wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY 已轮换"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                "a3bb45591f33360776e569bd65c3f2bf5915057e",
                "口令哈希 a3bb45591f33360776e569bd65c3f2bf5915057e 已泄露"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Domain, COMMIT, &format!("commit {COMMIT}")),
            NoiseVerdict::Keep
        );
    }

    #[test]
    fn hash_like_commit_chinese_context() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                COMMIT,
                &format!("基线提交   {COMMIT}")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                COMMIT,
                &format!("分支 feature/refund-query 的最新提交 {COMMIT}")
            ),
            NoiseVerdict::Suppress
        );
        // 行里有口令语境时，中文的“提交”不算 git 语境
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                COMMIT,
                &format!("用户提交的密码的 sha1 值 {COMMIT}")
            ),
            NoiseVerdict::Keep
        );
    }
}
