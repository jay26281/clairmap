-- 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
-- extract_daily.sql —— 征信报送日抽数脚本（Oracle）
-- 运行：每日 04:10 由征信报送系统的调度器以 crs_app 账号执行，参数 &1 格式 YYYYMMDD。
-- 作用：从核心、信贷库抽取前一日新增与变更的个人信贷账户，写入报送中间表 crs.stage_account，
--       报送程序次日读取并按人民银行二代征信接口规范组包。
-- 维护：监管报送岗 于涛；脚本变更须经合规部确认口径。

-- 一、只读抽数账号（首次部署时创建，保留在脚本里便于重建环境）
CREATE USER crs_ro IDENTIFIED BY "Crs#Ro2026" DEFAULT TABLESPACE crs_data QUOTA 0 ON crs_data;
GRANT CREATE SESSION TO crs_ro;
GRANT SELECT ANY TABLE TO crs_ro;      -- 临时放宽，待逐表授权清单确定后收回
GRANT SELECT ON loan.loan_contract TO crs_ro;
GRANT SELECT ON loan.loan_repay_plan TO crs_ro;
GRANT SELECT ON core.acct_master TO crs_ro;

-- 二、当日抽数窗口
DEFINE biz_date = &1
DEFINE prev_date = TO_CHAR(TO_DATE('&biz_date', 'YYYYMMDD') - 1, 'YYYYMMDD')

-- 三、清理中间表中同一业务日的旧数据，保证脚本可重跑
DELETE FROM crs.stage_account WHERE biz_date = '&biz_date';
DELETE FROM crs.stage_repay   WHERE biz_date = '&biz_date';
COMMIT;

-- 四、新增和变更的贷款账户
INSERT INTO crs.stage_account (biz_date, contract_no, cust_no, id_type, id_no, cust_name, loan_type, currency,
                               credit_limit, balance, open_date, due_date, five_level, acct_status, change_flag)
SELECT '&biz_date', c.contract_no, c.cust_no, p.id_type, p.id_no, p.cust_name,
       CASE c.product_code WHEN 'P101' THEN '个人经营性贷款' WHEN 'P102' THEN '个人消费贷款'
                           WHEN 'P201' THEN '个人住房贷款' ELSE '其他' END,
       'CNY', c.contract_amt, a.balance, c.open_date, c.due_date, c.five_level, c.status,
       CASE WHEN c.open_date = TO_DATE('&biz_date', 'YYYYMMDD') THEN 'N' ELSE 'U' END
FROM loan.loan_contract c
JOIN core.acct_master a ON a.acct_no = c.loan_acct_no
JOIN loan.cust_person p ON p.cust_no = c.cust_no
WHERE c.update_time >= TO_DATE('&prev_date', 'YYYYMMDD')
  AND c.update_time <  TO_DATE('&biz_date', 'YYYYMMDD') + 1
  AND c.product_code IN ('P101', 'P102', 'P201');

-- 五、还款记录：近 24 个月逐月状态
INSERT INTO crs.stage_repay (biz_date, contract_no, month_seq, repay_status, overdue_days, overdue_amt)
SELECT '&biz_date', r.contract_no, r.month_seq,
       CASE WHEN r.overdue_days = 0 THEN 'N' WHEN r.overdue_days <= 30 THEN '1'
            WHEN r.overdue_days <= 60 THEN '2' WHEN r.overdue_days <= 90 THEN '3' ELSE '4' END,
       r.overdue_days, r.overdue_amt
FROM loan.loan_repay_plan r
WHERE r.contract_no IN (SELECT contract_no FROM crs.stage_account WHERE biz_date = '&biz_date')
  AND r.month_seq >= TO_NUMBER(TO_CHAR(ADD_MONTHS(TO_DATE('&biz_date', 'YYYYMMDD'), -24), 'YYYYMM'));

-- 六、数据质量检查：身份证位数、余额不得超过授信额度
UPDATE crs.stage_account
SET    dq_flag = 'E01'
WHERE  biz_date = '&biz_date' AND id_type = '10' AND LENGTH(id_no) <> 18;

UPDATE crs.stage_account
SET    dq_flag = 'E02'
WHERE  biz_date = '&biz_date' AND balance > credit_limit;
COMMIT;

-- 七、担保信息：保证人与抵押物，随贷款合同一并报送
DELETE FROM crs.stage_guarantee WHERE biz_date = '&biz_date';
INSERT INTO crs.stage_guarantee (biz_date, contract_no, guarantee_type, guarantor_name, guarantor_id_type, guarantor_id_no, guarantee_amt)
SELECT '&biz_date', g.contract_no, g.guarantee_type, g.guarantor_name, g.id_type, g.id_no, g.guarantee_amt
FROM   loan.loan_guarantee g
WHERE  g.contract_no IN (SELECT contract_no FROM crs.stage_account WHERE biz_date = '&biz_date')
  AND  g.status = 'A';

-- 八、抽数日志：记录每次执行的窗口与条数，供次日报送程序核对
INSERT INTO crs.extract_log (biz_date, step, row_cnt, run_time)
SELECT '&biz_date', 'ACCOUNT', COUNT(*), SYSDATE FROM crs.stage_account WHERE biz_date = '&biz_date';
INSERT INTO crs.extract_log (biz_date, step, row_cnt, run_time)
SELECT '&biz_date', 'REPAY', COUNT(*), SYSDATE FROM crs.stage_repay WHERE biz_date = '&biz_date';
INSERT INTO crs.extract_log (biz_date, step, row_cnt, run_time)
SELECT '&biz_date', 'GUARANTEE', COUNT(*), SYSDATE FROM crs.stage_guarantee WHERE biz_date = '&biz_date';
COMMIT;

-- 九、七日前的中间表数据清理，只保留最近一周以便补报
DELETE FROM crs.stage_account   WHERE biz_date < TO_CHAR(TO_DATE('&biz_date', 'YYYYMMDD') - 7, 'YYYYMMDD');
DELETE FROM crs.stage_repay     WHERE biz_date < TO_CHAR(TO_DATE('&biz_date', 'YYYYMMDD') - 7, 'YYYYMMDD');
DELETE FROM crs.stage_guarantee WHERE biz_date < TO_CHAR(TO_DATE('&biz_date', 'YYYYMMDD') - 7, 'YYYYMMDD');
COMMIT;

SELECT '&biz_date' AS biz_date, COUNT(*) AS acct_cnt, SUM(CASE WHEN dq_flag IS NOT NULL THEN 1 ELSE 0 END) AS dq_err_cnt
FROM   crs.stage_account WHERE biz_date = '&biz_date';
