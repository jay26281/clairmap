//! 规范化规则的单元与边界测试（EXT-007、ERS-010）。

use clairmap_contracts::ontology::EntityType;
use clairmap_rules::canon::{
    CanonError, CanonInput, Scope, canonical, host_key, is_frozen, normalize_path, site_key,
};

fn canon(entity: EntityType, raw: &str) -> Result<String, CanonError> {
    canonical(
        entity,
        &CanonInput {
            raw,
            scope: Scope::NotScoped,
            worker_fingerprint: None,
        },
    )
}

fn canon_scoped(entity: EntityType, raw: &str, scope: Scope<'_>) -> Result<String, CanonError> {
    canonical(
        entity,
        &CanonInput {
            raw,
            scope,
            worker_fingerprint: None,
        },
    )
}

fn canon_fp(
    entity: EntityType,
    raw: &str,
    fingerprint: Option<&str>,
) -> Result<String, CanonError> {
    canonical(
        entity,
        &CanonInput {
            raw,
            scope: Scope::NotScoped,
            worker_fingerprint: fingerprint,
        },
    )
}

#[test]
fn ext_007_id_card_grouped_separators() {
    // 分组写法：数字之间的 ASCII 空格与横线在长度判断之前去掉（V14）。
    let cases: [(&str, &str); 9] = [
        ("110105 19491231 002X", "11010519491231002X"),
        ("110105-19491231-002X", "11010519491231002X"),
        ("110105 1949 1231 002X", "11010519491231002X"),
        ("110105-1949 1231-002x", "11010519491231002X"),
        (" 110105  19491231   002X ", "11010519491231002X"),
        ("--110105 19491231 002X--", "11010519491231002X"),
        ("110105--19491231--002X", "11010519491231002X"),
        ("110105 491231 002", "11010519491231002X"),
        (
            "１１０１０５ １９４９１２３１ ００２Ｘ",
            "11010519491231002X",
        ),
    ];
    for (raw, expected) in cases {
        assert_eq!(
            canon(EntityType::IdCard, raw),
            Ok(expected.into()),
            "{raw:?}"
        );
    }
    // 去掉之后仍然不合法的，或者夹着别的字符的。
    for raw in [
        "110105_19491231_002X",
        "110105.19491231.002X",
        "110105\t19491231\t002X",
        "１１０１０５－１９４９１２３１－００２Ｘ",
        "110105\u{3000}19491231\u{3000}002X",
        "110105 1949123 002X",
        "11010519491231 0021",
        "110105 19491331 002X",
        "- -",
        "110105 19491231 002X 1",
    ] {
        assert_eq!(
            canon(EntityType::IdCard, raw),
            Err(CanonError::Invalid),
            "{raw:?}"
        );
    }
    // 不带分隔符的写法与校验器不受影响。
    assert_eq!(
        canon(EntityType::IdCard, "11010519491231002x"),
        Ok("11010519491231002X".into())
    );
}

#[test]
fn ext_007_ipv6_rfc5952() {
    assert_eq!(
        canon(EntityType::Ip, "2001:DB8:0:0:0:0:0:1"),
        Ok("2001:db8::1".into())
    );
    assert_eq!(canon(EntityType::Ip, "0:0:0:0:0:0:0:1"), Ok("::1".into()));
    assert_eq!(canon(EntityType::Ip, "0:0:0:0:0:0:0:0"), Ok("::".into()));
    // 单个零字段不压缩（RFC 5952 第 4.2.2 条）。
    assert_eq!(
        canon(EntityType::Ip, "2001:db8:0:1:1:1:1:1"),
        Ok("2001:db8:0:1:1:1:1:1".into())
    );
    // 最长零串压缩；一样长时取最左边的。
    assert_eq!(
        canon(EntityType::Ip, "2001:db8:0:0:1:0:0:1"),
        Ok("2001:db8::1:0:0:1".into())
    );
    assert_eq!(
        canon(EntityType::Ip, "2001:0db8::0001"),
        Ok("2001:db8::1".into())
    );
    // zone 去掉。
    assert_eq!(canon(EntityType::Ip, "fe80::1%eth0"), Ok("fe80::1".into()));
}

#[test]
fn ext_007_ipv4_leading_zeros_and_mapped() {
    assert_eq!(
        canon(EntityType::Ip, "192.168.001.001"),
        Ok("192.168.1.1".into())
    );
    assert_eq!(
        canon(EntityType::Ip, "010.000.000.001"),
        Ok("10.0.0.1".into())
    );
    assert_eq!(
        canon(EntityType::Ip, "::ffff:192.0.2.1"),
        Ok("192.0.2.1".into())
    );
    assert_eq!(
        canon(EntityType::Ip, "::FFFF:198.51.100.7"),
        Ok("198.51.100.7".into())
    );
    assert_eq!(canon(EntityType::Ip, "256.0.0.1"), Err(CanonError::Invalid));
    assert_eq!(canon(EntityType::Ip, "1.2.3"), Err(CanonError::Invalid));
}

#[test]
fn ext_007_domain_idn_and_wildcard() {
    assert_eq!(
        canon(EntityType::Domain, "Example.COM."),
        Ok("example.com".into())
    );
    assert_eq!(
        canon(EntityType::Domain, "BÜCHER.Example."),
        Ok("xn--bcher-kva.example".into())
    );
    assert_eq!(
        canon(EntityType::Domain, "例え.jp"),
        Ok("xn--r8jz45g.jp".into())
    );
    assert_eq!(
        canon(EntityType::Domain, "*.例え.jp"),
        Ok("*.xn--r8jz45g.jp".into())
    );
    assert_eq!(
        canon(EntityType::Domain, "*.Example.COM."),
        Ok("*.example.com".into())
    );
    assert_eq!(canon(EntityType::Domain, "a..b"), Err(CanonError::Invalid));
    assert_eq!(canon(EntityType::Domain, "."), Err(CanonError::Invalid));
}

#[test]
fn ext_007_url_default_port_userinfo_fragment_secret_query() {
    assert_eq!(
        canon(
            EntityType::Url,
            "HTTP://user:pass@Example.COM:80/a?token=SECRET#frag"
        ),
        Ok("http://example.com/a?token=*".into())
    );
    assert_eq!(
        canon(EntityType::Url, "https://example.com:443"),
        Ok("https://example.com/".into())
    );
    assert_eq!(
        canon(EntityType::Url, "http://example.com:8080/x"),
        Ok("http://example.com:8080/x".into())
    );
    assert_eq!(
        canon(EntityType::Url, "https://example.com/?api_key=x&q=1"),
        Ok("https://example.com/?api_key=*&q=1".into())
    );
    // 跟踪参数删掉，删光之后不带 `?`（ontology.md 2.2 的 url 行）。
    assert_eq!(
        canon(EntityType::Url, "https://example.com/?utm_source=x"),
        Ok("https://example.com/".into())
    );
    assert_eq!(
        canon(EntityType::Url, "https://example.com/a/./b/../c//"),
        Ok("https://example.com/a/c/".into())
    );
    assert_eq!(
        canon(EntityType::Url, "http://[2001:db8::1]:8080/x"),
        Ok("http://[2001:db8::1]:8080/x".into())
    );
    assert_eq!(
        canon(EntityType::Url, "jdbc:mysql://x/y"),
        Err(CanonError::Invalid)
    );
}

#[test]
fn ext_007_url_hash_starts_the_fragment_even_inside_userinfo() {
    // 按 WHATWG URL 的解析，`#` 一定是片段的起点，userinfo 里也不能出现没有转义的 `#`：
    // `https://user:pa#ss@example.com/` 的授权部分是 `user:pa`（主机 user、端口 pa），端口不是数字，整个值不合法；
    // 规范化不为此迁就（公开语料里口令含 `#` 的写法要在规则层处理，见 s8-b5 的报告）。写成 %23 的才是合法 URL。
    assert_eq!(
        canon(EntityType::Url, "https://user:pa#ss@example.com/"),
        Err(CanonError::Invalid)
    );
    assert_eq!(
        canon(EntityType::Url, "https://user:pa%23ss@example.com/"),
        Ok("https://example.com/".into())
    );
    // `#` 之后的部分整段是片段，不再看里面的 `@` 与 `/`。
    assert_eq!(
        canon(EntityType::Url, "https://example.com/a#ss@example.com/x"),
        Ok("https://example.com/a".into())
    );
    assert_eq!(
        canon(EntityType::Url, "https://example.com/?a=1#&utm_source=x"),
        Ok("https://example.com/?a=1".into())
    );
}

#[test]
fn ext_007_url_tracking_parameters_are_removed() {
    // 跟踪参数表（2.6）：utm_ 开头、spm、fbclid、gclid；键不分 ASCII 大小写（与秘密查询键同一口径），顺序不变。
    assert_eq!(
        canon(
            EntityType::Url,
            "https://example.com/p?utm_source=newsletter&id=42&utm_medium=email&fbclid=abc"
        ),
        Ok("https://example.com/p?id=42".into())
    );
    assert_eq!(
        canon(
            EntityType::Url,
            "https://example.com/p?UTM_Source=x&SPM=a&FbClId=b&gclid=c"
        ),
        Ok("https://example.com/p".into()),
        "全是跟踪参数时去掉 ?"
    );
    assert_eq!(
        canon(
            EntityType::Url,
            "https://example.com/p?token=T&spm=a&utm_id=b"
        ),
        Ok("https://example.com/p?token=*".into()),
        "跟踪参数与秘密查询键同时出现"
    );
    assert_eq!(
        canon(EntityType::Url, "https://example.com/p?utm_source=a#frag"),
        Ok("https://example.com/p".into())
    );
    assert_eq!(
        canon(
            EntityType::Url,
            "https://example.com/p?&&utm_source=a&&id=1&"
        ),
        Ok("https://example.com/p?id=1".into()),
        "空段照旧跳过"
    );
    assert_eq!(
        canon(EntityType::Url, "https://example.com/p?utm_source"),
        Ok("https://example.com/p".into()),
        "没有 = 的跟踪参数"
    );
    // 不是跟踪参数的相近写法保留。
    assert_eq!(
        canon(
            EntityType::Url,
            "https://example.com/p?utmsource=x&xutm_source=1&spmx=2"
        ),
        Ok("https://example.com/p?utmsource=x&xutm_source=1&spmx=2".into())
    );
    // 站点键只看协议、主机、端口与路径，不受影响。
    assert_eq!(
        site_key("https://example.com/p?utm_source=x"),
        Ok("example.com".into())
    );
}

#[test]
fn ext_007_domain_labels_with_edge_hyphens_are_invalid() {
    // 标签首尾是连字符的不是合法域名（V13 的收紧；UTS-46 的 CheckHyphens 仍为 false）。
    for raw in [
        "-bad-.example",
        "-example.com",
        "example-.com",
        "a.-b.c",
        "a.b-.c",
        "example.-",
        "-.example",
        "*.example-.com",
        "-例え.jp",
        "例え-.jp",
    ] {
        assert_eq!(
            canon(EntityType::Domain, raw),
            Err(CanonError::Invalid),
            "{raw:?}"
        );
    }
    // 中间的连字符、xn-- 标签、第 3、4 位是连字符的标签照常（后者是 CheckHyphens = false 的本意）。
    assert_eq!(
        canon(EntityType::Domain, "a-b.example"),
        Ok("a-b.example".into())
    );
    assert_eq!(
        canon(EntityType::Domain, "ab--cd.example"),
        Ok("ab--cd.example".into())
    );
    assert_eq!(
        canon(EntityType::Domain, "xn--bcher-kva.example"),
        Ok("xn--bcher-kva.example".into())
    );
    assert_eq!(
        canon(EntityType::Domain, "XN--R8JZ45G.JP"),
        Ok("xn--r8jz45g.jp".into())
    );
    // A 标签解码后仍以 xn-- 开头的（嵌套的 A 标签）不合法。
    assert_eq!(
        canon(EntityType::Domain, "xn--xn---epa.example"),
        Err(CanonError::Invalid)
    );
    assert_eq!(
        canon(EntityType::Domain, "xn--xn--a--gua.pt"),
        Err(CanonError::Invalid)
    );
    // 主机键、校验器与规范值是同一套规则。
    assert_eq!(host_key("-bad-.example"), Err(CanonError::Invalid));
    assert_eq!(host_key("xn--r8jz45g.jp"), Ok("xn--r8jz45g.jp".into()));
    assert!(
        !clairmap_rules::validate::check(
            &clairmap_contracts::rulepack::Validator::Domain,
            "-bad-.example"
        ),
        "校验器与规范值是同一套规则"
    );
    // 公开的 UTS-46 一步：选项同上，长度不在这里查。
    assert_eq!(
        clairmap_rules::canon::idna_to_ascii("-b.example"),
        Err(CanonError::Invalid)
    );
    assert_eq!(
        clairmap_rules::canon::idna_to_ascii("例え.jp"),
        Ok("xn--r8jz45g.jp".into())
    );
    assert_eq!(clairmap_rules::canon::idna_to_ascii(""), Ok(String::new()));
    assert_eq!(
        clairmap_rules::canon::idna_to_ascii(&format!("{}.x", "a".repeat(64))),
        Ok(format!("{}.x", "a".repeat(64))),
        "VerifyDnsLength = false：长度由 canonical_domain 查"
    );
}

#[test]
fn ext_007_phone_mainland_e164_short() {
    assert_eq!(
        canon(EntityType::Phone, "138 0013 8000"),
        Ok("+8613800138000".into())
    );
    assert_eq!(
        canon(EntityType::Phone, "+86 138-0013-8000"),
        Ok("+8613800138000".into())
    );
    assert_eq!(
        canon(EntityType::Phone, "0086 13800138000"),
        Ok("+8613800138000".into())
    );
    assert_eq!(
        canon(EntityType::Phone, "+1 202 555 0147"),
        Ok("+12025550147".into())
    );
    assert_eq!(canon(EntityType::Phone, "10086"), Ok("sc:10086".into()));
    // 大陆座机带区号：E.164。
    assert_eq!(
        canon(EntityType::Phone, "010-12345678"),
        Ok("+861012345678".into())
    );
    assert_eq!(
        canon(EntityType::Phone, "0571-88888888"),
        Ok("+8657188888888".into())
    );
    // 没有区号的座机定不了。
    assert_eq!(
        canon(EntityType::Phone, "88888888"),
        Err(CanonError::NotDeterministic)
    );
    // 分机不进规范值。
    assert_eq!(
        canon(EntityType::Phone, "13800138000 转 123"),
        Ok("+8613800138000".into())
    );
}

#[test]
fn ext_007_service_host_port_proto() {
    assert_eq!(
        canon_scoped(EntityType::Service, "8080", Scope::Known("Example.COM")),
        Ok("example.com:8080/tcp".into())
    );
    assert_eq!(
        canon_scoped(EntityType::Service, "53/udp", Scope::Known("192.0.2.53")),
        Ok("192.0.2.53:53/udp".into())
    );
    assert_eq!(
        canon_scoped(EntityType::Service, "443", Scope::Known("2001:db8::1")),
        Ok("[2001:db8::1]:443/tcp".into())
    );
    assert_eq!(
        canon_scoped(
            EntityType::Service,
            "22",
            Scope::UnknownInDocument("doc_scope_0001")
        ),
        Ok("?doc:doc_scope_0001#22/tcp".into())
    );
    assert_eq!(
        canon_scoped(EntityType::Service, "8080", Scope::NotScoped),
        Err(CanonError::Invalid)
    );
    assert_eq!(
        canon_scoped(EntityType::Service, "8080", Scope::Known("localhost")),
        Err(CanonError::Invalid)
    );
    assert_eq!(
        canon_scoped(EntityType::Service, "8080", Scope::Known("example.com")),
        Ok("example.com:8080/tcp".into())
    );
}

#[test]
fn ext_007_key_fingerprints_from_worker_or_needs_worker() {
    // 私钥与 PEM 公钥不在核心里解析，只用 worker 指纹。
    assert_eq!(
        canon_fp(EntityType::PrivateKey, "-----BEGIN PRIVATE KEY-----", None),
        Err(CanonError::NeedsWorker)
    );
    assert_eq!(
        canon_fp(
            EntityType::PrivateKey,
            "-----BEGIN PRIVATE KEY-----",
            Some("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=")
        ),
        Ok("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU".into())
    );
    assert_eq!(
        canon_fp(EntityType::PublicKey, "-----BEGIN PUBLIC KEY-----", None),
        Err(CanonError::NeedsWorker)
    );
    // PEM 公钥的 worker 指纹是裸的 64 位十六进制。
    assert_eq!(
        canon_fp(
            EntityType::PublicKey,
            "-----BEGIN PUBLIC KEY-----",
            Some("1386FB8FDD8F759555E310F33FA0360FD3EEC1C9455769A56F2BCD5FDAB81972")
        ),
        Ok("SHA256:E4b7j92PdZVV4xDzP6A2D9PuwclFV2mlbyvNX9q4GXI".into())
    );
    // SSH 单行公钥在核心里算指纹。
    assert_eq!(
        canon(
            EntityType::PublicKey,
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl user@example"
        ),
        Ok("SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU".into())
    );
    // 证书的 PEM 在核心里算 SHA-256（不做 ASN.1 解析）。
    assert_eq!(
        canon(
            EntityType::Certificate,
            "-----BEGIN CERTIFICATE-----\nMIIBszCCAVmgAwIBAgIUQ2VydGlmaWNhdGUgZm9yIHRlc3Rz\n-----END CERTIFICATE-----"
        ),
        Ok("sha256:1386fb8fdd8f759555e310f33fa0360fd3eec1c9455769a56f2bcd5fdab81972".into())
    );
}

#[test]
fn ext_007_output_never_contains_nul() {
    let cases: &[(EntityType, &str, Scope<'_>)] = &[
        (EntityType::Ip, "192.0.2.1", Scope::NotScoped),
        (EntityType::Domain, "example.com", Scope::NotScoped),
        (EntityType::Url, "https://example.com/a", Scope::NotScoped),
        (EntityType::Credential, "\"secret\"", Scope::NotScoped),
        (EntityType::Account, "admin", Scope::Known("example.com")),
        (
            EntityType::Service,
            "8080",
            Scope::UnknownInDocument("doc_scope_0001"),
        ),
        (
            EntityType::PublicKey,
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
            Scope::NotScoped,
        ),
    ];
    for (entity, raw, scope) in cases {
        let output = canonical(
            *entity,
            &CanonInput {
                raw,
                scope: *scope,
                worker_fingerprint: None,
            },
        )
        .unwrap_or_else(|error| panic!("{entity:?} 规范化失败：{error:?}"));
        assert!(!output.contains('\0'), "{entity:?} 的输出含 0x00");
    }
    // 输入含 `0x00` 一律拒绝，错误里也不回显值。
    for entity in [
        EntityType::Ip,
        EntityType::Credential,
        EntityType::ConnectionString,
    ] {
        assert_eq!(canon(entity, "a\0b"), Err(CanonError::ContainsNul));
    }
}

#[test]
fn ext_007_input_length_limit() {
    let at_limit = "a".repeat(16 * 1024);
    assert_ne!(
        canon(EntityType::Domain, &at_limit),
        Err(CanonError::TooLong),
        "恰好 16 KiB 不按超长拒绝"
    );
    let too_long = "a".repeat(16 * 1024 + 1);
    assert_eq!(
        canon(EntityType::Domain, &too_long),
        Err(CanonError::TooLong)
    );
}

#[test]
fn ext_007_canon_is_pure() {
    let cases: &[(EntityType, &str, Scope<'_>)] = &[
        (EntityType::Ip, "2001:DB8::1", Scope::NotScoped),
        (EntityType::Domain, "BÜCHER.example", Scope::NotScoped),
        (
            EntityType::Url,
            "https://Example.com:443/a/../b",
            Scope::NotScoped,
        ),
        (EntityType::Phone, "138 0013 8000", Scope::NotScoped),
        (
            EntityType::Account,
            "admin",
            Scope::UnknownInDocument("doc_scope_0001"),
        ),
        (
            EntityType::PrivateKey,
            "-----BEGIN PRIVATE KEY-----",
            Scope::NotScoped,
        ),
    ];
    let forward: Vec<_> = cases
        .iter()
        .map(|(entity, raw, scope)| {
            canonical(
                *entity,
                &CanonInput {
                    raw,
                    scope: *scope,
                    worker_fingerprint: Some("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="),
                },
            )
        })
        .collect();
    let mut backward: Vec<_> = cases
        .iter()
        .rev()
        .map(|(entity, raw, scope)| {
            canonical(
                *entity,
                &CanonInput {
                    raw,
                    scope: *scope,
                    worker_fingerprint: Some("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="),
                },
            )
        })
        .collect();
    backward.reverse();
    assert_eq!(forward, backward, "调用顺序不能影响结果");

    // 不同线程里的结果一致。
    let handles: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(|| {
                cases
                    .iter()
                    .map(|(entity, raw, scope)| {
                        canonical(
                            *entity,
                            &CanonInput {
                                raw,
                                scope: *scope,
                                worker_fingerprint: Some(
                                    "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=",
                                ),
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.join().expect("线程正常结束"), forward);
    }
}

#[test]
fn ers_010_scope_prefix_when_scope_unknown() {
    assert_eq!(
        canon_scoped(
            EntityType::Account,
            "admin",
            Scope::UnknownInDocument("doc_scope_0001")
        ),
        Ok("?doc:doc_scope_0001#admin".into())
    );
    assert_eq!(
        canon_scoped(
            EntityType::Service,
            "443",
            Scope::UnknownInDocument("doc_scope_0001")
        ),
        Ok("?doc:doc_scope_0001#443/tcp".into())
    );
    assert_eq!(
        canon_scoped(
            EntityType::WebPath,
            "/a/b",
            Scope::UnknownInDocument("doc_scope_0001")
        ),
        Ok("?doc:doc_scope_0001#/a/b".into())
    );
    assert_eq!(
        canon_scoped(
            EntityType::CloudResource,
            "aws:s3:example-bucket",
            Scope::UnknownInDocument("doc_scope_0001")
        ),
        Ok("?doc:doc_scope_0001#aws:s3:example-bucket".into())
    );
    // 已知作用域不加前缀。
    assert_eq!(
        canon_scoped(EntityType::Account, "admin", Scope::Known("example.com")),
        Ok("admin@example.com".into())
    );
}

#[test]
fn ers_010_scoped_type_without_scope_is_invalid() {
    for entity in [
        EntityType::Account,
        EntityType::Service,
        EntityType::WebPath,
        EntityType::FilePath,
        EntityType::FileShare,
        EntityType::UserGroup,
        EntityType::CloudResource,
    ] {
        assert_eq!(
            canon(entity, "x"),
            Err(CanonError::Invalid),
            "{entity:?} 缺作用域时应为 Invalid"
        );
    }
    // 还没有规范值规则的三个作用域类型在给了作用域时仍是 NotDeterministic。
    for entity in [
        EntityType::FilePath,
        EntityType::FileShare,
        EntityType::UserGroup,
    ] {
        assert_eq!(
            canon_scoped(entity, "x", Scope::Known("example.com")),
            Err(CanonError::NotDeterministic),
            "{entity:?}"
        );
    }
}

#[test]
fn ers_010_namespace_is_not_guessed() {
    // 反向域名包名与裸数字定不了平台：纯函数不替规则猜（rulings.md V9）。
    assert_eq!(
        canon(EntityType::AppId, "com.Example.App"),
        Err(CanonError::NotDeterministic)
    );
    assert_eq!(
        canon(EntityType::SocialAccount, "12345678"),
        Err(CanonError::NotDeterministic)
    );
    // 规则知道平台时拼好命名空间再调规范化。
    assert_eq!(
        canon(EntityType::AppId, "android:com.Example.App"),
        Ok("android:com.example.app".into())
    );
    assert_eq!(
        canon(EntityType::AppId, "ios:com.Example.App"),
        Ok("ios:com.example.app".into())
    );
    assert_eq!(
        canon(EntityType::SocialAccount, "qq:12345678"),
        Ok("qq:12345678".into())
    );
    // 形态本身就指明平台的仍然推断。
    assert_eq!(
        canon(EntityType::AppId, "wx1234567890abcdef"),
        Ok("wechat:wx1234567890abcdef".into())
    );
    assert_eq!(
        canon(EntityType::AppId, "gh_abcdef123456"),
        Ok("wechat:gh_abcdef123456".into())
    );
    assert_eq!(
        canon(EntityType::SocialAccount, "wxid_abcd1234"),
        Ok("wechat:wxid_abcd1234".into())
    );
}

#[test]
fn ers_010_soft_types_are_not_deterministic() {
    for entity in [
        EntityType::Host,
        EntityType::BusinessSystem,
        EntityType::Person,
        EntityType::Organization,
        EntityType::Department,
        EntityType::MobileApp,
        EntityType::MiniProgram,
        EntityType::OfficialAccount,
    ] {
        assert_eq!(canon(entity, "anything"), Err(CanonError::NotDeterministic));
        assert!(!is_frozen(entity));
    }
    assert!(is_frozen(EntityType::Ip));
    assert!(!is_frozen(EntityType::Vulnerability));
}

#[test]
fn ers_010_shared_functions() {
    assert_eq!(host_key("Example.COM."), Ok("example.com".into()));
    assert_eq!(host_key("192.168.001.001"), Ok("192.168.1.1".into()));
    assert_eq!(host_key("2001:db8::1"), Ok("2001:db8::1".into()));
    assert_eq!(host_key("localhost"), Err(CanonError::Invalid));
    assert_eq!(host_key("0.0.0.0"), Err(CanonError::Invalid));
    assert_eq!(host_key("*.example.com"), Err(CanonError::Invalid));
    assert_eq!(
        site_key("https://Example.com:8443/a/b"),
        Ok("example.com:8443".into())
    );
    assert_eq!(site_key("http://example.com/"), Ok("example.com".into()));
    assert_eq!(site_key("example.com:80"), Ok("example.com".into()));
    assert_eq!(normalize_path(""), Ok("/".into()));
    assert_eq!(normalize_path("/a/./b/../c"), Ok("/a/c".into()));
    assert_eq!(normalize_path("/a;jsessionid=1/b"), Ok("/a/b".into()));
    assert_eq!(normalize_path("/a%7eb%2fc"), Ok("/a~b%2Fc".into()));
}

#[test]
fn ers_010_non_global_host_falls_back_to_document_scope() {
    // 不是全局主机键的值：host_key 返回 Invalid，引擎据此把作用域改成
    // Scope::UnknownInDocument，而不是丢掉提及（rulings.md V9）。
    for host in [
        "localhost",
        "example",
        "127.0.0.1",
        "::1",
        "0.0.0.0",
        "::",
        "169.254.1.1",
        "fe80::1",
        "*.example.com",
    ] {
        assert_eq!(host_key(host), Err(CanonError::Invalid), "{host}");
        assert_eq!(
            canon_scoped(EntityType::Service, "8080", Scope::Known(host)),
            Err(CanonError::Invalid),
            "{host} 不能作全局作用域"
        );
        assert_eq!(
            canon_scoped(
                EntityType::Service,
                "8080",
                Scope::UnknownInDocument("doc_scope_0001")
            ),
            Ok("?doc:doc_scope_0001#8080/tcp".into()),
            "改用文档作用域后仍有规范值"
        );
    }
    // 全局主机键照常可用（私网地址也是全局主机键）。
    assert_eq!(host_key("10.0.0.5"), Ok("10.0.0.5".into()));
    assert_eq!(host_key("db.example.com"), Ok("db.example.com".into()));
}
