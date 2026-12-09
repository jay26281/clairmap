#!/usr/bin/env python3
"""在稳定版 Rust 上用 LLVM 覆盖率反馈做限时模糊测试；只用合成输入。"""

import argparse
import base64
import hashlib
import io
import json
import os
import pathlib
import random
import struct
import subprocess
import sys
import tempfile
import time
import unittest
import zipfile

# Windows 控制台缺省是 cp1252 等本地代码页，中文输出会抛 UnicodeEncodeError；-I 也会忽略 PYTHONIOENCODING。
for _stream in (sys.stdout, sys.stderr):
    if hasattr(_stream, "reconfigure"):
        _stream.reconfigure(encoding="utf-8", errors="replace")


ROOT = pathlib.Path(__file__).resolve().parents[1]
MAX_SAMPLE = 8192
TARGETS = ("parser", "protocol")


class FuzzError(Exception):
    pass


def frame(kind, payload):
    return struct.pack("<IB", len(payload), kind) + payload


def protocol_seeds():
    task = {"task_id": "synthetic", "task_kind": "parse", "input_len": 4,
            "input_sha256": hashlib.sha256(b"text").hexdigest(), "read_block": 4,
            "limits": {"max_blocks": 32, "max_block_text": 256, "max_depth": 8,
                       "max_string": 256, "max_child_refs": 4, "max_external_refs": 4,
                       "max_output": 32768, "output_stop": 16384, "max_frame": 4096,
                       "max_read": 4096, "read_quota": 4096, "max_children": 4,
                       "max_child_bytes": 4096}}
    valid = frame(2, json.dumps(task, separators=(",", ":")).encode("ascii"))
    return [b"", frame(2, b"{}"), valid, valid + frame(4, b"text"), valid + frame(4, b"s"),
            frame(0x0A, b'{"roots":[]}')]


def parser_seeds():
    # 首字节为 parser 种类，次字节为扩展名提示索引（fuzz_tests.rs）；文档内容从第 3 字节开始。
    stored_zip = io.BytesIO()
    with zipfile.ZipFile(stored_zip, "w") as archive:
        archive.writestr(zipfile.ZipInfo("sample.txt"), b"synthetic document\n")
    return [b"\x00\x00synthetic\n",
            b'\x00\x01{"synthetic":["value",{"number":4}]}',
            b"\x00\x02<root><child value=\"test\">synthetic</child></root>",
            b"\x00\x03root:\n  child: [a, b, c]\n", b"\x00\x04[test]\nvalue=4\n",
            b"\x00\x06a,b,c\n1,2,3\n", b"\x00\x07<!doctype html><p>synthetic</p>",
            b"\x00\x08FLAG=enabled\n", b"\x00\x09full address:s:example.test\n",
            b"\x00\x0aWindows Registry Editor Version 5.00\n", b"\x00\x0b<mxfile></mxfile>",
            b"\x00\x00\xff\xfeh\x00i\x00\n\x00", b"\x01\x0d" + stored_zip.getvalue(),
            b"\x01\x12From: author@example.test\r\nSubject: synthetic\r\n\r\nbody\r\n",
            b"\x02\x15%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\n%%EOF\n",
            b"\x03\x16" + base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMB/awRHwAAAABJRU5ErkJggg==")]


def mutate(rng, queue):
    sample = bytearray(rng.choice(queue))
    for _ in range(rng.randint(1, 5)):
        start = rng.randrange(len(sample) + 1)
        op = rng.randrange(5)
        if op == 0 and start < len(sample):
            sample[start] ^= 1 << rng.randrange(8)
        elif op == 1:
            del sample[start:start + rng.randint(1, 64)]
        elif op == 2:
            sample[start:start] = rng.randbytes(rng.randint(1, 16))
        elif op == 3:
            sample[start:start + 1] = rng.choice((b"\0", b"\xff", b"\r\n", b'"', b">", b"\x80"))
        else:
            other = rng.choice(queue)
            offset = rng.randrange(len(other) + 1)
            sample[start:start] = other[offset:offset + rng.randint(1, 64)]
    return bytes(sample[:MAX_SAMPLE])


def coverage(text):
    # llvm-profdata merge --sparse --text：每个函数、函数哈希、计数编号。只保留实际被触及的计数。
    covered = set()
    records = text.rstrip().split("\n\n")
    for record in records:
        name, hash_label, func_hash, count_label, count, value_label, *values = record.splitlines()
        if (hash_label, count_label, value_label) != ("# Func Hash:", "# Num Counters:", "# Counter Values:"):
            raise FuzzError("LLVM 覆盖数据格式不符")
        for index in range(int(count)):
            if int(values[index]):
                covered.add((name, func_hash, index))
    if not covered:
        raise FuzzError("未收到 LLVM 覆盖率反馈")
    return covered


def build():
    args = ["rustc", "--locked", "-p", "clairmap-worker", "--bin", "clairmap-worker", "--profile", "test",
            "--message-format=json-render-diagnostics", "--", "-C", "instrument-coverage"]
    result = subprocess.run([os.environ.get("CARGO", "cargo"), *args], cwd=ROOT, stdout=subprocess.PIPE, check=True)
    artifacts = [row["executable"] for line in result.stdout.splitlines() if (row := json.loads(line))
                 and row["reason"] == "compiler-artifact" and row["target"]["name"] == "clairmap-worker"
                 and row["profile"]["test"] and row.get("executable")]
    if len(artifacts) != 1:
        raise FuzzError("没有找到唯一的覆盖率测试工件")
    libdir = subprocess.check_output(["rustc", "--print", "target-libdir"], cwd=ROOT, text=True).strip()
    llvm = pathlib.Path(libdir).parent / "bin" / "llvm-profdata"
    if not llvm.is_file():
        raise FuzzError("当前 Rust 工具链缺少 llvm-tools-preview")
    return artifacts[0], llvm


def execute(target, executable, llvm, profile, sample):
    profile.unlink(missing_ok=True)
    env = dict(os.environ, CLAIRMAP_TEST_FUZZ_STDIN="1", LLVM_PROFILE_FILE=str(profile))
    # 每例独立进程：Rust panic、原生崩溃、超时或测试未登记都失败；不回显子进程的任意输出。
    try:
        result = subprocess.run([executable, "--exact", f"fuzz_tests::arc_011_{target}_fuzz"], env=env,
                                input=sample, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=5)
    except subprocess.TimeoutExpired:
        raise FuzzError("单例超过 5 秒") from None
    if result.returncode != 0:
        raise FuzzError(f"测试进程失败（退出状态 {result.returncode}）")
    if b"1 passed; 0 failed" not in result.stdout:
        raise FuzzError("测试进程没有执行指定目标")
    try:
        exported = subprocess.run([llvm, "merge", "--sparse", "--text", profile, "-o", "-"],
                                  capture_output=True, check=True, timeout=5)
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
        raise FuzzError("不能读取单例的覆盖数据") from None
    return coverage(exported.stdout.decode("utf-8"))


def run(target, executable, llvm, scratch, args):
    profile = scratch / "sample.profraw"
    queue = parser_seeds() if target == "parser" else protocol_seeds()
    regression = ROOT / "fuzz" / "regressions" / target
    for path in sorted(regression.glob("*.hex")):
        queue.append(bytes.fromhex(path.read_text(encoding="ascii")))
    if any(len(sample) > MAX_SAMPLE for sample in queue):
        raise FuzzError("有种子超过样本限额")
    if args.replay:
        sample = bytes.fromhex(args.replay.read_text(encoding="ascii"))
        if len(sample) > MAX_SAMPLE:
            raise FuzzError("回归输入超过样本限额")
        execute(target, executable, llvm, profile, sample)
        print(f"{target} 单例通过")
        return
    rng = random.Random(args.seed)
    seen, seen_samples = set(), set(queue)
    added = attempts = mutations = 0
    seed_count = len(queue)
    started = time.monotonic()
    deadline = started + args.seconds
    while attempts < seed_count or (time.monotonic() < deadline and mutations < args.max_mutations):
        sample = queue[attempts] if attempts < seed_count else mutate(rng, queue)
        attempts += 1
        if attempts > seed_count:
            mutations += 1
            if sample in seen_samples:
                continue
        try:
            hits = execute(target, executable, llvm, profile, sample)
        except FuzzError as error:
            digest = hashlib.sha256(sample).hexdigest()
            if args.failure_dir:
                # 该开关只给本地合成语料用。CI 不保存或上传原始失败输入。
                args.failure_dir.mkdir(exist_ok=True, mode=0o700)
                with (args.failure_dir / f"{target}-{digest}.hex").open("x", encoding="ascii") as saved:
                    saved.write(sample.hex() + "\n")
            raise FuzzError(f"{target} 第 {attempts} 例失败（种子 {args.seed}，SHA-256 {digest}）：{error}") from None
        if attempts > seed_count and hits - seen:
            queue.append(sample)
            seen_samples.add(sample)
            added += 1
        seen.update(hits)
    if mutations == 0 or added == 0:
        raise FuzzError(f"{target} 限时内未由变异增加覆盖率，不能证明反馈有效")
    print(f"{target}：{time.monotonic() - started:.1f} 秒，{seed_count} 个种子，{mutations} 次变异，"
          f"保留 {added} 个增加覆盖率的样本，命中 {len(seen)} 个 LLVM 计数")


class CoverageTests(unittest.TestCase):
    def test_arc_011_coverage_distinguishes_new_counters(self):
        template = "name\n# Func Hash:\n123\n# Num Counters:\n2\n# Counter Values:\n1\n{}\n"
        self.assertEqual(coverage(template.format(1)) - coverage(template.format(0)), {("name", "123", 1)})
        with self.assertRaises(FuzzError):
            coverage(template.replace("\n1\n", "\n0\n").format(0))

    def test_arc_011_mutations_are_bounded_and_repeatable(self):
        a, b = random.Random(11), random.Random(11)
        queue = [b"", b"a" * MAX_SAMPLE, b"text"]
        for _ in range(100):
            sample = mutate(a, queue)
            self.assertLessEqual(len(sample), MAX_SAMPLE)
            self.assertEqual(sample, mutate(b, queue))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=30, help="每个目标的运行时间，不含构建")
    parser.add_argument("--seed", type=int, default=11)
    parser.add_argument("--target", choices=TARGETS)
    parser.add_argument("--replay", type=pathlib.Path, help="仅重放一份已审过的合成十六进制样本")
    parser.add_argument("--failure-dir", type=pathlib.Path, help="仅本地，在指定私有目录保留合成失败样本")
    parser.add_argument("--max-mutations", type=int, default=1_000_000)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(CoverageTests)
        return 0 if unittest.TextTestRunner().run(suite).wasSuccessful() else 1
    if sys.platform != "linux" or not 1 <= args.seconds <= 3600 or args.max_mutations < 1:
        parser.error("仅支持 Linux，时限须在 1–3600 秒且变异次数为正")
    if args.replay and not args.target:
        parser.error("重放时必须指定单个目标")
    if args.failure_dir and os.environ.get("CI"):
        parser.error("CI 不保存原始失败样本")
    try:
        executable, llvm = build()
        with tempfile.TemporaryDirectory(prefix="clairmap-coverage-") as name:
            for target in [args.target] if args.target else TARGETS:
                run(target, executable, llvm, pathlib.Path(name), args)
    except FuzzError as error:
        print(f"覆盖率模糊测试失败：{error}", file=sys.stderr)
        return 1
    except (OSError, ValueError, IndexError, subprocess.SubprocessError) as error:
        print(f"覆盖率模糊测试失败：{type(error).__name__}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
