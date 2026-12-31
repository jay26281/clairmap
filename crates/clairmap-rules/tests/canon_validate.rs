//! 校验器测试（EXT-002，ADR-0039 D96 第 1 点）：每个变体至少一正一负。

use clairmap_contracts::rulepack::Validator;
use clairmap_rules::validate::check;

fn passes(validator: Validator, value: &str) -> bool {
    check(&validator, value)
}

fn assert_accepts(validator: Validator, value: &str) {
    assert!(passes(validator, value), "{validator:?} 应接受 {value:?}");
}

fn assert_rejects(validator: Validator, value: &str) {
    assert!(!passes(validator, value), "{validator:?} 应拒绝 {value:?}");
}

#[test]
fn ext_002_validator_luhn() {
    assert_accepts(Validator::Luhn, "4111 1111 1111 1111");
    assert_accepts(Validator::Luhn, "5500005555555559");
    assert_rejects(Validator::Luhn, "4111 1111 1111 1112");
    assert_rejects(Validator::Luhn, "123");
}

#[test]
fn ext_002_validator_id_card() {
    assert_accepts(Validator::IdCard, "11010519491231002X");
    assert_accepts(Validator::IdCard, "110105491231002");
    assert_rejects(Validator::IdCard, "110105194912310021");
    assert_rejects(Validator::IdCard, "11010519491331002X");
}

#[test]
fn ext_002_validator_uscc() {
    assert_accepts(Validator::Uscc, "91350211M000100Y46");
    assert_rejects(Validator::Uscc, "91350211M000100Y43");
}

#[test]
fn ext_002_validator_ipv4() {
    assert_accepts(Validator::Ipv4, "192.0.2.1");
    assert_accepts(Validator::Ipv4, "192.168.001.001");
    assert_rejects(Validator::Ipv4, "192.0.2.256");
    assert_rejects(Validator::Ipv4, "2001:db8::1");
}

#[test]
fn ext_002_validator_ipv6() {
    assert_accepts(Validator::Ipv6, "2001:db8::1");
    assert_accepts(Validator::Ipv6, "fe80::1%eth0");
    assert_rejects(Validator::Ipv6, "2001:db8:::1");
    assert_rejects(Validator::Ipv6, "192.0.2.1");
}

#[test]
fn ext_002_validator_domain() {
    assert_accepts(Validator::Domain, "example.com");
    assert_accepts(Validator::Domain, "例え.jp");
    assert_rejects(Validator::Domain, "exa mple.com");
    assert_rejects(Validator::Domain, ".");
    // 标签首尾的连字符（切片 8b 的收紧）；xn-- 标签与第 3、4 位的连字符照常。
    assert_rejects(Validator::Domain, "-bad-.example");
    assert_rejects(Validator::Domain, "example-.com");
    assert_accepts(Validator::Domain, "a-b.example");
    assert_accepts(Validator::Domain, "ab--cd.example");
    assert_accepts(Validator::Domain, "xn--bcher-kva.example");
}

#[test]
fn ext_002_validator_email() {
    assert_accepts(Validator::Email, "user@example.com");
    assert_accepts(Validator::Email, "user@例え.jp");
    assert_rejects(Validator::Email, "user@@example.com");
    assert_rejects(Validator::Email, "no-at-sign");
}

#[test]
fn ext_002_validator_url() {
    assert_accepts(Validator::Url, "https://example.com/a");
    assert_accepts(Validator::Url, "http://[2001:db8::1]:8080/");
    assert_rejects(Validator::Url, "jdbc:mysql://example.com/db");
    assert_rejects(Validator::Url, "example.com");
}

#[test]
fn ext_002_validator_mac() {
    assert_accepts(Validator::Mac, "AA:BB:CC:DD:EE:FF");
    assert_accepts(Validator::Mac, "aabbccddeeff");
    assert_accepts(Validator::Mac, "ＡＡ：ＢＢ：ＣＣ：ＤＤ：ＥＥ：ＦＦ");
    assert_rejects(Validator::Mac, "AA:BB:CC:DD:EE");
    assert_rejects(Validator::Mac, "GG:BB:CC:DD:EE:FF");
    // 混着汉字、恰好凑够字节数的：不是 MAC，也不许切在字符中间。
    for value in ["中123456789", "中a.1234.5678", "12:34:56:78:9a:中"] {
        assert_rejects(Validator::Mac, value);
    }
}

#[test]
fn ext_002_validator_phone() {
    assert_accepts(Validator::Phone, "13800138000");
    assert_accepts(Validator::Phone, "+86 138-0013-8000");
    assert_rejects(Validator::Phone, "01012345678");
    assert_rejects(Validator::Phone, "12800138000");
}

#[test]
fn ext_002_validator_port() {
    assert_accepts(Validator::Port, "8080");
    assert_accepts(Validator::Port, "0");
    assert_rejects(Validator::Port, "65536");
    assert_rejects(Validator::Port, "http");
}

#[test]
fn ext_002_validator_web_path() {
    assert_accepts(Validator::WebPath, "/admin/login");
    assert_accepts(Validator::WebPath, "/api/v1/{id}");
    assert_rejects(Validator::WebPath, "admin/login");
    assert_rejects(Validator::WebPath, "/a b");
}

#[test]
fn ext_002_validator_imei() {
    assert_accepts(Validator::Imei, "490154203237518");
    assert_rejects(Validator::Imei, "490154203237519");
    assert_rejects(Validator::Imei, "12345");
}

#[test]
fn ext_002_validator_imsi() {
    assert_accepts(Validator::Imsi, "460001234567890");
    assert_rejects(Validator::Imsi, "160001234567890");
}

#[test]
fn ext_002_validator_iccid() {
    assert_accepts(Validator::Iccid, "89860012345678901238");
    assert_rejects(Validator::Iccid, "89860012345678901239");
}

#[test]
fn ext_002_validator_mrz() {
    let passport = "P<UTOERIKSSON<<ANNA<MARIA<<<<<<<<<<<<<<<<<<<\nL898902C36UTO7408122F1204159ZE184226B<<<<<10";
    assert_accepts(Validator::Mrz, passport);
    let broken = "P<UTOERIKSSON<<ANNA<MARIA<<<<<<<<<<<<<<<<<<<\nL898902C36UTO7408122F1204159ZE184226B<<<<<11";
    assert_rejects(Validator::Mrz, broken);

    let id_card = "I<UTOD231458907<<<<<<<<<<<<<<<\n7408122F1204159UTO<<<<<<<<<<<6\nERIKSSON<<ANNA<MARIA<<<<<<<<<<";
    assert_accepts(Validator::Mrz, id_card);
}

#[test]
fn ext_002_validator_plate() {
    assert_accepts(Validator::Plate, "京A12345");
    assert_accepts(Validator::Plate, "粤B12345");
    assert_rejects(Validator::Plate, "京112345");
    assert_rejects(Validator::Plate, "XXA12345");
}

#[test]
fn ext_002_validator_vin() {
    assert_accepts(Validator::Vin, "1M8GDM9A0KP042788");
    assert_accepts(Validator::Vin, "LSVAM4180E2000000");
    assert_rejects(Validator::Vin, "1M8GDM9A1KP042788");
    assert_rejects(Validator::Vin, "1M8GDM9AIKP042788");
}

#[test]
fn ext_002_validator_iban() {
    assert_accepts(Validator::Iban, "GB82WEST12345698765432");
    assert_accepts(Validator::Iban, "DE89 3704 0044 0532 0130 00");
    assert_rejects(Validator::Iban, "GB83WEST12345698765432");
}

#[test]
fn ext_002_validator_base58check() {
    assert_accepts(Validator::Base58check, "1BoatSLRHtKNngkdXEeobR76b53LETtpyT");
    assert_accepts(Validator::Base58check, "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa");
    assert_rejects(Validator::Base58check, "1BoatSLRHtKNngkdXEeobR76b53LETtpyU");
    assert_rejects(Validator::Base58check, "0OIl");
}

#[test]
fn ext_002_validator_bech32() {
    assert_accepts(
        Validator::Bech32,
        "bc1w508d6qejxtdg4y5r3zarvary0c5xw7kj7gz7z",
    );
    assert_accepts(
        Validator::Bech32,
        "bc1w508d6qejxtdg4y5r3zarvary0c5xw7k8zcwmq",
    );
    assert_rejects(
        Validator::Bech32,
        "bc1w508d6qejxtdg4y5r3zarvary0c5xw7kj7gz7q",
    );
    assert_rejects(
        Validator::Bech32,
        "BC1w508d6qejxtdg4y5r3zarvary0c5xw7kj7gz7z",
    );
}

#[test]
fn ext_002_validator_eip55() {
    // EIP-55 官方的四个已知向量（校验和来自 Keccak-256）；全小写与全大写不表达校验和，也合法。
    for address in [
        "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
        "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
        "0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB",
        "0xD1220A0cf47c7B9Be7A2E6BA89F429762e7b9aDb",
    ] {
        assert_accepts(Validator::Eip55, address);
    }
    assert_accepts(
        Validator::Eip55,
        "0x5aaeb6053f3e94c9b9a09f33669435e7ef1beaed",
    );
    assert_accepts(
        Validator::Eip55,
        "0x5AAEB6053F3E94C9B9A09F33669435E7EF1BEAED",
    );
    assert_rejects(
        Validator::Eip55,
        "0x5aaeb6053F3E94C9b9A09f33669435E7Ef1BeAed",
    );
    assert_rejects(
        Validator::Eip55,
        "0xfb6916095ca1df60bB79Ce92cE3Ea74c37c5d359",
    );
    assert_rejects(
        Validator::Eip55,
        "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAe",
    );
}

#[test]
fn ext_002_validator_bip39() {
    assert_accepts(
        Validator::Bip39,
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
    );
    assert_rejects(Validator::Bip39, "abandon abandon abandon");
    assert_rejects(
        Validator::Bip39,
        "Abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
    );
}

#[test]
fn ext_002_validator_bitlocker() {
    assert_accepts(
        Validator::Bitlocker,
        "123456-123456-123456-123456-123456-123456-123456-123456",
    );
    assert_rejects(
        Validator::Bitlocker,
        "123456-123456-123456-123456-123456-123456-123456",
    );
    assert_rejects(
        Validator::Bitlocker,
        "12345a-123456-123456-123456-123456-123456-123456-123456",
    );
}

#[test]
fn ext_002_validator_cve() {
    assert_accepts(Validator::Cve, "CVE-2021-44228");
    assert_accepts(Validator::Cve, "cve-2023-12345");
    assert_rejects(Validator::Cve, "CVE-21-1234");
    assert_rejects(Validator::Cve, "CVE-2021-123");
}

#[test]
fn ext_002_validator_icp_province() {
    assert_accepts(Validator::IcpProvince, "京");
    assert_accepts(Validator::IcpProvince, "浙");
    assert_accepts(Validator::IcpProvince, "北京");
    assert_rejects(Validator::IcpProvince, "US");
    assert_rejects(Validator::IcpProvince, "京ICP");
}

#[test]
fn ext_002_validator_purl() {
    assert_accepts(
        Validator::Purl,
        "pkg:golang/github.com/gin-gonic/gin@v1.9.0",
    );
    assert_accepts(Validator::Purl, "pkg:npm/%40angular/animation@12.3.1");
    assert_rejects(Validator::Purl, "pkg:Golang/x");
    assert_rejects(Validator::Purl, "github.com/gin-gonic/gin");
}

#[test]
fn ext_002_validator_ssh_pubkey() {
    assert_accepts(
        Validator::SshPubkey,
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl user@example",
    );
    assert_rejects(Validator::SshPubkey, "ssh-ed25519 !!!not-base64!!!");
    assert_rejects(Validator::SshPubkey, "random text");
}

#[test]
fn ext_002_validator_spki() {
    assert_accepts(
        Validator::Spki,
        "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA",
    );
    assert_accepts(
        Validator::Spki,
        "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA\n-----END PUBLIC KEY-----",
    );
    assert_rejects(Validator::Spki, "not base64!");
    assert_rejects(Validator::Spki, "");
}

#[test]
fn ext_002_validator_jwt() {
    assert_accepts(
        Validator::Jwt,
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
    );
    assert_rejects(Validator::Jwt, "abc.def.ghi");
    assert_rejects(Validator::Jwt, "eyJ0eXAiOiJKV1QifQ.eyJzdWIiOiIxIn0.sig");
}

#[test]
fn ext_002_validator_uuid() {
    assert_accepts(Validator::Uuid, "550e8400-e29b-41d4-a716-446655440000");
    assert_accepts(Validator::Uuid, "550E8400E29B41D4A716446655440000");
    assert_rejects(Validator::Uuid, "550e8400-e29b-41d4-a716-44665544000g");
    assert_rejects(Validator::Uuid, "550e8400e29b41d4a7164466554400000000");
}

#[test]
fn ext_002_validator_base32() {
    assert_accepts(Validator::Base32, "JBSWY3DPFQQFO33SNRSCC===");
    assert_rejects(Validator::Base32, "JBSWY3DPFQQFO33SNRSCC==");
    assert_rejects(Validator::Base32, "JBSWY3DPFQQF018SNRSCC===");
}

#[test]
fn ext_002_validator_base64() {
    assert_accepts(Validator::Base64, "SGVsbG8sIFdvcmxkIQ==");
    assert_accepts(Validator::Base64, "SGVsbG8sIFdvcmxkIQ");
    assert_rejects(Validator::Base64, "SGVsbG8sIFdvcmxkIQ=");
    assert_rejects(Validator::Base64, "SGVsbG8sIFdvcmxkIQ!");
}

#[test]
fn ext_002_validator_admin_division() {
    assert_accepts(Validator::AdminDivision, "110105");
    assert_accepts(Validator::AdminDivision, "11");
    assert_accepts(Validator::AdminDivision, "北京市朝阳区");
    assert_accepts(Validator::AdminDivision, "内蒙古自治区");
    assert_rejects(Validator::AdminDivision, "990105");
    assert_rejects(Validator::AdminDivision, "朝阳区");
}

#[test]
fn ext_002_validator_platform_id() {
    assert_accepts(Validator::PlatformId, "wx1234567890abcdef");
    assert_accepts(Validator::PlatformId, "com_example_app_1");
    assert_rejects(Validator::PlatformId, "short");
    assert_rejects(Validator::PlatformId, "has space 123");
}
