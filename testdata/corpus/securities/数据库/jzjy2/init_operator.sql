-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- 新一代集中交易柜员初始化脚本（2026-10 从旧柜台迁移生成）

CREATE TABLE "sys_operator" (
  "id" number(10) NOT NULL,
  "login_id" varchar2(32),
  "name" varchar2(32),
  "dept" varchar2(32),
  "pwd_md5" char(32),
  "role" varchar2(16),
  "status" number(1),
  PRIMARY KEY ("id")
);
COMMENT ON TABLE "sys_operator" IS '柜员表';
INSERT INTO "sys_operator" ("id", "login_id", "name", "dept", "pwd_md5", "role", "status") VALUES (1, 'admin', '系统管理员', '信息技术部', '0e7517141fb53f21ee439b355b5a1d0a', 'ADMIN', 1);
INSERT INTO "sys_operator" ("id", "login_id", "name", "dept", "pwd_md5", "role", "status") VALUES (2, 'gt_guanlan01', '冷静怡', '运营管理部', '68270bfdbd14cbab5e6402031e91a1b3', 'OPER', 1);
INSERT INTO "sys_operator" ("id", "login_id", "name", "dept", "pwd_md5", "role", "status") VALUES (3, 'gt_binhu01', '骆川', '运营管理部', '68270bfdbd14cbab5e6402031e91a1b3', 'OPER', 1);
INSERT INTO "sys_operator" ("id", "login_id", "name", "dept", "pwd_md5", "role", "status") VALUES (4, 'gt_linjiang01', '祁海', '运营管理部', '38f03b19056e38b4039a5a3066271b3b', 'OPER', 1);
INSERT INTO "sys_operator" ("id", "login_id", "name", "dept", "pwd_md5", "role", "status") VALUES (5, 'fk_rzrq01', '饶思齐', '风险管理部', '4ef5762c3bab03e0bc606cf92c470e40', 'OPER', 1);
INSERT INTO "sys_operator" ("id", "login_id", "name", "dept", "pwd_md5", "role", "status") VALUES (6, 'hg_check01', '郜子墨', '合规法务部', 'fe3584d04d8cb5de005f65cbd96aa11a', 'OPER', 1);
INSERT INTO "sys_operator" ("id", "login_id", "name", "dept", "pwd_md5", "role", "status") VALUES (7, 'qs_oper01', '谷雨', '清算托管部', 'e88fa55f69b5c4c65f99393b1d77079b', 'OPER', 1);
INSERT INTO "sys_operator" ("id", "login_id", "name", "dept", "pwd_md5", "role", "status") VALUES (8, 'jg_inst01', '韶华', '机构业务部', '28430b5b6799e2b6e1d1be734ff75209', 'OPER', 1);

CREATE TABLE "sys_branch" (
  "id" number(10) NOT NULL,
  "code" varchar2(8),
  "name" varchar2(64),
  PRIMARY KEY ("id")
);
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (1, '3101', '观澜路营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (2, '3102', '滨湖新区营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (3, '3103', '临江大道营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (4, '3104', '东港金融港营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (5, '3105', '南湾中山路营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (6, '3106', '鹭洲西湖路营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (7, '3107', '澄州高新区营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (8, '3108', '临江开发区营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (9, '3109', '观澜支江路营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (10, '3110', '滨湖大道营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (11, '3111', '鹭湾新城营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (12, '3112', '东港保税区营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (13, '3113', '南湾大学城营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (14, '3114', '澄州站前营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (15, '3115', '临江政务区营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (16, '3116', '观澜湖畔营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (17, '3117', '滨湖科创园营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (18, '3118', '鹭洲金融城营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (19, '3119', '东港自贸区营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (20, '3120', '南湾滨海营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (21, '3121', '澄州古城营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (22, '3122', '临江智造城营业部');
INSERT INTO "sys_branch" ("id", "code", "name") VALUES (23, '3123', '观澜汽车城营业部');

CREATE TABLE "sys_param" (
  "code" varchar2(32),
  "val" varchar2(256)
);
INSERT INTO "sys_param" ("code", "val") VALUES ('ORDER_MAX_QTY', '1000000');
INSERT INTO "sys_param" ("code", "val") VALUES ('MARGIN_WARN', '1.50');
INSERT INTO "sys_param" ("code", "val") VALUES ('MARGIN_CALL', '1.35');
INSERT INTO "sys_param" ("code", "val") VALUES ('MARGIN_CLOSE', '1.30');

CREATE TABLE "sys_operator_perm" (
  "id" number(10) NOT NULL,
  "login_id" varchar2(32),
  "perm" varchar2(32),
  PRIMARY KEY ("id")
);
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (1, 'admin', '开户');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (2, 'gt_guanlan01', '银证转账');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (3, 'gt_binhu01', '两融合同');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (4, 'gt_linjiang01', '参数维护');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (5, 'fk_rzrq01', '清算复核');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (6, 'hg_check01', '开户');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (7, 'qs_oper01', '银证转账');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (8, 'jg_inst01', '两融合同');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (9, 'admin', '参数维护');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (10, 'gt_guanlan01', '清算复核');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (11, 'gt_binhu01', '开户');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (12, 'gt_linjiang01', '银证转账');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (13, 'fk_rzrq01', '两融合同');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (14, 'hg_check01', '参数维护');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (15, 'qs_oper01', '清算复核');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (16, 'jg_inst01', '开户');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (17, 'admin', '银证转账');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (18, 'gt_guanlan01', '两融合同');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (19, 'gt_binhu01', '参数维护');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (20, 'gt_linjiang01', '清算复核');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (21, 'fk_rzrq01', '开户');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (22, 'hg_check01', '银证转账');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (23, 'qs_oper01', '两融合同');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (24, 'jg_inst01', '参数维护');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (25, 'admin', '清算复核');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (26, 'gt_guanlan01', '开户');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (27, 'gt_binhu01', '银证转账');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (28, 'gt_linjiang01', '两融合同');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (29, 'fk_rzrq01', '参数维护');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (30, 'hg_check01', '清算复核');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (31, 'qs_oper01', '开户');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (32, 'jg_inst01', '银证转账');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (33, 'admin', '两融合同');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (34, 'gt_guanlan01', '参数维护');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (35, 'gt_binhu01', '清算复核');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (36, 'gt_linjiang01', '开户');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (37, 'fk_rzrq01', '银证转账');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (38, 'hg_check01', '两融合同');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (39, 'qs_oper01', '参数维护');
INSERT INTO "sys_operator_perm" ("id", "login_id", "perm") VALUES (40, 'jg_inst01', '清算复核');

CREATE INDEX idx_oper_dept ON sys_operator (dept);
INSERT INTO sys_param (code, val) VALUES ('BANK_FTP_PASS', 'Qs#Clear2025');
INSERT INTO sys_param (code, val) VALUES ('OFFER_GW_PASS', 'Bp!Gw2024cg');
UPDATE sys_operator SET status = 0 WHERE login_id = 'gt_binhu01';
