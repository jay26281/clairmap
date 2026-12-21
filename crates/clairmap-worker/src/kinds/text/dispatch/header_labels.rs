//! TSV 嗅探使用的内置列名副本。规则引擎的 Label::of 和 Label::spelling 是真源。
//! 一致性测试读取规则引擎源码，逐项核对拼写、后缀和规范化实现。

pub(super) fn is_known(text: &str) -> bool {
    spelling(text).is_some_and(|name| {
        SPELLINGS.binary_search(&name.as_str()).is_ok()
            || SUFFIXES.iter().any(|&suffix| name.ends_with(suffix))
    })
}

fn spelling(text: &str) -> Option<String> {
    if text.len() > 96 || text.contains(['\r', '\n']) {
        return None;
    }
    Some(
        text.trim()
            .trim_end_matches([':', '：'])
            .trim_end()
            .chars()
            .map(|ch| match ch {
                '\u{ff01}'..='\u{ff5e}' => {
                    char::from_u32(u32::from(ch) - 0xfee0).expect("全角 ASCII")
                }
                _ => ch,
            })
            .map(|ch| ch.to_ascii_lowercase())
            .collect(),
    )
}

const SUFFIXES: &[&str] = &["的证件号", "的证件号码"];

const SPELLINGS: &[&str] = &[
    "access key id",
    "access key secret",
    "access_key_id",
    "access_key_secret",
    "accesskey id",
    "accesskey secret",
    "accesskeyid",
    "accesskeysecret",
    "account",
    "addr",
    "address",
    "bank_card",
    "card_no",
    "comment",
    "computername",
    "contact_person",
    "date",
    "department",
    "description",
    "displayname",
    "domain",
    "email",
    "fqdn",
    "host",
    "host name",
    "host_name",
    "hostname",
    "id_card",
    "index",
    "ip",
    "ip 地址",
    "ip_address",
    "ipv4",
    "ipv6",
    "ip地址",
    "listen_port",
    "login",
    "mail",
    "mobile",
    "note",
    "notes",
    "order_id",
    "organization",
    "passphrase",
    "passwd",
    "password",
    "phone",
    "port",
    "pwd",
    "samaccountname",
    "secret access key",
    "server",
    "server name",
    "servername",
    "service",
    "service_endpoint",
    "service_port",
    "system_name",
    "time",
    "url",
    "user",
    "user name",
    "user_name",
    "username",
    "上次修改",
    "业务系统",
    "临时账号",
    "主机",
    "主机名",
    "主机名称",
    "使用单位",
    "使用用途",
    "供应商",
    "信息系统",
    "信用卡号",
    "修改日期",
    "借记卡号",
    "值班人",
    "初始口令",
    "初始密码",
    "单位名称",
    "单号",
    "卡号",
    "口令",
    "合作单位",
    "员工姓名",
    "地址",
    "地址/端口",
    "域名",
    "备注",
    "备注说明",
    "姓名",
    "实例名",
    "审核人",
    "客户姓名",
    "客户经理",
    "密码",
    "对应账号",
    "对应账号或主机",
    "对应账户",
    "帐号",
    "序号",
    "库名",
    "应用账号",
    "建设单位",
    "当前口令",
    "所在主机或系统",
    "所在系统",
    "所属/连接地址",
    "所属主机",
    "所属单位",
    "所属地址",
    "所属系统",
    "所属部门",
    "手机",
    "手机号",
    "手机号码",
    "持卡人",
    "持卡人姓名",
    "接收单位",
    "控制台地址",
    "数据库口令",
    "数据库名",
    "数据库地址",
    "数据库密码",
    "数据库用户",
    "数据库账号",
    "日期",
    "时间",
    "服务器",
    "服务器名",
    "服务器名称",
    "服务地址",
    "服务端口",
    "服务端点",
    "柜员号",
    "流水号",
    "用户名",
    "用户姓名",
    "用途",
    "用途说明",
    "申请人",
    "申请单位",
    "电子邮箱",
    "电话",
    "登录入口",
    "登录口令",
    "登录名",
    "登录地址",
    "登录密码",
    "登录用户",
    "登录账号",
    "端口",
    "端口号",
    "签名",
    "签字",
    "管理口令",
    "管理员账号",
    "管理地址",
    "管理账号",
    "系统名称",
    "系统账号",
    "组织机构名称",
    "经办人",
    "维护账号",
    "编号",
    "编号序号",
    "联系人",
    "联系方式",
    "联系电话",
    "节点名",
    "节点名称",
    "订单号",
    "设备名",
    "设备名称",
    "访问地址",
    "证件号",
    "证件号码",
    "说明",
    "负责人",
    "责任部门",
    "账号",
    "账号@主机",
    "账号名",
    "账号或主机",
    "账号类别",
    "账号类型",
    "账户",
    "账户名",
    "账户类型",
    "身份证",
    "身份证号",
    "身份证号码",
    "运维账号",
    "连接地址",
    "邮件地址",
    "邮箱",
    "部门",
    "银行卡",
    "银行卡号",
    "默认口令",
    "默认密码",
    "默认账号",
];

#[cfg(test)]
mod tests {
    use super::*;

    const RULE_STRUCTURE: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../clairmap-rules/src/engine/structure.rs"
    ));

    fn spelling_body<'a>(source: &'a str, closing: &str) -> Vec<&'a str> {
        let (_, body) = source
            .split_once("fn spelling(text: &str) -> Option<String> {")
            .expect("列名规范化函数");
        let (body, _) = body.split_once(closing).expect("列名规范化函数末尾");
        body.lines().map(str::trim).collect()
    }

    #[test]
    fn prs_002_header_labels_match_the_rules_source() {
        let (_, arms) = RULE_STRUCTURE
            .split_once("Some(match spelling {")
            .expect("规则列名匹配块");
        let (arms, _) = arms
            .split_once("_ => return None,")
            .expect("规则列名的兜底分支");
        let mut spellings = Vec::new();
        let mut suffixes = Vec::new();
        for line in arms.lines().map(str::trim) {
            if let Some(guard) = line.strip_prefix("label if ") {
                let (guard, _) = guard.split_once(" => ").expect("规则列名后缀匹配");
                for term in guard.split(" || ") {
                    let suffix = term
                        .strip_prefix("label.ends_with(\"")
                        .and_then(|term| term.strip_suffix("\")"))
                        .expect("规则列名后缀");
                    suffixes.push(suffix);
                }
            } else {
                assert!(!line.contains(" if "), "规则列名出现了新的匹配条件");
                let mut parts = line.split('"').skip(1);
                while let Some(name) = parts.next() {
                    assert!(
                        parts.next().is_some() && !name.contains('\\'),
                        "规则列名出现了新的字面量写法"
                    );
                    spellings.push(name);
                }
            }
        }
        spellings.sort_unstable();
        suffixes.sort_unstable();
        assert_eq!(SPELLINGS, spellings.as_slice());
        assert_eq!(SUFFIXES, suffixes.as_slice());
        assert_eq!(
            spelling_body(include_str!("header_labels.rs"), "\n}\n"),
            spelling_body(RULE_STRUCTURE, "\n    }\n")
        );
    }

    #[test]
    fn prs_002_header_labels_normalize_like_rule_labels() {
        assert!(is_known("　ＳａｍＡｃｃｏｕｎｔＮａｍｅ：  "));
        assert!(is_known(" 部门 : "));
        assert!(is_known("客户的证件号码"));
        assert!(!is_known("自定义列"));
        assert!(!is_known("部门\n"));
        assert!(!is_known(&format!("{}账号", " ".repeat(91))));
    }
}
