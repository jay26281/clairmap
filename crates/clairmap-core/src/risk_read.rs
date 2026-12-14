//! 风险检测使用的只读接缝（D183）。快照须来自同一个项目、同一个读视图。

use clairmap_rules::risk::Facts;

/// 核心的存储适配器负责组装事实并把借用限定在同一快照内。
pub trait RiskRead {
    fn facts(&self) -> Facts<'_>;
}

/// 供检测器接入和上层测试使用的内存夹具。
pub struct RiskFixture<'a> {
    pub snapshot: Facts<'a>,
}

impl RiskRead for RiskFixture<'_> {
    fn facts(&self) -> Facts<'_> {
        self.snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::crypto::keystore::Secret32;
    use crate::infra::ids::HmacIds;
    use clairmap_contracts::finding::{AnchorKind, FindingType};
    use clairmap_rules::pack::PackOrigin;
    use clairmap_rules::risk::{BUILTIN_RISK_PACK, detect, load_risk_pack, stable_finding_id};

    #[test]
    fn grf_008_fixture_uses_the_project_hmac_callback() {
        let ids = HmacIds::new(Secret32::new([23; 32]));
        let fixture = RiskFixture {
            snapshot: Facts::default(),
        };
        let pack = load_risk_pack(BUILTIN_RISK_PACK, PackOrigin::Builtin).unwrap();
        let sign = |label: &str, parts: &[&[u8]]| ids.labelled(label, parts);
        let result = detect(&pack, fixture.facts(), &Default::default(), &sign).unwrap();
        assert!(result.findings.is_empty());
        let id = stable_finding_id(
            &sign,
            FindingType::BulkPiiExposure,
            AnchorKind::Project,
            "pii",
        )
        .unwrap();
        assert_eq!(id.len(), 36);
        assert!(
            stable_finding_id(
                &sign,
                FindingType::BulkPiiExposure,
                AnchorKind::Project,
                "pii\0"
            )
            .is_err()
        );
        let other = HmacIds::new(Secret32::new([24; 32]));
        let other_sign = |label: &str, parts: &[&[u8]]| other.labelled(label, parts);
        assert!(
            !id.eq(&stable_finding_id(
                &other_sign,
                FindingType::BulkPiiExposure,
                AnchorKind::Project,
                "pii"
            )
            .unwrap())
        );
    }
}
