#!/usr/bin/env python3
"""用旧版 CLI、真实 worker 和固定表头响应复验 #397 的跨版本资料生命周期。"""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread

# REQ: LLM-006
# REQ: NFR-006
NAME = "秦海澜"
CONTROL = "赵其澜"
RULE = "dict/clairmap.model-dictionary.person"


class HeaderHandler(BaseHTTPRequestHandler):
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert any("表头识别器" in message["content"] for message in request["messages"])
        content = json.dumps({"columns": [{"index": 0, "type": "person"}]})
        chunk = {"choices": [{"index": 0, "delta": {"content": content}}]}
        body = f"data: {json.dumps(chunk)}\n\ndata: [DONE]\n\n".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


@contextmanager
def header_server():
    with ThreadingHTTPServer(("127.0.0.1", 0), HeaderHandler) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}/v1"
        finally:
            server.shutdown()
            thread.join()


def install(root, cli, worker):
    suffix = cli.suffix if cli.suffix == ".exe" else ""
    runtime = root / "runtime"
    runtime.mkdir(parents=True)
    shutil.copy2(worker, runtime / f"clairmap-worker{suffix}")
    return Path(shutil.copy2(cli, root / f"clairmap{suffix}"))


class Project:
    def __init__(self, root, cli, url):
        self.root = root
        self.cli = cli
        self.root.mkdir()
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("CLAIRMAP_")}
        self.env.update(CLAIRMAP_DATA_DIR=str(root / "data"), CLAIRMAP_KEY_DIR=str(root / "keys"))
        self.run("init")
        self.run(
            "llm", "config-add", "map", "--protocol", "openai", "--base-url", url,
            "--model", "fixture-4b", "--tier", "1",
        )

    def run(self, *args):
        completed = subprocess.run(
            [self.cli, *args, "--json"], env=self.env, check=False,
            capture_output=True, timeout=120,
        )
        reply = json.loads(completed.stdout)
        if not reply["ok"]:
            raise AssertionError(f"{args[0]} 失败，退出码 {completed.returncode}")
        return reply["data"]

    def import_(self, path):
        result = self.run(
            "import", path, "--on-duplicate", "append", "--no-streams", "--until", "parse",
        )
        return result["items"][0]["document_id"]

    def table(self, group, name=NAME):
        path = self.root / f"表-{group}.csv"
        path.write_text(f"姓名,组别\n{name},{group}\n", encoding="utf-8")
        return path

    def collect(self, document):
        result = self.run("llm", "run", "--document", document, "--task", "header_map", "--config", "map")
        assert result["results"][0]["job"]["state"] == "done"

    def delete(self, document):
        return self.run("doc", "delete", document, "--yes")

    def mentions(self, document):
        return self.run("mention", "list", "--doc", document, "--entity-type", "person")["items"]

    def scan(self, label):
        path = self.root / f"复查-{label}.txt"
        path.write_text(f"本次复查 {label}\n{NAME}\n{CONTROL}\n", encoding="utf-8")
        document = self.import_(path)
        assert self.run("extract", "run", "--doc", document)["documents"] == 1
        return {item["raw"] for item in self.mentions(document) if item.get("rule") == RULE}

    def upgrade(self, new_cli):
        self.cli = new_cli
        return {row["text"]: row for row in self.run("llm", "dictionary-list")["items"]}


def returned(project, new_cli):
    path = project.table("原表")
    document = project.import_(path)
    project.collect(document)
    before = {row["id"] for row in project.mentions(document) if row["raw"] == NAME}
    assert before
    assert project.delete(document)["deleted"] == 1
    assert project.import_(path) == document
    project.collect(document)
    after = {row["id"] for row in project.mentions(document) if row["raw"] == NAME}
    assert before & after, "旧版重新分析须复活同一条提及"
    assert project.scan("升级前") == {NAME}
    entries = project.upgrade(new_cli)
    assert entries[NAME]["enabled"], "已交回并重新分析的词条被误停"
    assert project.scan("升级后") == {NAME}
    print("交回并重新分析：升级前后均命中 1 条", flush=True)


def reset(project, new_cli):
    a = project.import_(project.table("甲"))
    b = project.import_(project.table("乙"))
    project.collect(a)
    project.run("llm", "dictionary-revoke", "--yes")
    project.run("llm", "dictionary-resume")
    project.collect(a)
    project.collect(b)
    assert project.delete(b)["deleted"] == 1
    assert project.scan("升级前") == {NAME}
    entries = project.upgrade(new_cli)
    assert entries[NAME]["enabled"] and entries[NAME]["reason"] == "来源未知"
    assert project.scan("升级后") == {NAME}
    receipt = project.delete(a)
    assert receipt["model_dictionary_stopped"] == 0
    assert receipt["model_dictionary_unknown"] == 1
    assert NAME not in json.dumps(receipt, ensure_ascii=False)
    print("整层恢复后重复来源：升级后来源未知 1 条，命中 1 条", flush=True)


def deleted_with_control(project, new_cli):
    a = project.import_(project.table("被注销"))
    c = project.import_(project.table("在用对照", CONTROL))
    project.collect(a)
    project.collect(c)
    assert project.delete(a)["deleted"] == 1
    assert project.scan("升级前") == {NAME, CONTROL}
    entries = project.upgrade(new_cli)
    assert not entries[NAME]["enabled"] and entries[CONTROL]["enabled"]
    assert project.scan("升级后") == {CONTROL}
    print("旧版注销后升级：注销词条命中 0 条，同库在用对照命中 1 条", flush=True)


def middle(project, new_cli):
    first = "蒋雨瑶"
    deleted = project.import_(project.table("中间批", NAME))
    for group, name in (("第一批", first), ("中间批", NAME), ("末批", CONTROL)):
        document = deleted if name == NAME else project.import_(project.table(group, name))
        project.collect(document)
    assert project.delete(deleted)["deleted"] == 1
    assert project.scan("升级前") == {NAME, CONTROL}
    entries = project.upgrade(new_cli)
    assert entries[NAME]["reason"] == "来源资料已注销" and not entries[NAME]["enabled"]
    assert all(entries[name]["enabled"] and not entries[name].get("reason") for name in (first, CONTROL))
    assert project.scan("升级后") == {CONTROL}
    print("三次同代收词：未知 0 条，中间批注销词条命中 0 条", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("old-cli", "old-worker", "new-cli", "new-worker"):
        parser.add_argument(f"--{option}", type=Path, required=True)
    cases = {
        "returned": returned, "reset": reset, "deleted": deleted_with_control, "middle": middle,
    }
    parser.add_argument("--case", choices=cases, action="append")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="clairmap-397-") as directory, header_server() as url:
        root = Path(directory)
        old = install(root / "old", args.old_cli, args.old_worker)
        new = install(root / "new", args.new_cli, args.new_worker)
        for name in args.case or cases:
            cases[name](Project(root / name, old, url), new)


if __name__ == "__main__":
    main()
