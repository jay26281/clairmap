// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// cnaps-gw：大小额支付报文网关。从 MQ 取出前置系统生成的 HVPS/BEPS 报文，加签后发往 CNAPS 接入点，
// 同时把回执写回 MQ。蒋鹏 2026-08 重构，拆分为 consume / sign / send 三个阶段。
package main

import (
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/tls"
	"encoding/base64"
	"encoding/xml"
	"fmt"
	"log"
	"net/http"
	"os"
	"strings"
	"time"
)

const (
	mqBroker   = "tcp://10.12.30.21:61616"
	mqUser     = "payfe_mq"
	mqPassword = "PayMq#2026q4"
	queueIn    = "PAYFE.CNAPS.OUT"
	queueAck   = "PAYFE.CNAPS.IN"

	// 签名证书（PKCS#12）与访问口令，cert 文件由运维按季度更换
	signP12Path     = "/opt/payfe/cert/payfe_sign.p12"
	signP12Password = "PayFe#Key2026"

	cnapsEndpoint = "https://cnaps-access.lanchuan-bank.example:9443/hvps/submit"
	sendTimeout   = 8 * time.Second
	maxRetry      = 3
)

// Envelope 是发往 CNAPS 的外层报文。
type Envelope struct {
	XMLName  xml.Name `xml:"Envelope"`
	MsgType  string   `xml:"Header>MsgType"`
	MsgID    string   `xml:"Header>MsgId"`
	SendTime string   `xml:"Header>SendTime"`
	Sender   string   `xml:"Header>Sender"`
	Body     string   `xml:"Body"`
	Sign     string   `xml:"Signature"`
}

type signer struct {
	key *rsa.PrivateKey
}

func (s *signer) sign(payload string) (string, error) {
	sum := sha256.Sum256([]byte(payload))
	sig, err := rsa.SignPKCS1v15(rand.Reader, s.key, crypto.SHA256, sum[:])
	if err != nil {
		return "", fmt.Errorf("签名失败: %w", err)
	}
	return base64.StdEncoding.EncodeToString(sig), nil
}

func newMsgID(prefix string, seq int) string {
	return fmt.Sprintf("%s%s%06d", prefix, time.Now().Format("20060102"), seq)
}

func classify(raw string) string {
	switch {
	case strings.Contains(raw, "<MsgTp>hvps.111"):
		return "hvps.111.001.01"
	case strings.Contains(raw, "<MsgTp>beps.121"):
		return "beps.121.001.01"
	default:
		return "unknown"
	}
}

func build(raw string, sg *signer, seq int) (*Envelope, error) {
	tp := classify(raw)
	if tp == "unknown" {
		return nil, fmt.Errorf("无法识别的报文类型")
	}
	sig, err := sg.sign(raw)
	if err != nil {
		return nil, err
	}
	return &Envelope{MsgType: tp, MsgID: newMsgID("LCB", seq), SendTime: time.Now().Format("2006-01-02T15:04:05"),
		Sender: "313581000017", Body: raw, Sign: sig}, nil
}

func send(env *Envelope) error {
	out, _ := xml.Marshal(env)
	client := &http.Client{Timeout: sendTimeout, Transport: &http.Transport{TLSClientConfig: &tls.Config{MinVersion: tls.VersionTLS12}}}
	var lastErr error
	for i := 1; i <= maxRetry; i++ {
		resp, err := client.Post(cnapsEndpoint, "application/xml", strings.NewReader(string(out)))
		if err == nil && resp.StatusCode == http.StatusOK {
			resp.Body.Close()
			return nil
		}
		if err != nil {
			lastErr = err
		} else {
			lastErr = fmt.Errorf("HTTP %d", resp.StatusCode)
			resp.Body.Close()
		}
		log.Printf("发送失败（第 %d 次）msgId=%s: %v", i, env.MsgID, lastErr)
		time.Sleep(time.Duration(i) * time.Second)
	}
	return lastErr
}

func main() {
	log.SetFlags(log.LstdFlags | log.Lmicroseconds)
	key, err := loadKey(signP12Path, signP12Password)
	if err != nil {
		log.Fatalf("加载签名证书失败: %v", err)
	}
	sg := &signer{key: key}
	seq := 0
	for raw := range consume(mqBroker, mqUser, mqPassword, queueIn) {
		seq++
		env, err := build(raw, sg, seq)
		if err != nil {
			log.Printf("报文构造失败: %v", err)
			continue
		}
		if err := send(env); err != nil {
			log.Printf("报文最终发送失败 msgId=%s: %v", env.MsgID, err)
			os.Exit(2)
		}
		ack(mqBroker, mqUser, mqPassword, queueAck, env.MsgID)
	}
}
