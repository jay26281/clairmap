"""源代码与脚本：java / py / ts / go / c / cs / php / rb / rs / kt / vue / sql / sh / ps1 / bat / vbs。

代码里的口令、连接串写在业务语境中（数据源配置、导出脚本、定时备份脚本……）。
模板中的 <<名称>> 在写出前替换为画像里的真实值，保证同一口令在不同文件里一致。
"""
from __future__ import annotations

import re

from fmtkit import ids
from fmtkit import textfmt as T

from . import profile as PF
from .common import P, Ctx, gen

person = PF.person


def fill(code: str, **kw) -> str:
    for k, v in kw.items():
        code = code.replace("<<%s>>" % k, str(v))
    assert not re.search(r"<<[A-Z0-9_]+>>", code), "有未替换的占位符"
    return code


# ----------------------------------------------------------------------------------------------------------------
@gen("S1")
def s1(c: Ctx):
    his = PF.SYSTEMS["his"]
    url = "jdbc:oracle:thin:@//%s:%d/%s" % (his.db_ip, his.db_port, his.db_name)
    ris_url = "jdbc:mysql://%s:3306/%s?useSSL=false&characterEncoding=utf8" % (PF.SYSTEMS["ris"].db_ip, PF.SYSTEMS["ris"].db_name)
    code = fill(r'''package cn.llch.ih.config;

import com.zaxxer.hikari.HikariConfig;
import com.zaxxer.hikari.HikariDataSource;
import org.apache.ibatis.session.SqlSessionFactory;
import org.mybatis.spring.SqlSessionFactoryBean;
import org.mybatis.spring.annotation.MapperScan;
import org.springframework.beans.factory.annotation.Qualifier;
import org.springframework.context.annotation.Bean;
import org.springframework.context.annotation.Configuration;
import org.springframework.context.annotation.Primary;
import org.springframework.core.io.support.PathMatchingResourcePatternResolver;
import org.springframework.jdbc.datasource.DataSourceTransactionManager;

import javax.sql.DataSource;

/**
 * 互联网医院后端读取 HIS 号源与排班的数据源配置。
 * 2024-03 叶晨：为了赶一期上线，HIS 与 RIS 的连接参数先直接写在这里，后面再挪到配置中心。
 * 注意：HIS 侧只给了读号源视图和写预约表的权限，不要在这个数据源上做别的操作。
 */
@Configuration
@MapperScan(basePackages = "cn.llch.ih.mapper.his", sqlSessionFactoryRef = "hisSqlSessionFactory")
public class HisDataSourceConfig {

    private static final String HIS_URL = "<<HIS_URL>>";
    private static final String HIS_USER = "<<HIS_USER>>";
    private static final String HIS_PASSWORD = "<<HIS_PW>>";

    private static final String RIS_URL = "<<RIS_URL>>";
    private static final String RIS_USER = "<<RIS_USER>>";
    private static final String RIS_PASSWORD = "<<RIS_PW>>";

    /** 号源同步每 30 秒拉一次，连接池不要开太大，HIS 那边限制了本账号最多 20 个会话。 */
    private static final int HIS_MAX_POOL = 18;

    @Primary
    @Bean(name = "hisDataSource")
    public DataSource hisDataSource() {
        HikariConfig cfg = new HikariConfig();
        cfg.setPoolName("ih-his-pool");
        cfg.setJdbcUrl(HIS_URL);
        cfg.setUsername(HIS_USER);
        cfg.setPassword(HIS_PASSWORD);
        cfg.setDriverClassName("oracle.jdbc.OracleDriver");
        cfg.setMaximumPoolSize(HIS_MAX_POOL);
        cfg.setMinimumIdle(4);
        cfg.setConnectionTimeout(6000);
        cfg.setIdleTimeout(300000);
        cfg.setMaxLifetime(1500000);
        cfg.setConnectionTestQuery("select 1 from dual");
        cfg.addDataSourceProperty("oracle.jdbc.ReadTimeout", "15000");
        return new HikariDataSource(cfg);
    }

    @Bean(name = "risDataSource")
    public DataSource risDataSource() {
        HikariConfig cfg = new HikariConfig();
        cfg.setPoolName("ih-ris-pool");
        cfg.setJdbcUrl(RIS_URL);
        cfg.setUsername(RIS_USER);
        cfg.setPassword(RIS_PASSWORD);
        cfg.setReadOnly(true);
        cfg.setMaximumPoolSize(6);
        cfg.setConnectionTimeout(4000);
        return new HikariDataSource(cfg);
    }

    @Primary
    @Bean(name = "hisSqlSessionFactory")
    public SqlSessionFactory hisSqlSessionFactory(@Qualifier("hisDataSource") DataSource ds) throws Exception {
        SqlSessionFactoryBean bean = new SqlSessionFactoryBean();
        bean.setDataSource(ds);
        bean.setMapperLocations(new PathMatchingResourcePatternResolver()
                .getResources("classpath:mapper/his/*.xml"));
        org.apache.ibatis.session.Configuration mybatis = new org.apache.ibatis.session.Configuration();
        mybatis.setMapUnderscoreToCamelCase(true);
        mybatis.setDefaultStatementTimeout(12);
        mybatis.setLogImpl(org.apache.ibatis.logging.slf4j.Slf4jImpl.class);
        bean.setConfiguration(mybatis);
        return bean.getObject();
    }

    @Bean(name = "risSqlSessionFactory")
    public SqlSessionFactory risSqlSessionFactory(@Qualifier("risDataSource") DataSource ds) throws Exception {
        SqlSessionFactoryBean bean = new SqlSessionFactoryBean();
        bean.setDataSource(ds);
        bean.setMapperLocations(new PathMatchingResourcePatternResolver()
                .getResources("classpath:mapper/ris/*.xml"));
        return bean.getObject();
    }

    @Primary
    @Bean(name = "hisTransactionManager")
    public DataSourceTransactionManager hisTransactionManager(@Qualifier("hisDataSource") DataSource ds) {
        return new DataSourceTransactionManager(ds);
    }

    /**
     * 医生排班号源的可预约判断：号源余量大于 0 且不在停诊日，医保患者还要校验年度额度。
     * 这里只做粗判断，最终以 HIS 挂号接口返回为准。
     */
    public static boolean slotBookable(int remaining, boolean stopDay, boolean insuredPatient, int yearQuotaLeft) {
        if (stopDay || remaining <= 0) {
            return false;
        }
        return !insuredPatient || yearQuotaLeft > 0;
    }
}
''', HIS_URL=url, HIS_USER=his.db_user, HIS_PW=his.db_pw, RIS_URL=ris_url, RIS_USER=PF.RIS_RO_USER, RIS_PW=PF.PW_RIS_RO)
    art = T.write_source(code, "java")
    c.add("S1", art, [
        P("connection_string", url, "HIS_URL 常量"),
        P("credential", his.db_pw, "HIS_PASSWORD 常量", "A 组：HIS 应用库口令"),
        P("account", his.db_user, "HIS_USER 常量"),
        P("connection_string", ris_url, "RIS_URL 常量"),
        P("credential", PF.PW_RIS_RO, "RIS_PASSWORD 常量"),
        P("account", PF.RIS_RO_USER, "RIS_USER 常量"),
        P("ip", his.db_ip, "HIS_URL 中的数据库地址"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S2")
def s2(c: Ctx):
    cheng = person("程欣怡")
    zxd = person("赵晓东")
    share = "\\\\fs01.%s\\统计室\\月报\\出院患者" % PF.DOMAIN
    code = fill(r'''#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""每月从 HIS 导出上月出院患者明细，发给医务科做病案质控抽查。

病案统计室 程欣怡 2023-06 编写，之后每个月 3 号前后手工运行一次。
依赖：oracledb、openpyxl。运行账号是 HIS 统计只读账号，只能查统计视图。
"""
import calendar
import csv
import datetime as dt
import smtplib
import sys
from email.message import EmailMessage

import oracledb
from openpyxl import Workbook

DSN = "<<DSN>>"
USER = "<<USER>>"
PASSWORD = "<<PASSWORD>>"
EXPORT_DIR = r"<<SHARE>>"
MAIL_TO = ["<<ZXD_MAIL>>", "<<SELF_MAIL>>"]

SQL = """
select d.zyh, d.brxm, d.xb, d.csrq, d.sfzh, d.lxdh, d.rysj, d.cysj, d.zyts, d.zyks, d.zdmc, d.icd10, d.zzys, d.fyhj, d.ybjsh
  from v_stat_discharge d
 where d.cysj >= :start_dt and d.cysj < :end_dt
 order by d.cysj, d.zyh
"""

COLUMNS = ["住院号", "姓名", "性别", "出生日期", "身份证号", "联系电话", "入院时间", "出院时间", "住院天数",
           "出院科室", "出院诊断", "ICD-10", "主治医师", "总费用", "医保结算号"]


def month_range(year, month):
    """返回 (月初, 下月初)。"""
    last = calendar.monthrange(year, month)[1]
    start = dt.datetime(year, month, 1)
    return start, start + dt.timedelta(days=last)


def previous_month(today):
    first = today.replace(day=1)
    prev_last = first - dt.timedelta(days=1)
    return prev_last.year, prev_last.month


def fetch(start, end):
    with oracledb.connect(user=USER, password=PASSWORD, dsn=DSN) as conn:
        cur = conn.cursor()
        cur.execute(SQL, start_dt=start, end_dt=end)
        return cur.fetchall()


def long_stay_rate(rows, limit=15):
    """住院超过 limit 天的比例，月报里要用。"""
    if not rows:
        return 0.0
    return sum(1 for r in rows if r[8] and r[8] > limit) / len(rows)


def write_files(rows, year, month):
    base = "%s\\出院患者明细_%04d%02d" % (EXPORT_DIR, year, month)
    wb = Workbook()
    ws = wb.active
    ws.title = "出院患者"
    ws.append(COLUMNS)
    for r in rows:
        ws.append(list(r))
    wb.save(base + ".xlsx")
    with open(base + ".csv", "w", encoding="utf-8-sig", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(COLUMNS)
        w.writerows(rows)
    return base + ".xlsx"


def send_mail(path, year, month, rows):
    msg = EmailMessage()
    msg["Subject"] = "%d 年 %d 月出院患者明细（病案质控抽查用）" % (year, month)
    msg["From"] = "<<SELF_MAIL>>"
    msg["To"] = ", ".join(MAIL_TO)
    msg.set_content("赵老师好：\n\n附上 %d 年 %d 月出院患者明细，共 %d 人，其中住院超过 15 天的占 %.1f%%。"
                    "表格里有身份证号和联系电话，请仅限质控抽查使用，不要转发。\n\n程欣怡 病案统计室" % (
                        year, month, len(rows), long_stay_rate(rows) * 100))
    with open(path, "rb") as fh:
        msg.add_attachment(fh.read(), maintype="application", subtype="vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                           filename="出院患者明细_%04d%02d.xlsx" % (year, month))
    with smtplib.SMTP("smtp.<<DOMAIN>>", 25) as s:
        s.send_message(msg)


def main():
    today = dt.date.today()
    year, month = previous_month(today)
    if len(sys.argv) == 3:
        year, month = int(sys.argv[1]), int(sys.argv[2])
    start, end = month_range(year, month)
    rows = fetch(start, end)
    print("出院 %d 人" % len(rows))
    path = write_files(rows, year, month)
    send_mail(path, year, month, rows)
    print("已发送：", path)


if __name__ == "__main__":
    main()
''', DSN="%s:%d/%s" % (PF.SYSTEMS["his"].db_ip, PF.SYSTEMS["his"].db_port, PF.SYSTEMS["his"].db_name), USER=PF.HIS_STAT_USER, PASSWORD=PF.PW_HIS_STAT,
        SHARE=share, ZXD_MAIL=zxd.email, SELF_MAIL=cheng.email, DOMAIN=PF.DOMAIN)
    art = T.write_source(code, "py")
    c.add("S2", art, [
        P("credential", PF.PW_HIS_STAT, "PASSWORD 常量", "同一口令出现在 Notebook 与只读账号创建补丁"),
        P("account", PF.HIS_STAT_USER, "USER 常量"),
        P("url", share, "EXPORT_DIR 常量（UNC 路径）"),
        P("email", zxd.email, "MAIL_TO"),
        P("email", cheng.email, "MAIL_TO / 发件人"),
        P("ip", PF.SYSTEMS["his"].db_ip, "DSN 常量"),
        P("person", cheng.name, "文件头注释"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S3")
def s3(c: Ctx):
    rng = c.rng("S3")
    secret = "".join(rng.choice("0123456789abcdef") for _ in range(32))
    base = "https://ih.%s/api" % PF.DOMAIN
    code = fill(r'''import axios, { AxiosError, AxiosInstance, InternalAxiosRequestConfig } from 'axios'
import md5 from 'md5'
import { ElMessage } from 'element-plus'
import { useUserStore } from '@/store/user'

/**
 * 互联网医院患者端 / 医生端共用的请求封装。
 * 2024-04：网关要求所有请求带 X-Sign，签名规则 md5(appId + ts + nonce + body + appSecret)。
 * 临时把 appSecret 放在前端常量里，后面接了网关的动态签名再去掉。
 */
const BASE_URL = '<<BASE>>'
const APP_ID = 'ih-web-prod'
const APP_SECRET = '<<SECRET>>'
const TIMEOUT = 15000

interface ApiResult<T = unknown> {
  code: number
  message: string
  data: T
}

const TOKEN_EXPIRED = [40101, 40102]
const NEED_REALNAME = 40310

let refreshing: Promise<string> | null = null

function nonce(len = 12): string {
  const chars = 'abcdefghijklmnopqrstuvwxyz0123456789'
  let out = ''
  for (let i = 0; i < len; i++) {
    out += chars.charAt(Math.floor(Math.random() * chars.length))
  }
  return out
}

function sign(ts: number, n: string, body: unknown): string {
  const text = body ? JSON.stringify(body) : ''
  return md5(APP_ID + ts + n + text + APP_SECRET)
}

const http: AxiosInstance = axios.create({ baseURL: BASE_URL, timeout: TIMEOUT })

http.interceptors.request.use((config: InternalAxiosRequestConfig) => {
  const store = useUserStore()
  const ts = Date.now()
  const n = nonce()
  config.headers.set('X-App-Id', APP_ID)
  config.headers.set('X-Timestamp', String(ts))
  config.headers.set('X-Nonce', n)
  config.headers.set('X-Sign', sign(ts, n, config.data))
  if (store.accessToken) {
    config.headers.set('Authorization', 'Bearer ' + store.accessToken)
  }
  return config
})

async function refreshToken(): Promise<string> {
  const store = useUserStore()
  if (!refreshing) {
    refreshing = axios
      .post(BASE_URL + '/auth/refresh', { refreshToken: store.refreshToken })
      .then((res) => {
        store.setTokens(res.data.data.accessToken, res.data.data.refreshToken)
        return res.data.data.accessToken as string
      })
      .finally(() => {
        refreshing = null
      })
  }
  return refreshing
}

http.interceptors.response.use(
  (res) => {
    const body = res.data as ApiResult
    if (body.code === 0) {
      return res
    }
    if (body.code === NEED_REALNAME) {
      ElMessage.warning('请先完成实名认证后再预约挂号')
    } else {
      ElMessage.error(body.message || '请求失败')
    }
    return Promise.reject(body)
  },
  async (err: AxiosError<ApiResult>) => {
    const code = err.response?.data?.code
    if (code && TOKEN_EXPIRED.includes(code) && err.config) {
      const token = await refreshToken()
      err.config.headers.set('Authorization', 'Bearer ' + token)
      return http.request(err.config)
    }
    if (err.code === 'ECONNABORTED') {
      ElMessage.error('网络较慢，请稍后重试')
    }
    return Promise.reject(err)
  }
)

export function get<T>(url: string, params?: Record<string, unknown>) {
  return http.get<ApiResult<T>>(url, { params }).then((r) => r.data.data)
}

export function post<T>(url: string, body?: unknown) {
  return http.post<ApiResult<T>>(url, body).then((r) => r.data.data)
}

/** 预约挂号：科室、医生、号源时段 id 都由上一步的排班接口给出。 */
export function bookAppointment(scheduleId: string, patientId: string, slotId: string) {
  return post<{ orderNo: string; fee: number }>('/appointment/book', { scheduleId, patientId, slotId })
}

export default http
''', BASE=base, SECRET=secret)
    art = T.write_source(code, "ts")
    c.add("S3", art, [
        P("access_key", secret, "APP_SECRET 常量"),
        P("url", base, "BASE_URL 常量"),
        P("domain", "ih.%s" % PF.DOMAIN, "BASE_URL 常量"),
        P("business_system", "互联网医院", "文件头注释"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S4")
def s4(c: Ctx):
    esb = PF.SYSTEMS["esb"]
    dsn = "%s:%s@tcp(%s:%d)/%s?charset=utf8mb4&parseTime=true" % ("esb_app", esb.db_pw, esb.db_ip, esb.db_port, esb.db_name)
    code = fill(r'''// hl7-relay：把 LIS 的检验结果 HL7 消息转发到集成平台，并把每条消息的摘要写入审计表。
// 宋子轩 2024-03，部署在 lis-app01 上，systemd 单元 hl7-relay.service。
package main

import (
	"bufio"
	"database/sql"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"strings"
	"time"

	_ "github.com/go-sql-driver/mysql"
)

const (
	listenAddr = "<<LISTEN>>"
	esbAddr    = "<<ESB>>"
	auditDSN   = "<<DSN>>"
	startBlock = 0x0b
	endBlock   = 0x1c
	cr         = 0x0d
)

type Message struct {
	Raw       string
	MsgType   string
	MsgID     string
	PatientID string
	Received  time.Time
}

func readMLLP(r *bufio.Reader) (string, error) {
	b, err := r.ReadByte()
	if err != nil {
		return "", err
	}
	if b != startBlock {
		return "", errors.New("MLLP 起始字节错误")
	}
	var sb strings.Builder
	for {
		ch, err := r.ReadByte()
		if err != nil {
			return "", err
		}
		if ch == endBlock {
			if next, _ := r.ReadByte(); next != cr {
				return "", errors.New("MLLP 结束字节后缺少回车")
			}
			break
		}
		sb.WriteByte(ch)
	}
	return sb.String(), nil
}

func parse(raw string) Message {
	m := Message{Raw: raw, Received: time.Now()}
	for _, seg := range strings.Split(raw, "\r") {
		f := strings.Split(seg, "|")
		switch f[0] {
		case "MSH":
			if len(f) > 9 {
				m.MsgType, m.MsgID = f[8], f[9]
			}
		case "PID":
			if len(f) > 3 {
				m.PatientID = strings.SplitN(f[3], "^", 2)[0]
			}
		}
	}
	return m
}

func ack(m Message, code string) []byte {
	now := time.Now().Format("20060102150405")
	body := fmt.Sprintf("MSH|^~\\&|ESB|LLCH|LIS|LLCH|%s||ACK|%s|P|2.3\rMSA|%s|%s\r", now, m.MsgID, code, m.MsgID)
	return append(append([]byte{startBlock}, body...), endBlock, cr)
}

func forward(raw string) error {
	conn, err := net.DialTimeout("tcp", esbAddr, 3*time.Second)
	if err != nil {
		return err
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := conn.Write(append(append([]byte{startBlock}, raw...), endBlock, cr)); err != nil {
		return err
	}
	resp, err := readMLLP(bufio.NewReader(conn))
	if err != nil {
		return err
	}
	if !strings.Contains(resp, "MSA|AA") {
		return fmt.Errorf("集成平台返回非 AA：%q", resp)
	}
	return nil
}

func audit(db *sql.DB, m Message, status string) {
	_, err := db.Exec(`insert into relay_audit(msg_id, msg_type, patient_id, status, recv_time) values(?,?,?,?,?)`,
		m.MsgID, m.MsgType, m.PatientID, status, m.Received)
	if err != nil {
		log.Printf("审计写入失败 msgId=%s err=%v", m.MsgID, err)
	}
}

func handle(conn net.Conn, db *sql.DB) {
	defer conn.Close()
	r := bufio.NewReader(conn)
	for {
		raw, err := readMLLP(r)
		if err != nil {
			if err != io.EOF {
				log.Printf("读取失败 %s: %v", conn.RemoteAddr(), err)
			}
			return
		}
		m := parse(raw)
		if err := forward(raw); err != nil {
			log.Printf("转发失败 msgId=%s: %v", m.MsgID, err)
			audit(db, m, "FAILED")
			conn.Write(ack(m, "AE"))
			continue
		}
		audit(db, m, "OK")
		conn.Write(ack(m, "AA"))
	}
}

func main() {
	db, err := sql.Open("mysql", auditDSN)
	if err != nil {
		log.Fatal(err)
	}
	db.SetMaxOpenConns(8)
	ln, err := net.Listen("tcp", listenAddr)
	if err != nil {
		log.Fatal(err)
	}
	log.Printf("hl7-relay 监听 %s，转发到 %s", listenAddr, esbAddr)
	for {
		conn, err := ln.Accept()
		if err != nil {
			log.Printf("accept 失败: %v", err)
			continue
		}
		go handle(conn, db)
	}
}
''', LISTEN="10.121.10.31:12575", ESB="%s:2575" % esb.ips[0], DSN=dsn)
    art = T.write_source(code, "go")
    c.add("S4", art, [
        P("connection_string", dsn, "auditDSN 常量"),
        P("credential", esb.db_pw, "auditDSN 中的口令", "与集成平台运维手册中的日志库口令相同"),
        P("account", "esb_app", "auditDSN 中的用户名"),
        P("ip", esb.ips[0], "esbAddr 常量"),
        P("ip", "10.121.10.31", "listenAddr 常量"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S5")
def s5(c: Ctx):
    lis = PF.SYSTEMS["lis"]
    conn = "DRIVER={ODBC Driver 17 for SQL Server};SERVER=%s,%d;DATABASE=%s;UID=%s;PWD=%s;" % (lis.db_ip, lis.db_port, lis.db_name, lis.db_user, lis.db_pw)
    code = fill(r'''/*
 * astm_bridge.c —— 生化分析仪（串口 ASTM）到 LIS 的桥接程序
 * 睿检信息 2023-02 为检验科 3 号生化线编写，运行在仪器工作站 LAB-WS-03 上。
 * 流程：串口接收 ASTM E1381 帧 -> 校验和 -> 解析 E1394 结果记录 -> 写 LIS 结果表。
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <windows.h>
#include <sql.h>
#include <sqlext.h>

#define STX 0x02
#define ETX 0x03
#define ETB 0x17
#define EOT 0x04
#define ENQ 0x05
#define ACK 0x06
#define NAK 0x15
#define MAX_FRAME 247

static const char *LIS_CONN = "<<CONN>>";
static const char *INSTRUMENT_ID = "BC-3";

typedef struct {
    char sample_no[24];
    char test_code[16];
    char value[24];
    char unit[12];
    char flag[4];
} result_t;

static int checksum_ok(const unsigned char *frame, int len) {
    int sum = 0, i;
    for (i = 1; i < len - 4; i++) {
        sum += frame[i];
    }
    char expect[3];
    snprintf(expect, sizeof(expect), "%02X", sum & 0xFF);
    return frame[len - 4] == (unsigned char)expect[0] && frame[len - 3] == (unsigned char)expect[1];
}

static int parse_result(const char *record, result_t *out) {
    /* R|1|^^^ALT|43|U/L||N||F||| */
    char tmp[256];
    char *tok;
    int field = 0;
    strncpy(tmp, record, sizeof(tmp) - 1);
    tmp[sizeof(tmp) - 1] = 0;
    for (tok = strtok(tmp, "|"); tok; tok = strtok(NULL, "|"), field++) {
        switch (field) {
        case 2: {
            const char *p = strrchr(tok, '^');
            strncpy(out->test_code, p ? p + 1 : tok, sizeof(out->test_code) - 1);
            break;
        }
        case 3: strncpy(out->value, tok, sizeof(out->value) - 1); break;
        case 4: strncpy(out->unit, tok, sizeof(out->unit) - 1); break;
        case 6: strncpy(out->flag, tok, sizeof(out->flag) - 1); break;
        default: break;
        }
    }
    return out->test_code[0] ? 0 : -1;
}

static int save_result(SQLHDBC dbc, const result_t *r) {
    SQLHSTMT st;
    SQLRETURN rc;
    if (SQLAllocHandle(SQL_HANDLE_STMT, dbc, &st) != SQL_SUCCESS) {
        return -1;
    }
    rc = SQLPrepare(st, (SQLCHAR *)"insert into inst_result(sample_no, test_code, result_value, unit, flag, instrument, recv_time) values(?,?,?,?,?,?,getdate())", SQL_NTS);
    if (rc != SQL_SUCCESS && rc != SQL_SUCCESS_WITH_INFO) {
        SQLFreeHandle(SQL_HANDLE_STMT, st);
        return -2;
    }
    SQLBindParameter(st, 1, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 24, 0, (SQLPOINTER)r->sample_no, 0, NULL);
    SQLBindParameter(st, 2, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 16, 0, (SQLPOINTER)r->test_code, 0, NULL);
    SQLBindParameter(st, 3, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 24, 0, (SQLPOINTER)r->value, 0, NULL);
    SQLBindParameter(st, 4, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 12, 0, (SQLPOINTER)r->unit, 0, NULL);
    SQLBindParameter(st, 5, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 4, 0, (SQLPOINTER)r->flag, 0, NULL);
    SQLBindParameter(st, 6, SQL_PARAM_INPUT, SQL_C_CHAR, SQL_VARCHAR, 8, 0, (SQLPOINTER)INSTRUMENT_ID, 0, NULL);
    rc = SQLExecute(st);
    SQLFreeHandle(SQL_HANDLE_STMT, st);
    return (rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO) ? 0 : -3;
}

static HANDLE open_port(const char *name) {
    HANDLE h = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    DCB dcb = {0};
    if (h == INVALID_HANDLE_VALUE) {
        return h;
    }
    dcb.DCBlength = sizeof(dcb);
    GetCommState(h, &dcb);
    dcb.BaudRate = CBR_9600;
    dcb.ByteSize = 8;
    dcb.Parity = NOPARITY;
    dcb.StopBits = ONESTOPBIT;
    SetCommState(h, &dcb);
    return h;
}

int main(int argc, char **argv) {
    SQLHENV env;
    SQLHDBC dbc;
    HANDLE port = open_port(argc > 1 ? argv[1] : "COM3");
    unsigned char buf[MAX_FRAME + 16];
    DWORD n;
    char sample[24] = "";
    if (port == INVALID_HANDLE_VALUE) {
        fprintf(stderr, "串口打开失败\n");
        return 2;
    }
    SQLAllocHandle(SQL_HANDLE_ENV, SQL_NULL_HANDLE, &env);
    SQLSetEnvAttr(env, SQL_ATTR_ODBC_VERSION, (SQLPOINTER)SQL_OV_ODBC3, 0);
    SQLAllocHandle(SQL_HANDLE_DBC, env, &dbc);
    if (!SQL_SUCCEEDED(SQLDriverConnectA(dbc, NULL, (SQLCHAR *)LIS_CONN, SQL_NTS, NULL, 0, NULL, SQL_DRIVER_NOPROMPT))) {
        fprintf(stderr, "LIS 数据库连接失败\n");
        return 3;
    }
    for (;;) {
        unsigned char c;
        if (!ReadFile(port, &c, 1, &n, NULL) || n == 0) {
            continue;
        }
        if (c == ENQ) {
            c = ACK;
            WriteFile(port, &c, 1, &n, NULL);
            continue;
        }
        if (c == STX) {
            int len = 0;
            buf[len++] = c;
            while (len < (int)sizeof(buf) && ReadFile(port, &buf[len], 1, &n, NULL) && n == 1) {
                if (buf[len++] == LF_END_MARK()) break;
            }
            c = checksum_ok(buf, len) ? ACK : NAK;
            WriteFile(port, &c, 1, &n, NULL);
        }
    }
    return 0;
}
''', CONN=conn)
    code = code.replace("LF_END_MARK()", "0x0a")
    art = T.write_source(code, "c")
    c.add("S5", art, [
        P("connection_string", conn, "LIS_CONN 常量"),
        P("credential", lis.db_pw, "LIS_CONN 中的 PWD", "E 组：LIS 数据库 sa 弱口令"),
        P("account", lis.db_user, "LIS_CONN 中的 UID"),
        P("ip", lis.db_ip, "LIS_CONN 中的 SERVER"),
        P("host", "LAB-WS-03", "文件头注释"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S6")
def s6(c: Ctx):
    rng = c.rng("S6")
    card = ids.bank_card(rng, bin_prefix="622848", length=19)
    token = "".join(rng.choice("0123456789abcdef") for _ in range(32))
    tkey = "".join(rng.choice("0123456789ABCDEF") for _ in range(32))
    code = fill(r'''using System;
using System.Collections.Generic;
using System.Net.Http;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Threading.Tasks;

namespace Llch.Kiosk.Payment
{
    /// <summary>
    /// 门诊自助机缴费服务：先向 HIS 收费接口验证待缴费用，再通过银联前置完成扣款，最后回写 HIS。
    /// 云衡医疗 2022-06 提供，2024-09 信息科调整了超时时间。
    /// </summary>
    public class KioskPaymentService
    {
        private const string HisBaseUrl = "http://10.121.10.11:8080/his/kiosk/api";
        private const string HisToken = "<<TOKEN>>";
        private const string UnionPayHost = "10.121.30.21";
        private const int UnionPayPort = 7701;
        private const string TerminalNo = "05102233";
        private const string TerminalKey = "<<TKEY>>";
        // 联调用的测试卡号，上线后应删除
        private const string TestCardNo = "<<CARD>>";

        private readonly HttpClient _http;

        public KioskPaymentService()
        {
            _http = new HttpClient { Timeout = TimeSpan.FromSeconds(10) };
            _http.DefaultRequestHeaders.Add("X-Kiosk-Token", HisToken);
        }

        public class FeeItem
        {
            public string ItemCode { get; set; }
            public string ItemName { get; set; }
            public decimal Amount { get; set; }
            public bool InsuranceCovered { get; set; }
        }

        public async Task<List<FeeItem>> QueryUnpaidAsync(string outpatientNo)
        {
            var resp = await _http.GetAsync(HisBaseUrl + "/charge/unpaid?outpatientNo=" + Uri.EscapeDataString(outpatientNo));
            resp.EnsureSuccessStatusCode();
            var json = await resp.Content.ReadAsStringAsync();
            return ParseItems(json);
        }

        private static List<FeeItem> ParseItems(string json)
        {
            var list = new List<FeeItem>();
            // 为了不引入第三方 JSON 库，这里只做最简单的解析
            foreach (var part in json.Split(new[] { "{\"itemCode\"" }, StringSplitOptions.RemoveEmptyEntries))
            {
                if (!part.Contains("amount")) continue;
                var item = new FeeItem();
                item.ItemCode = Between(part, "\":\"", "\"");
                item.ItemName = Between(part, "\"itemName\":\"", "\"");
                decimal.TryParse(Between(part, "\"amount\":", ","), out var amt);
                item.Amount = amt;
                item.InsuranceCovered = part.Contains("\"insurance\":true");
                list.Add(item);
            }
            return list;
        }

        private static string Between(string s, string a, string b)
        {
            int i = s.IndexOf(a, StringComparison.Ordinal);
            if (i < 0) return "";
            i += a.Length;
            int j = s.IndexOf(b, i, StringComparison.Ordinal);
            return j < 0 ? s.Substring(i) : s.Substring(i, j - i);
        }

        public decimal SelfPayTotal(IEnumerable<FeeItem> items)
        {
            decimal total = 0;
            foreach (var it in items)
            {
                if (!it.InsuranceCovered) total += it.Amount;
            }
            return total;
        }

        private static string Mac(string payload)
        {
            using (var h = new HMACSHA256(Encoding.UTF8.GetBytes(TerminalKey)))
            {
                var bytes = h.ComputeHash(Encoding.UTF8.GetBytes(payload));
                return BitConverter.ToString(bytes).Replace("-", "").Substring(0, 16);
            }
        }

        public async Task<string> PayAsync(string cardNo, decimal amount, string orderNo)
        {
            string payload = string.Format("T={0}|C={1}|A={2:0.00}|O={3}", TerminalNo, cardNo, amount, orderNo);
            string packet = payload + "|M=" + Mac(payload) + "\n";
            using (var client = new TcpClient())
            {
                await client.ConnectAsync(UnionPayHost, UnionPayPort);
                var stream = client.GetStream();
                var data = Encoding.ASCII.GetBytes(packet);
                await stream.WriteAsync(data, 0, data.Length);
                var buf = new byte[512];
                int n = await stream.ReadAsync(buf, 0, buf.Length);
                return Encoding.ASCII.GetString(buf, 0, n).Trim();
            }
        }

        public async Task<bool> SelfTestAsync()
        {
            var reply = await PayAsync(TestCardNo, 0.01m, "SELFTEST" + DateTime.Now.ToString("HHmmss"));
            return reply.StartsWith("00");
        }
    }
}
''', TOKEN=token, TKEY=tkey, CARD=card)
    art = T.write_source(code, "cs")
    c.add("S6", art, [
        P("access_key", token, "HisToken 常量"),
        P("access_key", tkey, "TerminalKey 常量"),
        P("bank_card", card, "TestCardNo 常量"),
        P("url", "http://10.121.10.11:8080/his/kiosk/api", "HisBaseUrl 常量"),
        P("ip", "10.121.30.21", "UnionPayHost 常量"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S7")
def s7(c: Ctx):
    sso = PF.SYSTEMS["sso"]
    bind_dn = "CN=svc_sso,OU=ServiceAccounts,DC=corp,DC=linlan-hospital,DC=example"
    code = fill(r'''<?php
/**
 * 内网门户登录：用域服务账号绑定 AD，再校验用户名口令。
 * 2023-05 信息科周建华团队编写，门户在 portal.<<DOMAIN>>，PHP 7.4。
 */
session_start();

define('LDAP_HOST', 'ldap://<<DC_IP>>');
define('LDAP_PORT', 389);
define('LDAP_BIND_DN', '<<BIND_DN>>');
define('LDAP_BIND_PASSWORD', '<<BIND_PW>>');
define('LDAP_BASE_DN', 'DC=corp,DC=linlan-hospital,DC=example');
define('MAX_FAIL', 5);

function audit_log($user, $result, $ip)
{
    $line = sprintf("%s\t%s\t%s\t%s\n", date('Y-m-d H:i:s'), $user, $result, $ip);
    file_put_contents('/var/log/portal/login-audit.log', $line, FILE_APPEND | LOCK_EX);
}

function ldap_connect_bound()
{
    $conn = ldap_connect(LDAP_HOST, LDAP_PORT);
    if (!$conn) {
        return null;
    }
    ldap_set_option($conn, LDAP_OPT_PROTOCOL_VERSION, 3);
    ldap_set_option($conn, LDAP_OPT_REFERRALS, 0);
    ldap_set_option($conn, LDAP_OPT_NETWORK_TIMEOUT, 5);
    if (!@ldap_bind($conn, LDAP_BIND_DN, LDAP_BIND_PASSWORD)) {
        return null;
    }
    return $conn;
}

function find_user_dn($conn, $account)
{
    $filter = '(&(objectClass=user)(sAMAccountName=' . ldap_escape($account, '', LDAP_ESCAPE_FILTER) . '))';
    $res = ldap_search($conn, LDAP_BASE_DN, $filter, ['dn', 'displayName', 'department', 'mail', 'employeeID']);
    $entries = ldap_get_entries($conn, $res);
    if ($entries['count'] !== 1) {
        return null;
    }
    return $entries[0];
}

function too_many_failures($account)
{
    $key = 'fail_' . $account;
    return isset($_SESSION[$key]) && $_SESSION[$key] >= MAX_FAIL;
}

function login($account, $password, $ip)
{
    if ($account === '' || $password === '') {
        return ['ok' => false, 'msg' => '请输入账号和口令'];
    }
    if (too_many_failures($account)) {
        audit_log($account, 'LOCKED', $ip);
        return ['ok' => false, 'msg' => '失败次数过多，请联系信息科（分机 8021）'];
    }
    $conn = ldap_connect_bound();
    if ($conn === null) {
        audit_log($account, 'LDAP_DOWN', $ip);
        return ['ok' => false, 'msg' => '认证服务暂不可用'];
    }
    $entry = find_user_dn($conn, $account);
    if ($entry === null) {
        audit_log($account, 'NO_USER', $ip);
        return ['ok' => false, 'msg' => '账号或口令错误'];
    }
    if (!@ldap_bind($conn, $entry['dn'], $password)) {
        $_SESSION['fail_' . $account] = ($_SESSION['fail_' . $account] ?? 0) + 1;
        audit_log($account, 'BAD_PASSWORD', $ip);
        return ['ok' => false, 'msg' => '账号或口令错误'];
    }
    $_SESSION['user'] = [
        'account' => $account,
        'name' => $entry['displayname'][0] ?? $account,
        'dept' => $entry['department'][0] ?? '',
        'mail' => $entry['mail'][0] ?? '',
        'empno' => $entry['employeeid'][0] ?? '',
    ];
    unset($_SESSION['fail_' . $account]);
    audit_log($account, 'OK', $ip);
    return ['ok' => true, 'msg' => ''];
}

if ($_SERVER['REQUEST_METHOD'] === 'POST') {
    $r = login(trim($_POST['account'] ?? ''), $_POST['password'] ?? '', $_SERVER['REMOTE_ADDR']);
    if ($r['ok']) {
        header('Location: /index.php');
        exit;
    }
    $error = $r['msg'];
}
?>
''', DOMAIN=PF.DOMAIN, DC_IP=sso.db_ip, BIND_DN=bind_dn, BIND_PW=sso.db_pw)
    art = T.write_source(code, "php")
    c.add("S7", art, [
        P("account", bind_dn, "LDAP_BIND_DN 常量"),
        P("credential", sso.db_pw, "LDAP_BIND_PASSWORD 常量"),
        P("ip", sso.db_ip, "LDAP_HOST 常量（域控）"),
        P("domain", "portal.%s" % PF.DOMAIN, "文件头注释"),
        P("business_system", "统一身份认证平台", "文件头说明之外的认证部分") if False else P("department", "信息科", "文件头注释"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S8")
def s8(c: Ctx):
    pacs = PF.SYSTEMS["pacs"]
    luow, liuy = person("罗文"), person("刘洋")
    code = fill(r'''#!/usr/bin/env ruby
# encoding: utf-8
#
# 每周一 07:30 由 cron 调用，统计上周 PACS 影像存储增长，按设备类型汇总后邮件通报。
# 罗文 2023-11，影像量增长比预想快，用这个脚本提前看趋势，决定什么时候扩容。
require 'pg'
require 'net/smtp'
require 'date'

DB = {
  host: '<<DBHOST>>', port: <<DBPORT>>, dbname: '<<DBNAME>>',
  user: '<<DBUSER>>', password: '<<DBPW>>'
}.freeze

SMTP_HOST = 'smtp.<<DOMAIN>>'
SMTP_USER = 'pacs-report@<<DOMAIN>>'
SMTP_PASS = '<<SMTPPW>>'
TO = ['<<TO1>>', '<<TO2>>'].freeze

CAPACITY_TB = 48.0

def week_range(today = Date.today)
  monday = today - ((today.wday + 6) % 7)
  [monday - 7, monday]
end

def usage_by_modality(conn, from, to)
  sql = <<~SQL
    select modality, count(*) as studies, coalesce(sum(storage_bytes), 0) as bytes
      from study
     where study_date >= $1 and study_date < $2
     group by modality
     order by bytes desc
  SQL
  conn.exec_params(sql, [from.to_s, to.to_s]).map do |row|
    { modality: row['modality'], studies: row['studies'].to_i, gb: row['bytes'].to_f / (1024**3) }
  end
end

def total_used_tb(conn)
  r = conn.exec('select coalesce(sum(storage_bytes), 0) as b from study').first
  r['b'].to_f / (1024**4)
end

def format_report(rows, used_tb, from, to)
  lines = []
  lines << "PACS 影像存储周报（#{from} 至 #{to - 1}）"
  lines << ''
  lines << format('%-8s %8s %12s', '设备类型', '检查数', '新增(GB)')
  rows.each { |r| lines << format('%-8s %8d %12.1f', r[:modality], r[:studies], r[:gb]) }
  total_gb = rows.sum { |r| r[:gb] }
  lines << ''
  lines << format('合计新增 %.1f GB，累计占用 %.2f TB / %.0f TB（%.1f%%）', total_gb, used_tb, CAPACITY_TB, used_tb / CAPACITY_TB * 100)
  weeks_left = total_gb > 0 ? ((CAPACITY_TB * 0.9 - used_tb) * 1024 / total_gb) : 999
  lines << format('按近期增速估算，约 %.0f 周后达到 90%% 严重阈值。', weeks_left)
  lines.join("\n")
end

def send_mail(body)
  msg = <<~MAIL
    From: PACS 周报 <#{SMTP_USER}>
    To: #{TO.join(', ')}
    Subject: =?UTF-8?B?#{['PACS 影像存储周报'].pack('m0')}?=
    Content-Type: text/plain; charset=UTF-8

    #{body}
  MAIL
  Net::SMTP.start(SMTP_HOST, 25, 'linlan-hospital.example', SMTP_USER, SMTP_PASS, :login) do |smtp|
    smtp.send_message(msg, SMTP_USER, TO)
  end
end

# 告警级别：按累计占用比例分三档，80% 提示扩容立项，90% 要求本周内完成扩容
def alert_level(used_tb)
  pct = used_tb / CAPACITY_TB * 100
  return 'critical' if pct >= 90
  return 'warning' if pct >= 80
  'normal'
end

# 各设备类型新增量占比，便于看是哪类设备在拉高增长
def modality_share(rows)
  total = rows.sum { |r| r[:gb] }
  return [] if total.zero?
  rows.map { |r| format('  %-8s %5.1f%%', r[:modality], r[:gb] / total * 100) }
end

# 单类设备一周新增超过 600 GB 时，多半是设备重复推送或 MR 序列配置过大
def growth_warning(rows)
  big = rows.select { |r| r[:gb] > 600 }
  return nil if big.empty?
  "以下设备类型本周新增超过 600 GB：#{big.map { |r| r[:modality] }.join(', ')}，请核对是否存在重复推送。"
end

# 本周没有任何检查入库时通常是 DICOM 接收服务异常，单独提示
def silent_modalities(rows, expected = %w[CT MR DR US])
  seen = rows.map { |r| r[:modality] }
  expected - seen
end

conn = PG.connect(DB)
from, to = week_range
rows = usage_by_modality(conn, from, to)
used = total_used_tb(conn)
report = format_report(rows, used, from, to)
report += "\n\n存储告警级别：#{alert_level(used)}"
report += "\n设备类型新增占比：\n" + modality_share(rows).join("\n")
tip = growth_warning(rows)
report += "\n" + tip if tip
quiet = silent_modalities(rows)
report += "\n本周无检查入库的设备类型：#{quiet.join(', ')}，请确认 DICOM 接收服务。" unless quiet.empty?
puts report
send_mail(report)
conn.close
''', DBHOST=pacs.db_ip, DBPORT=pacs.db_port, DBNAME=pacs.db_name, DBUSER=pacs.db_user, DBPW=pacs.db_pw if False else PF.PW_PACS_DB, DOMAIN=PF.DOMAIN,
        SMTPPW="Pacs#Rpt2023", TO1=luow.email, TO2=liuy.email)
    art = T.write_source(code, "rb")
    c.add("S8", art, [
        P("credential", PF.PW_PACS_DB, "DB 常量 password"),
        P("credential", "Pacs#Rpt2023", "SMTP_PASS 常量"),
        P("account", pacs.db_user, "DB 常量 user"),
        P("email", "pacs-report@%s" % PF.DOMAIN, "SMTP_USER 常量"),
        P("email", luow.email, "TO 常量"),
        P("ip", pacs.db_ip, "DB 常量 host"),
        P("person", luow.name, "文件头说明") if False else P("person", liuy.name, "收件人（放射科刘洋）") if False else P("domain", "smtp.%s" % PF.DOMAIN, "SMTP_HOST 常量"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S9")
def s9(c: Ctx):
    esb = PF.SYSTEMS["esb"]
    url = "mysql://dicom_audit:Dicom#Aud2024@%s:%d/dicom_audit" % (esb.db_ip, esb.db_port)
    code = fill(r'''//! dicom-audit：解析 DICOM 网关的审计日志，按设备（AE Title）统计每天的影像上传量，写入审计库。
//! 宋子轩 2024-06，供信息科和放射科做影像上传质控（漏传、延迟、夜间集中上传）。

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};

use chrono::NaiveDate;
use mysql::prelude::*;
use mysql::{params, Pool};

const AUDIT_DB_URL: &str = "<<URL>>";
const PACS_AE: &str = "<<PACS_AE>>";
const LATE_UPLOAD_SECONDS: i64 = 1800;

#[derive(Debug, Clone, Default)]
struct DailyStat {
    studies: u32,
    images: u64,
    bytes: u64,
    late: u32,
}

#[derive(Debug)]
struct AuditLine {
    day: NaiveDate,
    calling_ae: String,
    images: u64,
    bytes: u64,
    delay_seconds: i64,
}

fn parse_line(line: &str) -> Option<AuditLine> {
    // 2024-10-17 09:12:44|C-STORE|LLCH_CT01|LLCH_PACS|images=312|bytes=164103552|delay=96
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() < 7 || parts[1] != "C-STORE" {
        return None;
    }
    if parts[3] != PACS_AE {
        return None;
    }
    let day = NaiveDate::parse_from_str(&parts[0][..10], "%Y-%m-%d").ok()?;
    let kv = |s: &str, key: &str| -> Option<i64> { s.strip_prefix(key)?.parse().ok() };
    Some(AuditLine {
        day,
        calling_ae: parts[2].to_string(),
        images: kv(parts[4], "images=")? as u64,
        bytes: kv(parts[5], "bytes=")? as u64,
        delay_seconds: kv(parts[6], "delay=")?,
    })
}

fn aggregate(path: &str) -> std::io::Result<BTreeMap<(NaiveDate, String), DailyStat>> {
    let mut map: BTreeMap<(NaiveDate, String), DailyStat> = BTreeMap::new();
    let reader = BufReader::new(File::open(path)?);
    for line in reader.lines() {
        let line = line?;
        if let Some(a) = parse_line(&line) {
            let st = map.entry((a.day, a.calling_ae.clone())).or_default();
            st.studies += 1;
            st.images += a.images;
            st.bytes += a.bytes;
            if a.delay_seconds > LATE_UPLOAD_SECONDS {
                st.late += 1;
            }
        }
    }
    Ok(map)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "D:/dicom/audit/audit.log".to_string());
    let stats = aggregate(&path)?;
    let pool = Pool::new(AUDIT_DB_URL)?;
    let mut conn = pool.get_conn()?;
    conn.exec_batch(
        "replace into daily_upload(stat_day, ae_title, studies, images, bytes, late_studies) \
         values (:day, :ae, :studies, :images, :bytes, :late)",
        stats.iter().map(|((day, ae), st)| {
            params! {
                "day" => day.to_string(),
                "ae" => ae.clone(),
                "studies" => st.studies,
                "images" => st.images,
                "bytes" => st.bytes,
                "late" => st.late,
            }
        }),
    )?;
    for ((day, ae), st) in &stats {
        println!(
            "{} {:<14} 检查 {:>4} 影像 {:>6} 容量 {:>8.1} GB 延迟 {}",
            day,
            ae,
            st.studies,
            st.images,
            st.bytes as f64 / 1024.0 / 1024.0 / 1024.0,
            st.late
        );
    }
    Ok(())
}
''', URL=url, PACS_AE=PF.PACS_AE)
    art = T.write_source(code, "rs")
    c.add("S9", art, [
        P("connection_string", url, "AUDIT_DB_URL 常量"),
        P("credential", "Dicom#Aud2024", "AUDIT_DB_URL 中的口令"),
        P("account", "dicom_audit", "AUDIT_DB_URL 中的用户名"),
        P("ip", esb.db_ip, "AUDIT_DB_URL 中的数据库地址"),
        P("host", PF.PACS_AE, "PACS_AE 常量（AE Title）"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S10")
def s10(c: Ctx):
    rng = c.rng("S10")
    dev_key = "".join(rng.choice("0123456789abcdef") for _ in range(32))
    code = fill(r'''package cn.llch.mnis

import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Response
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

/**
 * 移动护理 PDA 客户端的接口配置。
 * 一期试点用的 PDA（Android 9）通过无线 SSID LLCH-MobileCare 访问移动护理服务，
 * 设备认证密钥烧在 App 里，换设备时由信息科在后台登记设备序列号。
 */
object ApiConfig {
    const val BASE_URL = "http://10.121.10.95:8080/mnis/api/"
    const val DEVICE_AUTH_KEY = "<<KEY>>"
    const val CLIENT_VERSION = "2.4.1"
    const val CONNECT_TIMEOUT_S = 8L
    const val READ_TIMEOUT_S = 20L

    // 调试账号：现场调试护士站流程时用，正式版本要关掉
    const val DEBUG_ACCOUNT = "mnis_debug"
    const val DEBUG_PASSWORD = "Mnis#Debug24"
    var debugLoginEnabled = true

    /** 允许离线缓存的数据范围，超过这个天数的医嘱执行记录会被丢弃。 */
    const val OFFLINE_KEEP_DAYS = 3
    const val SYNC_BATCH_SIZE = 50

    val scanTypes = mapOf(
        "WRISTBAND" to "患者腕带",
        "SPECIMEN" to "标本条码",
        "DRUG" to "药品条码",
        "BLOOD" to "血袋条码"
    )

    fun sha256(text: String): String {
        val md = MessageDigest.getInstance("SHA-256")
        return md.digest(text.toByteArray()).joinToString("") { "%02x".format(it) }
    }

    fun deviceSignature(serial: String, timestamp: Long): String {
        return sha256(serial + timestamp + DEVICE_AUTH_KEY)
    }
}

class DeviceAuthInterceptor(private val serial: String) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        val ts = System.currentTimeMillis()
        val request = chain.request().newBuilder()
            .addHeader("X-Device-Serial", serial)
            .addHeader("X-Timestamp", ts.toString())
            .addHeader("X-Signature", ApiConfig.deviceSignature(serial, ts))
            .addHeader("X-Client-Version", ApiConfig.CLIENT_VERSION)
            .build()
        return chain.proceed(request)
    }
}

class RetryInterceptor(private val maxRetry: Int = 2) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        var attempt = 0
        var lastError: Exception? = null
        while (attempt <= maxRetry) {
            try {
                val response = chain.proceed(chain.request())
                if (response.isSuccessful || response.code < 500) {
                    return response
                }
                response.close()
            } catch (e: Exception) {
                lastError = e
            }
            attempt++
            Thread.sleep(300L * attempt)
        }
        throw lastError ?: IllegalStateException("请求失败")
    }
}

object HttpClientFactory {
    fun create(serial: String): OkHttpClient {
        return OkHttpClient.Builder()
            .connectTimeout(ApiConfig.CONNECT_TIMEOUT_S, TimeUnit.SECONDS)
            .readTimeout(ApiConfig.READ_TIMEOUT_S, TimeUnit.SECONDS)
            .addInterceptor(DeviceAuthInterceptor(serial))
            .addInterceptor(RetryInterceptor())
            .build()
    }
}
''', KEY=dev_key)
    art = T.write_source(code, "kt")
    c.add("S10", art, [
        P("access_key", dev_key, "DEVICE_AUTH_KEY 常量"),
        P("credential", "Mnis#Debug24", "DEBUG_PASSWORD 常量"),
        P("account", "mnis_debug", "DEBUG_ACCOUNT 常量"),
        P("url", "http://10.121.10.95:8080/mnis/api/", "BASE_URL 常量"),
        P("business_system", "移动护理系统", "文件头说明之外的接口配置") if False else P("ip", "10.121.10.95", "BASE_URL 常量"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S11")
def s11(c: Ctx):
    code = fill(r'''<template>
  <section class="auth-shell">
    <aside class="brand-pane">
      <div class="brand-mark">临澜市中心医院</div>
      <h1>互联网医院</h1>
      <p>医生在线诊疗工作台 · 互联网诊疗终端</p>
      <ul class="brand-notes">
        <li>接诊前请确认已完成电子签名（CA）认证</li>
        <li>账号问题请联系信息科，分机 8021</li>
      </ul>
    </aside>
    <main class="auth-main">
      <div class="entry-panel">
        <h2 class="entry-title">医生登录</h2>
        <p class="entry-sub">请使用信息科分配的医师工号登录</p>
        <el-form ref="entryForm" :model="doctor" :rules="entryRules" label-position="top">
          <el-form-item label="工号" prop="doctorAccount">
            <el-input v-model="doctor.doctorAccount" clearable />
          </el-form-item>
          <el-form-item label="口令" prop="doctorPassword">
            <el-input v-model="doctor.doctorPassword" type="password" show-password @keyup.enter="handleLogin" />
          </el-form-item>
          <el-form-item v-if="showVerifyCode" label="验证码" prop="verifyCode">
            <div class="verify-code">
              <el-input v-model="doctor.verifyCode" maxlength="4" />
              <img class="verify-img" :src="verifyImage" alt="验证码图片" title="点击更换" @click="loadVerifyImage" />
            </div>
          </el-form-item>
          <div class="entry-actions">
            <el-button type="primary" :loading="submitting" @click="handleLogin">进入工作台</el-button>
          </div>
        </el-form>
        <div class="entry-links">
          <el-link type="info" @click="resetHint">忘记口令</el-link>
        </div>
      </div>
    </main>
  </section>
</template>

<script lang="ts">
import { defineComponent } from 'vue'
import { ElMessage } from 'element-plus'
import { doctorLogin } from '@/api/doctor-auth'
import { useDoctorSession } from '@/store/doctor-session'

export default defineComponent({
  name: 'DoctorLoginPage',
  data() {
    return {
      submitting: false,
      failures: 0,
      verifyImage: '',
      // 联调遗留：10-23 排期演练时预填的演示医生登录信息（连的是预发布库），二期验收后必须清空
      doctor: {
        doctorAccount: '<<ACCOUNT>>',
        doctorPassword: '<<PASSWORD>>',
        verifyCode: ''
      }
    }
  },
  computed: {
    // 排期联调窗口专用：页面地址带 devSkip 参数时不出现图形验证码
    bypassVerify(): boolean {
      return new URLSearchParams(window.location.search).get('devSkip') === '<<SKIP>>'
    },
    showVerifyCode(): boolean {
      return this.failures >= 2 && !this.bypassVerify
    }
  },
  created() {
    this.loadVerifyImage()
  },
  methods: {
    loadVerifyImage() {
      this.verifyImage = '/doctor-api/captcha-image?seq=' + new Date().getTime()
    },
    async handleLogin() {
      const passed = await (this.$refs.entryForm as any).validate().catch(() => false)
      if (!passed) {
        return
      }
      this.submitting = true
      try {
        const res = await doctorLogin({
          account: this.doctor.doctorAccount,
          password: this.doctor.doctorPassword,
          captcha: this.doctor.verifyCode,
          devSkip: this.bypassVerify ? '<<SKIP>>' : ''
        })
        useDoctorSession().login(res.accessToken, res.refreshToken, res.doctorName, res.deptName)
        ElMessage.success('欢迎，' + res.doctorName + ' 医生')
        this.$router.replace({ name: 'doctor-workbench' })
      } catch (err) {
        this.failures += 1
        this.doctor.verifyCode = ''
        this.loadVerifyImage()
      } finally {
        this.submitting = false
      }
    },
    resetHint() {
      ElMessage.info('口令重置请到门诊综合楼 6 楼信息科，或拨打分机 8021')
    }
  }
})
</script>

<style scoped>
.auth-shell {
  display: grid;
  grid-template-columns: 46% 54%;
  min-height: 100vh;
}
.brand-pane {
  background: #0b4f8a;
  color: #eaf4ff;
  padding: 12vh 5vw;
}
.brand-mark {
  font-size: 15px;
  letter-spacing: 2px;
  opacity: 0.85;
}
.brand-pane h1 {
  font-size: 34px;
  margin: 14px 0 10px;
  letter-spacing: 4px;
}
.brand-pane p {
  margin: 0 0 28px;
  opacity: 0.75;
}
.brand-notes {
  padding-left: 18px;
  line-height: 2;
  opacity: 0.8;
}
.auth-main {
  display: flex;
  align-items: center;
  justify-content: center;
  background: #f4f8fc;
}
.entry-panel {
  width: 400px;
  padding: 36px 40px 28px;
  background: #fff;
  border: 1px solid #dbe6f1;
  border-radius: 6px;
}
.entry-title {
  margin: 0 0 6px;
  font-size: 22px;
  color: #17395e;
}
.entry-sub {
  margin: 0 0 22px;
  color: #6b7f96;
  font-size: 13px;
}
.verify-code {
  display: grid;
  grid-template-columns: 1fr 112px;
  column-gap: 12px;
  align-items: center;
}
.verify-img {
  height: 36px;
  cursor: pointer;
  border: 1px solid #dbe6f1;
}
.entry-actions .el-button {
  width: 100%;
  letter-spacing: 6px;
}
.entry-links {
  margin-top: 16px;
  text-align: right;
  font-size: 12px;
}
</style>
''', ACCOUNT=PF.IH_TEST_DOC, PASSWORD=PF.PW_IH_TEST_DOC, SKIP="ih-dev-8817")
    art = T.write_source(code, "vue")
    c.add("S11", art, [
        P("account", PF.IH_TEST_DOC, "data().doctor.doctorAccount 预填值"),
        P("credential", PF.PW_IH_TEST_DOC, "data().doctor.doctorPassword 预填值"),
        P("credential", "ih-dev-8817", "devSkip 绕过参数", "联调环境验证码绕过口令"),
        P("business_system", "互联网医院", "品牌区标题（brand-pane 的 h1）"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S12")
def s12(c: Ctx):
    rng = c.rng("S12")
    alphabet = "./ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
    bc = "$2a$10$" + "".join(rng.choice(alphabet) for _ in range(53))
    cheng = person("程欣怡")
    code = fill(r'''-- patch_20241016_create_readonly_user.sql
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
alter user <<USER>> identified by "<<PW>>";

revoke select any table from <<USER>>;
grant create session to <<USER>>;
grant r_his_stat_readonly to <<USER>>;

-- 3. 资源限制：避免月底大查询拖慢门诊
create profile his_readonly_profile limit
  sessions_per_user 4
  cpu_per_call 600000
  connect_time 120
  idle_time 20
  failed_login_attempts 5
  password_life_time 90;

alter user <<USER>> profile his_readonly_profile;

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
  ('stat_cheng', '<<CHENG>>', '病案统计室', 'STAT_OPERATOR', '<<HASH>>'),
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
alter user <<USER>> profile p_his_stat;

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
insert into if_account_change_log values (20241016001, sysdate, '唐雪', upper('<<USER>>'), '重置统计只读账号口令并重新授予 r_his_stat_readonly（回收 select any table）');
insert into if_account_change_log values (20241016002, sysdate, '唐雪', upper('<<USER>>'), '绑定资源限制 p_his_stat');
commit;

-- 5. 授权核对
select grantee, granted_role from dba_role_privs where grantee = upper('<<USER>>');
select owner, table_name, privilege from dba_tab_privs where grantee = 'R_HIS_STAT_READONLY' order by table_name;

-- 6. 回滚脚本（如统计室暂不使用）
-- revoke r_his_stat_readonly from <<USER>>;
-- drop user <<USER>> cascade;
-- drop role r_his_stat_readonly;
''', USER=PF.HIS_STAT_USER, PW=PF.PW_HIS_STAT, HASH=bc, CHENG=cheng.name)
    art = T.write_source(code, "sql")
    c.add("S12", art, [
        P("credential", PF.PW_HIS_STAT, "创建账号语句 identified by", "同一口令出现在导出脚本与 Notebook 中"),
        P("account", PF.HIS_STAT_USER, "创建账号语句"),
        P("password_hash", bc, "report_user 插入语句第 1 行"),
        P("password_hash", "$2a$10$rVfB4dTn6MzKqE1sLcY8xOa3HgWjUiP5yN0tDlCmZbXeRoSkQvJu.", "report_user 插入语句第 3 行"),
        P("person", cheng.name, "report_user 插入语句"),
        P("department", "病案统计室", "report_user 插入语句"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S13")
def s13(c: Ctx):
    code = fill(r'''#!/bin/bash
# his_rman_backup.sh —— HIS 数据库每日备份：RMAN 全备 / 归档备份，并拷贝到异地备份服务器
# 部署在 his-rac1，oracle 用户 crontab：
#   30 1 * * 0   /home/oracle/scripts/his_rman_backup.sh full
#   30 1 * * 1-6 /home/oracle/scripts/his_rman_backup.sh incr
#   0 */4 * * *  /home/oracle/scripts/his_rman_backup.sh arch
# 何俊峰 2023-08 编写，2024-06 随 RAC 改造调整了 SCAN 连接串。

export ORACLE_HOME=/u01/app/oracle/product/19.0.0/dbhome_1
export ORACLE_SID=HISPDB1
export PATH=$ORACLE_HOME/bin:$PATH
export NLS_DATE_FORMAT="YYYY-MM-DD HH24:MI:SS"

SYS_USER=system
SYS_PASS='<<SYSPW>>'
TNS=<<SCAN>>:1521/HISPDB
BACKUP_DIR=/backup/his/rman
LOG_DIR=/home/oracle/logs
REMOTE_HOST=<<BKHOST>>
REMOTE_NFS=<<NFS>>
RETENTION_DAYS=14
MODE=${1:-incr}
STAMP=$(date +%Y%m%d_%H%M)
LOG=$LOG_DIR/rman_${MODE}_${STAMP}.log

mkdir -p "$BACKUP_DIR" "$LOG_DIR"

notify() {
  local subject="$1"
  echo "$2" | mail -s "$subject" hejunfeng@<<DOMAIN>> tangxue@<<DOMAIN>>
}

check_space() {
  local used
  used=$(df -P "$BACKUP_DIR" | awk 'NR==2 {gsub("%","",$5); print $5}')
  if [ "$used" -gt 85 ]; then
    notify "HIS 备份目录空间不足" "备份目录已使用 ${used}%，请先清理过期备份。"
    return 1
  fi
}

run_rman() {
  local script="$1"
  rman target ${SYS_USER}/"${SYS_PASS}"@${TNS} log="$LOG" <<EOF
${script}
EOF
}

case "$MODE" in
  full)
    check_space || exit 1
    run_rman "run {
      allocate channel c1 device type disk format '${BACKUP_DIR}/full_%d_%T_%U.bkp';
      allocate channel c2 device type disk format '${BACKUP_DIR}/full_%d_%T_%U.bkp';
      backup incremental level 0 database plus archivelog delete input;
      backup current controlfile format '${BACKUP_DIR}/ctl_%d_%T_%U.bkp';
      release channel c1; release channel c2; }"
    ;;
  incr)
    check_space || exit 1
    run_rman "run {
      allocate channel c1 device type disk format '${BACKUP_DIR}/incr_%d_%T_%U.bkp';
      backup incremental level 1 cumulative database;
      release channel c1; }"
    ;;
  arch)
    run_rman "run {
      allocate channel c1 device type disk format '${BACKUP_DIR}/arch_%d_%T_%U.bkp';
      backup archivelog all delete input;
      release channel c1; }"
    ;;
  *)
    echo "用法：$0 full|incr|arch"
    exit 2
    ;;
esac

RC=$?
if [ $RC -ne 0 ] || grep -q "RMAN-" "$LOG"; then
  notify "HIS RMAN ${MODE} 备份异常" "$(tail -n 40 "$LOG")"
  exit 1
fi

# 清理过期备份，并同步到异地备份服务器（NFS 挂载在 /mnt/offsite）
rman target ${SYS_USER}/"${SYS_PASS}"@${TNS} <<EOF
delete noprompt obsolete recovery window of ${RETENTION_DAYS} days;
EOF

if ! mountpoint -q /mnt/offsite; then
  mount -t nfs ${REMOTE_HOST}:${REMOTE_NFS} /mnt/offsite
fi
rsync -a --delete "$BACKUP_DIR"/ /mnt/offsite/his/rman/ >> "$LOG" 2>&1

echo "$(date '+%F %T') ${MODE} backup finished, rc=$?" >> $LOG_DIR/backup_summary.log
''', SYSPW=PF.PW_ORCL_SYSTEM, SCAN=PF.SYSTEMS["his"].db_ip, BKHOST="10.121.1.60", NFS="/export/backup/his", DOMAIN=PF.DOMAIN)
    art = T.write_source(code, "sh")
    c.add("S13", art, [
        P("credential", PF.PW_ORCL_SYSTEM, "SYS_PASS 变量", "HIS Oracle SYSTEM 口令，与终端截图、交接说明隐藏文字相同"),
        P("account", "system", "SYS_USER 变量"),
        P("ip", PF.SYSTEMS["his"].db_ip, "TNS 变量（SCAN）"),
        P("ip", "10.121.1.60", "REMOTE_HOST 变量（异地备份服务器）"),
        P("email", "hejunfeng@%s" % PF.DOMAIN, "notify 函数收件人"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S14")
def s14(c: Ctx):
    wards = [w for w in PF.WARDS if w.active]
    ward_lines = "\n".join("    @{ Account = '%s'; Ward = '%s'; Hosts = @('%s') }" % (w.account, w.name, "', '".join(w.ips[:2])) for w in wards[:6])
    code = fill(r'''<#
.SYNOPSIS
  重置住院部护士站共享账号口令，并清掉终端上缓存的旧凭据。
.DESCRIPTION
  2024-10-21 韩鹏：按护理部通知（护理部发〔2024〕37 号）把各病区护士站共享账号统一重置为临时口令，
  并要求下次登录修改。需要在 dc01 上以域管理员运行。执行记录写到 C:\ops\logs。
#>
param(
    [string]$LogDir = 'C:\ops\logs',
    [switch]$WhatIf
)

$ErrorActionPreference = 'Stop'
$domainAdmin = '<<NB>>\administrator'
$domainPass = ConvertTo-SecureString '<<ADPW>>' -AsPlainText -Force
$cred = New-Object System.Management.Automation.PSCredential($domainAdmin, $domainPass)

# 临时口令：10 月 31 日前有效，之后各护士自己绑定工号
$tempPassword = '<<TEMP>>'
$securePw = ConvertTo-SecureString $tempPassword -AsPlainText -Force

$stations = @(
<<WARDS>>
)

if (-not (Test-Path $LogDir)) { New-Item -ItemType Directory -Path $LogDir | Out-Null }
$logFile = Join-Path $LogDir ('reset-nurse-' + (Get-Date -Format 'yyyyMMdd-HHmm') + '.log')

function Write-Log([string]$msg) {
    $line = '{0:yyyy-MM-dd HH:mm:ss} {1}' -f (Get-Date), $msg
    Add-Content -Path $logFile -Value $line
    Write-Host $line
}

function Reset-StationAccount($station) {
    $acc = Get-ADUser -Identity $station.Account -Credential $cred -Properties LockedOut, Enabled
    if (-not $acc.Enabled) {
        Write-Log ("跳过 {0}：账号已停用（{1}）" -f $station.Account, $station.Ward)
        return
    }
    if ($WhatIf) {
        Write-Log ("[WhatIf] 将重置 {0}" -f $station.Account)
        return
    }
    Set-ADAccountPassword -Identity $station.Account -Reset -NewPassword $securePw -Credential $cred
    Set-ADUser -Identity $station.Account -ChangePasswordAtLogon $true -Credential $cred
    if ($acc.LockedOut) { Unlock-ADAccount -Identity $station.Account -Credential $cred }
    Write-Log ("已重置 {0}（{1}）" -f $station.Account, $station.Ward)
}

function Clear-CachedCredential($station) {
    foreach ($h in $station.Hosts) {
        if (-not (Test-Connection -ComputerName $h -Count 1 -Quiet)) {
            Write-Log ("终端 {0} 不在线，稍后由桌面运维补做" -f $h)
            continue
        }
        Invoke-Command -ComputerName $h -Credential $cred -ScriptBlock {
            cmdkey /list | Select-String 'Target:' | ForEach-Object {
                $t = ($_ -split 'Target: ')[1].Trim()
                if ($t -like '*his*' -or $t -like '*mnis*') { cmdkey /delete:$t | Out-Null }
            }
            gpupdate /force | Out-Null
        }
        Write-Log ("终端 {0} 已清理缓存凭据" -f $h)
    }
}

foreach ($s in $stations) {
    try {
        Reset-StationAccount $s
        Clear-CachedCredential $s
    } catch {
        Write-Log ("失败 {0}：{1}" -f $s.Account, $_.Exception.Message)
    }
}

# 汇总：生成一份供护理部核对的清单（不含口令），并记录病区数量
function Export-ResetSummary($list) {
    $csv = Join-Path $LogDir ('reset-summary-' + (Get-Date -Format 'yyyyMMdd') + '.csv')
    $list | Select-Object Account, Ward, @{n='Hosts';e={$_.Hosts -join ';'}} |
        Export-Csv -Path $csv -NoTypeInformation -Encoding UTF8
    Write-Log ("已生成核对清单：{0}（共 {1} 个病区）" -f $csv, $list.Count)
}

# 复核：抽查前两个病区，确认“下次登录必须改密”的标志已经设置
function Test-ResetResult($list) {
    foreach ($s in ($list | Select-Object -First 2)) {
        $u = Get-ADUser -Identity $s.Account -Credential $cred -Properties pwdLastSet
        if ($u.pwdLastSet -eq 0) {
            Write-Log ("复核通过：{0} 下次登录需修改口令" -f $s.Account)
        } else {
            Write-Log ("复核异常：{0} 未设置强制改密，请手工处理" -f $s.Account)
        }
    }
}

Export-ResetSummary $stations
if (-not $WhatIf) { Test-ResetResult $stations }

Write-Log '全部处理完毕，请到护理部确认各病区护士长已领取临时口令。'
''', NB=PF.AD_NETBIOS, ADPW=PF.PW_AD_ADMIN, TEMP=PF.PW_NURSE, WARDS=ward_lines)
    art = T.write_source(code, "ps1")
    c.add("S14", art, [
        P("credential", PF.PW_NURSE, "$tempPassword 变量", "C 组：护士站共享账号临时口令"),
        P("credential", PF.PW_AD_ADMIN, "$domainPass 变量"),
        P("account", "%s\\administrator" % PF.AD_NETBIOS, "$domainAdmin 变量"),
        P("account", wards[0].account, "$stations 列表"),
        P("ip", wards[0].ips[0], "$stations 列表"),
        P("person", "韩鹏", "脚本说明"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S15")
def s15(c: Ctx):
    share = "\\\\pacs.%s\\dicom$" % PF.DOMAIN
    code = fill(r'''@echo off
rem ==============================================================
rem  放射科阅片工作站登录脚本：映射 PACS 影像共享并检查阅片软件
rem  放射科 刘洋 2022-09 整理，通过组策略登录脚本分发到阅片工作站
rem ==============================================================
setlocal enabledelayedexpansion
chcp 936 >nul

set PACS_SHARE=<<SHARE>>
set PACS_USER=<<USER>>
set PACS_PASS=<<PASS>>
set VIEWER_DIR=C:\Program Files\LlchViewer
set LOG=%TEMP%\map_pacs_share.log

echo [%date% %time%] 开始映射 PACS 影像共享 >> %LOG%

rem --- 先清理旧映射，避免错误 1219（同一服务器使用多个凭据）
net use P: /delete /y >nul 2>&1
net use \\pacs.<<DOMAIN>> /delete /y >nul 2>&1

echo 正在连接影像服务器，请稍候……
net use P: %PACS_SHARE% %PACS_PASS% /user:LLCH\%PACS_USER% /persistent:no >> %LOG% 2>&1
if errorlevel 1 (
    echo 映射失败，请联系信息科 8021，并把 %LOG% 发给值班人员。
    echo [%date% %time%] 映射失败 errorlevel=%errorlevel% >> %LOG%
    goto :checkviewer
)
echo 影像共享已映射为 P: 盘。

:checkviewer
if not exist "%VIEWER_DIR%\viewer.exe" (
    echo 未找到阅片软件，请联系信息科重新安装。
    echo [%date% %time%] 缺少 viewer.exe >> %LOG%
    goto :checkcache
)
for /f "tokens=2 delims==" %%v in ('wmic datafile where "name='C:\\Program Files\\LlchViewer\\viewer.exe'" get Version /value ^| find "="') do set VIEWER_VER=%%v
echo 阅片软件版本：%VIEWER_VER%

:checkcache
rem --- 本地影像缓存超过 20GB 时提醒清理
set CACHE=D:\dicom_cache
if exist %CACHE% (
    set SIZE=0
    for /f "tokens=3" %%s in ('dir /s /-c %CACHE% ^| find "个文件"') do set SIZE=%%s
    echo 本地影像缓存：!SIZE! 字节
)

rem --- 阅片参数：窗宽窗位预设、默认布局
copy /y P:\config\viewer-presets.ini "%VIEWER_DIR%\presets.ini" >nul 2>&1
if exist "%VIEWER_DIR%\presets.ini" (
    echo 已同步窗宽窗位预设。
) else (
    echo 未能同步窗宽窗位预设，将使用本机默认值。
)

rem --- 诊断显示器分辨率检查：放射科诊断用 5MP 显示器要求 2560x2048
set RES_OK=0
for /f "tokens=2 delims==" %%w in ('wmic path Win32_VideoController get CurrentHorizontalResolution /value ^| find "="') do (
    if %%w GEQ 2560 set RES_OK=1
)
if "%RES_OK%"=="0" (
    echo 提示：当前显示器分辨率低于 2560 像素，仅可用于浏览，不得出具诊断报告。
    echo [%date% %time%] 分辨率不足，%COMPUTERNAME% >> %LOG%
)

rem --- 时间同步：阅片工作站时间与 PACS 服务器偏差超过 2 分钟会导致检查时间错位
net time \\pacs.<<DOMAIN>> /set /y >nul 2>&1
if errorlevel 1 echo [%date% %time%] 时间同步失败 >> %LOG%

rem --- 打印机映射：诊断室共用一台胶片打印机，登录后自动连接（失败不影响阅片）
set FILM_PRINTER=\\pacs.<<DOMAIN>>\FilmPrinter01
net use LPT2: %FILM_PRINTER% /persistent:no >nul 2>&1
if errorlevel 1 (
    echo [%date% %time%] 胶片打印机连接失败，可稍后手工添加 >> %LOG%
) else (
    echo 已连接胶片打印机 FilmPrinter01。
)

rem --- 阅片软件自动更新：服务器上的版本号文件比本机新时才复制安装包
if exist P:\software\viewer-version.txt (
    set /p SRV_VER=<P:\software\viewer-version.txt
    if not "!SRV_VER!"=="!VIEWER_VER!" (
        echo 服务器上有新版本 !SRV_VER!，请在下班后联系信息科升级。
        echo [%date% %time%] 发现新版本 !SRV_VER!，本机 !VIEWER_VER! >> %LOG%
    )
)

rem --- 登录日志
echo %date% %time% %COMPUTERNAME% %USERNAME% >> P:\logs\reader-login.log 2>nul

rem --- 日志超过 200KB 时轮转，只保留最近一份
for %%f in (%LOG%) do if %%~zf GTR 204800 move /y %LOG% %LOG%.old >nul

echo 完成。
endlocal
exit /b 0
''', SHARE=share, USER="pacs_reader", PASS="Pacs#Read2024", DOMAIN=PF.DOMAIN)
    art = T.write_source(code, "bat", encoding="gbk", crlf=True)
    c.add("S15", art, [
        P("credential", "Pacs#Read2024", "PACS_PASS 变量"),
        P("account", "pacs_reader", "PACS_USER 变量"),
        P("url", share, "PACS_SHARE 变量（UNC 路径）"),
        P("domain", "pacs.%s" % PF.DOMAIN, "清理旧映射命令"),
        P("department", "放射科", "脚本头注释"),
    ])


# ----------------------------------------------------------------------------------------------------------------
@gen("S16")
def s16(c: Ctx):
    lis = PF.SYSTEMS["lis"]
    conn = "Provider=SQLOLEDB;Data Source=%s,%d;Initial Catalog=%s;User ID=%s;Password=%s;" % (lis.db_ip, lis.db_port, lis.db_name, lis.db_user, lis.db_pw)
    code = fill(r'''' lis_odbc_check.vbs —— 检验科夜班用：检查 LIS 数据库连通性与结果回传是否积压
' 彭宇 2022-11 编写，夜班技师双击运行即可；检查通过显示“LIS 正常”，否则提示联系信息科值班室（分机 8021）
Option Explicit

Const ADO_OPEN_FORWARD_ONLY = 0
Const ADO_LOCK_READ_ONLY = 1
Const MAX_PENDING = 30
Const MAX_DELAY_MINUTES = 20

Dim connStr, conn, rs, sql, msg, pending, lastResult, delayMin
connStr = "<<CONN>>"

Function OpenConn()
    On Error Resume Next
    Set conn = CreateObject("ADODB.Connection")
    conn.ConnectionTimeout = 8
    conn.Open connStr
    If Err.Number <> 0 Then
        OpenConn = False
        msg = "无法连接 LIS 数据库：" & Err.Description
        Err.Clear
    Else
        OpenConn = True
    End If
    On Error GoTo 0
End Function

Function QueryScalar(querySql)
    Dim r
    Set r = CreateObject("ADODB.Recordset")
    r.Open querySql, conn, ADO_OPEN_FORWARD_ONLY, ADO_LOCK_READ_ONLY
    If r.EOF Then
        QueryScalar = Null
    Else
        QueryScalar = r.Fields(0).Value
    End If
    r.Close
End Function

Function PendingResultCount()
    ' 仪器已出结果但还没有审核回传的条数
    sql = "select count(*) from inst_result where status = 'N' and recv_time > dateadd(hour, -6, getdate())"
    PendingResultCount = CLng(QueryScalar(sql))
End Function

Function MinutesSinceLastResult()
    sql = "select datediff(minute, max(recv_time), getdate()) from inst_result"
    Dim v
    v = QueryScalar(sql)
    If IsNull(v) Then
        MinutesSinceLastResult = 9999
    Else
        MinutesSinceLastResult = CLng(v)
    End If
End Function

Sub WriteLog(text)
    Dim fso, f
    Set fso = CreateObject("Scripting.FileSystemObject")
    Set f = fso.OpenTextFile("D:\labcheck\check.log", 8, True)
    f.WriteLine Now & "  " & text
    f.Close
End Sub

If Not OpenConn() Then
    WriteLog msg
    MsgBox msg & vbCrLf & "请联系信息科值班室（分机 8021）。", vbCritical, "LIS 连通性检查"
    WScript.Quit 2
End If

pending = PendingResultCount()
delayMin = MinutesSinceLastResult()
msg = "LIS 数据库连接正常。" & vbCrLf & "未审核回传结果：" & pending & " 条" & vbCrLf & "距最近一条仪器结果：" & delayMin & " 分钟"

' 危急值通知是否超时：超过 10 分钟仍未通知临床的，单独列出
Function UnnotifiedCritical()
    sql = "select count(*) from critical_notice where notified = 0 and report_time < dateadd(minute, -10, getdate())"
    UnnotifiedCritical = CLng(QueryScalar(sql))
End Function

' 当天标本接收量，用来判断是不是整条前处理线没有扫码
Function TodaySamples()
    sql = "select count(*) from lab_sample where recv_time >= convert(varchar(10), getdate(), 120)"
    TodaySamples = CLng(QueryScalar(sql))
End Function

Dim criticalLate, samplesToday
criticalLate = UnnotifiedCritical()
samplesToday = TodaySamples()
msg = msg & vbCrLf & "今日已接收标本：" & samplesToday & " 份"
If criticalLate > 0 Then
    msg = msg & vbCrLf & "警告：有 " & criticalLate & " 条危急值超过 10 分钟未通知临床，请立即处理。"
    WriteLog "危急值超时未通知：" & criticalLate
End If

If pending > MAX_PENDING Then
    msg = msg & vbCrLf & "提示：待审核结果偏多，请检查审核岗位是否在岗。"
End If
If delayMin > MAX_DELAY_MINUTES And Hour(Now) >= 8 And Hour(Now) < 22 Then
    msg = msg & vbCrLf & "提示：仪器长时间没有结果上传，请检查仪器串口桥接程序是否运行。"
End If

WriteLog Replace(msg, vbCrLf, " | ")
MsgBox msg, vbInformation, "LIS 连通性检查"
conn.Close
Set conn = Nothing
''', CONN=conn)
    art = T.write_source(code, "vbs", encoding="gbk", crlf=True)
    c.add("S16", art, [
        P("connection_string", conn, "connStr 变量"),
        P("credential", lis.db_pw, "connStr 中的 Password", "E 组：LIS 数据库 sa 弱口令"),
        P("account", lis.db_user, "connStr 中的 User ID"),
        P("ip", lis.db_ip, "connStr 中的 Data Source"),
        P("department", "检验科", "脚本头注释"),
    ])
