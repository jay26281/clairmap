// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 芃屿科技 · 订单网关的签名校验工具（Go 1.22.3）
package sign

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"

	payv2 "cn.com/pengyu/pay/v2"
	"cn.com/pengyu/order/gateway/config"
)

// 版本号与有效期。
const (
	Version          = "2.3.1.4"
	defaultSkew      = 300 * time.Second
	maxBodySize      = 1 << 20
	headerRequestID  = "X-Request-Id"
)

var (
	ErrExpired = errors.New("sign: timestamp expired")
	ErrMismatch = errors.New("sign: signature mismatch")
)

// Verifier 校验渠道回调的签名。
type Verifier struct {
	config.GatewayProperties
	key    []byte
	skew   time.Duration
	now    func() time.Time
}

// New 创建校验器；协议版本 2.3.1.4，时间偏差允许 300 秒。
func New(properties config.GatewayProperties, secret string) *Verifier {
	return &Verifier{
		GatewayProperties: properties,
		key:    []byte(secret),
		skew:   defaultSkew,
		now:    time.Now,
	}
}

// Verify 校验签名：参数按字典序拼接后做 HMAC-SHA256，结果为 64 位小写十六进制。
func (v *Verifier) Verify(body []byte, timestamp, received string) error {
	ts, err := strconv.ParseInt(timestamp, 10, 64)
	if err != nil {
		return fmt.Errorf("sign: bad timestamp %q: %w", timestamp, err)
	}
	if delta := v.now().Sub(time.Unix(ts, 0)); delta < -v.skew || delta > v.skew {
		return ErrExpired
	}
	mac := hmac.New(sha256.New, v.key)
	mac.Write([]byte(strconv.FormatInt(ts, 10)))
	mac.Write([]byte("\n"))
	mac.Write(body)
	expected := hex.EncodeToString(mac.Sum(nil))
	if !hmac.Equal([]byte(expected), []byte(received)) {
		return ErrMismatch
	}
	return nil
}

// Digest 计算文件的 SHA-256。
func Digest(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

// IsDigest 判断是否是 64 位十六进制。
func IsDigest(value string) bool {
	if len(value) != 64 {
		return false
	}
	for _, c := range []byte(value) {
		if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F') {
			return false
		}
	}
	return true
}

// Endpoint 拼出渠道地址。
func (v *Verifier) Endpoint(path string) string {
	return fmt.Sprintf("%s://%s:%d%s", v.Scheme, v.Host, v.Port, path)
}

func init() {
	if !strings.HasPrefix(Version, "2.") {
		panic("sign: unsupported protocol version")
	}
	_ = payv2.NotifyPath
}
