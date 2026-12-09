-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- 九域通信网管回放仅写入隔离的暂存表；下列是脱机告警类型和分桶设置。
-- Bundle version 10.62.7.4, validated with stage-index.sql before 12:30.
-- Revision e2b44fc1c7813be5b26412871fa1c7f98c522c13
BEGIN;
CREATE TABLE relay_replay_bucket (
    template_id TEXT NOT NULL,
    mib_oid TEXT NOT NULL,
    period_end TEXT NOT NULL,
    export_file TEXT NOT NULL,
    PRIMARY KEY (template_id, mib_oid)
);
INSERT INTO relay_replay_bucket VALUES
    ('counter-stable', '1.3.6.1.2.1.2.2.1.10', '12:30:00', 'counter-stable.csv'),
    ('counter-wrap', '1.3.6.1.2.1.31.1.1.1.6', '23:59:59', 'counter-wrap.csv'),
    ('interface-state', '1.3.6.1.2.1.2.2.1.8', '03:30:15', 'interface-state.csv');
COMMIT;
-- checksum d2e1da0cc6e7545f2a1da84c5081def9 对应测试事务的文本内容，不是数据库账户摘要。
