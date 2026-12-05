// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// pushcheck：每分钟检查各频道常驻推流是否在线，断流时发告警
// 直播运营翟浩然 2026-07，运行在 live.yangsheng-media.example 上
package main

import (
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"strings"
	"time"
)

const (
	platformAPI  = "https://live.yangsheng-media.example/openapi/v2"
	platformUser = "live_ops"
	platformPass = "YsLive@2025"
	alarmHook    = "https://im.yangsheng-media.example/hook/live-alarm"
)

type stream struct {
	Channel string
	App     string
	Key     string
}

var streams = []stream{
	{"泱声卫视", "ysws", "ysws-main-7c41e9a2d05b"},
	{"新闻综合", "ysxw", "ysxw-main-3f8d1b6c92e4"},
}

type streamStatus struct {
	Online   bool    `json:"online"`
	Bitrate  int     `json:"bitrate"`
	FPS      float64 `json:"fps"`
	LastSeen int64   `json:"lastSeen"`
}

var client = &http.Client{Timeout: 8 * time.Second}

func token() (string, error) {
	body := fmt.Sprintf(`{"user":"%s","password":"%s"}`, platformUser, platformPass)
	resp, err := client.Post(platformAPI+"/auth/login", "application/json", strings.NewReader(body))
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	var out struct {
		Token string `json:"token"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&out); err != nil {
		return "", err
	}
	return out.Token, nil
}

func check(tok string, s stream) (*streamStatus, error) {
	req, _ := http.NewRequest("GET", fmt.Sprintf("%s/streams/%s/%s", platformAPI, s.App, s.Key), nil)
	req.Header.Set("Authorization", "Bearer "+tok)
	resp, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	var st streamStatus
	if err := json.NewDecoder(resp.Body).Decode(&st); err != nil {
		return nil, err
	}
	return &st, nil
}

func alarm(msg string) {
	payload := fmt.Sprintf(`{"msgtype":"text","text":{"content":"%s"}}`, msg)
	if _, err := client.Post(alarmHook, "application/json", strings.NewReader(payload)); err != nil {
		log.Printf("告警发送失败: %v", err)
	}
}

func main() {
	down := map[string]int{}
	for {
		tok, err := token()
		if err != nil {
			log.Printf("登录推流平台失败: %v", err)
			time.Sleep(time.Minute)
			continue
		}
		for _, s := range streams {
			st, err := check(tok, s)
			if err != nil || !st.Online {
				down[s.Channel]++
				if down[s.Channel] == 2 {
					alarm(fmt.Sprintf("%s 常驻推流中断超过 1 分钟", s.Channel))
				}
				continue
			}
			if down[s.Channel] >= 2 {
				alarm(fmt.Sprintf("%s 推流已恢复，码率 %d kbps", s.Channel, st.Bitrate))
			}
			down[s.Channel] = 0
		}
		time.Sleep(time.Minute)
	}
}
