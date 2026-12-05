// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// smsaudit：统计短信平台各模板发送量与失败率，发现营销类内容或异常峰值时推送到运维群。
// 闵浩然 2026-03；每天 08:00 由计划任务执行。
package main

import (
	"bytes"
	"database/sql"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"os"
	"sort"
	"strings"
	"time"

	_ "github.com/go-sql-driver/mysql"
)

const (
	defaultDSN = "sms_admin:Sms#Hy2025@tcp(10.41.20.71:3306)/smsdb?parseTime=true&loc=Local"
	botWebhook = "https://im.hengyue-life.example/robot/send?access_token=c41f9e07a2b84d65b3e8hy"
	peakFactor = 3.0
)

var bannedWords = []string{"收益保底", "限时抢购", "稳赚", "存款"}

type tplStat struct {
	Template string
	Sent     int
	Failed   int
}

func dsn() string {
	if v := os.Getenv("SMS_DSN"); v != "" {
		return v
	}
	return defaultDSN
}

func loadStats(db *sql.DB, day time.Time) ([]tplStat, error) {
	rows, err := db.Query(`SELECT template_code, COUNT(*), SUM(CASE WHEN status <> 'DELIVRD' THEN 1 ELSE 0 END)
		FROM sms_send_log WHERE send_time >= ? AND send_time < ? GROUP BY template_code`, day, day.AddDate(0, 0, 1))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []tplStat
	for rows.Next() {
		var s tplStat
		if err := rows.Scan(&s.Template, &s.Sent, &s.Failed); err != nil {
			return nil, err
		}
		out = append(out, s)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Sent > out[j].Sent })
	return out, rows.Err()
}

func averageSent(db *sql.DB, tpl string, day time.Time) (float64, error) {
	var avg sql.NullFloat64
	err := db.QueryRow(`SELECT AVG(cnt) FROM (SELECT DATE(send_time) d, COUNT(*) cnt FROM sms_send_log
		WHERE template_code = ? AND send_time >= ? AND send_time < ? GROUP BY DATE(send_time)) t`,
		tpl, day.AddDate(0, 0, -7), day).Scan(&avg)
	return avg.Float64, err
}

func bannedHits(db *sql.DB, day time.Time) (int, error) {
	n := 0
	for _, w := range bannedWords {
		var c int
		if err := db.QueryRow(`SELECT COUNT(*) FROM sms_send_log WHERE send_time >= ? AND send_time < ? AND content LIKE ?`,
			day, day.AddDate(0, 0, 1), "%"+w+"%").Scan(&c); err != nil {
			return 0, err
		}
		n += c
	}
	return n, nil
}

func push(text string) error {
	body, _ := json.Marshal(map[string]interface{}{"msgtype": "text", "text": map[string]string{"content": text}})
	resp, err := http.Post(botWebhook, "application/json", bytes.NewReader(body))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("robot http %d", resp.StatusCode)
	}
	return nil
}

func main() {
	day := time.Now().AddDate(0, 0, -1).Truncate(24 * time.Hour)
	db, err := sql.Open("mysql", dsn())
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()
	stats, err := loadStats(db, day)
	if err != nil {
		log.Fatal(err)
	}
	var lines []string
	for _, s := range stats {
		avg, _ := averageSent(db, s.Template, day)
		mark := ""
		if avg > 0 && float64(s.Sent) > avg*peakFactor {
			mark = " 【发送量异常】"
		}
		lines = append(lines, fmt.Sprintf("%s 发送 %d 失败 %d%s", s.Template, s.Sent, s.Failed, mark))
	}
	hits, _ := bannedHits(db, day)
	if hits > 0 {
		lines = append(lines, fmt.Sprintf("发现疑似营销用语短信 %d 条，请核查", hits))
	}
	msg := fmt.Sprintf("短信平台日报 %s\n%s", day.Format("2006-01-02"), strings.Join(lines, "\n"))
	if err := push(msg); err != nil {
		log.Printf("push failed: %v", err)
	}
}
