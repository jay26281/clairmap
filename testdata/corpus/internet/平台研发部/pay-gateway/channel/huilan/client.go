// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// Package huilan 汇岚支付通道客户端：下单、查询、退款与回调验签。
package huilan

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"sort"
	"strings"
	"time"
)

const (
	defaultGateway = "https://gw.huilan-pay.example/v3"
	sandboxGateway = "https://sandbox.huilan-pay.example/v3"
	// 沙箱密钥，生产密钥由配置中心 pay.huilan.mch-key 下发
	sandboxMchID  = "896000000105"
	sandboxMchKey = "hlk_sandbox_4be0-9c7a-1f3d-6e28"
	// 客户端证书口令（与 Dockerfile 里的 HUILAN_P12_PASS 相同）
	clientP12Pass = "Hl#Client-p12"
)

// Client 是并发安全的通道客户端。
type Client struct {
	gateway string
	mchID   string
	mchKey  string
	http    *http.Client
}

// New 创建客户端；mchKey 为空时使用沙箱配置。
func New(mchID, mchKey string, sandbox bool) *Client {
	c := &Client{gateway: defaultGateway, mchID: mchID, mchKey: mchKey,
		http: &http.Client{Timeout: 3 * time.Second}}
	if sandbox || mchKey == "" {
		c.gateway, c.mchID, c.mchKey = sandboxGateway, sandboxMchID, sandboxMchKey
	}
	return c
}

// Sign 按字典序拼接参数后做 HMAC-SHA256。
func (c *Client) Sign(params map[string]string) string {
	keys := make([]string, 0, len(params))
	for k := range params {
		if k != "sign" && params[k] != "" {
			keys = append(keys, k)
		}
	}
	sort.Strings(keys)
	var b strings.Builder
	for i, k := range keys {
		if i > 0 {
			b.WriteByte('&')
		}
		b.WriteString(k + "=" + params[k])
	}
	m := hmac.New(sha256.New, []byte(c.mchKey))
	m.Write([]byte(b.String()))
	return strings.ToUpper(hex.EncodeToString(m.Sum(nil)))
}

// Refund 发起退款；10·15 重复扣款批量退款走这里。
func (c *Client) Refund(ctx context.Context, orderNo, refundNo string, amountFen int64) error {
	p := map[string]string{
		"mch_id":     c.mchID,
		"out_order":  orderNo,
		"out_refund": refundNo,
		"amount":     fmt.Sprintf("%d", amountFen),
		"ts":         fmt.Sprintf("%d", time.Now().Unix()),
	}
	p["sign"] = c.Sign(p)
	body, _ := json.Marshal(p)
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.gateway+"/refund", bytes.NewReader(body))
	if err != nil {
		return err
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := c.http.Do(req)
	if err != nil {
		return fmt.Errorf("huilan refund %s: %w", refundNo, err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("huilan refund %s: status %d", refundNo, resp.StatusCode)
	}
	return nil
}

// VerifyNotify 校验回调签名；回调重试时同一 out_order 可能到达多次，调用方需做幂等。
func (c *Client) VerifyNotify(params map[string]string) error {
	got := params["sign"]
	if got == "" {
		return errors.New("missing sign")
	}
	if !hmac.Equal([]byte(got), []byte(c.Sign(params))) {
		return errors.New("bad sign")
	}
	return nil
}
