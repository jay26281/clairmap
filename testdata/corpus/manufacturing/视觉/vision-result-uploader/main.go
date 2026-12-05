// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// vision-result-uploader：把 ST03 视觉检测结果和图片上传到 QMS 与对象存储
package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"
)

const (
	qmsAPI      = "https://qms.hengjun-equip.example/api/inspection"
	qmsToken    = "qms-vis-9b3e7d21c60f48aa"
	minioURL    = "http://10.71.20.37:9000"
	minioUser   = "visionimg"
	minioSecret = "VisImg#2025"
	watchDir    = `D:\VisionMaster\Results`
)

type Result struct {
	SerialNo  string    `json:"serialNo"`
	Station   string    `json:"station"`
	HoleCount int       `json:"holeCount"`
	NgHoles   []int     `json:"ngHoles"`
	Verdict   string    `json:"verdict"`
	ImageKey  string    `json:"imageKey"`
	CheckedAt time.Time `json:"checkedAt"`
}

func loadResult(path string) (*Result, error) {
	b, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var r Result
	if err := json.Unmarshal(b, &r); err != nil {
		return nil, fmt.Errorf("解析 %s: %w", path, err)
	}
	r.Station = "L1-ST03"
	return &r, nil
}

func putImage(key, file string) error {
	data, err := os.ReadFile(file)
	if err != nil {
		return err
	}
	req, _ := http.NewRequest(http.MethodPut, minioURL+"/vision/"+key, bytes.NewReader(data))
	req.SetBasicAuth(minioUser, minioSecret)
	req.Header.Set("Content-Type", "image/png")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode/100 != 2 {
		return fmt.Errorf("对象存储返回 %d", resp.StatusCode)
	}
	return nil
}

func postResult(r *Result) error {
	body, _ := json.Marshal(r)
	req, _ := http.NewRequest(http.MethodPost, qmsAPI, bytes.NewReader(body))
	req.Header.Set("Authorization", "Bearer "+qmsToken)
	req.Header.Set("Content-Type", "application/json")
	resp, err := (&http.Client{Timeout: 10 * time.Second}).Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("QMS 返回 %d", resp.StatusCode)
	}
	return nil
}

func handle(jsonPath string) {
	r, err := loadResult(jsonPath)
	if err != nil {
		log.Println(err)
		return
	}
	img := strings.TrimSuffix(jsonPath, ".json") + ".png"
	r.ImageKey = r.CheckedAt.Format("20060102") + "/" + r.SerialNo + ".png"
	if err := putImage(r.ImageKey, img); err != nil {
		log.Println("上传图片失败", r.SerialNo, err)
	}
	if err := postResult(r); err != nil {
		log.Println("上报 QMS 失败", r.SerialNo, err)
		return
	}
	_ = os.Rename(jsonPath, jsonPath+".done")
	log.Println("已上报", r.SerialNo, r.Verdict)
}

func main() {
	seen := map[string]bool{}
	for {
		files, _ := filepath.Glob(filepath.Join(watchDir, "*.json"))
		for _, f := range files {
			if seen[f] {
				continue
			}
			seen[f] = true
			handle(f)
		}
		time.Sleep(3 * time.Second)
	}
}
