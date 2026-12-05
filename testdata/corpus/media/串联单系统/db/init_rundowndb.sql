-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- rundowndb 测试库初始化：国庆串联单流程改造联调用，数据取自 2026-09-28 生产库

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
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (1, 'rd_admin', '系统管理员', '技术中心', '2e25e0bfa2cae93679d813897a729c5b', 'admin', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (2, 'fang.ruoxi', '方若溪', '新闻中心', '8e9d6c2fab257c8477b86e6d9c2d9084', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (3, 'yan.pengfei', '晏鹏飞', '新闻中心', '0aa7654ab8c665747a610605dcb873ea', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (4, 'yu.ting', '喻婷', '新闻中心', '222bf113367cb1cca3ece46df7e427fd', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (5, 'ji.hongwei', '计宏伟', '新闻中心', '16f2bee043bbcb436bb4f3bcd54cfc06', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (6, 'zhen.xiaoman', '甄小满', '新闻中心', '13210b553cbf2e3a96cedf8f651f1110', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (7, 'luo.zimo', '骆子墨', '新媒体中心', '8452d185f0e617d6523cc48a752f6fe2', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (8, 'niu.kexin', '钮可欣', '新媒体中心', '6f5e44b7cbae5997082aa12b04f9a4c4', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (9, 'zhai.haoran', '翟浩然', '新媒体中心', '0e765d3567a5c201c53e5c8dc0b1463d', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (10, 'lan.xinyue', '蓝心悦', '新媒体中心', 'b5601244066bdd81c28ab936e7ca4b59', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (11, 'ran.li', '冉立', '新媒体中心', 'beed8512a17e1c50dac351ce3505d527', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (12, 'shen.weidong', '申卫东', '总编室', '7bb189a569f0ec285ec1ac62a1b160f7', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (13, 'ju.mingyue', '鞠明月', '总编室', '529040aeec45361e6c1a36c2917c5dfb', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (14, 'chu.xiaofeng', '储晓峰', '总编室', 'eef62d30350b4c809bcafd81369aa0ba', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (15, 'kan.haitao', '阚海涛', '节目制作部', '35e8dd6e66a11006a0837a68c23329d9', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (16, 'sang.yu', '桑语', '节目制作部', 'c1839a72d9e319494f9026f88f2a5d23', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (17, 'fan.jingyi', '樊静怡', '节目制作部', 'cce767f7a97fd486afbaa0fcc02487d8', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (18, 'zhong.wei', '仲伟', '节目制作部', 'dc2c699b42dc350ed2dcd6fefa0c920e', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (19, 'qi.dong', '戚东', '节目制作部', '46245275a2ca1a79aa2f89d705db8d7f', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (20, 'mo.yanqiu', '莫砚秋', '节目制作部', 'ca52a45db9df3d501ebc01d90a60579e', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (21, 'ruan.qingshan', '阮青山', '新媒体中心', '2cba094bc37cc368e2fbecfd1a7357f4', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (22, 'gui.xiaolan', '桂晓澜', '新媒体中心', 'f0e352eff56833ac53e405a06ee923d8', 'editor', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "pwd_md5", "role", "status") VALUES (23, 'yong.qianfan', '雍千帆', '节目制作部', '62ec4feb692344e620debb610b65a4c3', 'editor', 1);

CREATE TABLE "sys_role" (
  "id" integer NOT NULL,
  "code" varchar(16),
  "name" varchar(32),
  PRIMARY KEY ("id")
);
INSERT INTO "sys_role" ("id", "code", "name") VALUES (1, 'admin', '系统管理');
INSERT INTO "sys_role" ("id", "code", "name") VALUES (2, 'chief', '值班总编');
INSERT INTO "sys_role" ("id", "code", "name") VALUES (3, 'producer', '制片人');
INSERT INTO "sys_role" ("id", "code", "name") VALUES (4, 'editor', '编辑');
INSERT INTO "sys_role" ("id", "code", "name") VALUES (5, 'reviewer', '审稿');

CREATE TABLE "sys_config" (
  "k" varchar(64),
  "v" varchar(256)
);

CREATE TABLE "rundown_item" (
  "id" integer NOT NULL,
  "rundown_no" varchar(32),
  "show_name" varchar(32),
  "show_date" date,
  "editor" varchar(32),
  "status" varchar(16),
  PRIMARY KEY ("id")
);
COMMENT ON TABLE "rundown_item" IS '串联单';
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (1, 'RD-20261001-01', '泱州新闻', '2026-10-01', '方若溪', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (2, 'RD-20261001-02', '午间新闻', '2026-10-01', '晏鹏飞', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (3, 'RD-20261001-03', '早安泱州', '2026-10-01', '喻婷', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (4, 'RD-20261001-04', '临湖夜话', '2026-10-01', '计宏伟', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (5, 'RD-20261001-05', '国庆特别直播', '2026-10-01', '甄小满', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (6, 'RD-20261002-01', '泱州新闻', '2026-10-02', '骆子墨', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (7, 'RD-20261002-02', '午间新闻', '2026-10-02', '方若溪', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (8, 'RD-20261002-03', '早安泱州', '2026-10-02', '晏鹏飞', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (9, 'RD-20261002-04', '临湖夜话', '2026-10-02', '喻婷', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (10, 'RD-20261002-05', '国庆特别直播', '2026-10-02', '计宏伟', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (11, 'RD-20261003-01', '泱州新闻', '2026-10-03', '甄小满', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (12, 'RD-20261003-02', '午间新闻', '2026-10-03', '骆子墨', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (13, 'RD-20261003-03', '早安泱州', '2026-10-03', '方若溪', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (14, 'RD-20261003-04', '临湖夜话', '2026-10-03', '晏鹏飞', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (15, 'RD-20261003-05', '国庆特别直播', '2026-10-03', '喻婷', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (16, 'RD-20261004-01', '泱州新闻', '2026-10-04', '计宏伟', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (17, 'RD-20261004-02', '午间新闻', '2026-10-04', '甄小满', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (18, 'RD-20261004-03', '早安泱州', '2026-10-04', '骆子墨', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (19, 'RD-20261004-04', '临湖夜话', '2026-10-04', '方若溪', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (20, 'RD-20261004-05', '国庆特别直播', '2026-10-04', '晏鹏飞', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (21, 'RD-20261005-01', '泱州新闻', '2026-10-05', '喻婷', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (22, 'RD-20261005-02', '午间新闻', '2026-10-05', '计宏伟', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (23, 'RD-20261005-03', '早安泱州', '2026-10-05', '甄小满', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (24, 'RD-20261005-04', '临湖夜话', '2026-10-05', '骆子墨', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (25, 'RD-20261005-05', '国庆特别直播', '2026-10-05', '方若溪', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (26, 'RD-20261006-01', '泱州新闻', '2026-10-06', '晏鹏飞', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (27, 'RD-20261006-02', '午间新闻', '2026-10-06', '喻婷', '编辑中');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (28, 'RD-20261006-03', '早安泱州', '2026-10-06', '计宏伟', '已三审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (29, 'RD-20261006-04', '临湖夜话', '2026-10-06', '甄小满', '已二审');
INSERT INTO "rundown_item" ("id", "rundown_no", "show_name", "show_date", "editor", "status") VALUES (30, 'RD-20261006-05', '国庆特别直播', '2026-10-06', '骆子墨', '编辑中');

CREATE INDEX idx_item_date ON rundown_item (show_date);
INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'Rd#Smtp2024');
INSERT INTO sys_config (k, v) VALUES ('wire.api.token', 'wire-ysnews-7d2c90b4e1a6');
UPDATE sys_user SET status = 0 WHERE account = 'guest';
