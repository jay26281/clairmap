//! 形似摘要的校验和与标识符被当成口令哈希或密钥 → [`NoiseVerdict::Suppress``
//! （ADR-0039 D98 第 2 点“形似哈希”；无格式密钥在日志上的误中，裁决 V15）。
//!
//! 没有格式前缀的秘密规则（40 / 32 / 30 / 20 位的字母数字）与带上下文词的摘要规则（`cred.hash-*-context`）只看长度与
//! 字符集：日志里的校验和、镜像摘要、会话与请求标识只要出现在“password”“AKIA”“华为云”这类词附近就会被命中。判据：
//!
//! - **标识符的标签**紧挨在值之前：`session=`、`trace_id:`、`instance`、`image`、`container`、`req`、`serial`、`SN:`、
//!   `X-Request-Id`，或任何以 `id` / `Id` / `ID` 结尾的键名（`instance_id`、`requestId`、`build-id`）——标签里含
//!   `key` / `secret` / `token` / `password` / `pass` 的不算（`AWS_ACCESS_KEY_ID` 就是要抽的访问密钥）；
//! - **摘要的记法**：紧挨在十六进制值之前的是算法名或校验和用词（`sha256:`、`md5=`、`sha1-`、`checksum`、`digest`、
//!   `integrity`、`signature`、`hmac`、`etag`、`Content-MD5`、`sha256sum`），且这一行里没有口令语境
//!   （“用户表 md5 值 …”“密码的 sha256 …”仍是口令哈希）；更前面还有一个算法名或校验和用词时（`checksum md5=…`），
//!   行里有口令语境词也是校验和（“口令迁移报告的 checksum md5=…”）；
//! - **校验和清单行**：值在行首，后面是两个空格或“星号空格”再加文件名（`sha256sum` 的输出）。
//!
//! 表格里的哈希值单独成块、同一行里没有算法名时（`certutil -hashfile` 的输出、校验和表），这里看不到上一行，压不掉。

use clairmap_contracts::ontology::EntityType;

use super::hash_like_commit::is_secret_type;
use super::tables::{DIGEST_LABELS, HASH_WORDS, HASH_WORDS_CJK, ID_LABELS, PASSWORD_WORDS};
use super::util::{
    count_word, ends_with_label, first_occurrence, has_word, is_hex, is_uuid, tail, trim_gap,
};
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static HASH_LIKE_IDENTIFIER: HashLikeIdentifier = HashLikeIdentifier;

pub(crate) const NAME: &str = "hash_like_identifier";

/// 标签里带这些片段的是秘密或密钥本身的名字，不按标识符处理。
const SECRET_MARKERS: [&str; 9] = [
    "credential",
    "key",
    "pass",
    "pwd",
    "secret",
    "sig",
    "token",
    "密码",
    "口令",
];

pub(crate) struct HashLikeIdentifier;

/// 证书或签名的指纹标签，可来自键路径或值之前的行内字段。
pub(crate) fn is_signing_fingerprint_label(label: &str) -> bool {
    let label = trim_gap(tail(label, 96));
    let label = label
        .rsplit([';', '；', ',', '，', '='])
        .next()
        .unwrap_or(label);
    let words = || {
        label
            .rsplit(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
    };
    let last_is_fingerprint = label.ends_with("指纹")
        || words()
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("fingerprint"));
    let ends_with_algorithm = ends_with_label(label, &["sha256", "sha-256"]).is_some();
    let has_fingerprint = last_is_fingerprint
        || ends_with_algorithm
            && (label.contains("指纹")
                || words().any(|word| word.eq_ignore_ascii_case("fingerprint")));
    has_fingerprint
        && (label.contains("证书")
            || label.contains("签名")
            || words().any(|word| {
                ["cert", "certificate", "signer", "signature", "signing"]
                    .iter()
                    .any(|marker| word.eq_ignore_ascii_case(marker))
            }))
        && !has_word(label, PASSWORD_WORDS)
}

impl NoiseFilter for HashLikeIdentifier {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !is_secret_type(ctx.entity_type) {
            return NoiseVerdict::Keep;
        }
        let value = ctx.value;
        // Cookie 请求头 / Set-Cookie 响应头的值整段就是会话凭据（`Cookie: session=…; theme=light`）：里面的 `session=`、
        // `sid=` 是 Cookie 名，不是标识符的标签。
        if cookie_header_before(first_occurrence(ctx.line, value).before) {
            return NoiseVerdict::Keep;
        }
        // 规则把 `job_id=…`、`trace_id:…`、`sha256:…` 这样的整段记号抽成了值：等号或冒号左边是标识符的标签或算法名。
        if let Some((head, _)) = value.split_once(['=', ':'])
            && !head.is_empty()
            && (id_label_before(head) || ends_with_label(trim_gap(head), DIGEST_LABELS).is_some())
        {
            return suppress(NAME);
        }
        let hex_like = value.len() >= 28 && value.len() <= 128 && is_hex(value);
        let unformatted =
            value.len() >= 20 && value.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if !(hex_like || is_uuid(value) || unformatted) {
            return NoiseVerdict::Keep;
        }
        let at = first_occurrence(ctx.line, value);
        if id_label_before(at.before) {
            return suppress(NAME);
        }
        if hex_like
            && (ends_with_label(tail(at.before, 64), DIGEST_LABELS).is_some()
                || checksum_list_line(at.before, at.after))
            && (!has_word(ctx.line, PASSWORD_WORDS) || digest_words(at.before) >= 2)
        {
            return suppress(NAME);
        }
        // 口令哈希被“中文口令语境附近的强口令”规则又抽成一次凭据（`NTLM 口令哈希: <32 位十六进制>`）：
        // 紧挨着的标签说的是哈希，它由口令哈希的规则产出，凭据这一份是重复。
        if ctx.entity_type == EntityType::Credential && hex_like && hash_label(at.before) {
            return suppress(NAME);
        }
        NoiseVerdict::Keep
    }
}

/// 紧挨在值之前的是 `Cookie:` 或 `Set-Cookie:` 头（大小写不敏感）。
fn cookie_header_before(before: &str) -> bool {
    let text = trim_gap(tail(before, 32)).to_ascii_lowercase();
    text.strip_suffix("cookie").is_some_and(|head| {
        !head
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// 紧挨在值之前的词说的是哈希（`口令哈希: `、`密码的 MD5 为 `、`password digest = `）。
fn hash_label(before: &str) -> bool {
    let text = trim_gap(tail(before, 48));
    HASH_WORDS_CJK.iter().any(|word| text.contains(*word))
        || HASH_WORDS
            .iter()
            .any(|word| ends_with_label(text, std::slice::from_ref(word)).is_some())
}

/// 值之前 96 字节里算法名与校验和用词出现的次数（含紧挨着值的那个）。
fn digest_words(before: &str) -> usize {
    let window = tail(before, 96);
    DIGEST_LABELS
        .iter()
        .map(|label| count_word(window, label))
        .sum()
}

/// 紧挨在值之前的记号是标识符的标签。
fn id_label_before(before: &str) -> bool {
    let text = trim_gap(tail(before, 96));
    let token_start = text
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let token = &text[token_start..];
    // 带序号的标签（`instance-0:`、`worker_1`）去掉末尾的序号再看
    let token = match token
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_digit())
        .count()
    {
        0 => token,
        digits => token[..token.len() - digits].trim_end_matches(['_', '-', '.']),
    };
    let lower = token.to_ascii_lowercase();
    if SECRET_MARKERS.iter().any(|marker| lower.contains(marker)) {
        return false;
    }
    if lower == "id" {
        return true;
    }
    let base = lower.strip_suffix("id").map_or(lower.as_str(), |base| {
        base.trim_end_matches(['_', '-', '.'])
    });
    ID_LABELS.contains(&base) || ID_LABELS.contains(&lower.as_str())
}

/// 值在行首，后面是“两个空格或星号加空格”再接文件的路径（带扩展名或路径分隔符）：`sha256sum`、`md5sum` 的输出。
fn checksum_list_line(before: &str, after: &str) -> bool {
    if !before.trim().is_empty() || !(after.starts_with("  ") || after.starts_with(" *")) {
        return false;
    }
    let name = after.trim_start();
    let end = name
        .find(|c: char| c.is_whitespace() || c == '\r' || c == '\n')
        .unwrap_or(name.len());
    name[..end].contains(['.', '/', '\\'])
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::ontology::EntityType;

    use super::*;

    const HEX32: &str = "3f2a9c1d8e4b6a7f8c9d0e1f2a3b4c5d";
    const HEX64: &str = "3b7e9f2a4c6d8e1f3a5b7c9d2e4f6a8b0c1d3e5f7a9b1c3d5e7f9a1b3c5d7e9f";

    fn judge(entity_type: EntityType, value: &str, line: &str) -> NoiseVerdict {
        HASH_LIKE_IDENTIFIER.judge(&NoiseContext {
            occurrence: None,
            entity_type,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn hash_like_identifier_keeps_cookie_header_values() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                EntityType::Credential,
                "session=abc123def456; theme=light",
                "curl -H \"Cookie: session=abc123def456; theme=light\""
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                &format!("session={HEX32}"),
                &format!("Set-Cookie: session={HEX32}; Path=/")
            ),
            NoiseVerdict::Keep
        );
        // 不在 Cookie 头里的 `session=` 仍是标识符的标签；`my_cookie:` 这样的键名不是 Cookie 头。
        assert_eq!(
            judge(
                EntityType::Credential,
                &format!("session={HEX32}"),
                &format!("job finished session={HEX32}")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                &format!("session={HEX32}"),
                &format!("my_cookie: session={HEX32}")
            ),
            NoiseVerdict::Suppress
        );
    }

    #[test]
    fn hash_like_identifier_labels_and_notation() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX32,
                &format!("password policy updated for admin; session={HEX32}")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX32,
                &format!("重置 password 后 trace_id: {HEX32}")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX64,
                &format!("image digest sha256:{HEX64} pulled")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX32,
                &format!("md5={HEX32} etag")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX64,
                &format!("{HEX64}  trade-gateway-2.3.1.4.jar")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                "9e107d9d372bb6826bd81d3542a419d6",
                "旧版沙箱用户表 NTLM 口令哈希: 9e107d9d372bb6826bd81d3542a419d6"
            ),
            NoiseVerdict::Suppress,
            "标明是口令哈希的十六进制值不再作为凭据重复产出"
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                "job_id=7W3X5WS0V55Z43MRZP4P",
                "AccessKeyId is excluded from normal logging; job_id=7W3X5WS0V55Z43MRZP4P"
            ),
            NoiseVerdict::Suppress,
            "整段记号：等号左边是标识符的标签"
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                "sha256:4394df8931f17ba7e88aebe1bc4d9b5cfafc2302",
                "Pushed 2.3.1.4-1043: digest: sha256:4394df8931f17ba7e88aebe1bc4d9b5cfafc2302"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                "210235A7XJ0000123456",
                "厂商 Huawei 交换机 SN: 210235A7XJ0000123456 已入库"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                "bDO0tdDFPu2OOjUz597TYG1TRtznn2",
                "aliyun 请求 requestId=bDO0tdDFPu2OOjUz597TYG1TRtznn2"
            ),
            NoiseVerdict::Suppress
        );
        // 更前面还有一个校验和用词：行里有口令语境词也是校验和
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX32,
                &format!("password migration report checksum md5={HEX32}")
            ),
            NoiseVerdict::Suppress
        );
        // 真正的口令哈希与密钥不压
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                "9e107d9d372bb6826bd81d3542a419d6",
                "用户表 md5 值 9e107d9d372bb6826bd81d3542a419d6"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                "9e107d9d372bb6826bd81d3542a419d6",
                "重置后的密码 md5=9e107d9d372bb6826bd81d3542a419d6"
            ),
            NoiseVerdict::Keep,
            "口令语境里紧挨着的算法名是口令哈希"
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                "08874A593C088C0A401F4410B2AAE074",
                "口令哈希 08874A593C088C0A401F4410B2AAE074 已泄露"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
                "AWS SecretAccessKey wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY 已轮换"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::AccessKey,
                "AKIAIOSFODNN7EXAMPLE",
                "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Credential,
                "HQ8emEeJ0Xf5VS5hBgtEzCyUlb1bjKbd",
                "腾讯云 SecretKey HQ8emEeJ0Xf5VS5hBgtEzCyUlb1bjKbd"
            ),
            NoiseVerdict::Keep
        );
    }

    #[test]
    fn hash_like_identifier_checksum_lines_and_sequences() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX32,
                &format!("{HEX32}  /opt/oms/bin/oms-server")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX32,
                &format!("severity=Warning probableCause=12 sequence={HEX32} upsert=1")
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::PasswordHash,
                HEX32,
                &format!("{HEX32}  没有路径分隔符的文件名")
            ),
            NoiseVerdict::Keep,
            "校验和清单行的文件名要带路径或扩展名"
        );
    }
}
