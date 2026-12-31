#!/usr/bin/env python3
"""用生产 CLI 和 worker 核对虚构 Markdown 表格的抽取、关系、风险和定位。"""

import argparse
import csv
import html
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import zipfile

FIXTURES = Path(__file__).resolve().parents[1] / "testdata/eval/markdown-tables"
WORD = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
CONTENT = "http://schemas.openxmlformats.org/package/2006/content-types"


def write_controls(source, rows):
    """各对照格式使用同一组可见格。"""
    with (source / "data.csv").open("w", encoding="utf-8", newline="") as stream:
        csv.writer(stream).writerows(rows)
    with (source / "data.html").open("w", encoding="utf-8") as stream:
        stream.write('<!doctype html><meta charset="utf-8"><table>')
        for index, row in enumerate(rows):
            tag = "td" if index else "th"
            stream.write("<tr>" + "".join(f"<{tag}>{html.escape(value)}</{tag}>" for value in row) + "</tr>")
        stream.write("</table>")
    with zipfile.ZipFile(source / "data.docx", "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr(
            "[Content_Types].xml",
            f'<Types xmlns="{CONTENT}">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Override PartName="/word/document.xml" '
            'ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'
            "</Types>",
        )
        archive.writestr(
            "_rels/.rels",
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Id="rId1" '
            'Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" '
            'Target="word/document.xml"/></Relationships>',
        )
        cells = [
            "<w:tr>" + "".join(
                f"<w:tc><w:p><w:r><w:t>{html.escape(value)}</w:t></w:r></w:p></w:tc>"
                for value in row
            ) + "</w:tr>" for row in rows
        ]
        archive.writestr(
            "word/document.xml",
            f'<w:document xmlns:w="{WORD}"><w:body><w:tbl>'
            + "".join(cells) + "</w:tbl><w:sectPr/></w:body></w:document>",
        )


class Case:
    def __init__(self, cli, root):
        self.cli = cli
        self.root = root
        root.mkdir()
        self.env = {name: os.environ[name] for name in ("PATH", "SYSTEMROOT", "WINDIR") if name in os.environ}
        home = root / "home"
        home.mkdir()
        self.env.update({
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home),
            "XDG_DATA_HOME": str(home),
            "XDG_STATE_HOME": str(home),
            "CLAIRMAP_DATA_DIR": str(root / "data"),
            "CLAIRMAP_KEY_DIR": str(root / "keys"),
            "TMPDIR": str(root),
            "TEMP": str(root),
            "TMP": str(root),
        })
        self.run("init")

    def run(self, *args, body=None, as_json=True, measure=False):
        command = [self.cli, *args, "--quiet"]
        if as_json:
            command.append("--json")
        if measure and Path("/usr/bin/time").is_file():
            command = ["/usr/bin/time", "-o", str(self.root / "peak"), "-f", "%M", *command]
        result = subprocess.run(
            command, cwd=self.root, env=self.env, input=body, capture_output=True, timeout=270,
        )
        assert result.returncode == 0, f"{args[:2]} 退出码 {result.returncode}"
        if not as_json:
            return result.stdout.decode()
        response = json.loads(result.stdout)
        assert response["ok"], f"{args[:2]} 没有成功"
        return response["data"]

    def ingest(self, src, *, note=False, cap=False):
        if note:
            receipt = self.run("note", "add", "--text", "-", "--no-parse", body=src.read_bytes())
        else:
            batch = self.run("import", str(src), "--no-parse")
            assert batch["counts"]["imported"] == 1
            receipt = batch["items"][0]
        doc = receipt["document_id"]
        start = time.monotonic()
        parse = self.run("parse", "run", "--no-ocr", measure=cap)
        assert parse["done"] == 1 and parse["failed"] == 0, (
            f"{self.root.name}: 真实 worker 未成功解析，"
            f"完成 {parse['done']}，失败 {parse['failed']}，分类 {parse['failures']}"
        )
        if cap:
            peak = self.root / "peak"
            print(f"{self.root.name} {time.monotonic() - start:.2f}s "
                  f"峰值 RSS KiB={peak.read_text().strip() if peak.exists() else '未测'}")
        cover = self.run("pipeline", "status")
        assert cover["caught_up"] and not any(
            cover.get(key) for key in ("unfinished", "unpublished", "not_read", "partly_read")
        ), "风险流水线未完整完成"
        return doc

    def answers(self, doc, *, locate):
        mentions = self.run("mention", "list", "--doc", doc, "--limit", "1000")["items"]
        relations = self.run("relation", "list", "--doc", doc, "--limit", "1000")["items"]
        findings = self.run("finding", "list", "--doc", doc, "--limit", "1000")["items"]
        detail = self.run("doc", "show", doc, "--content")
        blocks = {block["id"]: block for block in detail["content"]["blocks"]}
        if locate:
            for item in (item for item in mentions if item["type"] == "credential"):
                found = self.run("doc", "locate", doc, "--mention", item["id"])
                assert found["state"] == "exact", "口令不能点回原格"
                location = found["location"]
                assert location["block_id"] == item["block_id"]
                assert location["generation"] == detail["content"]["generation"]
                assert blocks[item["block_id"]]["kind"]["type"] == "table_cell"
        signatures = []
        for item in findings:
            finding = self.run("finding", "show", item["id"])
            signatures.append((
                item["type"], item["subkind"], item["subject"].get("label", ""),
                tuple(sorted((entry["reference"]["role"], entry["label"]) for entry in finding["impact"])),
            ))
        return (
            sorted((item["type"], item["raw"]) for item in mentions),
            sorted((item["type"], item["from"]["label"], item["to"]["label"]) for item in relations),
            sorted(signatures),
        )


def rows_of(input_file):
    lines = [line for line in input_file.read_text().splitlines() if line.startswith("|")]
    return [[cell.strip() for cell in line[1:-1].split("|")] for line in [lines[0], *lines[2:]]]


def comparison(cli, root):
    for fixture, formats in [
        ("ledger.md", ("csv", "md", "docx", "html", "note")),
        ("vertical.md", ("csv", "md", "note")),
        ("vertical-typed.md", ("csv", "md", "note")),
    ]:
        md = FIXTURES / fixture
        source = root / md.stem
        source.mkdir()
        write_controls(source, rows_of(md))
        reference = None
        for fmt in formats:
            case = Case(cli, source / fmt)
            doc = case.ingest(md if fmt in ("md", "note") else source / f"data.{fmt}", note=fmt == "note")
            values = case.answers(doc, locate=True)
            print(f"{md.stem}/{fmt} 提及、关系、风险 {tuple(map(len, values))}", flush=True)
            if reference is None:
                reference = values
                if md.stem == "ledger":
                    assert tuple(map(len, values)) == (6, 4, 2)
                if md.stem == "vertical-typed":
                    assert len(values[0]) == 2 and len(values[1]) == 1
            else:
                assert values == reference, f"{md.stem}/{fmt} 和 CSV 的值或数量不同"
    case = Case(cli, root / "glossary")
    doc = case.ingest(FIXTURES / "glossary.md")
    assert not any(kind == "credential" for kind, _ in case.answers(doc, locate=False)[0])


def warnings_and_size(cli, root):
    heading = "甲 | 乙 | 丙 | 丁 | 戊 | 己\n- | - | - | - | - | -\n"
    row = "甲 | 乙 | 丙 | 丁 | 戊 | 己\n"
    body = "| 账号 | 密码 | 主机 |\n| - | - | - |\n| svc_inventory | Invent!ory6kJ9 | ops-vault-01 |"
    # 表外的一条旧认法用于确认整份回退仍参与发布，而非只检查解析状态。
    assignment = "password = Invent!ory6kJ9\n\n"
    for name, text, expected in [
        ("ragged", "甲 | 乙\n- | - | -\n\n" + body +
         "\n| extra | values | should | stay |\n| svc_dispatch | Dispat#ch7mT2 | edge-store-02 |", None),
        ("small", assignment + heading + row * 3000, None),
        ("oversized", assignment + heading + row * 4000, "block_limit"),
        ("long-line", assignment + "甲 | 乙\n- | -\n| 左 | " + "字" * 50000 + " |", None),
    ]:
        src = root / f"{name}.md"
        src.write_text(text, encoding="utf-8")
        case = Case(cli, root / name)
        doc = case.ingest(src, cap=True)
        detail = case.run("doc", "show", doc, "--content")
        parse = detail["parse"]
        assert parse["omitted_blocks"] == parse["omitted_bytes"] == 0
        assert "truncated" not in parse.get("quality", [])
        notice = parse.get("markdown_tables", {})
        assert notice.get("fallback") == expected
        if name == "ragged":
            assert notice["skipped_lines"] == [2, 7] and notice["skipped_line_count"] == 2
            assert "行号 2、7" in case.run("doc", "show", doc, as_json=False)
            assert tuple(map(len, case.answers(doc, locate=True))) == (6, 4, 2)
        if name == "oversized":
            assert all(block["kind"]["type"] == "paragraph" for block in detail["content"]["blocks"])
            assert "另存成 CSV" in case.run("doc", "show", doc, as_json=False)
            assert any(kind == "plaintext_credential" for kind, _, _, _ in case.answers(doc, locate=False)[2])
        if name in ("small", "long-line"):
            assert any(block["kind"]["type"] == "table_cell" for block in detail["content"]["blocks"])


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--cli", type=Path, required=True)
    args.add_argument("--worker", type=Path, required=True)
    args.add_argument("--scratch", type=Path, required=True)
    args.add_argument("--size", action="store_true")
    options = args.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir=options.scratch.resolve()) as directory:
        root = Path(directory)
        runtime = root / "runtime"
        runtime.mkdir()
        cli = root / options.cli.name
        shutil.copy2(options.cli, cli)
        shutil.copy2(options.worker, runtime / options.worker.name)
        if options.size:
            warnings_and_size(str(cli), root)
        else:
            comparison(str(cli), root)


if __name__ == "__main__":
    main()
