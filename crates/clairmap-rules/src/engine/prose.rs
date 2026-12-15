//! 用短句中明示的语法核对规则提及的位置，给出可用于发布的局部记录。

use std::sync::LazyLock;

use clairmap_contracts::ontology::EntityType;
use regex::{Match, Regex};

use crate::canon::host_key;

use super::draft::ScopeChoice;

pub(super) const REUSES: &str = "_record_reuses";

static HOST_CLAUSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:^|[ \t，,、；;。])(?:[ \t]*(?:堡垒机|跳板机|服务器|主机))?[ \t]*",
        r"(?P<host>[A-Za-z][0-9A-Za-z.-]{1,126})[ \t]*的[ \t]*",
        r"(?:(?:账号|账户|用户名)[ \t]*[:：]?[ \t]*)?",
        r"(?P<user>[A-Za-z][0-9A-Za-z_.-]{0,63})[ \t]*",
        r"(?:(?:口令|密码)[ \t]*(?:是|为|[:：=]|(?:已)?(?:改为|改成了?|重置为))[ \t]*",
        r#"(?P<password>"[^"\r\n]{1,64}"|“[^”\r\n]{1,64}”|'[^'\r\n]{1,64}'|[^ \t\r\n,，;；。、()（）【】《》〈〉「」『』'"“”]{3,62}[^ \t\r\n,，;；。、()（）【】《》〈〉「」『』'"“”.])"#,
        r"|也用(?:这个|同一个(?:口令|密码)))",
    ))
    .expect("短句记录语法")
});

static DOMAIN_PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?-u:\b)(?P<user>[A-Za-z][0-9A-Za-z_.-]{0,63})[ \t]*[（(][ \t]*域账号[ \t]*[（(]",
        r"(?P<domain>[0-9A-Za-z-]{1,63}(?:\.[0-9A-Za-z-]{1,63}){1,6})[）)][ \t]*[）)][ \t]*/[ \t]*",
        r#"(?P<password>[!#-&(-.0-~]{3,63}[A-Za-z0-9])(?:$|[^!-~]|[)"'])"#,
    ))
    .expect("域账号括注语法")
});

pub(super) struct Evidence {
    pub role: &'static str,
    pub anchor: usize,
    pub system: Option<String>,
    pub reuse_anchor: Option<usize>,
}

impl Evidence {
    pub fn scope(&self) -> ScopeChoice {
        self.system
            .clone()
            .map_or(ScopeChoice::Unknown, ScopeChoice::Known)
    }
}

fn at(span: &(usize, usize), capture: Option<Match<'_>>) -> bool {
    capture.is_some_and(|m| (m.start(), m.end()) == *span)
}

pub(super) fn evidence(line: &str, span: (usize, usize), kind: EntityType) -> Option<Evidence> {
    use EntityType as E;
    let role = match kind {
        E::Host => "host",
        E::Account => "account",
        E::Credential => "credential",
        _ => return None,
    };
    if line.len() > 2048 {
        return None;
    }
    if kind != E::Host && line.contains("域账号") {
        for cap in DOMAIN_PAIR.captures_iter(line) {
            let Ok(domain) = host_key(cap.name("domain")?.as_str()) else {
                continue;
            };
            let user = cap.name("user")?;
            let matched = match kind {
                E::Account => Some(user),
                _ => cap.name("password"),
            };
            if at(&span, matched) {
                return Some(Evidence {
                    role,
                    anchor: user.start(),
                    system: (kind == E::Account).then(|| format!("ad:{domain}")),
                    reuse_anchor: None,
                });
            }
        }
    }
    if !line.contains('的')
        || !(line.contains("口令") || line.contains("密码") || line.contains("也用"))
    {
        return None;
    }
    let mut previous = None;
    for cap in HOST_CLAUSE.captures_iter(line) {
        let host = cap.name("host")?;
        // 软主机名只取有明确形态的短名或 FQDN，避免从普通英文词创建主机。
        if !host
            .as_str()
            .bytes()
            .any(|ch| ch.is_ascii_digit() || matches!(ch, b'-' | b'.'))
        {
            previous = None;
            continue;
        }
        let clause = cap.get(0)?;
        let password = cap.name("password");
        let reuse_anchor = previous.filter(|&(_, end): &(usize, usize)| {
            let gap = &line[end..host.start()];
            password.is_none()
                && gap.len() <= 64
                && gap.trim_start().starts_with(['，', ',', '、'])
                && line[end..clause.start()].trim().is_empty()
        });
        let matched = match kind {
            E::Host => Some(host),
            E::Account => cap.name("user"),
            _ => password,
        };
        if at(&span, matched) {
            return Some(Evidence {
                role,
                anchor: host.start(),
                system: if kind == E::Account {
                    host_key(host.as_str()).ok()
                } else {
                    None
                },
                reuse_anchor: reuse_anchor
                    .filter(|_| kind == E::Account)
                    .map(|(start, _)| start),
            });
        }
        previous = password.map(|p| (host.start(), p.end()));
    }
    None
}
