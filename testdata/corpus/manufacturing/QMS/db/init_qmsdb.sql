-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- QMS 追溯链演示环境建库脚本（2026-10 宁佳慧从生产库导出，含用户表）

CREATE TABLE "sys_user" (
  "id" integer NOT NULL,
  "account" varchar(32),
  "name" varchar(32),
  "dept" varchar(32),
  "email" varchar(64),
  "pwd_md5" char(32),
  "role" varchar(16),
  "status" smallint,
  PRIMARY KEY ("id")
);
COMMENT ON TABLE "sys_user" IS '用户表';
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (1, 'qms_admin', '系统管理员', '信息管理部', 'qms_admin@hengjun-equip.example', '04f0cdaaf99bcdecc9056f1ea5c2e4ca', 'admin', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (2, 'ge.jianping', '葛建平', '工艺部', 'ge.jianping@hengjun-equip.example', 'e841fd39ce581a1a13159ee82275c769', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (3, 'zhai.zhichao', '翟志超', '工艺部', 'zhai.zhichao@hengjun-equip.example', 'a781998b103120809f3069c846cd227b', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (4, 'sui.lina', '隋丽娜', '工艺部', 'sui.lina@hengjun-equip.example', 'c309ae71cf3a4a177315456e8b15d78c', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (5, 'ran.qihang', '冉启航', '工艺部', 'ran.qihang@hengjun-equip.example', '78a73e484c52909873337bb768432c83', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (6, 'shi.meiling', '施美玲', '质量部', 'shi.meiling@hengjun-equip.example', 'a3e50c7e01ec29a236b0771ecc5d9639', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (7, 'pang.guoqing', '庞国庆', '质量部', 'pang.guoqing@hengjun-equip.example', 'f31b27ab42b1a493e51e6bc7c3cd3eaf', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (8, 'miao.xinyan', '苗欣妍', '质量部', 'miao.xinyan@hengjun-equip.example', '7ee83d4870704f91afe8612eb811d07e', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (9, 'bao.wenjie', '鲍文杰', '质量部', 'bao.wenjie@hengjun-equip.example', '85a62667a46c2f7819c6153e63deb8c0', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (10, 'zhen.haitao', '甄海涛', '采购部', 'zhen.haitao@hengjun-equip.example', '7577d478cdf1cd8f0709c5b6bbb4fc34', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (11, 'huo.yuting', '霍玉婷', '采购部', 'huo.yuting@hengjun-equip.example', 'f179c7e60d60b2800e74458f552eba6e', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (12, 'guan.simin', '管思敏', '采购部', 'guan.simin@hengjun-equip.example', 'ebb4909479a4d4c26677bc2edd0cb380', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (13, 'pu.kai', '濮凯', '采购部', 'pu.kai@hengjun-equip.example', '08d62eb84830082660f707832168ec00', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (14, 'luan.desheng', '栾德胜', '装配车间', 'luan.desheng@hengjun-equip.example', '04a58c4c21cbf7fdd950562dcf0d5187', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (15, 'shen.guodong', '申国栋', '装配车间', 'shen.guodong@hengjun-equip.example', '89fd0d6eb96fdfb3401be7844abb8407', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (16, 'bao.zhigang', '包志刚', '装配车间', 'bao.zhigang@hengjun-equip.example', 'cd454fa68752ae1b94efe515fb1c5b5e', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (17, 'ji.chunyan', '嵇春燕', '装配车间', 'ji.chunyan@hengjun-equip.example', '8c9f75aa07b4316857dd4f8550f2e37c', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (18, 'shang.wei', '尚伟', '装配车间', 'shang.wei@hengjun-equip.example', 'ef37574c6e4ed875764d6bb7957adcb5', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (19, 'qiu.le', '仇乐', '装配车间', 'qiu.le@hengjun-equip.example', '324bf943ef79ec47cfc44dd8e02f4886', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (20, 'ji.changqing', '季长青', '设备动力部', 'ji.changqing@hengjun-equip.example', '215180dcd8f72a33f819a79506eb7372', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (21, 'ruan.junjie', '阮俊杰', '设备动力部', 'ruan.junjie@hengjun-equip.example', '0377000cd487bc4b90c18586e8d0a595', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (22, 'ying.xuefeng', '应雪峰', '设备动力部', 'ying.xuefeng@hengjun-equip.example', '09daca95e23074bf6c7b254c11487191', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (23, 'sang.hongxia', '桑红霞', '设备动力部', 'sang.hongxia@hengjun-equip.example', 'efbad99007665381e9f843cfb87513a1', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (24, 'mi.lichen', '宓立辰', '研发中心', 'mi.lichen@hengjun-equip.example', '2b44fa0cf0c94cc33181505814d498c7', 'inspector', 1);
INSERT INTO "sys_user" ("id", "account", "name", "dept", "email", "pwd_md5", "role", "status") VALUES (25, 'ouyang.qing', '欧阳清', '研发中心', 'ouyang.qing@hengjun-equip.example', 'b32650bceccbf9db65981725f983bf0d', 'inspector', 1);

CREATE TABLE "sys_config" (
  "k" varchar(64),
  "v" varchar(256)
);

CREATE TABLE "trace_keypart" (
  "id" integer NOT NULL,
  "serial_no" varchar(24),
  "part" varchar(32),
  "lot_no" varchar(24),
  "supplier" varchar(32),
  "station" varchar(16),
  PRIMARY KEY ("id")
);
COMMENT ON TABLE "trace_keypart" IS '整机关键件追溯';
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (1, 'V850-26001', '主轴单元', 'LOT2610011', '鸿屹传动', 'L1-ST01');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (2, 'V850-26001', '摇篮转台', 'LOT2610012', '—', 'L1-ST02');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (3, 'V850-26001', '数控装置', 'LOT2610013', '栎川数控', 'L1-ST03');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (4, 'V850-26001', '滚珠丝杠 X', 'LOT2610014', '鸿屹传动', 'L1-ST04');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (5, 'V850-26001', '滚珠丝杠 Y', 'LOT2610015', '鸿屹传动', 'L1-ST05');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (6, 'V850-26001', '滚珠丝杠 Z', 'LOT2610016', '鸿屹传动', 'L1-ST06');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (7, 'V850-26001', '床身铸件', 'LOT2610017', '岱衡精密', 'L1-ST07');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (8, 'V850-26001', '立柱铸件', 'LOT2610018', '岱衡精密', 'L1-ST08');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (9, 'V850-26002', '主轴单元', 'LOT2610019', '鸿屹传动', 'L1-ST01');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (10, 'V850-26002', '摇篮转台', 'LOT2610020', '—', 'L1-ST02');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (11, 'V850-26002', '数控装置', 'LOT2610021', '栎川数控', 'L1-ST03');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (12, 'V850-26002', '滚珠丝杠 X', 'LOT2610022', '鸿屹传动', 'L1-ST04');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (13, 'V850-26002', '滚珠丝杠 Y', 'LOT2610023', '鸿屹传动', 'L1-ST05');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (14, 'V850-26002', '滚珠丝杠 Z', 'LOT2610024', '鸿屹传动', 'L1-ST06');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (15, 'V850-26002', '床身铸件', 'LOT2610025', '岱衡精密', 'L1-ST07');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (16, 'V850-26002', '立柱铸件', 'LOT2610026', '岱衡精密', 'L1-ST08');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (17, 'V850-26003', '主轴单元', 'LOT2610027', '鸿屹传动', 'L1-ST01');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (18, 'V850-26003', '摇篮转台', 'LOT2610028', '—', 'L1-ST02');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (19, 'V850-26003', '数控装置', 'LOT2610029', '栎川数控', 'L1-ST03');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (20, 'V850-26003', '滚珠丝杠 X', 'LOT2610030', '鸿屹传动', 'L1-ST04');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (21, 'V850-26003', '滚珠丝杠 Y', 'LOT2610031', '鸿屹传动', 'L1-ST05');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (22, 'V850-26003', '滚珠丝杠 Z', 'LOT2610032', '鸿屹传动', 'L1-ST06');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (23, 'V850-26003', '床身铸件', 'LOT2610033', '岱衡精密', 'L1-ST07');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (24, 'V850-26003', '立柱铸件', 'LOT2610034', '岱衡精密', 'L1-ST08');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (25, 'V850-26004', '主轴单元', 'LOT2610035', '鸿屹传动', 'L1-ST01');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (26, 'V850-26004', '摇篮转台', 'LOT2610036', '—', 'L1-ST02');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (27, 'V850-26004', '数控装置', 'LOT2610037', '栎川数控', 'L1-ST03');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (28, 'V850-26004', '滚珠丝杠 X', 'LOT2610038', '鸿屹传动', 'L1-ST04');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (29, 'V850-26004', '滚珠丝杠 Y', 'LOT2610039', '鸿屹传动', 'L1-ST05');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (30, 'V850-26004', '滚珠丝杠 Z', 'LOT2610040', '鸿屹传动', 'L1-ST06');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (31, 'V850-26004', '床身铸件', 'LOT2610041', '岱衡精密', 'L1-ST07');
INSERT INTO "trace_keypart" ("id", "serial_no", "part", "lot_no", "supplier", "station") VALUES (32, 'V850-26004', '立柱铸件', 'LOT2610042', '岱衡精密', 'L1-ST08');

CREATE INDEX idx_trace_serial ON trace_keypart (serial_no);
INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'QmsMail#2026');
INSERT INTO sys_config (k, v) VALUES ('mes.api.token', 'qms-mes-4e19c7b02a');
UPDATE sys_user SET status = 0 WHERE account = 'test';
