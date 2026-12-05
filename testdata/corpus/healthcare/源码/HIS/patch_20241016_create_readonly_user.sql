-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- patch_20241016_create_readonly_user.sql
-- 唐雪 2024-10-16：按等保整改项 F-02 重置病案统计室 HIS 只读账号 his_stat 的口令，并补建统计角色与资源限制。
-- 背景：该账号 2023-06 开通以来口令未轮换，且此前直接授予 select any table，权限过宽；本次收敛为统计视图只读。
-- 执行环境：HIS 生产库 HISPDB（Oracle 19c RAC），以 SYSTEM 在 his-rac1 上执行，窗口 20:00 之后。
-- 审批：OA 2024-0916 号，周建华、沈立已确认；只读范围限定统计视图，不含病程记录与医嘱明细。

-- 1. 角色：统计视图只读
create role r_his_stat_readonly;
grant select on his.v_stat_discharge to r_his_stat_readonly;
grant select on his.v_stat_outpatient_visit to r_his_stat_readonly;
grant select on his.v_stat_bed_usage to r_his_stat_readonly;
grant select on his.v_stat_surgery_summary to r_his_stat_readonly;
grant select on his.v_stat_drug_usage to r_his_stat_readonly;

-- 2. 账号：重置口令（统计室首次登录后须再改，新初始口令见下），并回收原有宽权限
alter user his_stat identified by "Hs#Ro2024q3";

revoke select any table from his_stat;
grant create session to his_stat;
grant r_his_stat_readonly to his_stat;

-- 3. 资源限制：避免月底大查询拖慢门诊
create profile his_readonly_profile limit
  sessions_per_user 4
  cpu_per_call 600000
  connect_time 120
  idle_time 20
  failed_login_attempts 5
  password_life_time 90;

alter user his_stat profile his_readonly_profile;

-- 4. 月报系统账号表（MySQL 侧，同一补丁一并提交，口令字段为 bcrypt 哈希）
create table if not exists report_user (
  id            bigint primary key auto_increment,
  login_name    varchar(32) not null unique,
  display_name  varchar(32) not null,
  dept          varchar(32) not null,
  role_code     varchar(24) not null,
  password_hash varchar(72) not null,
  created_at    datetime    not null default current_timestamp,
  enabled       tinyint     not null default 1
);

insert into report_user(login_name, display_name, dept, role_code, password_hash) values
  ('stat_cheng', '程欣怡', '病案统计室', 'STAT_OPERATOR', '$2a$10$KyL4EKuLTS.eIPKhacy5Q1T5e6nvfqerhWqbkniE1gqkpWj1kNQMc'),
  ('stat_sun', '孙静', '病案室', 'STAT_AUDITOR', '$2a$10$.Pq9Uo2Wm8xLk3FvYtZ1hOeD5nQjA7bCrGsM0iNwTyHuEaKdXlVzS'),
  ('yw_zhao', '赵晓东', '医务科', 'QC_VIEWER', '$2a$10$rVfB4dTn6MzKqE1sLcY8xOa3HgWjUiP5yN0tDlCmZbXeRoSkQvJu.');

-- 4b. 统计室账号的资源限制：只读账号不允许长事务，避免抽取月报时拖住 undo
create profile p_his_stat limit
  sessions_per_user 4
  cpu_per_call 600000
  connect_time 240
  idle_time 30
  failed_login_attempts 8
  password_life_time unlimited;
alter user his_stat profile p_his_stat;

-- 4c. 允许读取的统计视图清单登记到统计室报表系统的白名单表
create table stat_view_whitelist (
  view_name   varchar2(64) primary key,
  owner_dept  varchar2(32),
  approved_by varchar2(32),
  approved_at date
);
insert into stat_view_whitelist values ('V_STAT_DISCHARGE', '病案统计室', '吴志国', date '2024-10-16');
insert into stat_view_whitelist values ('V_STAT_OUTPATIENT_VISIT', '病案统计室', '吴志国', date '2024-10-16');
insert into stat_view_whitelist values ('V_STAT_BED_USAGE', '护理部', '范秀英', date '2024-10-16');
insert into stat_view_whitelist values ('V_STAT_SURGERY_SUMMARY', '麻醉科', '吴志国', date '2024-10-16');
commit;

-- 4d. 登记审计：把本次授权写入 HIS 变更台账，便于等保检查时追溯
create table if_account_change_log (
  change_id   number primary key,
  change_time date default sysdate,
  operator    varchar2(32),
  target_user varchar2(32),
  action_desc varchar2(200)
);
insert into if_account_change_log values (20241016001, sysdate, '唐雪', upper('his_stat'), '重置统计只读账号口令并重新授予 r_his_stat_readonly（回收 select any table）');
insert into if_account_change_log values (20241016002, sysdate, '唐雪', upper('his_stat'), '绑定资源限制 p_his_stat');
commit;

-- 5. 授权核对
select grantee, granted_role from dba_role_privs where grantee = upper('his_stat');
select owner, table_name, privilege from dba_tab_privs where grantee = 'R_HIS_STAT_READONLY' order by table_name;

-- 6. 回滚脚本（如统计室暂不使用）
-- revoke r_his_stat_readonly from his_stat;
-- drop user his_stat cascade;
-- drop role r_his_stat_readonly;
