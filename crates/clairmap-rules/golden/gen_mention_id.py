#!/usr/bin/env python3
"""生成 `mention-id-v1.jsonl`：提及 ID 与文档标签 ID 的黄金样例。

独立于 Rust 实现，只按 ontology.md 第 3 节的公式算（Python 标准库的 hashlib）：

    提及 ID = "men_" + hex(SHA-256(块 ID ‖ start ‖ end ‖ 附加区间… ‖ 抽取器@版本 ‖ 类型代码))[0..32]
    标签 ID = "dtg_" + hex(SHA-256(文档 ID ‖ 来源 ‖ 规则 ‖ 标签))[0..32]

字段之间是字节 0x00，整数的十进制文本，附加区间是每一项的「块 ID ‖ start ‖ end」按顺序接在主区间之后。

用法：`python3 gen_mention_id.py > mention-id-v1.jsonl`（在本目录下）。
样例里的值都是虚构的：块 ID 的形态与核心生成的一样（`blk_` 加 32 位十六进制）。
"""
import hashlib
import json

SEP = b"\x00"
ENGINE = "clairmap.rules"

TYPE_CODES = [
    "ip", "cidr", "domain", "url", "mac", "email", "phone", "id_card", "bank_card", "uscc",
    "account", "credential", "private_key", "access_key", "connection_string", "password_hash",
    "certificate", "host", "business_system", "person", "organization", "department", "service",
    "web_path", "asn", "wifi", "network_zone", "mobile_app", "mini_program", "official_account",
    "app_id", "chat_group", "device_serial", "remote_access_id", "mobile_device_id", "facility",
    "product", "database", "file_share", "file_path", "code_repo", "container_image", "file_hash",
    "data_asset", "cloud_account", "cloud_resource", "object_bucket", "k8s_cluster", "user_group",
    "ad_domain", "public_key", "webhook", "id_document", "social_account", "member_no",
    "vehicle_id", "address", "financial_account", "vulnerability", "reported_issue",
    "threat_entity", "filing_number",
]


def mention_id(block_id, start, end, parts, extractor, version, type_code):
    h = hashlib.sha256()
    h.update(block_id.encode("utf-8"))
    h.update(SEP)
    h.update(str(start).encode())
    h.update(SEP)
    h.update(str(end).encode())
    for part_block, part_start, part_end in parts:
        h.update(SEP)
        h.update(part_block.encode("utf-8"))
        h.update(SEP)
        h.update(str(part_start).encode())
        h.update(SEP)
        h.update(str(part_end).encode())
    h.update(SEP)
    h.update(f"{extractor}@{version}".encode("utf-8"))
    h.update(SEP)
    h.update(type_code.encode("utf-8"))
    return "men_" + h.hexdigest()[:32]


def doc_tag_id(document_id, source, rule, tag):
    h = hashlib.sha256()
    h.update(document_id.encode("utf-8"))
    h.update(SEP)
    h.update(source.encode("utf-8"))
    h.update(SEP)
    h.update(rule.encode("utf-8"))
    h.update(SEP)
    h.update(tag.encode("utf-8"))
    return "dtg_" + h.hexdigest()[:32]


def span(start, end):
    return {"start": start, "end": end}


def part(block_id, start, end):
    return {"block_id": block_id, "span": span(start, end)}


def case(block_id, start, end, parts, type_code, extractor=None, note=None):
    entry = {
        "block_id": block_id,
        "span": span(start, end),
        "parts": parts,
        "type": type_code,
    }
    if extractor is not None:
        entry["extractor"] = extractor
    if note is not None:
        entry["note"] = note
    extractor_id, version = (extractor or f"{ENGINE}@1").split("@", 1)
    entry["id"] = mention_id(block_id, start, end, [(p["block_id"], p["span"]["start"], p["span"]["end"]) for p in parts], extractor_id, version, type_code)
    return entry


def tag_case(document_id, source, rule, tag_value, note=None):
    entry = {"document_id": document_id, "source": source, "rule": rule, "tag": tag_value}
    if note is not None:
        entry["note"] = note
    entry["id"] = doc_tag_id(document_id, source, rule, tag_value)
    return entry


def main():
    lines = [
        {
            "format": "clairmap-mention-id",
            "version": 1,
            "engine": ENGINE,
            "engine_version": 1,
            "note": "每行一个样例：默认抽取器是 clairmap.rules@1，写了 extractor 的用它；有 document_id 的是文档标签 ID。",
        }
    ]
    blk_a = "blk_0123456789abcdef0123456789abcdef"
    blk_b = "blk_fedcba9876543210fedcba9876543210"
    # 没有附加区间。
    lines.append(case(blk_a, 5, 16, [], "ip", note="没有附加区间"))
    # 同区间不同类型。
    lines.append(case(blk_a, 5, 16, [], "cidr", note="同区间不同类型"))
    lines.append(case(blk_a, 5, 16, [], "domain", note="同区间不同类型"))
    # 同块同类型不同区间。
    lines.append(case(blk_a, 6, 16, [], "ip", note="起点不同"))
    lines.append(case(blk_a, 5, 15, [], "ip", note="终点不同"))
    # 一个附加区间。
    lines.append(case(blk_a, 5, 16, [part(blk_b, 0, 9)], "service", note="一个附加区间（跨块）"))
    # 多个附加区间。
    lines.append(case(blk_a, 5, 16, [part(blk_b, 0, 9), part("blk_00000000000000000000000000000000", 100, 104)], "url", note="两个附加区间"))
    lines.append(case(blk_a, 5, 16, [part(blk_b, 0, 9), part("blk_00000000000000000000000000000000", 100, 104), part(blk_a, 20, 22)], "connection_string", note="三个附加区间，其中一个与主区间同块"))
    # 附加区间的顺序参与哈希。
    lines.append(case(blk_a, 5, 16, [part("blk_00000000000000000000000000000000", 100, 104), part(blk_b, 0, 9)], "url", note="同两个附加区间，顺序相反"))
    # 附加区间与主区间相同时。
    lines.append(case(blk_a, 5, 16, [part(blk_a, 5, 16)], "ip", note="附加区间等于主区间"))
    # 边界：空区间、u32 上界、空块 ID、空的附加块 ID。
    lines.append(case(blk_a, 0, 0, [], "ip", note="空区间"))
    lines.append(case(blk_a, 4294967295, 4294967295, [], "ip", note="u32 上界"))
    lines.append(case(blk_a, 0, 4294967295, [], "credential", note="终点是 u32 上界"))
    lines.append(case("", 0, 1, [], "email", note="空的块 ID"))
    lines.append(case("", 0, 0, [], "email", note="空的块 ID 与空区间"))
    lines.append(case(blk_a, 1, 2, [part("", 0, 1)], "url", note="附加区间的块 ID 为空"))
    lines.append(case(blk_a, 1, 2, [part(blk_b, 0, 0)], "url", note="附加区间是空区间"))
    # 非 ASCII 的块 ID 按 UTF-8 字节进哈希。
    lines.append(case("块-一", 1, 4, [], "email", note="非 ASCII 的块 ID"))
    lines.append(case(blk_a, 1, 4, [part("附加块", 0, 3)], "url", note="非 ASCII 的附加块 ID"))
    # 值不进哈希：同区间同类型的两个不同值得到同一个 ID（这里只能给一个，说明在 note 里）。
    lines.append(case(blk_a, 0, 9, [], "access_key", note="原文不参与：同区间同类型的任意值 ID 相同"))
    # 指定抽取器与版本。
    lines.append(case(blk_a, 5, 16, [], "ip", extractor="clairmap.plugin.demo@3", note="插件抽取器"))
    lines.append(case(blk_a, 5, 16, [], "ip", extractor="clairmap.rules@2", note="引擎版本 2"))
    lines.append(case(blk_a, 5, 16, [], "ip", extractor=" Clairmap.rules @1", note="抽取器 ID 原样进哈希（这里的空格是样例，不是合法 ID）"))
    # 全部类型代码。
    for code in TYPE_CODES:
        lines.append(case(blk_b, 3, 11, [part(blk_a, 0, 2)], code, note="类型代码"))

    # 文档标签 ID。
    doc = "doc_0123456789abcdef0123456789abcdef"
    lines.append(tag_case(doc, "rule", "example.custom/tag", "pii", note="文档标签"))
    lines.append(tag_case(doc, "yara", "example.custom/rule", "malware", note="YARA 来源"))
    lines.append(tag_case(doc, "external_ref", "", "external_ref:hyperlink", note="外部引用的标签没有规则"))
    lines.append(tag_case("", "rule", "", "", note="全空的标签"))
    lines.append(tag_case("文档", "rule", "example.标签/规则", "标签", note="非 ASCII"))
    lines.append(tag_case(doc, "rule", "example.custom/tag", "pii", note="与上面相同的标签：ID 相同"))
    assert len(TYPE_CODES) == 62, len(TYPE_CODES)
    for entry in lines:
        print(json.dumps(entry, ensure_ascii=False, separators=(",", ":")))


if __name__ == "__main__":
    main()
