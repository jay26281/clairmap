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
from urllib.parse import urlsplit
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

    def risk_cells(self, doc, expected, *, paragraph=False):
        """从风险的口令证据点回已知的格，核对行列及原文行。"""
        detail = self.run("doc", "show", doc, "--content")
        blocks = {block["id"]: block for block in detail["content"]["blocks"]}
        mentions = {
            item["id"]: item
            for item in self.run("mention", "list", "--doc", doc, "--limit", "1000")["items"]
            if item["type"] == "credential"
        }
        assert len(mentions) == len(expected), "口令提及次数不符"
        assert {item["raw"] for item in mentions.values()} == set(expected), "缺少预期口令提及"
        visited = set()
        for item in self.run("finding", "list", "--doc", doc, "--limit", "1000")["items"]:
            if item["type"] != "plaintext_credential":
                continue
            finding = self.run("finding", "show", item["id"])
            for evidence in finding["evidence"]:
                ident = evidence["reference"].get("mention_id")
                mention = mentions.get(ident)
                if not mention:
                    continue
                value = mention["raw"]
                found = self.run("doc", "locate", doc, "--mention", ident)
                assert found["state"] == "exact", "风险证据不能点回原格"
                location = found["location"]
                assert location["generation"] == detail["content"]["generation"]
                assert location["block_id"] == mention["block_id"]
                block = blocks[location["block_id"]]
                row, column, line = expected[value]
                if paragraph:
                    assert block["kind"]["type"] == "paragraph"
                else:
                    assert block["kind"]["type"] == "table_cell"
                    assert (block["kind"]["row"], block["kind"]["column"]) == (row, column)
                if line is not None:
                    assert block["locator"]["line_start"] == line
                span = mention["span"]
                assert any(span in window["ranges"] for window in found["windows"])
                assert block["text"].encode()[span["start"]:span["end"]] == value.encode()
                visited.add(ident)
        assert visited == set(mentions), "没有找到全部预期提及的明文口令风险证据"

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
            if md.stem == "vertical":
                detail = case.run("doc", "show", doc, "--content")
                assert sum(b["kind"]["type"] == "table_cell" for b in detail["content"]["blocks"]) == 6
            if md.stem == "ledger":
                row_cells = rows_of(md)
                if fmt in ("md", "note"):
                    source_lines = (6, 7)
                else:
                    source_lines = (None, None)
                case.risk_cells(doc, {row_cells[row][1]: (row, 1, line)
                                      for row, line in zip((1, 2), source_lines)})
            elif md.stem == "vertical-typed":
                case.risk_cells(doc, {rows_of(md)[1][1]: (1, 1, 3 if fmt != "csv" else None)})
            if reference is None:
                reference = values
                expected_counts = {"ledger": (6, 4, 2), "vertical": (0, 0, 0),
                                   "vertical-typed": (2, 1, 1)}
                assert tuple(map(len, values)) == expected_counts[md.stem]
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
        if name in ("small", "oversized", "long-line"):
            case.risk_cells(doc, {assignment.split("=", 1)[1].strip(): (None, None, 1)},
                            paragraph=True)
        if name == "small":
            assert parse["blocks"] == 18_008
        if name == "long-line":
            cells = [block["text"] for block in detail["content"]["blocks"] if block["kind"]["type"] == "table_cell"]
            assert cells == ["甲", "乙", "左", "字" * 50_000]


def review_case(cli, root, name):
    def fixture(body):
        src = root / f"{name}.md"
        src.write_text(body, encoding="utf-8")
        case = Case(cli, root / name)
        return case, case.ingest(src)

    if name == "r1":
        body = ("分类 | 内容\n- | -\n"
                "入口 | [控制台](<https://ops:Vk8)Rn27x@host.test/>)\n"
                "入口 | [VPN](https://gw.test/)password=Kb7mQ92x;\n"
                "入口 | [飞书](https://relay.test/get?app_secret=Dk7mP9s2Va3qT4r8Bw5nH6z1Yu2cX7f9)\n"
                "图片 | //cdn/p-old 和 ![//cdn/p](//cdn/p)\n")
        case, doc = fixture(body)
        detail = case.run("doc", "show", doc, "--content")
        assert detail["parse"]["markdown_tables"]["fallback"] == "table_has_links"
        assert [block["text"] for block in detail["content"]["blocks"]] == [body]
        assert all(block["kind"]["type"] == "paragraph" for block in detail["content"]["blocks"])
        assert "这份资料的表格里有链接，所以整份按文字读，表里的账号口令可能认不出来；要认得全，把链接去掉，或者另存成 csv、Excel 再导入。" in case.run("doc", "show", doc, as_json=False)
        mentions, _, _ = case.answers(doc, locate=False)
        expected = {"Vk8)Rn27x", "Kb7mQ92x", "Dk7mP9s2Va3qT4r8Bw5nH6z1Yu2cX7f9"}
        assert {value for kind, value in mentions if kind == "credential"} == expected
    elif name == "r2":
        body = ("账号 | 密码\n- | -\nsvc_prior | prior-noted\n\n"
                '账号 | [密码](https://docs.test/field "字段说明")\n- | -\n'
                "[svc_inv][name] | [Bk7R5z8m](https://docs.test/p)\n\n"
                "[name]: https://docs.test/u\n")
        case, doc = fixture(body)
        detail = case.run("doc", "show", doc, "--content")
        assert detail["parse"]["markdown_tables"]["fallback"] == "table_has_links"
        assert [block["text"] for block in detail["content"]["blocks"]] == [
            section + "\n" for section in body.rstrip("\n").split("\n\n")]
        assert all(block["kind"]["type"] == "paragraph" for block in detail["content"]["blocks"])
    elif name == "r3":
        for i, blank in enumerate(("", "  ")):
            name = f"r3-{i}"
            case, doc = fixture(f"- > 说明\n{blank}\n    ~~~\n  A | B\n  - | -\n  x | y\n  ~~~\n\n"
                                "username | password\n- | -\nsvc_a | Bx9Uv3xK\n")
            blocks = case.run("doc", "show", doc, "--content")["content"]["blocks"]
            assert [b["locator"]["line_start"] for b in blocks if b["kind"]["type"] == "table"] == [9]
            assert [b["text"] for b in blocks if b["kind"]["type"] == "table_cell"] == [
                "username", "password", "svc_a", "Bx9Uv3xK"]
            case.risk_cells(doc, {"Bx9Uv3xK": (1, 1, 11)})
    elif name == "r4":
        case, doc = fixture("账号 | 密码\n- | -\nsvc_inv | Bk7R5z8m\n\n" + "|" * 20002 + "\n- | -\n")
        detail = case.run("doc", "show", doc, "--content")
        assert not detail["parse"].get("markdown_tables"), "空表头误触发回退"
        assert sum(b["kind"]["type"] == "table" for b in detail["content"]["blocks"]) == 1
        case.risk_cells(doc, {"Bk7R5z8m": (1, 1, 3)})
    print(name, "通过", flush=True)


def review_cases(cli, root):
    for name in ("r1", "r2", "r3", "r4"):
        review_case(cli, root, name)

    src = root / "bare-addresses.md"
    src.write_text("账号 | 密码 | 地址 | 说明\n- | - | - | -\n"
                   "svc_a | Ab[12]xz | http://192.0.2.5:8080 | [可选]\n"
                   "svc_b | N9a]b8Zx | <http://192.0.2.6:8080> | [mysql] <键>\n", encoding="utf-8")
    case = Case(cli, root / "bare-addresses")
    doc = case.ingest(src)
    case.risk_cells(doc, {"Ab[12]xz": (1, 1, 3), "N9a]b8Zx": (2, 1, 4)})
    detail = case.run("doc", "show", doc, "--content")
    assert not detail["parse"].get("markdown_tables")
    blocks = {block["id"]: block for block in detail["content"]["blocks"]}
    mentions = case.run("mention", "list", "--doc", doc)["items"]
    _, relations, _ = case.answers(doc, locate=False)
    for row, (account, secret, address) in enumerate((
        ("svc_a", "Ab[12]xz", "http://192.0.2.5:8080"),
        ("svc_b", "N9a]b8Zx", "http://192.0.2.6:8080"),
    ), start=1):
        endpoint = urlsplit(address)
        for col, (kind, value) in enumerate((("account", account), ("credential", secret), ("url", address))):
            mention, = [item for item in mentions if (item["type"], item["raw"]) == (kind, value)]
            cell = blocks[mention["block_id"]]["kind"]
            assert (cell["type"], cell["row"], cell["column"]) == ("table_cell", row, col)
            if kind == "account":
                assert mention["normalized"] == f"{account}@{endpoint.hostname}:{endpoint.port}/tcp"
        assert ("uses_credential", account, secret) in relations
        assert any(kind == "served_by" and left == address for kind, left, _ in relations)

    for num, definition in enumerate(("[控制台]: /portal", "> [控制台]: /portal")):
        src = root / f"reference-{num}.md"
        src.write_text(f"A | B\n- | -\na | [控制台]\n\n{definition}", encoding="utf-8")
        case = Case(cli, root / f"reference-{num}")
        doc = case.ingest(src)
        detail = case.run("doc", "show", doc, "--content")
        assert detail["parse"]["markdown_tables"]["fallback"] == "table_has_links"
        assert all(block["kind"]["type"] == "paragraph" for block in detail["content"]["blocks"])
        assert (
            "这份资料的表格里有链接，所以整份按文字读，表里的账号口令可能认不出来；"
            "要认得全，把链接去掉，或者另存成 csv、Excel 再导入。"
        ) in case.run("doc", "show", doc, as_json=False)

    src = root / "url-userinfo.md"
    urls = ("https://ops:Vk8&sol;Rn27x@host.test/", "https://ops:Qm9&sol;Ly82z@host.test/")
    src.write_text(f"分类 | 地址\n- | -\n甲 | {urls[0]}\n乙 | <{urls[1]}>\n", encoding="utf-8")
    case = Case(cli, root / "url-userinfo")
    doc = case.ingest(src)
    case.risk_cells(doc, {"Vk8&sol;Rn27x": (1, 1, 3), "Qm9&sol;Ly82z": (2, 1, 4)})
    mentions = case.run("mention", "list", "--doc", doc)["items"]
    assert sorted(m["raw"] for m in mentions if m["type"] == "url") == sorted(urls)

    src = root / "text-context.md"
    src.write_text("设备 | SNMP\n- | -\ncore | ro=Lantern-RW-9558\n", encoding="utf-8")
    case = Case(cli, root / "text-context")
    doc = case.ingest(src)
    detail = case.run("doc", "show", doc, "--content")
    mentions = case.run("mention", "list", "--doc", doc)["items"]
    assert sum(m["type"] == "credential" and m["raw"] == "Lantern-RW-9558" for m in mentions) == 1
    assert detail["parse"]["markdown_tables"]["fallback"] == "table_needs_text_context"
    assert all(block["kind"]["type"] == "paragraph" for block in detail["content"]["blocks"])
    assert (
        "这份资料的表格里有密钥或摘要，暂时整份按文字读，表里的账号口令可能认不出来；"
        "另存成 csv、Excel 再导入认得更全。"
    ) in case.run("doc", "show", doc, as_json=False)

    src = root / "wide.md"
    last_password = "Fixture" + "Wide9Xx"
    src.write_text("| start |" + " |" * 20000 + f" password={last_password} |\n"
                   + "| - |" + " - |" * 20000 + " - |\n", encoding="utf-8")
    case = Case(cli, root / "wide")
    doc = case.ingest(src)
    detail = case.run("doc", "show", doc, "--content")
    assert detail["parse"]["markdown_tables"]["fallback"] == "column_limit"
    assert detail["parse"]["markdown_tables"].get("skipped_line_count", 0) == 0
    assert "超宽" in case.run("doc", "show", doc, as_json=False)
    assert detail["parse"]["omitted_blocks"] == detail["parse"]["omitted_bytes"] == 0
    case.risk_cells(doc, {last_password: (None, None, 1)}, paragraph=True)
    print("链接和超宽末列的风险均已核对", flush=True)


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--cli", type=Path, required=True)
    args.add_argument("--worker", type=Path, required=True)
    args.add_argument("--scratch", type=Path, required=True)
    args.add_argument("--size", action="store_true")
    args.add_argument("--review", action="store_true")
    args.add_argument("--review-case", choices=("r1", "r2", "r3", "r4"))
    options = args.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir=options.scratch.resolve()) as directory:
        root = Path(directory)
        runtime = root / "runtime"
        runtime.mkdir()
        cli = root / options.cli.name
        shutil.copy2(options.cli, cli)
        shutil.copy2(options.worker, runtime / options.worker.name)
        if options.review_case:
            review_case(str(cli), root, options.review_case)
        elif options.review:
            review_cases(str(cli), root)
        elif options.size:
            warnings_and_size(str(cli), root)
        else:
            comparison(str(cli), root)


if __name__ == "__main__":
    main()
