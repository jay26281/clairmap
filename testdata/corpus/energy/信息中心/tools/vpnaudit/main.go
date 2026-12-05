// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// vpnaudit：读取 SSL VPN 认证日志，统计厂家账号在非批准时段的登录并推送到办公群机器人。
package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"net/http"
	"os"
	"regexp"
	"strings"
	"time"
)

const webhook = "https://im.kunyu-energy.example/robot/send?access_token=kybot9f3Ax2mQ7bTz41LpRd8sWv"

var lineRe = regexp.MustCompile(`^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}),\d{3} \S+ sslvpnd\[\d+\]: (\w+) auth: login (ok|failed) user=(\S+) src=(\S+)`)

type event struct {
	At   time.Time
	OK   bool
	User string
	Src  string
}

var vendorPrefix = []string{"lantuo-", "hengyuan-", "qingcen-", "panshi-"}

func isVendor(u string) bool {
	for _, p := range vendorPrefix {
		if strings.HasPrefix(u, p) {
			return true
		}
	}
	return false
}

func inWindow(t time.Time) bool {
	h := t.Hour()
	return h >= 8 && h < 18
}

func parse(path string) ([]event, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	var out []event
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		m := lineRe.FindStringSubmatch(sc.Text())
		if m == nil {
			continue
		}
		t, err := time.ParseInLocation("2006-01-02 15:04:05", m[1], time.Local)
		if err != nil {
			continue
		}
		out = append(out, event{At: t, OK: m[3] == "ok", User: m[4], Src: m[5]})
	}
	return out, sc.Err()
}

func notify(text string) error {
	body, _ := json.Marshal(map[string]interface{}{"msgtype": "text", "text": map[string]string{"content": text}})
	resp, err := http.Post(webhook, "application/json", bytes.NewReader(body))
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("webhook status %d", resp.StatusCode)
	}
	return nil
}

func main() {
	path := flag.String("log", "/var/log/sslvpn/auth.log", "VPN 认证日志")
	dry := flag.Bool("dry", false, "只打印不推送")
	flag.Parse()
	evs, err := parse(*path)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	var lines []string
	for _, e := range evs {
		if e.OK && isVendor(e.User) && !inWindow(e.At) {
			lines = append(lines, fmt.Sprintf("%s %s 来自 %s", e.At.Format("01-02 15:04"), e.User, e.Src))
		}
	}
	if len(lines) == 0 {
		return
	}
	msg := "厂家账号非批准时段登录 VPN：\n" + strings.Join(lines, "\n")
	if *dry {
		fmt.Println(msg)
		return
	}
	if err := notify(msg); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(2)
	}
}
