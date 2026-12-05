-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- ucenter 库初始化脚本（MySQL 8.0）。2026-03 重建 staging 时从生产导出结构后整理，米可欣。
-- 生产执行记录：2024-11-02（首次），2026-03-18（重建从库账号）

CREATE DATABASE IF NOT EXISTS ucenter DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci;
USE ucenter;

CREATE TABLE IF NOT EXISTS user_account (
  user_id        BIGINT UNSIGNED NOT NULL PRIMARY KEY,
  mobile         VARCHAR(20)  NOT NULL,
  mobile_hash    CHAR(64)     NOT NULL,
  nickname       VARCHAR(64)  DEFAULT NULL,
  password_hash  VARCHAR(100) DEFAULT NULL COMMENT 'bcrypt',
  reg_channel    VARCHAR(32)  NOT NULL DEFAULT 'app',
  reg_time       DATETIME     NOT NULL,
  status         TINYINT      NOT NULL DEFAULT 1 COMMENT '1 正常 2 冻结 3 注销冷静期 9 已注销',
  realname_level TINYINT      NOT NULL DEFAULT 0,
  updated_at     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  UNIQUE KEY uk_mobile (mobile),
  KEY idx_updated (updated_at)
) ENGINE=InnoDB COMMENT='用户账号';

CREATE TABLE IF NOT EXISTS user_realname (
  user_id     BIGINT UNSIGNED NOT NULL PRIMARY KEY,
  real_name   VARCHAR(32)  NOT NULL,
  id_card_enc VARBINARY(64) NOT NULL COMMENT 'AES-256-GCM，密钥在 KMS',
  id_card_tail CHAR(4)     NOT NULL,
  verified_at DATETIME     NOT NULL,
  channel     VARCHAR(16)  NOT NULL COMMENT 'face / bankcard'
) ENGINE=InnoDB COMMENT='实名认证';

CREATE TABLE IF NOT EXISTS user_bankcard (
  id          BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  user_id     BIGINT UNSIGNED NOT NULL,
  card_enc    VARBINARY(64) NOT NULL,
  card_tail   CHAR(4)      NOT NULL,
  bank_code   VARCHAR(16)  NOT NULL,
  bound_at    DATETIME     NOT NULL,
  KEY idx_user (user_id)
) ENGINE=InnoDB COMMENT='绑卡';

CREATE TABLE IF NOT EXISTS admin_user (
  id            INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
  username      VARCHAR(32)  NOT NULL UNIQUE,
  password_hash VARCHAR(100) NOT NULL,
  role          VARCHAR(16)  NOT NULL,
  created_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB COMMENT='用户中心管理后台账号';

-- 管理后台初始账号（口令首次登录后修改；superadmin 至今未改）
INSERT INTO admin_user (username, password_hash, role) VALUES
  ('superadmin', '$2a$10$Py7rKqW2vXl9N0sA3dF4uO1mE8bC6tH5jG2iL0kZ9yX7wV3qR4sTe', 'super'),
  ('cs_viewer',  '$2a$10$Qm3nB8vC1xZ6aS9dF2gH4uJ7kL0pO5iU3yT6rE9wQ1zX8cV4bN2Ma', 'viewer'),
  ('risk_ops',   '$2a$10$Lk8jH5gF2dS9aP6oI3uY0tR7eW4qZ1xC8vB5nM2lK9jH6gF3dS0Pa', 'risk');

-- 应用账号
CREATE USER IF NOT EXISTS 'uc_app'@'172.20.%' IDENTIFIED BY 'Uc#Mysql-2024!';
GRANT SELECT, INSERT, UPDATE ON ucenter.* TO 'uc_app'@'172.20.%';

-- 2026-03：等保测评 H-01 之前，应用账号还允许办公网直连，整改后删除下面这一行
CREATE USER IF NOT EXISTS 'uc_app'@'10.81.100.%' IDENTIFIED BY 'Uc#Mysql-2024!';
GRANT SELECT ON ucenter.* TO 'uc_app'@'10.81.100.%';

-- 从库只读账号（数仓同步脚本使用）
CREATE USER IF NOT EXISTS 'uc_ro'@'10.81.70.%' IDENTIFIED BY 'UcRo#Sync2026';
GRANT SELECT ON ucenter.user_account TO 'uc_ro'@'10.81.70.%';

-- 备份账号
CREATE USER IF NOT EXISTS 'bak_ucenter'@'10.81.10.%' IDENTIFIED BY 'Bak#Uc-2025nightly';
GRANT SELECT, LOCK TABLES, SHOW VIEW, EVENT, TRIGGER, RELOAD, REPLICATION CLIENT ON *.* TO 'bak_ucenter'@'10.81.10.%';

-- 风控临时账号模板（DBA 按审批单开通，到期 DROP）
-- CREATE USER 'tmp_risk_<name>'@'10.81.10.20' IDENTIFIED BY '<审批单上的初始口令>';
-- GRANT SELECT ON ucenter.user_account TO 'tmp_risk_<name>'@'10.81.10.20';
-- GRANT SELECT ON ucenter.user_realname TO 'tmp_risk_<name>'@'10.81.10.20';

FLUSH PRIVILEGES;

-- 统计视图：按日注册量
CREATE OR REPLACE VIEW v_daily_reg AS
SELECT DATE(reg_time) AS d, reg_channel, COUNT(*) AS n
FROM user_account
GROUP BY DATE(reg_time), reg_channel;

-- 注销冷静期到期处理（由 uc-job 每日 03:00 调用）
DELIMITER //
CREATE PROCEDURE IF NOT EXISTS sp_finish_deregister()
BEGIN
  UPDATE user_account SET status = 9, mobile = CONCAT('del_', user_id), nickname = NULL
  WHERE status = 3 AND updated_at < NOW() - INTERVAL 15 DAY;
  DELETE r FROM user_realname r JOIN user_account a ON a.user_id = r.user_id WHERE a.status = 9;
  DELETE b FROM user_bankcard b JOIN user_account a ON a.user_id = b.user_id WHERE a.status = 9;
END //
DELIMITER ;
