-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- 代理人管理系统初始化脚本（2026-02 生产环境导出，云帆信科提供）

CREATE TABLE `sys_user` (
  `id` integer NOT NULL,
  `account` varchar(32),
  `name` varchar(32),
  `dept` varchar(32),
  `mobile` varchar(16),
  `pwd_md5` char(32),
  `role` varchar(16),
  `status` smallint,
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='用户表';
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (1, 'agent_admin', '系统管理员', '信息技术部', '', '8c4dc58faa097c6b457522fdc0a4875d', 'admin', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (2, 'song.jingchuan', '宋景川', '信息技术部', '17317684968', '4e9c0796b2b8fd3e0f240733fd1bd8e3', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (3, 'cheng.lihang', '程立航', '信息技术部', '13784005919', 'ebb644ca4baf0452d84ca0a4b49a6ce1', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (4, 'xia.wanqing', '夏婉清', '信息技术部', '18521038721', '29afd3ac9d00b3f0cd42922450967ba9', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (5, 'qin.lang', '秦朗', '信息技术部', '18506919114', 'e2d4cf27f1c6a2972669550d5348a866', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (6, 'qi.wenbo', '戚文博', '信息技术部', '15565286725', '7812691453647806028ed19d0d2a1a4f', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (7, 'lu.jiaqi', '卢佳琪', '信息技术部', '18362518164', '6f37470994f2286f91bd9bda83381162', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (8, 'wan.zihao', '万子豪', '信息技术部', '18969622953', '9b82cfb1f4f930ddcfbe433e85115560', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (9, 'hang.xiaolei', '杭晓蕾', '信息技术部', '15796088487', '4cd2497190541c1c46591dcd21c955f5', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (10, 'min.haoran', '闵浩然', '信息技术部', '18216393517', '18ab68d61004148ac5e1ab375b4dfed0', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (11, 'wu.jianping', '邬建平', '个险事业部', '18023845488', '6a282a607b073004bd1b3540cefb92ce', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (12, 'pu.lijuan', '濮丽娟', '个险事业部', '13696201954', 'f1d524767bd5de554795c6447bac0a92', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (13, 'bo.yunfei', '薄云飞', '个险事业部', '15084770412', 'f57f68ad9a50826bda5ca0eb06625c6a', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (14, 'che.xiaoyan', '车晓燕', '个险事业部', '18242081457', 'ec0de61e97ac354a8e80141f807f1268', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (15, 'guan.siyuan', '管思远', '银保部', '13343142281', 'f2144488fa7dee7915c16d5678cb9f99', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (16, 'chu.jiayi', '储佳怡', '银保部', '15890100650', 'd948e7e0d2238d9bfdcd2fc7e6f0af95', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (17, 'lan.tianyou', '蓝天佑', '银保部', '13732473528', 'eb72a571cfe8fb8127c91c0247dd8921', 'user', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (18, 'ji.hongxia', '季红霞', '财务部', '15924238411', '2610766196665e49e9ffa951ae77f0cc', 'finance', 1);
INSERT INTO `sys_user` (`id`, `account`, `name`, `dept`, `mobile`, `pwd_md5`, `role`, `status`) VALUES (19, 'xiao.min', '萧敏', '财务部', '17846808830', 'fca2643de69693573378333627ea3b55', 'finance', 1);

CREATE TABLE `sys_role` (
  `id` integer NOT NULL,
  `code` varchar(16),
  `name` varchar(32),
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (1, 'admin', '系统管理');
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (2, 'finance', '佣金发放');
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (3, 'calc', '佣金核算');
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (4, 'team', '营业部经理');
INSERT INTO `sys_role` (`id`, `code`, `name`) VALUES (5, 'user', '普通用户');

CREATE TABLE `sys_config` (
  `k` varchar(64),
  `v` varchar(256)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE `agent` (
  `agent_id` integer NOT NULL,
  `agent_code` varchar(16),
  `name` varchar(32),
  `team_name` varchar(32),
  `grade` varchar(16),
  `license_no` varchar(32),
  `license_expire` date,
  `status` varchar(16),
  PRIMARY KEY (`agent_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='代理人';
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (1, 'A3310000', '贾芳', '滨湖一部', '主任', '020125437034185651', '2027-01-01', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (2, 'A3310037', '刘娟兰', '江北营业部', '业务员', '020152168183983393', '2027-02-02', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (3, 'A3310074', '邵晓怡', '临澜营业部', '业务员', '020127787286479320', '2027-03-03', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (4, 'A3310111', '王欣', '滨湖一部', '业务员', '020190731607077619', '2027-04-04', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (5, 'A3310148', '宋晓刚', '江北营业部', '业务员', '020199268312106750', '2027-05-05', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (6, 'A3310185', '毛轩磊', '临澜营业部', '主任', '020165479010095637', '2027-06-06', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (7, 'A3310222', '金玲', '滨湖一部', '业务员', '020166841532724037', '2027-07-07', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (8, 'A3310259', '韦敏', '江北营业部', '业务员', '020171547758581753', '2027-08-08', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (9, 'A3310296', '田轩', '临澜营业部', '业务员', '020146864884101731', '2027-09-09', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (10, 'A3310333', '刘海', '滨湖一部', '业务员', '020128251108178635', '2027-10-10', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (11, 'A3310370', '钱勇', '江北营业部', '主任', '020187253168848871', '2027-11-11', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (12, 'A3310407', '张超俊', '临澜营业部', '业务员', '020143035477775414', '2027-12-12', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (13, 'A3310444', '石峰涛', '滨湖一部', '业务员', '020112109025054822', '2027-01-13', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (14, 'A3310481', '孟燕超', '江北营业部', '业务员', '020161252522298977', '2027-02-14', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (15, 'A3310518', '丁平', '临澜营业部', '业务员', '020173539418986224', '2027-03-15', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (16, 'A3310555', '魏军', '滨湖一部', '主任', '020168913560552322', '2027-04-16', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (17, 'A3310592', '范娟芳', '江北营业部', '业务员', '020117788159415567', '2027-05-17', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (18, 'A3310629', '江子磊', '临澜营业部', '业务员', '020112093153726651', '2027-06-18', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (19, 'A3310666', '韦勇', '滨湖一部', '业务员', '020192388426647740', '2027-07-19', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (20, 'A3310703', '崔立', '江北营业部', '业务员', '020131086464707282', '2027-08-20', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (21, 'A3310740', '罗英梅', '临澜营业部', '主任', '020136885063329876', '2027-09-21', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (22, 'A3310777', '秦秀英', '滨湖一部', '业务员', '020147793069637003', '2027-10-22', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (23, 'A3310814', '叶伟敏', '江北营业部', '业务员', '020162251298329721', '2027-11-23', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (24, 'A3310851', '谭婷', '临澜营业部', '业务员', '020168603352029510', '2027-12-24', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (25, 'A3310888', '侯婷琪', '滨湖一部', '业务员', '020124884907016011', '2027-01-25', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (26, 'A3310925', '雷梓海', '江北营业部', '主任', '020116517236408950', '2027-02-26', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (27, 'A3310962', '严春芳', '临澜营业部', '业务员', '020193505427378365', '2027-03-27', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (28, 'A3310999', '彭燕军', '滨湖一部', '业务员', '020184945792321595', '2027-04-28', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (29, 'A3311036', '高超', '江北营业部', '业务员', '020139529075079849', '2027-05-01', 'ACTIVE');
INSERT INTO `agent` (`agent_id`, `agent_code`, `name`, `team_name`, `grade`, `license_no`, `license_expire`, `status`) VALUES (30, 'A3311073', '汪子红', '临澜营业部', '业务员', '020140380027446448', '2027-06-02', 'ACTIVE');

CREATE INDEX idx_agent_team ON agent (team_name);
CREATE INDEX idx_agent_license ON agent (license_expire);
INSERT INTO sys_config (k, v) VALUES ('mail.smtp.password', 'AgtMail#2026');
UPDATE sys_user SET status = 0 WHERE account = 'guest';
