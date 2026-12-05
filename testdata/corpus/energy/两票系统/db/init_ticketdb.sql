-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- 两票系统初始化脚本（2026-02 生产环境导出）

CREATE TABLE "sys_user" (
  "id" integer NOT NULL,
  "account" varchar(32),
  "name" varchar(32),
  "dept" varchar(32),
  "pwd_md5" char(32),
  "role" varchar(16),
  "status" smallint,
  PRIMARY KEY ("id")
);
COMMENT ON TABLE "sys_user" IS '用户表';
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (1, 'ticket_admin', '系统管理员', '信息中心', 'e41ca58c94002055b2e9f69144deebf5', 'admin', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (2, 'shao.lixin', '邵立新', '生产技术部', 'cb5e30bbf6590b3f30411306af4e5ba6', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (3, 'he.zixuan', '贺子轩', '生产技术部', '44ffa938b6c30d00056f2ad57c0fb013', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (4, 'gu.siqi', '顾思琪', '生产技术部', '8b8b7aace4663c6ce2379f2df4b2537d', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (5, 'mo.junfeng', '莫俊峰', '生产技术部', '26585f9cdc0fff804159d178f473f8b2', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (6, 'wei.haiyan', '韦海燕', '调度中心', '0a33406aa6b673467ebf0934d608b312', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (7, 'qin.hao', '覃浩', '调度中心', '94892dfb4450236d204d7798640deb42', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (8, 'long.xinyi', '龙欣怡', '调度中心', 'e7a46af43782beb227d0db53213c90ec', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (9, 'kong.dehua', '孔德华', '调度中心', 'a03018937fe512c6aba756c2e92fb6ae', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (10, 'li.chen', '黎晨', '调度中心', 'fce3f0fbdf36baedb7f7b62ef71c84d2', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (11, 'liang.jianwen', '梁建文', '信息中心', '5a0903644cdae3eb1b87e1d93e79d853', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (12, 'bai.yu', '白宇', '信息中心', '2ff5951493caf5e6cc2e68f704809b94', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (13, 'zou.zihan', '邹梓涵', '信息中心', '3a0257426272b70d0ceffd4fce1324ab', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (14, 'yin.lei', '尹磊', '信息中心', '1e65307dc7b30744201ba700ecfbc425', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (15, 'xue.wen', '薛文', '信息中心', '13d1c20bd72a5fab4513abb4e7c3eab3', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (16, 'duan.peng', '段鹏', '信息中心', 'a8a9039bad4784b860fabbb9a46d78eb', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (17, 'lei.ting', '雷婷', '信息中心', '43e165f164850bb538fb29589126bbbf', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (18, 'zhong.xiaodong', '钟晓东', '安全环保部', '0ac1910c30f2a93ac46d2a28dcdcb667', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (19, 'hou.xue', '侯雪', '安全环保部', 'ce15c0d9e04436d6d539993fe645140e', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (20, 'shi.qiang', '史强', '安全环保部', '4b3e70ce52739b1a8beffa7be57e4a88', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (21, 'tao.hongmei', '陶红梅', '安全环保部', '07e5453855976e92b1d4cb82d7d92aed', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (22, 'tian.zhiguo', '田志国', '燃料管理部', 'cddac7b1950606a2277ac7ab6bd255c1', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (23, 'fu.xiuxia', '付秀霞', '燃料管理部', 'a4bc420d490f0369dbdba34467702c68', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (24, 'fang.jun', '方俊', '燃料管理部', '86e06e24af636cf8b94b1a19b9c7a3b7', 'user', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (25, 'xiong.na', '熊娜', '燃料管理部', '5d5377532da3d882ef320f995d986604', 'user', 1);

CREATE TABLE "sys_role" (
  "id" integer NOT NULL,
  "code" varchar(16),
  "name" varchar(32),
  PRIMARY KEY ("id")
);
INSERT INTO "sys_role" ("id", "code", "name") VALUES (1, 'admin', '系统管理');
INSERT INTO "sys_role" ("id", "code", "name") VALUES (2, 'signer', '工作票签发人');
INSERT INTO "sys_role" ("id", "code", "name") VALUES (3, 'leader', '工作负责人');
INSERT INTO "sys_role" ("id", "code", "name") VALUES (4, 'permit', '许可人');
INSERT INTO "sys_role" ("id", "code", "name") VALUES (5, 'user', '普通用户');

CREATE TABLE "sys_config" (
  "k" varchar(64),
  "v" varchar(256)
);

CREATE TABLE "work_ticket" (
  "id" integer NOT NULL,
  "ticket_no" varchar(32),
  "kind" varchar(16),
  "device" varchar(64),
  "leader" varchar(32),
  "signer" varchar(32),
  "status" varchar(16),
  PRIMARY KEY ("id")
);
COMMENT ON TABLE "work_ticket" IS '工作票';
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (1, 'CJ-DQ-2026-0210', '电气一种', '1号炉A送风机', '秦立', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (2, 'CJ-RJ-2026-0211', '热机', '1号机凝结水泵A', '邱桂英', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (3, 'CJ-RJ-2026-0212', '热机', '6kV IA段开关柜', '姚静', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (4, 'CJ-DQ-2026-0213', '电气一种', '输煤皮带3A', '戴敏', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (5, 'CJ-RJ-2026-0214', '热机', '#1主变冷却器', '莫芳', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (6, 'CJ-RJ-2026-0215', '热机', '化学除盐水泵B', '汤明', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (7, 'CJ-DQ-2026-0216', '电气一种', '1号机EH油泵', '秦立', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (8, 'CJ-RJ-2026-0217', '热机', '脱硫浆液循环泵C', '邱桂英', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (9, 'CJ-RJ-2026-0218', '热机', '1号炉A送风机', '姚静', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (10, 'CJ-DQ-2026-0219', '电气一种', '1号机凝结水泵A', '戴敏', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (11, 'CJ-RJ-2026-0220', '热机', '6kV IA段开关柜', '莫芳', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (12, 'CJ-RJ-2026-0221', '热机', '输煤皮带3A', '汤明', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (13, 'CJ-DQ-2026-0222', '电气一种', '#1主变冷却器', '秦立', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (14, 'CJ-RJ-2026-0223', '热机', '化学除盐水泵B', '邱桂英', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (15, 'CJ-RJ-2026-0224', '热机', '1号机EH油泵', '姚静', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (16, 'CJ-DQ-2026-0225', '电气一种', '脱硫浆液循环泵C', '戴敏', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (17, 'CJ-RJ-2026-0226', '热机', '1号炉A送风机', '莫芳', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (18, 'CJ-RJ-2026-0227', '热机', '1号机凝结水泵A', '汤明', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (19, 'CJ-DQ-2026-0228', '电气一种', '6kV IA段开关柜', '秦立', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (20, 'CJ-RJ-2026-0229', '热机', '输煤皮带3A', '邱桂英', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (21, 'CJ-RJ-2026-0230', '热机', '#1主变冷却器', '姚静', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (22, 'CJ-DQ-2026-0231', '电气一种', '化学除盐水泵B', '戴敏', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (23, 'CJ-RJ-2026-0232', '热机', '1号机EH油泵', '莫芳', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (24, 'CJ-RJ-2026-0233', '热机', '脱硫浆液循环泵C', '汤明', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (25, 'CJ-DQ-2026-0234', '电气一种', '1号炉A送风机', '秦立', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (26, 'CJ-RJ-2026-0235', '热机', '1号机凝结水泵A', '邱桂英', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (27, 'CJ-RJ-2026-0236', '热机', '6kV IA段开关柜', '姚静', '秦立', '待签发');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (28, 'CJ-DQ-2026-0237', '电气一种', '输煤皮带3A', '戴敏', '龚春兰', '已终结');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (29, 'CJ-RJ-2026-0238', '热机', '#1主变冷却器', '莫芳', '江涛', '已许可');
INSERT INTO "work_ticket" ("id", "ticket_no", "kind", "device", "leader", "signer", "status") VALUES (30, 'CJ-RJ-2026-0239', '热机', '化学除盐水泵B', '汤明', '秦立', '待签发');

CREATE INDEX idx_user_dept ON sys_user (dept);
CREATE INDEX idx_ticket_status ON work_ticket (status);
INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'Tkt#Mail2024');
UPDATE sys_user SET status = 0 WHERE account = 'guest';
