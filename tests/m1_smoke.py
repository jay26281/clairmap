#!/usr/bin/env python3
"""用生产 CLI 与 worker 做 M1 冒烟；不读取用户资料、也不输出样本内容。"""

import argparse
import base64
import json
import os
import pathlib
import re
import secrets
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

# Windows 控制台缺省是 cp1252 等本地代码页，中文输出会抛 UnicodeEncodeError；-I 也会忽略 PYTHONIOENCODING。
for _stream in (sys.stdout, sys.stderr):
    if hasattr(_stream, "reconfigure"):
        _stream.reconfigure(encoding="utf-8", errors="replace")


class CheckError(Exception):
    pass


def require(condition, label):
    if not condition:
        raise CheckError(label)


def encodings(*markers):
    return [marker.encode(encoding) for marker in markers
            for encoding in ("utf-8", "utf-16-le", "utf-16-be")]


def contains(stream, needles, chunk=65536):
    overlap = max(map(len, needles)) - 1
    tail = b""
    while block := stream.read(chunk):
        window = tail + block
        if any(needle in window for needle in needles):
            return True
        tail = window[-overlap:] if overlap else b""
    return False


def scan_tree(root, needles, excluded=()):
    # 不跟随目录联接或符号链接，不读设备、管道等。测试自己的目录出现此类项即失败。
    for path in root.iterdir():
        if any(needle in path.name.encode("utf-8", "surrogatepass") for needle in needles):
            return True
        meta = path.lstat()
        attrs = getattr(meta, "st_file_attributes", 0)
        require(not (stat.S_ISLNK(meta.st_mode) or attrs & stat.FILE_ATTRIBUTE_REPARSE_POINT),
                "扫描范围出现链接或重解析点")
        if stat.S_ISDIR(meta.st_mode):
            if scan_tree(path, needles, excluded):
                return True
        else:
            require(stat.S_ISREG(meta.st_mode), "扫描范围出现非普通文件")
            if path not in excluded:
                with path.open("rb") as stream:
                    if contains(stream, needles):
                        return True
    return False


def check_namespace():
    require(sys.platform == "linux" and os.geteuid() != 0, "断网测试必须在 Linux 以普通用户运行")
    links = subprocess.check_output(["ip", "-o", "link", "show"], text=True).splitlines()
    require(len(links) == 1 and re.match(r"\d+: lo: <LOOPBACK>", links[0]),
            "断网测试要求独立命名空间（仅有关闭的 lo）")
    for family in ("-4", "-6"):
        routes = subprocess.check_output(["ip", family, "route", "show", "table", "all"], text=True)
        require(not routes.strip(), "断网环境仍有网络路由")


# -e raw=%network 不展开报文或地址；只放行真实 worker 启动时的两次固定探针。
# strace 以带 PID 的完整行/unfinished+resumed 两种形式输出；未识别的行不能静默漏掉。
PROBE = re.compile(r"socket\((0x2|0x1), 0x80001, 0\)\s+= -1 EACCES\b")
EXEC = re.compile(r'^execve\("([^"]+)", .*\)\s+= 0$')
OPAQUE_EXEC = re.compile(r"^execve\(0x[\da-f]+, 0x[\da-f]+, 0x[\da-f]+\)\s+= 0$")
# strace 的续行标记后可以直接跟右括号。
RESUMED = re.compile(r"<\.\.\. (\w+) resumed> ?(.*)")


def check_trace(trace, cli, worker):
    images, probes, pending = {}, {}, {}
    calls = 0
    seen_cli = False
    for line in trace.splitlines():
        if not line:
            continue
        pid, _, event = line.partition(" ")
        event = event.lstrip()
        require(pid.isdecimal(), "跟踪输出没有进程 ID")
        if event.startswith(("+++ ", "--- ")):
            continue
        if event.endswith(" <unfinished ...>"):
            require(pid not in pending, "跟踪调用配对异常")
            pending[pid] = event.removesuffix(" <unfinished ...>")
            continue
        if match := RESUMED.fullmatch(event):
            prefix = pending.pop(pid, "")
            require(prefix.startswith(match[1] + "("), "跟踪调用配对异常")
            event = prefix + match[2]
        if match := EXEC.fullmatch(event):
            images[pid] = match[1]
            probes[pid] = []
            seen_cli |= match[1] == cli
            continue
        if OPAQUE_EXEC.fullmatch(event):
            # 核心先禁转储，普通用户的 strace 能观察成功的 exec 和探针，不能读 exec 路径；
            # 只承认不同于 CLI 的新进程，后面还必须恰好有一对被拒绝的自检调用。
            require(seen_cli and pid not in images, "无法归属的 exec 事件")
            images[pid] = None
            probes[pid] = []
            continue
        match = PROBE.match(event)
        require(match and pid in images and images[pid] in (worker, None),
                "检测到预期探针以外的网络/异步 I/O 调用")
        probes[pid].append(match[1])
        require(probes[pid] in (["0x2"], ["0x2", "0x1"]), "worker 网络探针顺序或次数不符")
        calls += 1
    require(seen_cli and not pending, "网络跟踪缺失或不完整")
    require(all(images[pid] == cli or pair == ["0x2", "0x1"] for pid, pair in probes.items()),
            "worker 网络探针不完整")
    return calls // 2


class Smoke:
    def __init__(self, root, cli, worker, offline):
        self.root, self.offline = root, offline
        suffix = ".exe" if os.name == "nt" else ""
        runtime = root / "install" / "runtime"
        runtime.mkdir(parents=True)
        self.cli = runtime.parent / ("clairmap" + suffix)
        self.worker = runtime / ("clairmap-worker" + suffix)
        for source, dest in ((cli, self.cli), (worker, self.worker)):
            shutil.copyfile(source, dest)
            dest.chmod(0o700)
        self.data, self.keys = root / "data", root / "keys"
        self.tmp, self.logs, self.home = root / "tmp", root / "logs", root / "home"
        self.cwd = root / "work"
        for directory in (self.tmp, self.logs, self.home, self.cwd):
            directory.mkdir()
        self.backup = self.cwd / "master-key.backup"
        # 只继承平台运行所需的环境，不继承产品配置、代理、模型服务或同步设置。
        self.env = {name: os.environ[name] for name in ("PATH", "SystemRoot", "WINDIR", "COMSPEC")
                    if name in os.environ}
        self.env.update({"HOME": str(self.home), "XDG_STATE_HOME": str(self.logs),
                         "XDG_CONFIG_HOME": str(self.home), "XDG_DATA_HOME": str(self.home),
                         **{name: str(self.tmp) for name in ("TMPDIR", "TMP", "TEMP")}})
        self.text = "M1 合成资料：" + secrets.token_hex(24)
        self.access_key = "AKIA" + secrets.token_hex(8).upper()
        self.needles = encodings(self.text.split("：")[1], self.access_key)
        self.probes = 0
        self.step = "准备"
        self.key_needles = []

    def scan(self):
        # 两个已安装的二进制不是数据产物；不在每条命令后重复读取它们。
        binaries = (self.cli, self.worker)
        require(not scan_tree(self.root, self.needles, excluded=(*binaries, self.source)),
                "持久目录、临时目录或日志检测到样本明文")
        master = self.keys / "master.key"
        if master.is_file() and not self.key_needles:
            key = json.loads(master.read_bytes())["master_key"]
            self.key_needles = encodings(key) + [base64.b64decode(key, validate=True)]
        if self.key_needles:
            require(not scan_tree(self.root, self.key_needles, excluded=(*binaries, master, self.backup)),
                    "授权文件之外检测到主密钥")

    def run(self, *args, display=False, expected=0):
        self.step = " ".join(args[:2] if args[0] in ("doc", "key", "log", "parse", "mention") else args[:1])
        command = [str(self.cli), *args, "--json", "--key-dir", str(self.keys), "--data-dir", str(self.data)]
        trace = self.logs / "network.trace"
        if self.offline:
            command = ["strace", "-f", "-qq", "-s", "0", "-e",
                       "trace=%network,execve,execveat,io_uring_setup,io_uring_enter,io_uring_register",
                       "-e", "raw=%network", "-o", str(trace), "--", *command]
        result = subprocess.run(command, cwd=self.cwd, env=self.env, input=b"",
                                capture_output=True, timeout=90, check=False)
        self.scan()
        blobs = (result.stderr, result.stdout if not display or result.returncode else b"")
        require(not any(needle in blob for needle in self.needles for blob in blobs),
                "命令诊断检测到样本明文")
        require(not any(needle in blob for needle in self.key_needles for blob in (result.stdout, result.stderr)),
                "命令输出检测到主密钥")
        if self.offline:
            self.probes += check_trace(trace.read_text(encoding="ascii"), str(self.cli), str(self.worker))
            trace.unlink()
        require(result.returncode == expected, f"退出码 {result.returncode}，预期 {expected}")
        envelope = json.loads(result.stdout)
        require(envelope["ok"] is (expected == 0), "命令信封状态不符")
        return envelope.get("data")

    def exercise(self):
        source_dir = self.root / "source"
        source_dir.mkdir()
        self.source = source_dir / "fixture.txt"
        self.source.write_text(f"{self.text}\naws_access_key_id = {self.access_key}\n", encoding="utf-8")
        self.run("init")
        imported = self.run("import", str(self.source), "--no-parse")
        require(imported["counts"]["imported"] == 1, "没有导入合成文档")
        parsed = self.run("parse", "run", "--no-ocr")
        require(parsed["done"] == 1 and parsed["failed"] == 0 and not parsed.get("parse_unavailable"),
                "未由真实 worker 成功解析")
        require(parsed["extract"]["done"] == 1 and parsed["extract"]["mentions_new"] >= 1,
                "未完成自动抽取")
        level = parsed["sandbox_level"]
        require(level in ("L1", "L2", "L3"), "解析时没有可用沙箱")
        docs = self.run("doc", "list")["documents"]
        require(len(docs) == 1 and docs[0]["parse_status"] == "parsed", "文档列表状态不符")
        doc_id = docs[0]["document_id"]
        require(re.fullmatch(r"doc_[0-9a-fA-F-]+", doc_id), "文档 ID 不符")
        viewed = self.run("doc", "show", doc_id, "--content", display=True)
        require(self.text in json.dumps(viewed["content"], ensure_ascii=False), "IR 缺少源文标记")
        mentions = self.run("mention", "list", "--doc", doc_id, display=True)["items"]
        require(any(row.get("raw") == self.access_key and row.get("type") == "access_key" for row in mentions),
                "未找到凭据形态标记的提及")
        # 当前已实现的文件导出是主密钥备份。只比较内容，不输出、不上传备份。
        saved = self.run("key", "export", str(self.backup))
        backup = json.loads(self.backup.read_bytes())
        original = json.loads((self.keys / "master.key").read_bytes())
        require(saved["protection"] == backup["protection"] == "none"
                and saved["key_id"] == backup["key_id"] == original["key_id"]
                and backup["master_key"] == original["master_key"], "主密钥备份与原文件不符")
        self.run("key", "export", str(self.backup), expected=4)
        query = self.run("log", "query", "--all", "--limit", "100")
        require(not query.get("skipped"), "审计跳过了链")
        actions = {row["action"] for row in query["events"] if row["outcome"] == "success"}
        require({"init", "import", "parse", "extract", "key_export"} <= actions, "缺少流程审计动作")
        verified = self.run("log", "verify")["summary"]
        require(verified["chains"] >= 2 and verified["intact"] == verified["chains"], "审计链不完整")
        if self.offline:
            require(self.probes > 0, "未观察到真实 worker 的网络自检")
        return level


class SmokeChecks(unittest.TestCase):
    def test_arc_011_scanner_finds_utf16_across_chunks(self):
        import io
        needles = encodings("marker-123")
        for needle in needles:
            self.assertTrue(contains(io.BytesIO(b"x" * 15 + needle), needles, chunk=16))
        self.assertFalse(contains(io.BytesIO(b"other"), needles, chunk=4))

    def test_arc_011_scanner_does_not_scan_source_but_scans_siblings(self):
        with tempfile.TemporaryDirectory() as name:
            root = pathlib.Path(name)
            source = root / "source"
            source.write_bytes(b"marker")
            self.assertFalse(scan_tree(root, [b"marker"], excluded=(source,)))
            (root / "sidecar").write_bytes(b"marker")
            self.assertTrue(scan_tree(root, [b"marker"], excluded=(source,)))

    def test_plt_013_trace_accepts_exec_resumed_without_space(self):
        cli, worker = "/case/clairmap", "/case/clairmap-worker"
        trace = (f'10 execve("{cli}", [...], 0) = 0\n'
                 f'11 execve("{worker}", [...], 0 <unfinished ...>\n'
                 '11 <... execve resumed>) = 0\n'
                 '11 socket(0x2, 0x80001, 0) = -1 EACCES\n'
                 '11 socket(0x1, 0x80001, 0) = -1 EACCES\n')
        self.assertEqual(check_trace(trace, cli, worker), 1)
        opaque = trace.replace(f'execve("{worker}", [...], 0', 'execve(0x1, 0x2, 0x3')
        self.assertEqual(check_trace(opaque, cli, worker), 1)

    def test_plt_013_trace_accepts_only_worker_probes_and_fails_closed(self):
        cli, worker = "/case/clairmap", "/case/clairmap-worker"
        base = (f'10 execve("{cli}", [...], 0) = 0\n'
                f'11 execve("{worker}", [...], 0) = 0\n'
                '11 socket(0x2, 0x80001, 0) = -1 EACCES (Permission denied)\n'
                '11 socket(0x1, 0x80001, 0 <unfinished ...>\n'
                '11 <... socket resumed> ) = -1 EACCES (Permission denied)\n')
        self.assertEqual(check_trace(base, cli, worker), 1)
        self.assertEqual(check_trace(base.replace("socket resumed> )", "socket resumed>)"), cli, worker), 1)
        opaque = base.replace(f'execve("{worker}", [...], 0)', 'execve(0x1, 0x2, 0x3)')
        self.assertEqual(check_trace(opaque, cli, worker), 1)
        with self.assertRaises(CheckError):
            check_trace(opaque.splitlines()[0] + "\n11 execve(0x1, 0x2, 0x3) = 0\n", cli, worker)
        for extra in ("10 socket(0x2, 0x80001, 0) = -1 EACCES",
                      "11 socket(0x2, 0x80001, 0) = -1 EACCES",
                      "11 connect(3, 0, 0) = -1 ENETUNREACH",
                      "11 connect(3, 0, 0 <unfinished ...>\n"
                      "11 <... connect resumed>) = -1 ENETUNREACH",
                      "10 socket(0x2, 0x80001, 0 <unfinished ...>\n"
                      "10 <... socket resumed>) = -1 EACCES",
                      "10 io_uring_setup(1, 0) = -1 EPERM",
                      "11 socket(0x2, 0x80001, 0 <unfinished ...>"):
            with self.subTest(extra=extra), self.assertRaises(CheckError):
                check_trace(base + extra + "\n", cli, worker)
        with self.assertRaises(CheckError):
            check_trace("", cli, worker)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=pathlib.Path)
    parser.add_argument("--worker", type=pathlib.Path)
    parser.add_argument("--offline", action="store_true", help="在已隔离网络的 Linux 上跟踪产品进程树")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(SmokeChecks)
        return 0 if unittest.TextTestRunner().run(suite).wasSuccessful() else 1
    if not args.cli or not args.worker:
        parser.error("需要指定 --cli 与 --worker")
    smoke = None
    try:
        if sys.platform == "linux":
            require(os.geteuid() != 0, "Linux 冒烟必须以普通用户运行")
        if args.offline:
            check_namespace()
        with tempfile.TemporaryDirectory(prefix="clairmap-m1-") as name:
            smoke = Smoke(pathlib.Path(name).resolve(), args.cli, args.worker, args.offline)
            level = smoke.exercise()
    except CheckError as error:
        print(f"M1 冒烟失败（{smoke.step if smoke else '准备'}）：{error}", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        # 路径、原始输出及异常正文可能带合成资料，不能回显。
        print(f"M1 冒烟失败（{smoke.step if smoke else '准备'}）：{type(error).__name__}", file=sys.stderr)
        return 1
    print(f"M1 冒烟通过：沙箱 {level}，明文扫描通过"
          + (f"，断网且只观察到 {smoke.probes} 对预期网络探针" if args.offline else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main())
