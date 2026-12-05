-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- ITSM 工单系统初始化脚本（2026-04 升级前从生产库导出）

CREATE TABLE `sys_user` (
  `id` integer NOT NULL,
  `account` varchar(32),
  `name` varchar(32),
  `dept` varchar(32),
  `pwd_md5` char(32),
  `role` varchar(16),
  `status` smallint,
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='用户表';
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (1, 'itsm_admin', '系统管理员', 'IT 支撑中心', 'a3192db012074ef91354b10310758ff1', 'admin', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (2, 'du.guoliang', '杜国梁', '网络运维中心', '99a0bba2d505384c2eaf0f414ef0ef05', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (3, 'wei.chenhao', '卫宸浩', '网络运维中心', '461b21f05779d9104b63335503aab9e0', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (4, 'su.wanqing', '苏婉清', '网络运维中心', '978321f58c78269b7865a06bd6ffb66f', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (5, 'cheng.ziang', '程子昂', '网络运维中心', '3883c2537e8720acbea5f3ae8382c0e1', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (6, 'pan.zhenyu', '潘振宇', '网络运维中心', '32ebf5e86080d5461c38d486aa6a9bc5', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (7, 'feng.yaqin', '冯雅琴', '网络运维中心', '14d23cb147a9561606f3aa2d8775b6f9', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (8, 'cai.mingxuan', '蔡明轩', '网络运维中心', '0f3303103d934a93549e1722ca592016', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (9, 'wei.yiming', '魏一鸣', '网络运维中心', '39a20e2eee32dd3303549a113e45dd03', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (10, 'shen.liqun', '沈立群', 'IT 支撑中心', '662f25e4a8711724970c52ff7f58ab0f', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (11, 'fei.junling', '费俊岭', 'IT 支撑中心', '848ed3191316594a7d1f029dfa04f3db', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (12, 'xu.jianing', '许佳宁', 'IT 支撑中心', '9e15c61a3ce24cb1ce85606b7183a767', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (13, 'cao.wenbo', '曹文博', 'IT 支撑中心', 'e52506f687431a94801a6da479611374', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (14, 'ke.yanqing', '柯砚青', 'IT 支撑中心', '987d27bc4acf2a7192ffe71187da96cd', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (15, 'lu.xinyan', '陆欣妍', 'IT 支撑中心', 'f18347145c15145e44cdb7eb6d512538', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (16, 'han.xu', '韩旭', 'IT 支撑中心', '8925a98887972fccf6cb2f2b57cd2265', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (17, 'peng.xiaofeng', '彭晓峰', 'IT 支撑中心', 'b596e2d7302c6ed04c7927fe5de9dc02', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (18, 'fan.zhiwei', '范志伟', '政企事业部', '4b9707590bc5ed087cedf26f02629348', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (19, 'qi.lina', '戚丽娜', '政企事业部', '8bfae9ca3816567718b8d9985ec4c4dc', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (20, 'qi.haoran', '齐浩然', '政企事业部', '6751a72dede70ccf380485eca2403adc', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (21, 'deng.qiuyue', '邓秋月', '政企事业部', '38ac72b76a3fc2a0e7025570747d94c7', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (22, 'shang.meiling', '尚美玲', '客户服务中心', 'bf11633c6699e269ffa2261a4bce2823', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (23, 'liu.qing', '柳青', '客户服务中心', 'ce06b39d4acfe89a95bb112eea65179b', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (24, 'ruan.jiayi', '阮佳怡', '客户服务中心', '4ea0bc02cb60bdda153c9a87002d65c8', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (25, 'jin.chenxi', '金晨曦', '客户服务中心', 'dbddb2d26526bb65937aa0096623cd12', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (26, 'wen.xiaoguang', '温晓光', '客户服务中心', '8a187738977618f906c4124b60a77e74', 'agent', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `pwd_md5`, `role`, `status`) VALUES (27, 'lu.haitao', '鲁海涛', '网络安全部', 'c32c0004d126e8edbc93905a84c66e98', 'agent', 1);

CREATE TABLE `sys_group` (
  `id` integer NOT NULL,
  `code` varchar(16),
  `name` varchar(32),
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
INSERT INTO `sys_group` (`id`, `code`, `name`) VALUES (1, 'noc', '网管中心');
INSERT INTO `sys_group` (`id`, `code`, `name`) VALUES (2, 'bb', '宽带接入');
INSERT INTO `sys_group` (`id`, `code`, `name`) VALUES (3, 'core', '核心网');
INSERT INTO `sys_group` (`id`, `code`, `name`) VALUES (4, 'it', 'IT 支撑');
INSERT INTO `sys_group` (`id`, `code`, `name`) VALUES (5, 'sec', '网络安全');
INSERT INTO `sys_group` (`id`, `code`, `name`) VALUES (6, 'idc', 'IDC 运维');

CREATE TABLE `sys_config` (
  `k` varchar(64),
  `v` varchar(256)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE `ticket` (
  `id` integer NOT NULL,
  `ticket_no` varchar(32),
  `kind` varchar(16),
  `reporter` varchar(32),
  `group_code` varchar(16),
  `status` varchar(16),
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='工单';
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (1, 'INC-2026-07-0300', '宽带故障', '杜国梁', 'noc', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (2, 'INC-2026-07-0307', '专线故障', '卫宸浩', 'bb', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (3, 'CHG-2026-07-0314', '变更', '苏婉清', 'core', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (4, 'INC-2026-07-0321', '投诉转办', '程子昂', 'it', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (5, 'INC-2026-07-0328', '账号申请', '潘振宇', 'sec', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (6, 'INC-2026-07-0335', '安全事件', '冯雅琴', 'idc', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (7, 'INC-2026-07-0342', '宽带故障', '蔡明轩', 'noc', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (8, 'INC-2026-07-0349', '专线故障', '魏一鸣', 'bb', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (9, 'CHG-2026-07-0356', '变更', '沈立群', 'core', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (10, 'INC-2026-07-0363', '投诉转办', '费俊岭', 'it', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (11, 'INC-2026-07-0370', '账号申请', '许佳宁', 'sec', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (12, 'INC-2026-07-0377', '安全事件', '曹文博', 'idc', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (13, 'INC-2026-08-0384', '宽带故障', '柯砚青', 'noc', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (14, 'INC-2026-08-0391', '专线故障', '陆欣妍', 'bb', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (15, 'CHG-2026-08-0398', '变更', '韩旭', 'core', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (16, 'INC-2026-08-0405', '投诉转办', '彭晓峰', 'it', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (17, 'INC-2026-08-0412', '账号申请', '范志伟', 'sec', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (18, 'INC-2026-08-0419', '安全事件', '戚丽娜', 'idc', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (19, 'INC-2026-08-0426', '宽带故障', '齐浩然', 'noc', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (20, 'INC-2026-08-0433', '专线故障', '邓秋月', 'bb', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (21, 'CHG-2026-08-0440', '变更', '杜国梁', 'core', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (22, 'INC-2026-08-0447', '投诉转办', '卫宸浩', 'it', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (23, 'INC-2026-08-0454', '账号申请', '苏婉清', 'sec', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (24, 'INC-2026-08-0461', '安全事件', '程子昂', 'idc', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (25, 'INC-2026-09-0468', '宽带故障', '潘振宇', 'noc', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (26, 'INC-2026-09-0475', '专线故障', '冯雅琴', 'bb', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (27, 'CHG-2026-09-0482', '变更', '蔡明轩', 'core', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (28, 'INC-2026-09-0489', '投诉转办', '魏一鸣', 'it', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (29, 'INC-2026-09-0496', '账号申请', '沈立群', 'sec', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (30, 'INC-2026-09-0503', '安全事件', '费俊岭', 'idc', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (31, 'INC-2026-09-0510', '宽带故障', '许佳宁', 'noc', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (32, 'INC-2026-09-0517', '专线故障', '曹文博', 'bb', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (33, 'CHG-2026-09-0524', '变更', '柯砚青', 'core', '待审批');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (34, 'INC-2026-09-0531', '投诉转办', '陆欣妍', 'it', '已关闭');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (35, 'INC-2026-09-0538', '账号申请', '韩旭', 'sec', '处理中');
INSERT INTO `ticket` (`id`, `ticket_no`, `kind`, `reporter`, `group_code`, `status`) VALUES (36, 'INC-2026-09-0545', '安全事件', '彭晓峰', 'idc', '待审批');

CREATE INDEX idx_ticket_group ON ticket (group_code);
CREATE INDEX idx_ticket_status ON ticket (status);
INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'Itsm#Mail2024');
INSERT INTO sys_config (k, v) VALUES ('ldap.bind.password', 'Jy-AD#Adm!u7w');
UPDATE sys_user SET status = 0 WHERE account = 'guest';
