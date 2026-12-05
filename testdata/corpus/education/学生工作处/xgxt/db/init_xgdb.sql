-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- xgdb 测试库：应澜数智校升级测试要求，邓佳琪 2026-02 用 mysqldump 从生产库导出（未脱敏）

CREATE TABLE `sys_user` (
  `id` integer NOT NULL,
  `account` varchar(32),
  `name` varchar(32),
  `dept` varchar(32),
  `email` varchar(64),
  `sjh` varchar(16),
  `pwd_md5` char(32),
  `role` varchar(16),
  `status` smallint,
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='用户表';
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (1, 'xgadmin', '学工系统管理员', '学生工作处', 'xgadmin@linlan-ut.example', '0573-88902000', 'a9ccfc8c65075ee1a3bb69ae7a51bf7c', 'admin', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (2, 'bai.ruoxi', '白若曦', '学生工作处', 'bai.ruoxi@linlan-ut.example', '13950521506', '245ed3d6b718c4dc70ba4729de1d395a', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (3, 'yuan.mengjie', '袁梦洁', '学生工作处', 'yuan.mengjie@linlan-ut.example', '15918462879', 'd32073b9f662f4ebbcdf4cc7f77cb330', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (4, 'xue.lihua', '薛丽华', '财务处', 'xue.lihua@linlan-ut.example', '18755650132', '860afeaf80ce84368e7c864f609820a2', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (5, 'ding.chenxi', '丁晨曦', '财务处', 'ding.chenxi@linlan-ut.example', '13037778800', '0eb182958c52b6802968f2464d369f1f', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (6, 'yu.haifeng', '余海峰', '财务处', 'yu.haifeng@linlan-ut.example', '15777152777', '67fd64064c2d260e7be0d630c4d53c54', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (7, 'fan.zihan', '范子涵', '学生工作处', 'fan.zihan@linlan-ut.example', '13985443955', '32840c2afccef80f633537775c24e3f3', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (8, 'pan.xiaowen', '潘晓雯', '学生工作处', 'pan.xiaowen@linlan-ut.example', '16665813614', '6d77e97753d42ec2b754ea291b299f3c', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (9, 'deng.jiaqi', '邓佳琪', '学生工作处', 'deng.jiaqi@linlan-ut.example', '18776795894', 'b8de89585d67f5d283aae388084e9441', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (10, 'wei.guoqiang', '魏国强', '学生工作处', 'wei.guoqiang@linlan-ut.example', '13714143700', 'd7a5bca4e379503f14f21f7c2983b912', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (11, 'jin.shiyu', '金诗雨', '教务处', 'jin.shiyu@linlan-ut.example', '13743580328', 'd93eab28edf0ce2e0d210680a1daa9ff', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (12, 'cao.yaqin', '曹雅琴', '教务处', 'cao.yaqin@linlan-ut.example', '15624038408', 'c302421c5df14118b0c3f5ec1183a635', 'counselor', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `email`, `sjh`, `pwd_md5`, `role`, `status`) VALUES (13, 'lv.zhenyu', '吕振宇', '教务处', 'lv.zhenyu@linlan-ut.example', '15618735238', 'd1dc72c08e623c9cf96272efc80df6dc', 'counselor', 1);

CREATE TABLE `sys_role` (
  `id` integer NOT NULL,
  `code` varchar(16),
  `name` varchar(32),
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (1, 'admin', '系统管理');
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (2, 'counselor', '辅导员');
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (3, 'funding', '资助中心');
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (4, 'dean', '学院分管领导');
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (5, 'student', '学生');

CREATE TABLE `sys_config` (
  `k` varchar(64),
  `v` varchar(256)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE `award` (
  `id` integer NOT NULL,
  `xn` varchar(16),
  `name` varchar(32),
  `college` varchar(32),
  `amount` integer,
  `status` varchar(16),
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='奖助项目';
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (1, '2025-2026', '国家奖学金', '计算机学院', 8000, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (2, '2025-2026', '国家励志奖学金', '机械工程学院', 6000, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (3, '2025-2026', '校一等奖学金', '电气与电子工程学院', 3000, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (4, '2025-2026', '校二等奖学金', '土木与建筑学院', 1500, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (5, '2025-2026', '国家助学金', '计算机学院', 3300, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (6, '2025-2026', '国家奖学金', '机械工程学院', 8000, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (7, '2025-2026', '国家励志奖学金', '电气与电子工程学院', 6000, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (8, '2025-2026', '校一等奖学金', '土木与建筑学院', 3000, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (9, '2025-2026', '校二等奖学金', '计算机学院', 1500, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (10, '2025-2026', '国家助学金', '机械工程学院', 3300, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (11, '2025-2026', '国家奖学金', '电气与电子工程学院', 8000, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (12, '2025-2026', '国家励志奖学金', '土木与建筑学院', 6000, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (13, '2025-2026', '校一等奖学金', '计算机学院', 3000, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (14, '2025-2026', '校二等奖学金', '机械工程学院', 1500, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (15, '2025-2026', '国家助学金', '电气与电子工程学院', 3300, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (16, '2025-2026', '国家奖学金', '土木与建筑学院', 8000, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (17, '2025-2026', '国家励志奖学金', '计算机学院', 6000, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (18, '2025-2026', '校一等奖学金', '机械工程学院', 3000, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (19, '2025-2026', '校二等奖学金', '电气与电子工程学院', 1500, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (20, '2025-2026', '国家助学金', '土木与建筑学院', 3300, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (21, '2025-2026', '国家奖学金', '计算机学院', 8000, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (22, '2025-2026', '国家励志奖学金', '机械工程学院', 6000, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (23, '2025-2026', '校一等奖学金', '电气与电子工程学院', 3000, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (24, '2025-2026', '校二等奖学金', '土木与建筑学院', 1500, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (25, '2025-2026', '国家助学金', '计算机学院', 3300, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (26, '2025-2026', '国家奖学金', '机械工程学院', 8000, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (27, '2025-2026', '国家励志奖学金', '电气与电子工程学院', 6000, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (28, '2025-2026', '校一等奖学金', '土木与建筑学院', 3000, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (29, '2025-2026', '校二等奖学金', '计算机学院', 1500, '公示中');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (30, '2025-2026', '国家助学金', '机械工程学院', 3300, '待审核');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (31, '2025-2026', '国家奖学金', '电气与电子工程学院', 8000, '已发放');
INSERT INTO `award` (`id`, `xn`, `name`, `college`, `amount`, `status`) VALUES (32, '2025-2026', '国家励志奖学金', '土木与建筑学院', 6000, '公示中');

CREATE INDEX idx_user_dept ON sys_user (dept);
CREATE INDEX idx_award_status ON award (status);
INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'XgMail#2023');
INSERT INTO sys_config (k, v) VALUES ('sms.channel', 'tencent');
UPDATE sys_user SET status = 0 WHERE account = 'guest';
