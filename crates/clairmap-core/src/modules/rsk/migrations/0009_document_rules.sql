-- 现在的风险结果按哪一版规则算的：逐份资料一处，项目级的大量个人信息一处。空值出自没有这两列的版本，按旧规则处理。
ALTER TABLE rsk_doc_profile ADD COLUMN rules_fingerprint TEXT;
ALTER TABLE rsk_state ADD COLUMN project_rules_fingerprint TEXT;
-- 状态和清单每次都要找出不是按现在的规则算的资料。这一列排在很长的 published_winners 后面，不走索引要逐份翻过它。
CREATE INDEX rsk_doc_profile_rules ON rsk_doc_profile(rules_fingerprint, document_id) WHERE indexed=1;
-- 数旧规则的发现也是每次都要做。原来的索引缺 canonical_id，条件里要用它，逐条都得回到带长字段的整行。
DROP INDEX rsk_finding_fingerprint;
CREATE INDEX rsk_finding_fingerprint ON rsk_finding(fingerprint, id, canonical_id, anchor_kind, active)
  WHERE active=1 AND id=canonical_id;
