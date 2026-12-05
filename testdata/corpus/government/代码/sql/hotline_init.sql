-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/* 12345 热线系统初始化脚本（SQL Server）。
   用于新建测试库或灾备库：建表、写入基础字典、创建系统管理员，并给报表账号授权。
   维护：黎建业（热线系统管理员）  2026-03 */
USE master;
GO
IF DB_ID('HotlineDB') IS NULL
    CREATE DATABASE HotlineDB COLLATE Chinese_PRC_CI_AS;
GO
USE HotlineDB;
GO

CREATE TABLE dbo.hl_user (
    user_id        INT IDENTITY(1,1) PRIMARY KEY,
    login_name     NVARCHAR(40) NOT NULL UNIQUE,
    display_name   NVARCHAR(40) NOT NULL,
    password_hash  CHAR(64) NOT NULL,
    salt           CHAR(16) NOT NULL,
    role_code      VARCHAR(20) NOT NULL,
    enabled        BIT NOT NULL DEFAULT 1,
    created_at     DATETIME NOT NULL DEFAULT GETDATE()
);

CREATE TABLE dbo.hl_category (
    category_id    INT PRIMARY KEY,
    parent_id      INT NULL,
    category_name  NVARCHAR(60) NOT NULL,
    default_dept   NVARCHAR(60) NULL,
    sla_hours      INT NOT NULL DEFAULT 72
);

CREATE TABLE dbo.hl_call (
    call_id        BIGINT PRIMARY KEY,
    caller_phone   VARCHAR(20) NULL,
    state          VARCHAR(12) NOT NULL,
    agent_no       VARCHAR(10) NULL,
    talk_seconds   INT NULL,
    started_at     DATETIME NOT NULL,
    updated_at     DATETIME NULL
);

CREATE TABLE dbo.hl_ticket (
    ticket_no      VARCHAR(16) PRIMARY KEY,
    call_id        BIGINT NULL REFERENCES dbo.hl_call(call_id),
    category_id    INT NOT NULL REFERENCES dbo.hl_category(category_id),
    caller_name    NVARCHAR(40) NULL,
    caller_phone   VARCHAR(20) NULL,
    content        NVARCHAR(2000) NOT NULL,
    status         VARCHAR(12) NOT NULL DEFAULT 'NEW',
    created_at     DATETIME NOT NULL DEFAULT GETDATE(),
    first_response_seconds INT NULL
);
GO

CREATE INDEX ix_ticket_status ON dbo.hl_ticket (status, created_at);
CREATE INDEX ix_call_started ON dbo.hl_call (started_at);
GO

INSERT INTO dbo.hl_category (category_id, parent_id, category_name, default_dept, sla_hours) VALUES
 (1, NULL, N'城市管理', N'市综合行政执法局', 72),
 (11, 1, N'占道经营', N'市综合行政执法局', 48),
 (12, 1, N'噪音扰民', N'市生态环境局', 72),
 (2, NULL, N'社会保障', N'市人力资源和社会保障局', 120),
 (21, 2, N'养老保险', N'市人力资源和社会保障局', 120),
 (3, NULL, N'住房保障', N'市住房和城乡建设局', 120),
 (4, NULL, N'政务服务', N'市政务服务和数据管理局', 48);
GO

-- 系统管理员与班长账号：哈希为 SHA-256(salt + 口令)，初始口令见热线系统运维手册
INSERT INTO dbo.hl_user (login_name, display_name, password_hash, salt, role_code) VALUES
 ('rx_admin', N'系统管理员', '0f3a65a7624ad8d10b8c901570881935ec51ab698ea211243b13292a3de209a5', '7c1e9a40b25d83f6', 'ADMIN'),
 ('lijianye', N'黎建业', '94e021cb3fa187824091245693176294c2427e9cec52979b145f65940d2f1933', 'a93f60d1c4e87b25', 'ADMIN'),
 ('fengxiaoyan', N'冯小燕', 'dd12110a6f5e51b2cf95dc6199915ce386f7dab43ed9c32d80a4990c103e64ec', '2d57e8b0911fca64', 'LEADER');
GO

-- 报表与同步账号授权
CREATE LOGIN rx_report WITH PASSWORD = 'Rpt#Hot2026r', CHECK_POLICY = OFF;
CREATE USER rx_report FOR LOGIN rx_report;
GRANT SELECT ON SCHEMA::dbo TO rx_report;
GO

-- 每天 06:00 由作业调用：把超过时限仍未办结的工单标记为超期，供督办员当天处理
CREATE PROCEDURE dbo.sp_mark_overdue
AS
BEGIN
    SET NOCOUNT ON;
    UPDATE t
       SET t.status = 'OVERDUE'
      FROM dbo.hl_ticket t
      JOIN dbo.hl_category c ON c.category_id = t.category_id
     WHERE t.status IN ('NEW', 'PROCESSING')
       AND DATEDIFF(HOUR, t.created_at, GETDATE()) > c.sla_hours;
END;
GO
