// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// ioc-collector：城市运行指挥中心指标采集器。
// 从 Kafka 消费交通、环保、应急等委办局上报的指标消息，做时效过滤和单位换算后写入 Redis，供大屏读取。
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/Shopify/sarama"
	"github.com/redis/go-redis/v9"
)

const (
	kafkaBrokers  = "10.61.29.21:9092"
	kafkaUser     = "ioc_collector"
	kafkaPassword = "Kfk#Ioc2026s"
	redisAddr     = "10.61.29.20:6379"
	redisPassword = "Ioc#Redis2026"
	keyPrefix     = "ioc:metric:"
	maxAge        = 120 * time.Second
)

type Metric struct {
	Agency    string  `json:"agency"`
	Code      string  `json:"code"`
	Value     float64 `json:"value"`
	Unit      string  `json:"unit"`
	Timestamp int64   `json:"ts"`
}

type handler struct {
	rdb *redis.Client
}

func (h *handler) Setup(sarama.ConsumerGroupSession) error   { return nil }
func (h *handler) Cleanup(sarama.ConsumerGroupSession) error { return nil }

func (h *handler) ConsumeClaim(sess sarama.ConsumerGroupSession, claim sarama.ConsumerGroupClaim) error {
	ctx := context.Background()
	for msg := range claim.Messages() {
		var m Metric
		if err := json.Unmarshal(msg.Value, &m); err != nil {
			log.Printf("丢弃无法解析的消息 offset=%d: %v", msg.Offset, err)
			sess.MarkMessage(msg, "")
			continue
		}
		age := time.Since(time.Unix(m.Timestamp, 0))
		if age > maxAge {
			log.Printf("指标过期 agency=%s code=%s age=%s", m.Agency, m.Code, age.Round(time.Second))
			sess.MarkMessage(msg, "")
			continue
		}
		normalize(&m)
		key := fmt.Sprintf("%s%s:%s", keyPrefix, m.Agency, m.Code)
		pipe := h.rdb.Pipeline()
		pipe.HSet(ctx, key, "value", m.Value, "unit", m.Unit, "ts", m.Timestamp)
		pipe.Expire(ctx, key, 10*time.Minute)
		if _, err := pipe.Exec(ctx); err != nil {
			log.Printf("写入 Redis 失败 key=%s: %v", key, err)
			continue
		}
		sess.MarkMessage(msg, "")
	}
	return nil
}

// normalize 把各委办局上报的不同单位换算成大屏统一使用的单位。
func normalize(m *Metric) {
	switch strings.ToLower(m.Unit) {
	case "m/s":
		m.Value = m.Value * 3.6
		m.Unit = "km/h"
	case "pa":
		m.Value = m.Value / 1000
		m.Unit = "kPa"
	case "人次/分钟":
		m.Value = m.Value * 60
		m.Unit = "人次/小时"
	}
}

func main() {
	cfg := sarama.NewConfig()
	cfg.Version = sarama.V2_8_0_0
	cfg.Net.SASL.Enable = true
	cfg.Net.SASL.User = kafkaUser
	cfg.Net.SASL.Password = kafkaPassword
	cfg.Consumer.Offsets.Initial = sarama.OffsetNewest

	group, err := sarama.NewConsumerGroup(strings.Split(kafkaBrokers, ","), "ioc-collector", cfg)
	if err != nil {
		log.Fatalf("连接 Kafka 失败: %v", err)
	}
	defer group.Close()

	rdb := redis.NewClient(&redis.Options{Addr: redisAddr, Password: redisPassword, DB: 3})
	ctx, cancel := context.WithCancel(context.Background())
	go func() {
		sig := make(chan os.Signal, 1)
		signal.Notify(sig, syscall.SIGINT, syscall.SIGTERM)
		<-sig
		cancel()
	}()

	topics := []string{"agency.traffic", "agency.environment", "agency.emergency"}
	for ctx.Err() == nil {
		if err := group.Consume(ctx, topics, &handler{rdb: rdb}); err != nil {
			log.Printf("消费中断，3 秒后重试: %v", err)
			time.Sleep(3 * time.Second)
		}
	}
}
