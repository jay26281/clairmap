// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// hl7-relay：把 LIS 的检验结果 HL7 消息转发到集成平台，并把每条消息的摘要写入审计表。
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
	listenAddr = "10.121.10.31:12575"
	esbAddr    = "10.121.10.71:2575"
	auditDSN   = "esb_app:Esb#Plat2023@tcp(10.121.20.71:3306)/esb_log?charset=utf8mb4&parseTime=true"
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
