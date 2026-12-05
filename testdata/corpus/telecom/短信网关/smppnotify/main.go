// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// smppnotify：营业通知短信下发客户端（SMPP 3.4，bind_transmitter）
// 柯砚青 2026-03；网关地址与 SP 账号默认值写在常量里，生产环境应由环境变量覆盖
package main

import (
	"bufio"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"strings"
	"time"
)

const (
	defaultGateway  = "10.131.40.20:7890"
	defaultSystemID = "jy_notify"
	defaultPassword = "Smgw#Sp2024"
	sourceAddr      = "1069013100"
	cmdBindTx       = 0x00000002
	cmdSubmitSM     = 0x00000004
	cmdEnquireLink  = 0x00000015
	cmdUnbind       = 0x00000006
)

type pdu struct {
	cmd  uint32
	seq  uint32
	body []byte
}

func cstr(s string) []byte { return append([]byte(s), 0) }

func (p pdu) bytes() []byte {
	b := make([]byte, 16+len(p.body))
	binary.BigEndian.PutUint32(b[0:], uint32(len(b)))
	binary.BigEndian.PutUint32(b[4:], p.cmd)
	binary.BigEndian.PutUint32(b[8:], 0)
	binary.BigEndian.PutUint32(b[12:], p.seq)
	copy(b[16:], p.body)
	return b
}

func readPDU(r io.Reader) (pdu, error) {
	h := make([]byte, 16)
	if _, err := io.ReadFull(r, h); err != nil {
		return pdu{}, err
	}
	n := binary.BigEndian.Uint32(h[0:])
	if n < 16 || n > 4096 {
		return pdu{}, errors.New("bad pdu length")
	}
	body := make([]byte, n-16)
	if _, err := io.ReadFull(r, body); err != nil {
		return pdu{}, err
	}
	status := binary.BigEndian.Uint32(h[8:])
	if status != 0 {
		return pdu{}, fmt.Errorf("command_status=0x%08x", status)
	}
	return pdu{cmd: binary.BigEndian.Uint32(h[4:]), seq: binary.BigEndian.Uint32(h[12:]), body: body}, nil
}

func env(k, def string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return def
}

func bind(conn net.Conn, seq uint32) error {
	var body []byte
	body = append(body, cstr(env("SMGW_SYSTEM_ID", defaultSystemID))...)
	body = append(body, cstr(env("SMGW_PASSWORD", defaultPassword))...)
	body = append(body, cstr("NOTIFY")...)
	body = append(body, 0x34, 0, 0)
	body = append(body, cstr("")...)
	if _, err := conn.Write(pdu{cmd: cmdBindTx, seq: seq, body: body}.bytes()); err != nil {
		return err
	}
	_, err := readPDU(conn)
	return err
}

func submit(conn net.Conn, seq uint32, dest, text string) error {
	ucs2 := make([]byte, 0, len(text)*2)
	for _, r := range text {
		ucs2 = append(ucs2, byte(r>>8), byte(r))
	}
	var body []byte
	body = append(body, cstr("")...)
	body = append(body, 0, 0)
	body = append(body, cstr(sourceAddr)...)
	body = append(body, 1, 1)
	body = append(body, cstr(dest)...)
	body = append(body, 0, 0, 0)
	body = append(body, cstr("")...)
	body = append(body, cstr("")...)
	body = append(body, 1, 0, 8, 0, byte(len(ucs2)))
	body = append(body, ucs2...)
	if _, err := conn.Write(pdu{cmd: cmdSubmitSM, seq: seq, body: body}.bytes()); err != nil {
		return err
	}
	_, err := readPDU(conn)
	return err
}

func main() {
	conn, err := net.DialTimeout("tcp", env("SMGW_ADDR", defaultGateway), 5*time.Second)
	if err != nil {
		log.Fatal(err)
	}
	defer conn.Close()
	var seq uint32 = 1
	if err := bind(conn, seq); err != nil {
		log.Fatal("bind: ", err)
	}
	sc := bufio.NewScanner(os.Stdin)
	for sc.Scan() {
		parts := strings.SplitN(sc.Text(), "\t", 2)
		if len(parts) != 2 {
			continue
		}
		seq++
		if err := submit(conn, seq, parts[0], parts[1]); err != nil {
			log.Printf("submit %s: %v", parts[0], err)
		}
	}
	seq++
	conn.Write(pdu{cmd: cmdUnbind, seq: seq}.bytes())
}
