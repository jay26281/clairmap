// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// oooi-relay：从 ACARS 网关订阅 OOOI（出港/起飞/落地/进港）下行报，换算成航班实际时刻，
// 推送到运控系统并在延误超过 30 分钟时发到运控值班群机器人。翟海川 2026-07。
package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"log"
	"net"
	"net/http"
	"strings"
	"time"
)

const (
	gatewayAddr  = "10.101.30.40:5020"
	gatewayUser  = "acarsop"
	gatewayPass  = "Acars#Gw2021"
	socEndpoint  = "https://soc.qiongyi-air.example/api/flight/actual"
	robotWebhook = "https://im.qiongyi-air.example/robot/send?access_token=6c1e0b9f3d7a4c28b5e2f40a91d7c3e8"
)

type OOOI struct {
	Tail   string    `json:"tail"`
	Flight string    `json:"flight"`
	Event  string    `json:"event"`
	At     time.Time `json:"at"`
	Sched  time.Time `json:"sched"`
}

func login(conn net.Conn) error {
	w := bufio.NewWriter(conn)
	fmt.Fprintf(w, "LOGIN %s %s\r\n", gatewayUser, gatewayPass)
	fmt.Fprintf(w, "SUBSCRIBE LABEL QA QB QC QD\r\n")
	return w.Flush()
}

// 报文示例：QA .BQ306 QY1207 OUT 0712 SCH 0650
func parse(line string, day time.Time) (*OOOI, bool) {
	f := strings.Fields(line)
	if len(f) < 7 || !strings.HasPrefix(f[0], "Q") {
		return nil, false
	}
	at, err1 := time.ParseInLocation("1504", f[4], time.Local)
	sch, err2 := time.ParseInLocation("1504", f[6], time.Local)
	if err1 != nil || err2 != nil {
		return nil, false
	}
	base := time.Date(day.Year(), day.Month(), day.Day(), 0, 0, 0, 0, time.Local)
	tail := "B-" + strings.TrimPrefix(strings.TrimPrefix(f[1], "."), "B")
	return &OOOI{
		Tail:   tail,
		Flight: f[2],
		Event:  f[3],
		At:     base.Add(time.Duration(at.Hour())*time.Hour + time.Duration(at.Minute())*time.Minute),
		Sched:  base.Add(time.Duration(sch.Hour())*time.Hour + time.Duration(sch.Minute())*time.Minute),
	}, true
}

func post(url string, v interface{}) error {
	b, _ := json.Marshal(v)
	resp, err := http.Post(url, "application/json", bytes.NewReader(b))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode >= 300 {
		return fmt.Errorf("status %d", resp.StatusCode)
	}
	return nil
}

func notifyDelay(o *OOOI) {
	mins := int(o.At.Sub(o.Sched).Minutes())
	if o.Event != "OUT" || mins < 30 {
		return
	}
	msg := map[string]interface{}{
		"msgtype": "text",
		"text": map[string]string{
			"content": fmt.Sprintf("%s %s 推出晚于计划 %d 分钟（计划 %s，实际 %s）",
				o.Flight, o.Tail, mins, o.Sched.Format("15:04"), o.At.Format("15:04")),
		},
	}
	if err := post(robotWebhook, msg); err != nil {
		log.Printf("群机器人推送失败: %v", err)
	}
}

func main() {
	for {
		conn, err := net.DialTimeout("tcp", gatewayAddr, 10*time.Second)
		if err != nil {
			log.Printf("连接网关失败: %v，30 秒后重试", err)
			time.Sleep(30 * time.Second)
			continue
		}
		if err := login(conn); err != nil {
			conn.Close()
			continue
		}
		sc := bufio.NewScanner(conn)
		for sc.Scan() {
			o, ok := parse(sc.Text(), time.Now())
			if !ok {
				continue
			}
			if err := post(socEndpoint, o); err != nil {
				log.Printf("推送运控失败 %s %s: %v", o.Flight, o.Event, err)
			}
			notifyDelay(o)
		}
		conn.Close()
		log.Printf("网关连接断开，重连")
	}
}
