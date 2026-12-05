// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// mcastwatch：行情组播丢包与延时监控，异常时推送到行情组企业微信群
// 聂一鸣 2026-06（同城灾备演练后写的，部署在 hq-gw01 与灾备 hq-gw11）
package main

import (
	"bytes"
	"encoding/binary"
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"sync"
	"time"
)

const (
	botWebhook = "https://qyapi.chengguan-sec.example/cgi-bin/webhook/send?key=e7a663c6-1257-f2dc-4c07-eda93328b563"
	gapAlarm   = 10
	latAlarmUs = 3000
)

type channel struct {
	Name  string
	Group string
	Port  int
}

var channels = []channel{
	{Name: "L1-DG", Group: "239.51.1.11", Port: 5261},
	{Name: "L1-NW", Group: "239.51.1.21", Port: 5262},
	{Name: "L2-DG-TICK", Group: "239.51.2.11", Port: 6261},
	{Name: "L2-NW-TICK", Group: "239.51.2.21", Port: 6262},
	{Name: "IDX", Group: "239.51.3.1", Port: 7001},
}

type stat struct {
	sync.Mutex
	lastSeq uint64
	pkts    uint64
	gaps    uint64
	maxLat  int64
}

func listen(ch channel, iface *net.Interface, st *stat) {
	addr := &net.UDPAddr{IP: net.ParseIP(ch.Group), Port: ch.Port}
	conn, err := net.ListenMulticastUDP("udp4", iface, addr)
	if err != nil {
		log.Printf("join %s failed: %v", ch.Name, err)
		return
	}
	defer conn.Close()
	buf := make([]byte, 1500)
	for {
		n, _, err := conn.ReadFromUDP(buf)
		if err != nil || n < 16 {
			continue
		}
		seq := binary.BigEndian.Uint64(buf[0:8])
		sendNs := int64(binary.BigEndian.Uint64(buf[8:16]))
		lat := (time.Now().UnixNano() - sendNs) / 1000
		st.Lock()
		if st.lastSeq != 0 && seq > st.lastSeq+1 {
			st.gaps += seq - st.lastSeq - 1
		}
		st.lastSeq = seq
		st.pkts++
		if lat > st.maxLat {
			st.maxLat = lat
		}
		st.Unlock()
	}
}

func alarm(text string) {
	body, _ := json.Marshal(map[string]interface{}{
		"msgtype": "text",
		"text":    map[string]string{"content": text},
	})
	resp, err := http.Post(botWebhook, "application/json", bytes.NewReader(body))
	if err != nil {
		log.Printf("alarm failed: %v", err)
		return
	}
	resp.Body.Close()
}

func main() {
	ifname := flag.String("iface", "ens2f0", "行情网卡")
	every := flag.Duration("every", 10*time.Second, "统计周期")
	flag.Parse()
	iface, err := net.InterfaceByName(*ifname)
	if err != nil {
		log.Fatal(err)
	}
	stats := make(map[string]*stat)
	for _, ch := range channels {
		st := &stat{}
		stats[ch.Name] = st
		go listen(ch, iface, st)
	}
	tick := time.NewTicker(*every)
	for range tick.C {
		for _, ch := range channels {
			st := stats[ch.Name]
			st.Lock()
			msg := fmt.Sprintf("%s %s:%d pkts=%d gaps=%d maxLat=%dus", ch.Name, ch.Group, ch.Port, st.pkts, st.gaps, st.maxLat)
			bad := st.gaps >= gapAlarm || st.maxLat >= latAlarmUs
			st.pkts, st.gaps, st.maxLat = 0, 0, 0
			st.Unlock()
			log.Println(msg)
			if bad {
				alarm("【行情告警】" + msg)
			}
		}
	}
}
