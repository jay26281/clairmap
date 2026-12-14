//! 只在测试内写入已有提及的派生实体，供图谱读取测试使用。

use crate::infra::db::{SqlError, Tx};
use crate::modules::extract;

pub(crate) const FIXTURE_LEGACY: &str = "ent_eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
const ALIAS: &str = "als_11111111111111111111111111111111";

pub(crate) fn seed_read_fixture(
    tx: &mut Tx<'_>,
    doc: &str,
    ip: &str,
    service: &str,
    mention_ip: &str,
    mention_service: &str,
) -> Result<(), SqlError> {
    let view = tx.query_view();
    let ip_loc = extract::evidence_location(&view, mention_ip)?.unwrap();
    let svc_loc = extract::evidence_location(&view, mention_service)?.unwrap();
    let hlc = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    for (id, ty, value, mention, loc, observed) in [
        (ip, "ip", "198.51.100.42", mention_ip, &ip_loc, Some(10_i64)),
        (
            service,
            "service",
            "fixture-service",
            mention_service,
            &svc_loc,
            None,
        ),
    ] {
        tx.execute("INSERT INTO ers_entity(id,entity_type,identity_kind,canon_v,normalized,label,canonical_id,state,confidence,sources_json,created_by,created_hlc) VALUES (?1,?2,'deterministic',1,?3,?3,?1,'candidate',0.8,'[\"rule\"]',?4,?5)", &[id.into(),ty.into(),value.into(),(&client).into(),hlc.into()])?;
        let revision = loc.revision as i64;
        tx.execute("INSERT INTO ers_entity_mention(basis_entity_id,mention_id,support_role,document_id,evidence_generation,payload_revision,payload_revision_by,effective_entity_id,source,observed_ms,created_by,created_hlc) VALUES (?1,?2,'identity',?3,1,?4,?5,?1,'rule',?6,?7,?8)", &[id.into(),mention.into(),doc.into(),revision.into(),(&loc.revision_by).into(),observed.into(),(&client).into(),hlc.into()])?;
    }
    tx.execute("INSERT INTO ers_alias(id,basis_entity_id,alias_kind,legacy_id,source,created_by,created_hlc) VALUES (?1,?2,'legacy_id',?3,'human',?4,?5)", &[ALIAS.into(),ip.into(),FIXTURE_LEGACY.into(),(&client).into(),hlc.into()])?;
    Ok(())
}

/// 给规模测试复制已有证据的服务节点。每个合成节点自成一类。
pub(crate) fn seed_read_peer(tx: &mut Tx<'_>, template: &str, id: &str) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO ers_entity(id,entity_type,identity_kind,canon_v,normalized,label,canonical_id,state,confidence,sources_json,created_by,created_hlc)
         SELECT ?2,entity_type,identity_kind,canon_v,normalized,label,?2,state,confidence,sources_json,created_by,created_hlc
         FROM ers_entity WHERE id=?1",
        &[template.into(), id.into()],
    )?;
    tx.execute(
        "INSERT INTO ers_entity_mention(basis_entity_id,mention_id,support_role,document_id,evidence_generation,payload_revision,payload_revision_by,effective_entity_id,source,created_by,created_hlc)
         SELECT ?2,mention_id,support_role,document_id,evidence_generation,payload_revision,payload_revision_by,?2,source,created_by,created_hlc
         FROM ers_entity_mention WHERE basis_entity_id=?1",
        &[template.into(), id.into()],
    )?;
    Ok(())
}

/// 为读夹具构造有证端点。未指定规范值时沿用模板的值。
pub(crate) fn seed_named_peer(
    tx: &mut Tx<'_>,
    template: &str,
    id: &str,
    kind: &str,
    label: &str,
    normalized: Option<&str>,
) -> Result<(), SqlError> {
    seed_read_peer(tx, template, id)?;
    tx.execute(
        "UPDATE ers_entity SET normalized=coalesce(?4, normalized),
         entity_type=?2,label=?3 WHERE id=?1",
        &[id.into(), kind.into(), label.into(), normalized.into()],
    )?;
    Ok(())
}
