//! 名称规范化、统一社会信用代码与日期校验的测试（PRJ-002）。

use super::error::ProjectError;
use super::names::{self, NORM_VERSION};

fn invalid_field(result: Result<String, ProjectError>) -> (&'static str, &'static str) {
    match result {
        Err(ProjectError::Invalid { field, reason }) => (field, reason),
        other => panic!("应报字段错误：{other:?}"),
    }
}

#[test]
fn prj_002_tidy_trims_and_collapses_whitespace_of_every_kind() {
    assert_eq!(
        names::tidy("  沃尔玛   （中国） \t投资\n有限公司  "),
        "沃尔玛 （中国） 投资 有限公司"
    );
    // 全角空格也是空白。
    assert_eq!(names::tidy("\u{3000}甲\u{3000}\u{3000}乙\u{3000}"), "甲 乙");
    assert_eq!(names::tidy("   "), "");
    // 展示形式不改全角标点与大小写。
    assert_eq!(
        names::tidy("沃尔玛（中国）Walmart"),
        "沃尔玛（中国）Walmart"
    );
}

#[test]
fn prj_002_normalize_folds_width_whitespace_and_ascii_case() {
    // 全角括号与字母、全角空格、多余空白、大小写差异：规范化后相同。
    let a = names::normalize("沃尔玛（中国）投资有限公司");
    let b = names::normalize("  沃尔玛(中国)投资有限公司 ");
    assert_eq!(a, b);
    assert_eq!(a, "沃尔玛(中国)投资有限公司");
    assert_eq!(
        names::normalize("ＡＣＭＥ　Corp.　Ltd"),
        names::normalize("acme corp. ltd")
    );
    assert_eq!(names::normalize("ＡＣＭＥ　Corp.　Ltd"), "acme corp. ltd");
    // 中文不受影响，不同名称仍然不同。
    assert_ne!(names::normalize("沃尔玛"), names::normalize("沃尔玛集团"));
    // 规范化是幂等的。
    assert_eq!(names::normalize(&a), a);
    assert_eq!(NORM_VERSION, 1);
}

#[test]
fn prj_002_names_reject_blank_control_and_invisible_characters_without_echoing_them() {
    assert_eq!(
        invalid_field(names::name("company_name", "   ")),
        ("company_name", "不能为空")
    );
    assert_eq!(
        invalid_field(names::name("company_name", "甲\u{0007}公司")).1,
        "含有控制字符或不可见的格式字符"
    );
    // 零宽空格与双向文字控制符可以让两个看起来一样的名称不相等：拒绝。
    for sneaky in [
        "甲\u{200B}公司",
        "甲\u{202E}公司",
        "\u{FEFF}甲公司",
        "甲\u{00AD}公司",
    ] {
        assert!(names::name("company_name", sneaky).is_err(), "{sneaky:?}");
    }
    // 与终端显示转义的集合是同一份：阿拉伯字母标记与蒙古文元音分隔符也被拒（CLI-10）。
    for sneaky in ["甲\u{061C}公司", "甲\u{180E}公司", "\u{061C}甲公司"] {
        assert_eq!(
            invalid_field(names::name("company_name", sneaky)).1,
            "含有控制字符或不可见的格式字符",
            "{sneaky:?}"
        );
        assert!(names::alias(sneaky).is_err(), "{sneaky:?}");
        assert!(names::tag(sneaky).is_err(), "{sneaky:?}");
        assert!(names::remark(sneaky).is_err(), "{sneaky:?}");
    }
    // 行与段分隔符是空白：名称里被折叠成一个半角空格，备注里（保留换行的字段）被拒。
    assert_eq!(
        names::name("company_name", "甲\u{2028}公司").expect("折叠"),
        "甲 公司"
    );
    assert!(names::remark("甲\u{2028}公司").is_err());
    assert!(names::remark("甲\u{2029}公司").is_err());
    assert_eq!(
        invalid_field(names::name("company_name", &"甲".repeat(201))).1,
        "太长"
    );
    assert!(names::name("company_name", &"甲".repeat(200)).is_ok());
    // 错误只含字段名与原因，不含输入。
    let error = names::name("company_name", "机密客户\u{0000}").expect_err("含 NUL");
    assert!(!error.to_string().contains("机密客户"), "{error}");
}

#[test]
fn prj_002_remark_keeps_line_breaks_but_rejects_control_characters() {
    assert_eq!(
        names::remark("  第一行\r\n第二行\t缩进  ").expect("合规"),
        "第一行\n第二行\t缩进"
    );
    assert!(names::remark("a\u{0000}b").is_err());
    assert!(names::remark("  ").is_err());
    assert!(names::remark(&"备".repeat(2001)).is_err());
}

#[test]
fn prj_002_uscc_check_digit_is_verified() {
    // GB 32100-2015 附录里的示例代码，及独立算出的其他样例。
    for valid in [
        "91350100M000100Y43",
        "911100007109303541",
        "92440300MA5ABCDEFR",
    ] {
        assert_eq!(names::uscc(valid).as_deref().ok(), Some(valid), "{valid}");
    }
    // 小写与全角输入先折叠成半角大写。
    assert_eq!(
        names::uscc(" 91350100m000100y43 ").expect("小写"),
        "91350100M000100Y43"
    );
    assert_eq!(
        names::uscc("９１３５０１００Ｍ０００１００Ｙ４３").expect("全角"),
        "91350100M000100Y43"
    );
    // 校验位错：改动任一位都被发现。
    assert_eq!(
        invalid_field(names::uscc("91350100M000100Y44")),
        ("uscc", "校验位不符")
    );
    assert_eq!(
        invalid_field(names::uscc("91350100M000100Y33")).1,
        "校验位不符"
    );
    // 长度与字符集。
    assert_eq!(
        invalid_field(names::uscc("91350100M000100Y4")).1,
        "必须是 18 位字符"
    );
    assert_eq!(
        invalid_field(names::uscc("91350100M000100Y431")).1,
        "必须是 18 位字符"
    );
    assert_eq!(invalid_field(names::uscc("")).1, "必须是 18 位字符");
    for forbidden in ['I', 'O', 'S', 'V', 'Z'] {
        let code = format!("91350100M000100Y4{forbidden}");
        assert_eq!(
            invalid_field(names::uscc(&code)).1,
            "含有不允许的字符（只能是数字与除 I、O、S、V、Z 以外的大写字母）",
            "{code}"
        );
    }
    // 含中文的 18 个字符（字节数不是 18）。
    assert!(names::uscc("九十一三五零一零零M000100Y43").is_err());
}

#[test]
fn prj_002_uscc_check_digit_matches_an_independent_computation_for_every_position() {
    // 前 17 位里把任意一位改成另一个合法字符，原校验位都不再成立（权重都与 31 互质）。
    let base = "91350100M000100Y4";
    let full = names::uscc_with_check_digit_for_tests(base);
    assert_eq!(full, "91350100M000100Y43");
    for index in 0..17 {
        let mut chars: Vec<char> = base.chars().collect();
        chars[index] = if chars[index] == '1' { '2' } else { '1' };
        let tampered: String = chars.into_iter().collect::<String>() + "3";
        assert!(
            names::uscc(&tampered).is_err(),
            "改动第 {} 位后仍通过",
            index + 1
        );
    }
}

#[test]
fn prj_005_dates_are_validated_as_real_calendar_days() {
    assert_eq!(
        names::date("period_start", "2026-02-28").as_deref().ok(),
        Some("2026-02-28")
    );
    assert!(names::date("period_start", "2024-02-29").is_ok(), "闰年");
    assert!(
        names::date("period_start", "2000-02-29").is_ok(),
        "能被 400 整除的闰年"
    );
    for bad in [
        "2026-02-29",
        "1900-02-29",
        "2026-13-01",
        "2026-00-10",
        "2026-04-31",
        "2026-4-1",
        "20260401",
        "2026/04/01",
        "1969-12-31",
        "2026-04-01x",
        "",
    ] {
        assert!(names::date("period_start", bad).is_err(), "{bad:?}");
    }
    // 全角数字与全角连字符折叠成半角。
    assert_eq!(
        names::date("period_start", "２０２６－０４－０１").expect("全角日期"),
        "2026-04-01"
    );
    assert!(names::check_period(Some("2026-01-01"), Some("2026-01-01")).is_ok());
    assert!(names::check_period(Some("2026-01-02"), Some("2026-01-01")).is_err());
    assert!(names::check_period(None, Some("2026-01-01")).is_ok());
}

#[test]
fn prj_005_aliases_compare_by_normalized_key_and_tags_by_displayed_text() {
    let (shown, key) = names::alias("  Ｗalmart　China ").expect("别名");
    assert_eq!(shown, "Ｗalmart China");
    assert_eq!(key, "walmart china");
    assert_eq!(names::tag("  红队  演练 ").expect("标签"), "红队 演练");
    assert!(names::alias("  ").is_err());
    assert!(names::tag("\u{0000}").is_err());
}
