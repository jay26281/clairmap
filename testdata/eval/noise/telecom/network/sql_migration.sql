-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- 九域通信 · 网管系统 · 数据库迁移 20240522_03_2_0_1__add_alarm_index.sql
-- 版本 3.2.0.1，基线 3.1.2.6；按 Flyway 的命名规则，校验和见文末

SET NAMES utf8mb4;
SET @migration_id = '750b4f21-ab45-4ae6-ac64-3a153a8f4c91';
SET @started_at = NOW();

CREATE TABLE IF NOT EXISTS schema_version (
    installed_rank INT NOT NULL,
    version VARCHAR(50) NOT NULL,
    description VARCHAR(200) NOT NULL,
    type VARCHAR(20) NOT NULL,
    script VARCHAR(1000) NOT NULL,
    checksum INT NOT NULL,
    installed_by VARCHAR(100) NOT NULL,
    installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    execution_time INT NOT NULL,
    success BOOLEAN NOT NULL,
    PRIMARY KEY (installed_rank)
);

-- 告警表：加索引与摘要列
ALTER TABLE oms_alarm
    ADD COLUMN alarm_oid VARCHAR(64) NULL COMMENT '告警 OID，如 1.3.6.1.4.1.2011.2.31.128.1.1.2.2.2',
    ADD COLUMN sequence_hash CHAR(32) NULL COMMENT '去重用的 32 位十六进制摘要',
    ADD COLUMN cleared_at DATETIME NULL,
    ADD INDEX idx_alarm_device_time (device_id, alarm_time),
    ADD INDEX idx_alarm_sequence (sequence_hash);

-- 设备表：版本与采集参数
ALTER TABLE oms_device
    MODIFY COLUMN software_version VARCHAR(64) NOT NULL DEFAULT '5.170',
    ADD COLUMN collect_interval_sec INT NOT NULL DEFAULT 300,
    ADD COLUMN snmp_port INT NOT NULL DEFAULT 161;

UPDATE oms_device SET collect_interval_sec = 300 WHERE software_version IN ('V200R005C00', 'V200R019C00', 'V800R010C10', '5.170');
UPDATE oms_device SET collect_interval_sec = 900 WHERE software_version LIKE '10.0.%' OR software_version LIKE '12.1.%';

-- 管理账号的口令哈希列（算法 bcrypt，60 位；这里只改列宽）
ALTER TABLE sys_user
    MODIFY COLUMN password_hash VARCHAR(60) NOT NULL,
    ADD COLUMN password_changed_at DATETIME NULL,
    ADD COLUMN failed_login_count INT NOT NULL DEFAULT 0;

INSERT INTO sys_dict (dict_type, dict_key, dict_value, sort_no) VALUES
    ('alarm_severity', '1', 'Critical', 1),
    ('alarm_severity', '2', 'Major', 2),
    ('alarm_severity', '3', 'Minor', 3),
    ('alarm_severity', '4', 'Warning', 4),
    ('alarm_severity', '5', 'Info', 5);

INSERT INTO oms_job (job_name, cron_expr, enabled, last_run_at) VALUES
    ('mib-collect', '30 * * * *', 1, '2024-05-22 12:30:00'),
    ('alarm-clean', '59 23 * * *', 1, '2024-05-21 23:59:00'),
    ('weekly-report', '0 0 * * 0', 1, '2024-05-19 00:00:00'),
    ('backup', '30 20 * * *', 1, '2024-05-21 20:30:00');

-- 校验：迁移前后的行数
SELECT 'oms_alarm' AS table_name, COUNT(*) AS rows_before FROM oms_alarm;
SELECT 'oms_device' AS table_name, COUNT(*) AS rows_before FROM oms_device;

-- 回滚（脚本 20240522_03_2_0_1__add_alarm_index.rollback.sql）
-- DROP INDEX idx_alarm_sequence ON oms_alarm;
-- ALTER TABLE sys_user DROP COLUMN password_changed_at, DROP COLUMN failed_login_count;

/*
迁移记录
  基线提交   bebbbbdb6779aaf66508b3a2fde295b0c79ccca0
  合并提交   352d2b96ef494cd9377a603559576c250196ac31
  脚本摘要   sha256:3944b67af3f95ee2bf19c6101afb07303932630510934898802c35dd8de81e6f
  回滚脚本   sha256:5d5a94a00cf4fe884ef4279b3080fabc13bc7cb294094e8b2e43d11abece89e7
  作者       oms-release-bot <release@jiuyu.example>
  执行时间   2024-05-22 23:30:00 至 23:59:59
*/
