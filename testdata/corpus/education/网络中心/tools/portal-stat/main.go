// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// portal-stat：统计宿舍网在线用户与认证失败账号，每天 8:00 推送到网络组工作群
// 周博文 2026-03；读 RADIUS 记账库 radacct（只读查询，勿在高峰期运行）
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
	"time"

	_ "github.com/go-sql-driver/mysql"
)

const (
	dsn        = "radius:Rad1us#Lut@tcp(10.111.1.43:3306)/radius?parseTime=true&loc=Local"
	webhookURL = "https://im.linlan-ut.example/hook/net-group?key=6b1f0e2c-93ad-4c7e-b5d8-lutnet"
	topN       = 20
)

type failRow struct {
	User  string
	Count int
	Bldg  string
}

type report struct {
	Date      string    `json:"date"`
	Online    int       `json:"online"`
	PeakEast  int       `json:"peak_east"`
	PeakWest  int       `json:"peak_west"`
	TopFailed []failRow `json:"top_failed"`
}

func queryOnline(db *sql.DB) (int, error) {
	var n int
	err := db.QueryRow("SELECT COUNT(*) FROM radacct WHERE acctstoptime IS NULL").Scan(&n)
	return n, err
}

func queryPeak(db *sql.DB, prefix string, day time.Time) (int, error) {
	var n int
	err := db.QueryRow(`SELECT IFNULL(MAX(c),0) FROM (
	    SELECT COUNT(*) c FROM radacct
	    WHERE framedipaddress LIKE ? AND acctstarttime BETWEEN ? AND ?
	    GROUP BY HOUR(acctstarttime)) t`,
		prefix+"%", day, day.Add(24*time.Hour)).Scan(&n)
	return n, err
}

func queryFailed(db *sql.DB, day time.Time) ([]failRow, error) {
	rows, err := db.Query(`SELECT username, COUNT(*), IFNULL(MAX(nasportid),'') FROM radpostauth
	    WHERE reply = 'Access-Reject' AND authdate BETWEEN ? AND ? GROUP BY username`, day, day.Add(24*time.Hour))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []failRow
	for rows.Next() {
		var r failRow
		if err := rows.Scan(&r.User, &r.Count, &r.Bldg); err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Count > out[j].Count })
	if len(out) > topN {
		out = out[:topN]
	}
	return out, rows.Err()
}

func push(r report) error {
	text := fmt.Sprintf("宿舍网日报 %s\n当前在线 %d，东区峰值 %d，西区峰值 %d", r.Date, r.Online, r.PeakEast, r.PeakWest)
	for i, f := range r.TopFailed {
		if i >= 5 {
			break
		}
		text += fmt.Sprintf("\n失败 TOP%d %s %d 次", i+1, f.User, f.Count)
	}
	body, _ := json.Marshal(map[string]interface{}{"msgtype": "text", "text": map[string]string{"content": text}})
	resp, err := http.Post(webhookURL, "application/json", bytes.NewReader(body))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("webhook HTTP %d", resp.StatusCode)
	}
	return nil
}

func main() {
	db, err := sql.Open("mysql", dsn)
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()
	day := time.Now().Truncate(24 * time.Hour).Add(-24 * time.Hour)
	var r report
	r.Date = day.Format("2006-01-02")
	if r.Online, err = queryOnline(db); err != nil {
		log.Fatal(err)
	}
	r.PeakEast, _ = queryPeak(db, "172.21.1", day)
	r.PeakWest, _ = queryPeak(db, "172.21.3", day)
	if r.TopFailed, err = queryFailed(db, day); err != nil {
		log.Println("查询失败账号出错：", err)
	}
	if os.Getenv("DRY") != "" {
		out, _ := json.MarshalIndent(r, "", "  ")
		fmt.Println(string(out))
		return
	}
	if err := push(r); err != nil {
		log.Fatal(err)
	}
}
