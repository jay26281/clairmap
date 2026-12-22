#!/usr/bin/env python3
"""用旧版 CLI、真实 worker 和固定模型响应复验 #397 的跨版本资料生命周期。

此脚本未接入 CI。修改旧库升级、模型词表撤回或重跑提示后，在交付前手动复验。
从仓库根目录运行：
  python3 tests/llm_dictionary_upgrade.py --old-cli <旧版 CLI> --old-worker <旧版 worker> \
    --new-cli <新版 CLI> --new-worker <新版 worker> --case normal-recollect-upgrade-stopped
旧版使用 b38aa5c5，worker 使用可在沙箱运行的生产构建。省去 --case 跑完整跨版本集，
同时给 --template-cli 指定支持模板选列的 ext@2 CLI。已安装前端依赖时，可用
--local-regressions 单独跑本地的核心、CLI 和桌面组件回归。
"""

import argparse
from contextlib import contextmanager
from functools import partial
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import pty
import select
import time
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from xml.sax.saxutils import escape
from zipfile import ZipFile

# REQ: LLM-006
# REQ: NFR-006
NAME = "秦海澜"
CONTROL = "赵其澜"
FIRST = "蒋雨瑶"
RULE = "dict/clairmap.model-dictionary.person"
BODY_MARKER = "合成正文收词探针"


class HeaderHandler(BaseHTTPRequestHandler):
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        messages = request["messages"]
        if any("表头识别器" in message["content"] for message in messages):
            count = 2 if "候补人" in messages[-1]["content"] else 1
            response = {"columns": [{"index": col, "type": "person"} for col in range(count)]}
        elif "inventory" in messages[0]["content"]:
            response = {"category": "inventory", "sensitivity": "internal", "signals": []}
        else:
            assert "信息抽取器" in messages[0]["content"]
            content = messages[-1]["content"]
            entities = [{"type": "person", "text": NAME}] if BODY_MARKER in content and NAME in content else []
            response = {"entities": entities}
        content = json.dumps(response)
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

    def run(self, *args, input_=None):
        completed = subprocess.run(
            [self.cli, *args, "--json"], env=self.env, check=False,
            input=input_, capture_output=True, timeout=120,
        )
        reply = json.loads(completed.stdout)
        if not reply["ok"]:
            group = args[0]
            name = " ".join(args[:2]) if group in {"doc", "extract", "llm", "log", "mention", "project"} else group
            raise AssertionError(f"{name} 失败，错误码 {reply['error']['code']}，退出码 {completed.returncode}")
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

    def analyze(self, document, task):
        result = self.run("llm", "run", "--document", document, "--task", task, "--config", "map")
        assert result["results"], f"{task} 未运行"
        job = result["results"][0]["job"]
        assert job["state"] == "done", f"{task} 未完成（{job.get('error', job['state'])}）"

    def collect(self, document, *, classify=True):
        if classify:
            self.analyze(document, "classify")
        self.analyze(document, "header_map")

    def snapshot(self, root):
        shutil.copytree(self.root, root)
        copy = object.__new__(Project)
        copy.root = root
        copy.cli = self.cli
        copy.env = dict(self.env, CLAIRMAP_DATA_DIR=str(root / "data"), CLAIRMAP_KEY_DIR=str(root / "keys"))
        return copy

    def scan_old(self, label):
        # 抽取探针只读对照旧词表。探针资料没有历史收词任务，不应写进待升级的库。
        with TemporaryDirectory(dir=self.root.parent) as scratch:
            return self.snapshot(Path(scratch) / "probe").scan(label)

    def delete(self, document):
        return self.run("doc", "delete", document, "--yes")

    def mentions(self, document):
        return self.run("mention", "list", "--doc", document, "--entity-type", "person")["items"]

    def scan(self, label):
        path = self.root / f"复查-{label}.txt"
        path.write_text(f"本次复查 {label}\n{NAME}\n{CONTROL}\n", encoding="utf-8")
        document = self.import_(path)
        report = self.run("extract", "run", "--doc", document)
        assert report["documents"] >= 1 and report["done"] == report["documents"]
        assert self.run("doc", "show", document)["extraction"]["state"] == "done"
        return {item["raw"] for item in self.mentions(document) if item.get("rule") == RULE}

    def upgrade(self, new_cli):
        self.cli = new_cli
        return {row["text"]: row for row in self.run("llm", "dictionary-list")["items"]}

    def ext_migrations(self):
        data = self.run("log", "query", "--action", "db_migrate", "--limit", "1000")
        events = data["items"] if "items" in data else data["events"]
        return {
            (row["detail"]["from_version"], row["detail"]["to_version"]): row["detail"]
            for row in events if row.get("detail", {}).get("module") == "ext"
        }

    def ext_upgrades(self):
        return self.ext_migrations().keys()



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
    assert project.scan_old("升级前") == {NAME}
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
    assert project.scan_old("升级前") == {NAME}
    entries = project.upgrade(new_cli)
    assert entries[NAME]["enabled"] and entries[NAME]["reason"] == "来源未知"
    assert project.scan("升级后") == {NAME}
    receipt = project.delete(a)
    assert receipt["model_dictionary_stopped"] == 0
    assert receipt["model_dictionary_unknown"] == 1
    assert NAME not in json.dumps(receipt, ensure_ascii=False)
    assert project.scan("来源未知仍生效") == {NAME}
    confirmed = project.import_(project.table("升级后重新收词"))
    project.collect(confirmed)
    scoped = project.run("llm", "dictionary-revoke", "--unknown-only", "--yes")
    assert scoped == {"revoked": False, "changed": True, "stopped_unknown": 0, "discarded_unknown": 1}
    assert project.scan("保留明确在用来源") == {NAME}
    assert project.delete(confirmed)["model_dictionary_stopped"] == 1
    assert not project.scan("注销最后明确来源")
    print("整层恢复后重复来源：来源未知照常生效，后续明确来源经局部撤销仍有效", flush=True)


def deleted_with_control(project, new_cli):
    a = project.import_(project.table("被注销"))
    c = project.import_(project.table("在用对照", CONTROL))
    project.collect(a)
    project.collect(c)
    assert project.delete(a)["deleted"] == 1
    assert project.scan_old("升级前") == {NAME, CONTROL}
    entries = project.upgrade(new_cli)
    assert not entries[NAME]["enabled"] and entries[CONTROL]["enabled"]
    assert project.scan("升级后") == {CONTROL}
    print("旧版注销后升级：注销词条命中 0 条，同库在用对照命中 1 条", flush=True)


def middle(project, new_cli, *, uncertain=False, classify=True, screenshot=False):
    deleted = project.import_(project.table("中间批", NAME))
    for group, name in (("第一批", FIRST), ("中间批", NAME), ("末批", CONTROL)):
        document = deleted if name == NAME else project.import_(project.table(group, name))
        project.collect(document, classify=classify)
        assert any(row.get("rule") == "header_map" and row["raw"] == name for row in project.mentions(document))
    if screenshot:
        retained = project.snapshot(project.root.parent / f"{project.root.name}-retained")
        import_screenshot(retained)
        assert retained.upgrade(new_cli)[NAME]["enabled"], "不注销的词条应保留"
        assert NAME in retained.scan("不注销的截图识别文字"), "不注销的在用词条应命中识别文字"
    assert project.delete(deleted)["deleted"] == 1
    if screenshot:
        import_screenshot(project)
    old_upgrades = project.ext_upgrades()
    assert (1, 2) in old_upgrades and (2, 3) not in old_upgrades
    (database,) = (project.root / "data").glob("**/project.db")
    before = database.read_bytes()
    entries = project.upgrade(new_cli)
    backups = sorted((database.parent / "backups").glob("project.db.*.pre-migrate.bak"))
    assert sum(backup.read_bytes() == before for backup in backups) == 1, "自动备份必须与升级前密文一致"
    detail = project.ext_migrations()[(2, 3)]
    assert detail["model_dictionary_evidence"] == "complete", "每份资料都满足实际分析路径的证据要求"
    assert entries == project.upgrade(new_cli), "重开后词条状态必须一致"
    assert len(entries) == 3, "三批各应有一条词条"
    unknown = sum(row.get("reason") == "来源未知" for row in entries.values())
    if uncertain:
        assert unknown == 3 and all(row["enabled"] for row in entries.values())
        assert project.scan("升级后") == {NAME, CONTROL}
        print("撤销后替代解析：未知 3/3（100%），中间批命中 1，备份及重开通过", flush=True)
        return
    assert unknown == 0, f"三批来源未知 {unknown}/3，预期 0/3"
    assert entries[NAME]["reason"] == "来源资料已注销" and not entries[NAME]["enabled"]
    assert all(entries[name]["enabled"] and not entries[name].get("reason") for name in (FIRST, CONTROL))
    assert project.scan("升级后") == {CONTROL}
    print("三批各 1 条：闸判全，首批在用、中间批停用、末批在用，各批未知 0/1（0%），中间批命中 0，备份及重开通过", flush=True)


def import_screenshot(project):
    repo = Path(__file__).resolve().parents[1]
    image, = (repo / "testdata/corpus/education/截图").glob("*.bmp")
    document = project.run("import", image, "--no-streams", "--source", "合成样本核对")["items"][0]["document_id"]
    project.run("pipeline", "run")
    project.run("finding", "run", "--all")
    project.run("pipeline", "run")
    assert not any(job["document_id"] == document for job in project.run("llm", "queue", "--all")["jobs"])


def unanalysed_scope(project, new_cli):
    for index, term in enumerate((FIRST, NAME, CONTROL)):
        document = project.import_(project.table(f"发布批次 {index + 1}", term))
        project.collect(document, classify=False)
        if term == NAME:
            project.delete(document)
    path = project.root / "待解析.txt"
    path.write_text("合成样本。导入后等待第一次解析。", encoding="utf-8")
    document = project.run("import", path, "--no-streams", "--until", "none")["items"][0]["document_id"]
    retained = project.snapshot(project.root.parent / "unanalysed-current")
    rows = retained.upgrade(new_cli)
    detail = retained.ext_migrations()[(2, 3)]
    assert detail["model_dictionary_evidence"] == "incomplete"
    assert detail["missing_unanalysed"] == {"parse_summary": 1, "parse_task": 1}
    assert len(rows) == 3 and all(row["reason"] == "来源未知" for row in rows.values())
    assert NAME in retained.scan("未分析资料仍在项目中")

    assert project.delete(document)["deleted"] == 1
    rows = project.upgrade(new_cli)
    assert project.ext_migrations()[(2, 3)]["model_dictionary_evidence"] == "complete"
    assert len(rows) == 3 and not rows[NAME]["enabled"]
    assert all(row.get("reason") != "来源未知" for row in rows.values())
    assert project.scan("未分析资料已注销") == {CONTROL}
    print("未解析且从未分析的资料：仍在项目时闸判不全、未知 3/3；注销后闸判全、未知 0/3", flush=True)


def after_resume_fork(project, new_cli, *, reverse):
    old = project.import_(project.table("恢复前", FIRST))
    project.collect(old)
    assert project.run("llm", "dictionary-revoke", "--yes")["revoked"]
    assert not project.run("llm", "dictionary-resume")["revoked"]
    order = [("甲", NAME), ("乙", CONTROL)]
    if reverse:
        order.reverse()
    first = project.import_(project.table(*order[0]))
    project.collect(first)
    first_mentions = project.mentions(first)
    assert any(row["raw"] == order[0][1] and row.get("rule") == "header_map" for row in first_mentions)
    target = project.run("project", "list")["current_id"]

    def check_snapshot(label, expected):
        root = project.root.parent / f"{project.root.name}-{label}"
        copy = project.snapshot(root)
        entries = copy.upgrade(new_cli)
        assert set(entries) == expected and all(row["enabled"] for row in entries.values())
        assert copy.mentions(first) == first_mentions
        assert copy.scan(f"{label}清除前") == expected
        result = copy.run("llm", "dictionary-revoke", "--project", target, "--unknown-only", "--yes")
        assert result["stopped_unknown"] == 0, f"{label}：恢复后已经证明的来源必须保留"
        assert copy.scan(f"{label}清除后") == expected
        assert copy.delete(first)["model_dictionary_stopped"] == 1, "移除首批资料应撤下补登的来源"
        assert copy.scan(f"{label}注销后") == expected - {order[0][1]}
        copy.run("log", "verify")

    check_snapshot("仅首批", {order[0][1]})
    second = project.import_(project.table(*order[1]))
    check_snapshot("末批仅解析", {order[0][1]})
    project.collect(second)
    assert (2, 3) not in project.ext_upgrades()
    check_snapshot("两批都发布", {NAME, CONTROL})


def after_reset(project, new_cli, *, replaced):
    path = project.root / "无关文字.txt"
    path.write_text("会议次序另行通知。请在会前核对设备。", encoding="utf-8")
    doc = project.import_(path)

    def reparse():
        old = project.run("doc", "show", doc, "--content")["content"]["generation"]
        project.run("doc", "reparse", doc, "--until", "parse")
        assert project.run("doc", "show", doc, "--content")["content"]["generation"] == old + 1

    if replaced == "before":
        reparse()
    assert project.run("llm", "dictionary-revoke", "--yes")["revoked"]
    assert not project.run("llm", "dictionary-resume")["revoked"]
    if replaced == "after":
        reparse()
    project.analyze(doc, "classify")
    project.analyze(doc, "block_extract")
    middle(project, new_cli, uncertain=replaced == "after")


def docx_table(rows):
    def cell(item):
        value, prop = item if isinstance(item, tuple) else (item, "")
        return f"<w:tc><w:tcPr>{prop}</w:tcPr><w:p><w:r><w:t>{escape(value)}</w:t></w:r></w:p></w:tc>"

    grid = '<w:tblGrid><w:gridCol w:w="2300"/><w:gridCol w:w="2300"/></w:tblGrid>'
    body = "".join("<w:tr>" + "".join(map(cell, row)) + "</w:tr>" for row in rows)
    return f"<w:tbl>{grid}{body}</w:tbl>"


def write_docx(path, rows, *, paragraph=None):
    ns = "http://schemas.openxmlformats.org"
    document = docx_table(rows) + "<w:p/>" + docx_table([["姓名", "所属组"], [CONTROL, "在用"]])
    if paragraph is not None:
        document += f"<w:p><w:r><w:t>{escape(paragraph)}</w:t></w:r></w:p>"
    with ZipFile(path, "w") as archive:
        archive.writestr(
            "_rels/.rels",
            f'<Relationships xmlns="{ns}/package/2006/relationships">'
            f'<Relationship Id="rId1" Type="{ns}/officeDocument/2006/relationships/officeDocument"'
            ' Target="word/document.xml"/></Relationships>',
        )
        archive.writestr(
            "[Content_Types].xml",
            f'<Types xmlns="{ns}/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
            "</Types>",
        )
        archive.writestr(
            "word/document.xml",
            f'<w:document xmlns:w="{ns}/wordprocessingml/2006/main"><w:body>{document}</w:body></w:document>',
        )


HORIZONTAL = '<w:gridSpan w:val="2"/>'
VERTICAL = '<w:vMerge w:val="restart"/>'
VERTICAL_CONTINUATION = "<w:vMerge/>"


def rejected_table(project, new_cli, *, rows=None, title=None):
    original = project.import_(project.table("唯一发布", NAME))
    project.collect(original)
    if rows is None:
        candidate = project.root / "列名对照.csv"
        candidate.write_text(f'姓名,"{title}"\n{CONTROL},在用\n', encoding="utf-8")
    else:
        candidate = project.root / "版式对照.docx"
        write_docx(candidate, rows)
    other = project.import_(candidate)
    project.collect(other)
    published = {m["raw"] for m in project.mentions(other) if m.get("rule") == "header_map"}
    assert NAME not in published and CONTROL in published
    assert project.delete(original)["deleted"] == 1
    assert project.scan_old("升级前") == {NAME, CONTROL}
    entries = project.upgrade(new_cli)
    assert entries[NAME]["reason"] == "来源资料已注销" and not entries[NAME]["enabled"], "不具备发布资格的表不能让目标词继续生效"
    assert entries[CONTROL]["enabled"] and not entries[CONTROL].get("reason")
    assert project.scan("升级后") == {CONTROL}, "升级后目标应命中 0 次，在用对照应命中 1 次"


def shared_reparsed(project, new_cli, *, recollect):
    removed = project.import_(project.table("已注销"))
    retained = project.import_(project.table("仍在用"))
    project.collect(removed)
    project.collect(retained)
    project.run("doc", "reparse", retained, "--until", "parse")
    if recollect:
        project.collect(retained)
    assert project.delete(removed)["deleted"] == 1
    assert project.upgrade(new_cli)[NAME]["enabled"]
    assert project.scan("升级后") == {NAME}
    assert project.delete(retained)["model_dictionary_stopped"] == 1
    assert project.scan("最后来源注销后") == set()


def normal_operations(project, new_cli, *, operation):
    if operation in ("archive", "project-delete"):
        chosen = project.run("project", "create", "--company-name", "合成企业", "--short-name", "合成")
        project.run("project", "use", chosen["id"])
    active_path = project.table("共享的在用来源")
    active = project.import_(active_path)
    project.collect(active)
    other = project.table("共享的注销来源")
    with other.open("a", encoding="utf-8") as table:
        table.write(f"{FIRST},合成对照\n")
    removed = project.import_(other)
    project.collect(removed)
    reference = project.import_(project.table("在用对照", CONTROL))
    project.collect(reference)
    assert project.delete(removed)["deleted"] == 1

    if operation == "reparse":
        before = project.run("doc", "show", active, "--content")["content"]["generation"]
        project.run("doc", "reparse", active, "--until", "parse")
        assert project.run("doc", "show", active, "--content")["content"]["generation"] == before + 1
    elif operation == "cleanup":
        project.run("doc", "gc", "--dry-run")
        project.run("parse", "clear-cache")
        project.run("password", "add", "--stdin", "--until", "parse", input_=b"fixture-password\n")
        assert project.run("password", "remove", "--all")["removed"] == 1
    elif operation == "queue":
        path = project.root / "待取消.txt"
        path.write_text("一段合成的待分析文本。", encoding="utf-8")
        document = project.import_(path)
        for cancel_all in (False, True):
            queued = project.run("llm", "run", "--document", document, "--task", "classify", "--enqueue-only")
            assert queued["enqueued"] == 1
            tasks = project.run("llm", "queue")["jobs"]
            task, = [job for job in tasks if job["document_id"] == document and job["state"] == "queued"]
            cancel = ("--all",) if cancel_all else (task["job_id"],)
            assert project.run("llm", "queue-cancel", *cancel)["changed"] == 1
    elif operation == "archive":
        project_id = project.run("project", "list")["current_id"]
        assert project.run("project", "archive", "--project", project_id)["project"]["status"] == "archived"
        archived = project.snapshot(project.root.parent / "normal-ops-archived")
        archived.cli = new_cli
        archive_rows = archived.run("llm", "dictionary-list", "--project", project_id)["items"]
        assert any(row["text"] == NAME and row["enabled"] for row in archive_rows)
        audit = archived.run("log", "query", "--project", project_id, "--action", "db_migrate")
        events = audit.get("events", audit.get("items", []))
        assert not any(
            detail.get("module") == "ext" and detail.get("to_version") == 3
            for detail in (event.get("detail") or {} for event in events)
        )
        assert project.run("project", "unarchive", "--project", project_id)["project"]["status"] == "active"
        project.run("project", "use", project_id)
    elif operation == "project-delete":
        project_id = project.run("project", "list")["current_id"]
        project.run("project", "delete", "--project", project_id, "--yes")
        assert all(row["id"] != project_id for row in project.run("project", "list")["projects"])
        project.cli = new_cli
        assert project.run("project", "list")["current_id"] != project_id
        assert not project.run("llm", "dictionary-list")["items"]
        return
    elif operation == "column-revoke":
        header, = [row["block_id"] for row in project.run("llm", "candidates", active)["candidates"]
                   if row["kind"] == "column"]
        assert project.run("llm", "column-revoke", active, header)["retired"] == 1
        assert not any(row.get("rule") == "header_map" for row in project.mentions(active))
    elif operation == "note":
        text = "一段合成笔记。"
        original = project.run("note", "add", "--text", text)
        shared = project.root / "文件和笔记.txt"
        shared.write_text(text, encoding="utf-8")
        assert project.import_(shared) == original["document_id"]
        versions = project.run("note", "history", original["note_id"])["versions"]
        project.run("note", "edit", original["note_id"], "--base-version", versions[0]["version_id"],
                    "--text", "一段新版本的合成笔记。")
        project.run("note", "delete", original["note_id"], "--yes")
    elif operation == "note-switch":
        note = project.run("note", "add", "--text", active_path.read_text(encoding="utf-8"))
        assert note["document_id"] == active, "文件和笔记应共用已收词的资料"
        removal = project.delete(active)
        assert removal["deleted"] == 0 and removal["retained_for_note"] == 1
        assert project.run("note", "show", note["note_id"])["version"]["document_id"] == active
    elif operation == "rule-reextract":
        project.run("extract", "run", "--doc", active)
        project.run("extract", "run", "--stale")
    elif operation == "analysis-republish":
        project.collect(active)

    assert project.scan_old("正常操作后升级前") == {NAME, CONTROL}
    assert (2, 3) not in project.ext_upgrades()
    rows = project.upgrade(new_cli)
    assert rows[NAME]["enabled"] and rows[CONTROL]["enabled"], f"正常操作后误停在用词条：{operation}"
    assert project.scan("正常操作后升级") == {NAME, CONTROL}
    assert project.run("log", "verify")["summary"]["broken"] == 0, "升级后审计链应完整"


def recollect_upgrade_stopped(project, new_cli):
    path = project.table("待重新收词的来源")
    document = project.import_(path)
    project.collect(document)
    assert project.delete(document)["deleted"] == 1
    probe = project.root / "早先已抽取的截图文字.txt"
    probe.write_text(f"合成识别文字\n{NAME}\n", encoding="utf-8")
    existing = project.import_(probe)
    project.run("extract", "run", "--doc", existing)

    def existing_hits():
        return {row["raw"] for row in project.mentions(existing) if row.get("rule") == RULE}

    assert existing_hits() == {NAME}
    project.cli = new_cli
    # 第一次打开旧库要把迁移提示放进命令回执，之后打开不重复报回执。
    def read_listing():
        return json.loads(subprocess.run(
            [project.cli, "llm", "dictionary-list", "--json"], env=project.env,
            capture_output=True, check=True, timeout=120,
        ).stdout)

    first = read_listing()
    assert first["data"]["upgrade"]["stopped"] == 1
    message = "已有的命中要 extract run --stale 后才退役"
    advice = [item for item in first["advice"] if item["code"] == "MODEL_DICTIONARY_UPGRADE_STOPPED"]
    assert len(advice) == 1 and message in advice[0]["message"]
    assert not any(item["code"] == "MODEL_DICTIONARY_UPGRADE_STOPPED" for item in read_listing().get("advice", []))
    rows = project.upgrade(new_cli)
    assert not rows[NAME]["enabled"]
    assert existing_hits() == {NAME}, "升级不直接退役已有命中"
    project.run("extract", "run", "--stale")
    assert not existing_hits(), "显式重抽才退役已有命中"
    undone = project.snapshot(project.root.parent / "normal-ops-undo")
    assert undone.run("llm", "dictionary-undo-upgrade", "--yes")["restored"] == 1
    assert undone.upgrade(new_cli)[NAME]["reason"] == "来源未知"
    assert undone.run("llm", "dictionary-list")["upgrade"]["message"] == "升级停用了 1 条词条。"
    assert undone.scan("撤回升级停用") == {NAME}
    assert project.import_(path) == document
    assert not project.upgrade(new_cli)[NAME]["enabled"]
    project.collect(document)
    listing = project.run("llm", "dictionary-list")
    assert listing["upgrade"]["restorable"] == 0
    assert listing["upgrade"]["message"] == "升级停用了 1 条词条。"
    term, = [row for row in listing["items"] if row["text"] == NAME]
    assert term["enabled"] and not term.get("reason") and project.scan("重做分析后") == {NAME}
    assert project.delete(document)["deleted"] == 1
    assert project.run("llm", "dictionary-undo-upgrade", "--yes")["restored"] == 0, "撤回不应复活后来重新收录再停用的词条"
    term = project.upgrade(new_cli)[NAME]
    assert not term["enabled"] and term["reason"] == "来源资料已注销", "再次注销后的词条仍应停用"
    assert not project.scan("交回重做分析再注销后撤回")
    print("交回、重做分析、再次注销后：撤回恢复 0 条，词仍停用，重抽命中 0", flush=True)


def explicit_recollect(project, new_cli, task):
    if task == "header_map":
        path = project.table("单选表头任务")
    else:
        path = project.root / "单选正文抽取.txt"
        path.write_text(f"{BODY_MARKER}\n{NAME}\n", encoding="utf-8")
    document = project.import_(path)
    project.analyze(document, "classify")
    project.analyze(document, task)
    assert project.scan_old("清空前") == {NAME}
    assert project.upgrade(new_cli)[NAME]["enabled"]
    # 整层撤销再恢复收集，清除词表但保持同一份资料、模型和模板。
    project.run("llm", "dictionary-revoke", "--yes")
    project.run("llm", "dictionary-resume")
    all_tasks = project.run("llm", "run", "--document", document, "--config", "map")
    assert any(skip["task"] == task and skip["code"] == "already_done" for skip in all_tasks["skipped"]), f"未指定任务时应跳过已完成的 {task}"
    assert not project.scan("未单选任务"), "未重跑收词任务时词条不应恢复命中"
    project.analyze(document, task)
    assert project.upgrade(new_cli)[NAME]["enabled"]
    assert project.scan("单选任务后") == {NAME}, f"显式重跑 {task} 后应从词表命中一条"
    print(f"{task}：不带 --task 时 already_done，命中 0；单选任务后命中 1", flush=True)


UPGRADE_ADVICE = "MODEL_DICTIONARY_UPGRADE_STOPPED"


def assert_upgrade_advice(envelope, project_id):
    matches = [item for item in envelope.get("advice", []) if item["code"] == UPGRADE_ADVICE]
    assert len(matches) == 1, "首次回执应带一条独立升级提示"
    notice = matches[0]
    assert notice["params"]["stopped"] == 1
    assert notice["params"]["project"] == project_id
    assert f"llm dictionary-undo-upgrade --project {project_id}" in notice["message"], "首次回执缺撤回命令"
    assert "extract run --stale" in notice["message"] and NAME not in notice["message"]


def upgrade_receipts(project, new_cli):
    document = project.import_(project.table("升级回执来源"))
    project.collect(document, classify=False)
    project.delete(document)
    project_id = project.run("project", "list")["current_id"]
    for command in (["doc", "list"], ["llm", "queue", "--all"]):
        branch = project.snapshot(project.root.parent / f"receipt-{command[0]}")
        args = [new_cli, *command, "--json"]
        first = subprocess.run(args, env=branch.env, capture_output=True, text=True, check=True, timeout=120)
        second = subprocess.run(args, env=branch.env, capture_output=True, text=True, check=True, timeout=120)
        assert_upgrade_advice(json.loads(first.stdout), project_id)
        assert "升级停用了" not in first.stderr
        assert "advice" not in json.loads(second.stdout)
    for as_json in (False, True):
        branch = project.snapshot(project.root.parent / f"receipt-{as_json}")
        args = [new_cli, "llm", "dictionary-undo-upgrade", "--project", project_id, "--yes"]
        if as_json:
            args.append("--json")
        first = subprocess.run(args, env=branch.env, capture_output=True, text=True, check=True, timeout=120)
        second = subprocess.run(args, env=branch.env, capture_output=True, text=True, check=True, timeout=120)
        if as_json:
            packet = json.loads(first.stdout)
            assert packet["data"] == {"restored": 1}
            assert_upgrade_advice(packet, project_id)
            assert "升级停用了" not in first.stderr
            packet = json.loads(second.stdout)
            assert packet["data"] == {"restored": 0} and "advice" not in packet
        else:
            assert "已恢复 1 条" in first.stdout and "升级停用了" not in first.stdout
            assert "升级停用了 1 条" in first.stderr and "extract run --stale" in first.stderr
            assert f"llm dictionary-undo-upgrade --project {project_id}" in first.stderr, "首次文本回执缺撤回命令"
            assert "升级停用了" not in second.stderr
    branch = project.snapshot(project.root.parent / "receipt-conflict")
    reply = subprocess.run([new_cli, "llm", "dictionary-undo-upgrade", "--yes", "--json",
                            "--project", project_id, "--if-plan", "stale"],
                           env=branch.env, text=True, capture_output=True, timeout=120)
    packet = json.loads(reply.stdout)
    assert reply.returncode != 0 and "data" not in packet
    assert_upgrade_advice(packet, project_id)


def upgrade_mcp_receipts(project, new_cli):
    document = project.import_(project.table("协议回执来源"))
    project.collect(document, classify=False)
    project.delete(document)
    project_id = project.run("project", "list")["current_id"]
    config = Path(project.env["CLAIRMAP_DATA_DIR"]) / "config.toml"
    with config.open("a", encoding="utf-8") as stream:
        stream.write(f"\n[mcp.clients.upgrade_fixture]\nprojects = [{json.dumps(project_id)}]\n")
    confirm_cli(project, "config", "set", "mcp.plaintext_confirmed", "true")
    for version in ("2025-11-25", "2026-07-28"):
        for background in (False, True):
            branch = project.snapshot(project.root.parent / f"mcp-{version}-{background}")
            with subprocess.Popen([new_cli, "mcp", "--client", "upgrade_fixture"], env=branch.env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                try:
                    check_mcp_upgrade(child, version, project_id, background)
                    child.stdin.close()
                    assert child.wait(timeout=30) == 0
                finally:
                    if child.poll() is None:
                        child.kill()
            branch.cli = new_cli
            events = branch.run("log", "query", "--via", "mcp", "--action", "rule_change")["events"]
            assert [row["detail"]["restored"] for row in events
                    if row["detail"]["op"] == "model_dictionary_undo_upgrade"] == [0, 1]
            assert branch.scan("协议撤回后") == {NAME}


def check_mcp_upgrade(child, version, project_id, background):
    next_id = 0

    def send(frame):
        child.stdin.write(json.dumps({"jsonrpc": "2.0", **frame}).encode() + b"\n")
        child.stdin.flush()

    def rpc(method, params):
        nonlocal next_id
        next_id += 1
        if version == "2026-07-28":
            params["_meta"] = {"io.modelcontextprotocol/protocolVersion": version,
                               "io.modelcontextprotocol/clientCapabilities": {},
                               "io.modelcontextprotocol/clientInfo": {"name": "fixture", "version": "1"}}
        send({"method": method, "id": next_id, "params": params})
        assert select.select([child.stdout], [], [], 35)[0], "等候 MCP 回执超时"
        frame = json.loads(child.stdout.readline())
        assert frame["id"] == next_id
        return frame["result"]

    def call(name, **args):
        reply = rpc("tools/call", {"name": name, "arguments": {"project": project_id, **args}})
        packet = reply["structuredContent"]
        assert json.loads(reply["content"][0]["text"]) == packet
        return packet

    if version == "2025-11-25":
        assert rpc("initialize", {"protocolVersion": version, "capabilities": {},
                                  "clientInfo": {"name": "fixture", "version": "1"}})["protocolVersion"] == version
        send({"method": "notifications/initialized"})
    else:
        assert version in rpc("server/discover", {})["supportedVersions"]
    if background:
        launch = call("ingest_path", file_name="fixture.txt", content_base64="Zml4dHVyZQo=")
        assert "advice" not in launch
        job_id = launch["data"]["job_id"]
        for _ in range(60):
            first = call("job_status", job_id=job_id)
            if first["data"]["job"]["state"] != "running":
                break
            time.sleep(0.25)
        assert first["data"]["job"]["state"] == "completed"
        assert_upgrade_advice(first, project_id)
        assert "advice" not in call("job_status", job_id=job_id)
    else:
        first = call("llm_dictionary_revoke_unknown", unknown_only=True, yes=True)
        assert first["data"]["stopped_unknown"] == 0
        assert_upgrade_advice(first, project_id)
    first = call("llm_dictionary_undo_upgrade", yes=True)
    assert first["data"] == {"restored": 1} and "advice" not in first
    again = call("llm_dictionary_undo_upgrade", yes=True)
    assert again["data"] == {"restored": 0} and "advice" not in again


def same_named_projects(project, new_cli):
    ids = []
    for label in ("甲", "乙"):
        selected = project.run(
            "project", "create", "--company-name", f"合成{label}方有限公司",
            "--short-name", f"合成{label}", "--project-name", "同名核对",
        )["id"]
        project.run("project", "use", selected)
        document = project.import_(project.table(label))
        project.collect(document)
        ids.append((selected, document))
    (removed, doc), (retained, _) = ids
    assert project.run("doc", "delete", doc, "--project", removed, "--yes")["deleted"] == 1
    project.cli = new_cli
    first = project.run("llm", "dictionary-list", "--project", removed)["items"]
    second = project.run("llm", "dictionary-list", "--project", retained)["items"]
    assert len(first) == len(second) == 1
    assert not first[0]["enabled"] and second[0]["enabled"]
    assert project.scan("另一个项目仍命中") == {NAME}
    project.run("llm", "dictionary-revoke", "--project", removed, "--yes")
    assert project.run("llm", "dictionary-list", "--project", removed)["items"] == []
    assert project.run("llm", "dictionary-list", "--project", retained)["items"] == second


def analyze_body_only_table(project, term):
    path = project.root / "同词待核.docx"
    write_docx(path, [["姓名", "组别"], [term, "未知"]], paragraph="核对目前表单并登记版本。")
    document = project.import_(path)
    project.analyze(document, "classify")
    project.analyze(document, "block_extract")
    assert not any(mention.get("rule") == "header_map" for mention in project.mentions(document))


def seed_independent_publication(project):
    document = project.import_(project.table("旧库独立发布"))
    project.collect(document)
    published = [row for row in project.mentions(document) if row.get("rule") == "header_map"]
    assert len(published) == 1 and published[0]["raw"] == NAME
    assert project.scan_old("旧库词表") == {NAME}, "旧版抽取必须从模型词表命中已发布的词"
    assert (2, 3) not in project.ext_upgrades()
    analyze_body_only_table(project, NAME)
    return document


def independent_publication(project, new_cli):
    original = seed_independent_publication(project)
    assert project.delete(original)["deleted"] == 1
    assert project.scan_old("旧词表仍加载") == {NAME}
    row = project.upgrade(new_cli)[NAME]
    assert row["enabled"] and row.get("reason") == "来源未知", "同词数据格须经升级重放登记未知来源"
    assert project.ext_migrations()[(2, 3)]["model_dictionary_evidence"] == "complete"
    assert project.scan("仅靠缺证活来源保留的命中") == {NAME}
    clear_unknown_and_check(project, stopped=1, discarded=1, expected=set())


def minimal_proven_and_unknown(project, new_cli):
    document = seed_independent_publication(project)
    row = project.upgrade(new_cli)[NAME]
    assert row["enabled"] and row.get("reason") == "来源未知", "同词数据格须经升级重放登记未知来源"
    assert project.ext_migrations()[(2, 3)]["model_dictionary_evidence"] == "complete"
    assert project.scan("迁移重放") == {NAME}
    clear_unknown_and_check(project, stopped=0, discarded=1, expected={NAME})
    assert project.mentions(document)
    assert project.delete(document)["model_dictionary_stopped"] == 1
    assert not project.scan("注销唯一已知来源")


def clear_unknown_and_check(project, *, stopped, discarded, expected):
    target = project.run("project", "list")["current_id"]
    listing = project.run("llm", "dictionary-list", "--project", target)
    assert listing["unknown_sources"]["count"] == discarded
    assert f"--project {target} --unknown-only" in listing["unknown_sources"]["fix"]
    scoped = project.run("llm", "dictionary-revoke", "--project", target, "--unknown-only", "--yes")
    assert scoped["stopped_unknown"] == stopped, "局部撤销应保护所有明确在用来源"
    assert scoped["discarded_unknown"] == discarded and not scoped["revoked"]
    assert project.scan("清除未知登记后") == expected
    assert "unknown_sources" not in project.run("llm", "dictionary-list", "--project", target)


def mixed_proven_and_unknown(project, new_cli):
    first = project.import_(project.table("已重置的旧表"))
    project.collect(first)
    project.run("llm", "dictionary-revoke", "--yes")
    project.run("llm", "dictionary-resume")
    project.collect(first)
    duplicate = project.import_(project.table("重复后注销"))
    project.collect(duplicate)
    assert project.delete(duplicate)["deleted"] == 1
    proven = project.import_(project.table("明确在用", CONTROL))
    project.collect(proven)
    assert project.scan_old("升级前") == {NAME, CONTROL}
    analyze_body_only_table(project, CONTROL)
    rows = project.upgrade(new_cli)
    assert all(rows[key]["enabled"] and rows[key].get("reason") == "来源未知"
               for key in (NAME, CONTROL)), "正文分析过的同词资料仍要逐词排疑"
    clear_unknown_and_check(project, stopped=1, discarded=2, expected={CONTROL})
    assert project.delete(proven)["model_dictionary_stopped"] == 1
    assert not project.scan("明确来源随后注销")


def prepare_nonpublishing_input(project):
    original = project.import_(project.table("唯一发布"))
    project.collect(original)
    other = project.import_(project.table("在用对照", CONTROL))
    project.collect(other)
    return original


def check_accepted_uncertainty(project, new_cli, original, unknown):
    assert project.delete(original)["deleted"] == 1
    assert project.scan_old("升级前") == {NAME, CONTROL}
    rows = project.upgrade(new_cli)
    assert rows[NAME]["enabled"] and rows[NAME]["reason"] == "来源未知"
    assert sum(row.get("reason") == "来源未知" for row in rows.values()) == unknown
    assert project.scan("升级后：保留未知") == {NAME, CONTROL}


def oversized_old_table(project, new_cli):
    original = prepare_nonpublishing_input(project)
    path = project.root / "数字.csv"
    path.write_text("序号,数量\n" + "".join(f"{i},{i+10}\n" for i in range(1, 10_000)), encoding="utf-8")
    doc = project.import_(path)
    report = project.run("llm", "run", "--document", doc, "--task", "header_map", "--config", "map")
    assert "document_block_limit" in json.dumps(report)
    assert not project.mentions(doc)
    check_accepted_uncertainty(project, new_cli, original, 2)
    clear_unknown_and_check(project, stopped=1, discarded=2, expected={CONTROL})


def structured_body(project, new_cli):
    original = prepare_nonpublishing_input(project)
    path = project.root / "结构化登记.json"
    path.write_text(json.dumps({"holder": NAME, "code": "2478"}, ensure_ascii=False), encoding="utf-8")
    doc = project.import_(path)
    project.run("llm", "run", "--document", doc, "--task", "classify", "--config", "map")
    assert any(row.get("value") == "inventory" for row in project.run("llm", "candidates", doc)["candidates"])
    report = project.run("llm", "run", "--document", doc, "--task", "block_extract", "--config", "map")
    assert "llm.block_structured_only" in json.dumps(report)
    assert not project.mentions(doc)
    check_accepted_uncertainty(project, new_cli, original, 2)


def confirm_cli(project, *args):
    master, terminal = pty.openpty()
    command = [project.cli, *args]
    try:
        with subprocess.Popen(command, env=project.env, stdin=terminal, stdout=terminal, stderr=terminal) as child:
            os.close(terminal)
            terminal = None
            deadline = time.monotonic() + 45
            output = bytearray()
            try:
                while time.monotonic() < deadline:
                    if not select.select([master], [], [], 1)[0]:
                        continue
                    try:
                        output.extend(os.read(master, 4096))
                    except OSError:
                        break
                    if "输入 yes".encode() in output:
                        os.write(master, b"yes\n")
                        break
                else:
                    raise AssertionError("等待 CLI 确认超时")
                assert "输入 yes".encode() in output
                assert child.wait(timeout=45) == 0
            finally:
                if child.poll() is None:
                    child.kill()
    finally:
        if terminal is not None:
            os.close(terminal)
        os.close(master)


def dropped_template_column(project, new_cli):
    original = prepare_nonpublishing_input(project)
    path = project.root / "模板.csv"
    path.write_text(f"经办人,候补人\n{CONTROL},{FIRST}\n", encoding="utf-8")
    doc = project.import_(path)
    project.collect(doc)
    candidates = project.run("llm", "candidates", doc)["candidates"]
    headers = [row for row in candidates if row["task"] == "header_map"]
    assert len(headers) == 2
    confirm_cli(project, "llm", "template-save", doc, headers[0]["candidate_id"], "--drop-column", "2")
    path.write_text(f"经办人,候补人\n{CONTROL},{NAME}\n", encoding="utf-8")
    retained = project.import_(path)
    project.analyze(retained, "classify")
    report = project.run("llm", "run", "--document", retained, "--task", "header_map", "--config", "map")
    assert report["results"][0]["calls"] == 0
    published = [(m["rule"], m["raw"]) for m in project.mentions(retained)
                 if m.get("rule") in ("header_map", "header_template")]
    assert published == [("header_template", CONTROL)], "模板任务只应发布保留列"
    check_accepted_uncertainty(project, new_cli, original, 1)


def promoted_default_project(project, new_cli):
    original = project.run("project", "list")["current_id"]
    project.collect(project.import_(project.table("默认项目")))
    promoted = project.run("project", "set", "--company-name", "合成示例有限公司",
                           "--short-name", "合成项目", "--project-name", "同名项目")
    assert promoted["promoted"] and promoted["project"]["id"] == original
    second = project.run("project", "create", "--company-name", "合成另一家公司",
                         "--short-name", "另一家", "--project-name", "同名项目")["id"]
    project.run("project", "use", second)
    project.collect(project.import_(project.table("另一项目")))
    project.cli = new_cli
    assert project.run("llm", "dictionary-list", "--project", original)["items"][0]["enabled"]
    project.run("llm", "dictionary-revoke", "--yes", "--project", original)
    assert project.run("llm", "dictionary-list", "--project", original)["revoked"]
    assert not project.run("llm", "dictionary-list")["revoked"]
    assert project.run("project", "list")["current_id"] == second
    assert project.scan("同名项目照常生效") == {NAME}


CASES = {
    "returned": returned,
    "independent-publication": independent_publication,
    "minimal-proven-and-unknown": minimal_proven_and_unknown,
    "mixed-proven-and-unknown": mixed_proven_and_unknown,
    # 已接受的保守保留。三种正常情形的旧词都记来源未知、继续命中。
    "oversized-old-table": oversized_old_table,
    "dropped-template-column": dropped_template_column,
    "structured-body": structured_body,
    "reset": reset,
    "deleted": deleted_with_control,
    "middle": middle,
    "middle-no-classification": partial(middle, classify=False),
    "middle-screenshot": partial(middle, classify=False, screenshot=True),
    "unanalysed-scope": unanalysed_scope,
    "resume-fork-first-a": partial(after_resume_fork, reverse=False),
    "resume-fork-first-b": partial(after_resume_fork, reverse=True),
    "resume-main-first-a": partial(after_resume_fork, reverse=False),
    "resume-main-first-b": partial(after_resume_fork, reverse=True),
    "reset-control": partial(after_reset, replaced=None),
    "reset-reparse": partial(after_reset, replaced="before"),
    "reset-reparse-after": partial(after_reset, replaced="after"),
    "header-name": partial(rejected_table, title=NAME),
    "multiline-header-name": partial(rejected_table, title=NAME + "\n备注"),
    "horizontal-header": partial(rejected_table, rows=[[("人员信息", HORIZONTAL)], [NAME, "甲"]]),
    "vertical-header": partial(rejected_table, rows=[[("姓名", VERTICAL), "组别"], [("", VERTICAL_CONTINUATION), "二级列名"], [NAME, "乙"]]),
    "merged-neighbor": partial(rejected_table, rows=[["姓名", "组别"], [NAME, "丙"], [("合并备注", HORIZONTAL)]]),
    "missing-header": partial(rejected_table, rows=[["姓名"], ["新源组", NAME]]),
    "horizontal-data": partial(rejected_table, rows=[["姓名", "组别"], [(NAME, HORIZONTAL)]]),
    "vertical-data": partial(rejected_table, rows=[["姓名", "组别"], [(NAME, VERTICAL), "甲"], [("", VERTICAL_CONTINUATION), "乙"]]),
    "shared-reparse": partial(shared_reparsed, recollect=False),
    "shared-reanalyze": partial(shared_reparsed, recollect=True),
    "normal-delete": partial(normal_operations, operation="delete"),
    "normal-reparse": partial(normal_operations, operation="reparse"),
    "normal-cleanup": partial(normal_operations, operation="cleanup"),
    "normal-queue": partial(normal_operations, operation="queue"),
    "normal-archive": partial(normal_operations, operation="archive"),
    "normal-project-delete": partial(normal_operations, operation="project-delete"),
    "normal-column-revoke": partial(normal_operations, operation="column-revoke"),
    "normal-note": partial(normal_operations, operation="note"),
    "normal-note-switch": partial(normal_operations, operation="note-switch"),
    "normal-rule-reextract": partial(normal_operations, operation="rule-reextract"),
    "normal-analysis-republish": partial(normal_operations, operation="analysis-republish"),
    "normal-migration": partial(normal_operations, operation="migration"),
    "normal-recollect-upgrade-stopped": recollect_upgrade_stopped,
    "explicit-recollect-header": partial(explicit_recollect, task="header_map"),
    "explicit-recollect-body": partial(explicit_recollect, task="block_extract"),
    "upgrade-receipts": upgrade_receipts,
    "upgrade-mcp-receipts": upgrade_mcp_receipts,
    "same-named-projects": same_named_projects,
    "promoted-default-project": promoted_default_project,
    "same-named-new-projects": same_named_projects,
}

# 旧库夹具、事务交错和窗口状态复用已有测试。每个反例在集合里单列。
CORE_CASES = {
    "重分类后只余正文候选墓碑": "conservative_path_joint_tombstone",
    "重分类后正文候选也已遗失": "conservative_path_joint_removed",
    "部分成功的判断仅余候选": "conservative_path_partial_judgement",
    "完整成功的判断仅余候选": "conservative_path_retained_judgement",
    "仅有排队中的命中判断": "conservative_path_queued_judgement",
    "新增但未列入表头白名单的任务": "conservative_path_future_task",
    "表头任务下出现未识别的候选类型": "conservative_path_unknown_candidate",
    "任务行遗失后经候选关联正文审计": "conservative_path_candidate_audit",
    "任务行遗失后经候选关联表头审计": "conservative_path_candidate_header_audit",
    "表头候选缺少可关联的表头审计": "conservative_path_unconfirmed_header_candidate",
    "缺解析证据的当前未分析资料纳入闸": "conservative_path_unanalysed_current",
    "缺解析证据的已注销未分析资料排除在闸外": "conservative_path_unanalysed_retired",
    "只走表头且证据齐全": "evidence_gate_header_complete",
    "表头路径缺收词": "evidence_gate_header_missing_collection",
    "表头与缺分类正文共存": "evidence_gate_mixed_missing_classification",
    "仅存正文模型提及": "evidence_gate_body_mention_only",
    "仅存正文候选墓碑": "evidence_gate_body_candidate_only",
    "升级前已正常导入截图": "evidence_gate_screenshot_imported_before_upgrade",
    "仅留可关联的表头审计": "evidence_gate_header_audit_only",
    "人为删记录才会出现，已接受：表头审计无法关联，词条停用，重新分析后恢复": "evidence_gate_unmatched_audit",
    "可关联但路径不明的旧模型调用审计": "evidence_gate_call_audit_unknown_path",
    "只带资料 ID 的模型调用审计": "evidence_gate_document_call_audit_without_detail",
    "未分析资料缺解析任务": "evidence_gate_unanalysed_missing_task",
    "证据齐全按词停用": "evidence_gate_complete",
    "解析摘要缺失整个项目不停用": "evidence_gate_missing_summary",
    "解析任务缺失整个项目不停用": "evidence_gate_missing_parse_task",
    "已注销资料只剩失败的解析尝试": "evidence_gate_retired_attempt",
    "分类缺失整个项目不停用": "evidence_gate_missing_classification",
    "收词任务缺失整个项目不停用": "evidence_gate_missing_collection",
    "正文候选打墓碑且缺分类": "evidence_gate_body_tombstone",
    "正文候选移除且缺分类": "evidence_gate_body_removed",
    "确认后新增停用对象": "unknown_confirmation_rejects_added_stop",
    "确认后调换停用对象": "unknown_confirmation_rejects_swapped_stop",
    "交回后尚未重新分析": "reimport_does_not_restore_terms_until_reanalysis",
    "复活保留旧提及 ID": "rework_republished_mention_stays_live",
    "撤销前活提及仍可解释重复发布": "rework_reset_does_not_drop_a_possible_live_publisher",
    "首发缺证且此后无写入": "rework_missing_first_publisher_leaves_unknown",
    "首发缺证且后续再写词典": "rework_a_later_write_does_not_hide_the_missing_first_publication",
    "首批缺一条发布": "d200_missing_first_batch_term_stays_enabled",
    "中间批发布全缺": "d200_missing_middle_batch_stays_enabled",
    "首批提及和任务同时缺失": "missing_first_publication_and_job_keep_term_enabled",
    "旧库已知在用、停用及未知三类": "upgrades_proven_deleted_and_unknown_sources",
    "同词两个来源依次注销": "term_stays_active_until_its_last_source_is_deleted",
    "同词既有注销来源也有缺证发布": "rework_mixed_unproven_and_deleted_sources_guard_against_continue",
    "同词既有注销来源也有缺失资料行": "rework_mixed_missing_document_and_deleted_source_guard_against_continue",
    "最后一份笔记退出": "rework_last_note_source_retires_dictionary_terms",
    "笔记编辑撤下旧来源": "rework_edit_retires_the_previous_notes_dictionary_source",
    "文件和笔记互换": "rework_switching_file_and_note_retires_previous_sources",
    "迟到模型结果与注销交错": "rework_deletion_wins_over_late_header_response",
    "确认后停用集合缩小": "rework_confirmation_allows_the_stop_set_to_shrink",
    "确认后新增待停用词": "rework_confirmation_rejects_a_new_term_to_stop",
    "已命中的词在重抽时退役": "existing_dictionary_hit_retires_during_stale_scan",
    "老归档只读": "rework_archived_dictionary_list_leaves_old_project_read_only",
    "超限挤出后重新收词": "rework_evicted_term_drops_all_old_sources",
    "一千词条升级耗时上限": "upgrade_times_a_thousand_old_terms",
    "旧库截图命中与在用对照": "old_table_deleted_before_upgrade_does_not_match_screenshot",
    "升级后的未知计数提示": "unknown_source_notice_after_upgrade",
    "撤回升级停用的确认与审计": "undo_upgrade_stop_is_confirmed_and_audited",
    "别处先重收或撤回，确认范围缩小": "upgrade_undo_confirmation_allows_a_smaller_set",
    "只剩一个空位时撤回保留原有 127 条": "upgrade_undo_preserves_the_existing_dictionary_at_capacity",
    "词表满额仍提示未撤回词条重抽": "upgrade_notice_keeps_stale_hint_when_dictionary_is_full",
    "后来单独撤销的词条不可由升级撤回复活": "undo_upgrade_stop_never_overrides_a_later_dictionary_revoke",
    "补登途中退出": "reopen_after_interrupted_source_backfill",
    "写入停用后退出": "reopen_after_interrupted_source_backfill",
    "记录迁移后提交前退出": "reopen_after_interrupted_source_backfill",
    "提示保留显式项目": "d200_revoke_hint_keeps_the_explicit_project",
    "撤销确认后切项目": "dictionary_revoke_pins_the_project_and_explains_permanence",
    "列名不是旧词来源": "header_label_cannot_keep_an_old_term_enabled",
    "去掉撤销前旧解析结果": "reset_ignores_previously_replaced_input",
    "等待口令空代次同时保留旧代次": "llm_006_nfr_006_history_blocked_same_client",
    "其他客户端的等待口令空代次": "llm_006_nfr_006_history_blocked_other_client",
    "跳代等待口令": "llm_006_nfr_006_history_blocked_with_gap",
    "遗失首代解析摘要": "llm_006_nfr_006_history_missing_first",
    "遗失首代及中间代解析摘要": "llm_006_nfr_006_history_missing_first_and_middle",
    "跳代且早期块数置零": "llm_006_nfr_006_history_gap_with_zero_count",
    "仅保留成功解析任务": "llm_006_nfr_006_history_missing_all_summaries",
    "缺分类但保留其他词的正文候选": "candidate_other_word_still_requires_body_check",
    "已接受正文候选的分类缺证": "candidate_body_without_classification",
    "已接受表头候选的解析缺证": "candidate_header_without_parse_history",
    "已接受正文候选的解析缺证": "candidate_body_without_parse_history",
    "混合明确来源与未知登记": "mixed_proven_and_unknown_source_survives_revoke",
    "只停用未知旧词条并审计": "revoke_unknown_only_keeps_known_and_collection",
    "共享整表及同列资格": "replay_checks_entire_table_and_column",
    "发布和重放共用原文资格": "header_replay_and_publication_share_source_qualification",
}

DESKTOP_CASES = (
    "桌面提示升级停用与重抽，并通过确认命令撤回",
    "只停用来源未知旧词条并保持收集",
    "在别的窗口撤销词表后，分析页定时更新来源未知提示",
    "本页恢复收集后，另一窗口撤销会刷新词表状态",
    "词表查询比轮询间隔慢时，已返回的撤销结果仍会更新计数",
    "迟到的旧词表结果不会覆盖已采用的撤销结果",
    "本页撤销成功后，较早的轮询返回且后续刷新失败也不会恢复旧提示",
    "显示注销停用与未知词条计数并带上撤销项目，零时省略",
)


def check_parse_store(repo):
    # REQ: ARC-005
    module = (repo / "crates/clairmap-core/src/modules/parse/mod.rs").read_text(encoding="utf-8")
    body = module.split("fn legacy_model_inputs_after(", 1)[1].split("\n}", 1)[0]
    assert "store::legacy_model_inputs_after(" in body and "prs_result" not in body, "旧解析输入 SQL 应由解析的私有存储执行"


def local_regressions():
    repo = Path(__file__).resolve().parents[1]
    check_parse_store(repo)
    core = ["cargo", "test", "-p", "clairmap-core", "--lib", "--"]
    listed = subprocess.run([*core, "--list"], cwd=repo, text=True, stdout=subprocess.PIPE, check=True)
    tests = [line.removesuffix(": test") for line in listed.stdout.splitlines() if line.endswith(": test")]
    selected = set()
    for case, selector in CORE_CASES.items():
        matches = [name for name in tests if name.rsplit("::", 1)[-1].endswith(selector)]
        assert len(matches) == 1, f"{case} 核心筛选命中 {len(matches)}，预期 1"
        selected.add(matches[0])
    subprocess.run([*core, "--exact", "--test-threads=3", *sorted(selected)], cwd=repo, check=True)
    subprocess.run(["cargo", "test", "-p", "clairmap-cli", "--test", "dictionary_sources_e2e", "--test", "mcp_e2e"], cwd=repo, check=True)
    with TemporaryDirectory(prefix="dictionary-desktop-report-") as directory:
        report = Path(directory) / "results.json"
        subprocess.run(["npm", "test", "--", "src/pages/Analysis.component.test.ts", "src/lib/lifecycle.test.ts",
                        "--testNamePattern", "|".join(map(re.escape, DESKTOP_CASES)),
                        "--reporter=json", "--outputFile", str(report)],
                       cwd=repo / "crates/clairmap-gui/ui", check=True)
        executed = [item["title"] for file in json.loads(report.read_text())["testResults"]
                    for item in file["assertionResults"] if item["status"] == "passed"]
        for case in DESKTOP_CASES:
            matches = executed.count(case)
            assert matches == 1, f"{case} 桌面筛选命中 {matches}，预期 1"
    print(f"逐项命中核对通过：核心 {len(CORE_CASES)} 个场景、{len(selected)} 项测试，桌面 {len(DESKTOP_CASES)} 项", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("old-cli", "old-worker", "new-cli", "new-worker"):
        parser.add_argument(f"--{option}", type=Path)
    parser.add_argument("--case", choices=CASES, action="append")
    parser.add_argument("--template-cli", type=Path, help="支持保存模板的 ext@2 CLI")
    parser.add_argument("--local-regressions", action="store_true", help="运行同组核心、CLI 和组件回归")
    args = parser.parse_args()
    if args.local_regressions:
        local_regressions()
        return
    if not all((args.old_cli, args.old_worker, args.new_cli, args.new_worker)):
        parser.error("跨版本用例需要指定新旧 CLI 与 worker")
    cases = args.case or CASES
    if any(name == "dropped-template-column" or name.startswith("resume-main-") for name in cases) and not args.template_cli:
        parser.error("模板排除列及主分支恢复用例需要 --template-cli")
    with TemporaryDirectory(prefix="clairmap-397-") as directory, header_server() as url:
        root = Path(directory)
        old = install(root / "old", args.old_cli, args.old_worker)
        new = install(root / "new", args.new_cli, args.new_worker)
        failures = []
        template = install(root / "template", args.template_cli, args.old_worker) if args.template_cli else None
        for name in cases:
            try:
                initial_cli = new if name == "same-named-new-projects" else old
                if name == "dropped-template-column" or name.startswith("resume-main-"):
                    initial_cli = template
                CASES[name](Project(root / name, initial_cli, url), new)
            except AssertionError as error:
                failures.append(name)
                print(f"{name} 失败：{error}", flush=True)
            else:
                print(f"{name} 通过", flush=True)
        if failures:
            raise SystemExit(f"失败用例：{', '.join(failures)}")


if __name__ == "__main__":
    main()
