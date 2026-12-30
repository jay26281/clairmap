"""测试数据约定（与 testdata/README.md 保持一致）。

这里是 manifest 字段、特征 / 风险 / 实体类型代码、测试标记、虚构单位与虚构数据规则的唯一来源；
validate / coverage / selftest / manifest 都从这里读取。testdata/README.md 修改后只需同步本文件。

可选覆盖：同目录 conventions.json（或环境变量 FMTKIT_CONVENTIONS 指向的文件），JSON 对象中出现的
键整体替换 DEFAULTS 中的同名键。一般不需要。
"""
from __future__ import annotations

import json
import os
from pathlib import Path

# ---------------------------------------------------------------------------
# 测试标记（README 第 2 条）："【测试样本·虚拟数据】" 或 `TEST SAMPLE - FICTIONAL DATA`
# ---------------------------------------------------------------------------
TEST_MARK_CN = "【测试样本·虚拟数据】"
TEST_MARK_EN = "TEST SAMPLE - FICTIONAL DATA"
# 写入器默认使用英文标记（纯 ASCII，任何编码、证书字段、二进制格式都能原样容纳）；
# 能容纳中文的位置用 TEST_MARKER_LINE（两种标记都有）。
TEST_MARKER = TEST_MARK_EN
TEST_MARKER_LINE = TEST_MARK_CN + " " + TEST_MARK_EN

# ---------------------------------------------------------------------------
# 12 个行业与虚构单位（README"虚构单位"表）。domain 是建议的单位域名（<简称拼音>.example）。
# ---------------------------------------------------------------------------
INDUSTRIES: dict = {
    "finance-bank": dict(full_name="澜川商业银行股份有限公司", short_name="澜川银行",
                         english_name="Lanchuan Commercial Bank Co., Ltd.", domain="lanchuan-bank.example"),
    "energy": dict(full_name="坤舆能源集团有限公司", short_name="坤舆能源",
                   english_name="Kunyu Energy Group Co., Ltd.", domain="kunyu-energy.example"),
    "insurance": dict(full_name="恒岳人寿保险股份有限公司", short_name="恒岳人寿",
                      english_name="Hengyue Life Insurance Co., Ltd.", domain="hengyue-life.example"),
    "securities": dict(full_name="澄观证券股份有限公司", short_name="澄观证券",
                       english_name="Chengguan Securities Co., Ltd.", domain="chengguan-sec.example"),
    "government": dict(full_name="临澜市政务服务和数据管理局", short_name="临澜数管局",
                       english_name="Linlan Municipal Bureau of Government Services and Data Management",
                       domain="linlan-data.example"),
    "manufacturing": dict(full_name="衡钧智能装备股份有限公司", short_name="衡钧装备",
                          english_name="Hengjun Intelligent Equipment Co., Ltd.", domain="hengjun-equip.example"),
    "internet": dict(full_name="芃屿网络科技有限公司", short_name="芃屿科技",
                     english_name="Pengyu Network Technology Co., Ltd.", domain="pengyu-tech.example"),
    "media": dict(full_name="泱声广电传媒集团有限公司", short_name="泱声传媒",
                  english_name="Yangsheng Broadcasting & Media Group Co., Ltd.", domain="yangsheng-media.example"),
    "civil-aviation": dict(full_name="穹翼航空股份有限公司", short_name="穹翼航空",
                           english_name="Qiongyi Airlines Co., Ltd.", domain="qiongyi-air.example"),
    "education": dict(full_name="临澜理工大学", short_name="临澜理工",
                      english_name="Linlan University of Technology", domain="linlan-ut.example"),
    "healthcare": dict(full_name="临澜市中心医院", short_name="临澜中心医院",
                       english_name="Linlan Central Hospital", domain="linlan-hospital.example"),
    "telecom": dict(full_name="九域通信股份有限公司", short_name="九域通信",
                    english_name="Jiuyu Telecom Co., Ltd.", domain="jiuyu-telecom.example"),
}

# ---------------------------------------------------------------------------
# 代码表（README manifest 一节）
# ---------------------------------------------------------------------------
FEATURES: dict = {
    "hidden_sheet": "隐藏工作表",
    "very_hidden_sheet": "深度隐藏工作表",
    "hidden_row": "隐藏行",
    "hidden_column": "隐藏列",
    "hidden_slide": "隐藏幻灯片",
    "hidden_text": "隐藏文字",
    "comment": "批注",
    "revision": "修订痕迹",
    "speaker_notes": "演讲者备注",
    "doc_properties": "文档属性含信息",
    "macro_flag": "宏工程存在",
    "merged_cells": "合并单元格",
    "multi_row_header": "多行表头",
    "embedded_image_ocr": "内嵌图片含文字",
    "image_only_pdf": "无文本层的 PDF 页",
    "password_required": "需要密码才能打开",
    "extension_mismatch": "扩展名与实际格式不符",
    "nested_archive": "压缩包嵌套",
    "gbk_filename": "压缩包内 GBK 文件名",
    "non_utf8_encoding": "GBK / GB18030 / UTF-16 编码",
    "key_path_config": "配置键路径含敏感键",
    "attachment": "邮件附件",
    "external_template": "远程模板引用",
    "external_image": "外链图片",
    "unc_path": "UNC 路径",
    "pdf_uri_action": "PDF 链接动作",
    "pdf_launch_action": "PDF 启动动作",
    "large_table": "大表格（≥ 500 行）",
}

RISKS: dict = {
    "plaintext_credential": "明文凭据暴露",
    "password_reuse": "口令复用",
    "privileged_account_exposure": "高权限账号暴露",
    "default_or_weak_password": "默认 / 弱口令",
    "bulk_pii_exposure": "大量个人信息暴露",
    "sensitive_hidden_content": "隐藏内容含敏感信息",
    "external_reference_honeytoken": "外链 / 蜜标",
}

# ---------------------------------------------------------------------------
# planted[].type：docs/specs/ontology.md 2.2 的 62 个实体类型
# ---------------------------------------------------------------------------
# 原有 22 个核心类型（内容与顺序不变）。
CORE_ENTITY_TYPES: tuple = (
    "ip", "domain", "url", "email", "phone", "id_card", "bank_card", "uscc", "account",
    "credential", "private_key", "access_key", "connection_string", "password_hash",
    "certificate", "mac", "cidr", "host", "business_system", "person", "organization", "department",
)

# 兼容名：行业脚本与 generators/_lib/quota.py 用它做"每类 ≥ 3 个"的覆盖检查，只针对 22 个核心类型。
# 新增的 40 个类型不在这个检查里，按 PROFILE_ENTITY_TYPES 的行业画像覆盖（见 testdata/README.md"覆盖要求"）。
ENTITY_TYPES: tuple = CORE_ENTITY_TYPES

# 全部 62 个实体类型，顺序与 docs/specs/ontology.md 2.2 各表的行序一致（按大类分表）。
# `cargo xtask ontology` 检查本元组与 clairmap-contracts 的 EntityType 的代码集合和顺序一致；
# 因此写法固定：下面的赋值语句占一行开头，其后只有双引号字符串（每行若干个），以单独一行右括号结束，元组内不写注释。
# 大类依次为：网络与 Web 资产、移动与互联网应用、主机设备与场所、系统与软件、云与基础设施、身份与权限、
# 凭据与密钥、组织与人员、个人身份信息、金融、漏洞事件与合规。
ALL_ENTITY_TYPES: tuple = (
    "ip", "cidr", "domain", "url", "mac", "service", "web_path", "asn", "wifi", "network_zone",
    "mobile_app", "mini_program", "official_account", "app_id", "chat_group",
    "host", "device_serial", "remote_access_id", "mobile_device_id", "facility",
    "business_system", "product", "database", "file_share", "file_path", "code_repo",
    "container_image", "file_hash", "data_asset",
    "cloud_account", "cloud_resource", "object_bucket", "k8s_cluster",
    "account", "user_group", "ad_domain",
    "credential", "private_key", "public_key", "access_key", "connection_string", "password_hash",
    "certificate", "webhook",
    "person", "organization", "department", "uscc",
    "phone", "email", "id_card", "id_document", "social_account", "member_no", "vehicle_id",
    "address",
    "bank_card", "financial_account",
    "vulnerability", "reported_issue", "threat_entity", "filing_number",
)

# 类型落地阶段（ontology.md 2.2 的「阶段」列）：M1 为本阶段，M2 为下一阶段，M3+ 为之后。
ENTITY_PHASE: dict = {
    # 网络与 Web 资产
    "ip": "M1", "cidr": "M1", "domain": "M1", "url": "M1", "mac": "M1", "service": "M1",
    "web_path": "M1", "asn": "M3+", "wifi": "M3+", "network_zone": "M2",
    # 移动与互联网应用
    "mobile_app": "M1", "mini_program": "M1", "official_account": "M1", "app_id": "M1",
    "chat_group": "M2",
    # 主机、设备与场所
    "host": "M1", "device_serial": "M2", "remote_access_id": "M2", "mobile_device_id": "M2",
    "facility": "M3+",
    # 系统与软件
    "business_system": "M1", "product": "M2", "database": "M2", "file_share": "M2",
    "file_path": "M3+", "code_repo": "M2", "container_image": "M3+", "file_hash": "M3+",
    "data_asset": "M3+",
    # 云与基础设施
    "cloud_account": "M2", "cloud_resource": "M2", "object_bucket": "M2", "k8s_cluster": "M3+",
    # 身份与权限
    "account": "M1", "user_group": "M2", "ad_domain": "M2",
    # 凭据与密钥
    "credential": "M1", "private_key": "M1", "public_key": "M1", "access_key": "M1",
    "connection_string": "M1", "password_hash": "M1", "certificate": "M1", "webhook": "M2",
    # 组织与人员
    "person": "M1", "organization": "M1", "department": "M1", "uscc": "M1",
    # 个人身份信息
    "phone": "M1", "email": "M1", "id_card": "M1", "id_document": "M2", "social_account": "M1",
    "member_no": "M2", "vehicle_id": "M3+", "address": "M3+",
    # 金融
    "bank_card": "M1", "financial_account": "M2",
    # 漏洞、事件与合规
    "vulnerability": "M2", "reported_issue": "M2", "threat_entity": "M3+", "filing_number": "M1",
}

# M1 阶段新增的 9 个类型（22 个核心类型之外的 M1 类型）。
M1_NEW_TYPES: tuple = (
    "service", "web_path", "mobile_app", "mini_program", "official_account", "app_id", "filing_number",
    "public_key", "social_account",
)

# 行业画像应覆盖的新类型（依据 testdata_impact 与 types.json 的语境）。只用于覆盖报告与补充需求，
# validate 不据此报错：M1 新类型在画像相关的行业要求每类 ≥ 3 个，M2 类型只在画像声明的行业要求，
# M3+ 类型只要求规则单元样例、不要求行业语料覆盖。新类型的行业覆盖补齐前不计入验收。
_ALL_INDUSTRY_M1 = ("service", "web_path", "public_key", "filing_number")
_APP_FAMILY = ("mobile_app", "mini_program", "official_account", "app_id")
PROFILE_ENTITY_TYPES: dict = {
    # 手机银行 / 网银；ATM 终端；核心与信贷系统的网络分区、文件共享、代码仓库
    "finance-bank": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "network_zone", "product", "database", "file_share", "code_repo", "ad_domain", "user_group",
        "device_serial", "financial_account", "member_no", "vulnerability", "reported_issue"),
    # 巡检 App、生产控制区；RTU / PLC 序列号、厂商远程维护、两票单据
    "energy": _ALL_INDUSTRY_M1 + _APP_FAMILY + (
        "network_zone", "product", "database", "file_share", "ad_domain", "user_group", "device_serial",
        "remote_access_id", "member_no", "vulnerability", "reported_issue"),
    # 个险 App 与代理人微信；保单号、理赔号；医院直连
    "insurance": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "product", "database", "file_share", "code_repo", "financial_account", "member_no", "id_document",
        "chat_group", "vulnerability", "reported_issue"),
    # 券商 App、投顾微信；资金账号；行情与报盘网络分区
    "securities": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "network_zone", "product", "database", "file_share", "code_repo", "financial_account", "member_no",
        "cloud_account", "webhook", "vulnerability", "reported_issue"),
    # 一网通办 App 与小程序、政务云、钉钉群；证件、办件编号
    "government": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "network_zone", "product", "database", "file_share", "ad_domain", "user_group", "cloud_account",
        "cloud_resource", "chat_group", "member_no", "id_document", "vulnerability", "reported_issue"),
    # 产线网络分区、设备序列号、厂商远程维护；没有面向用户的 App 与公众号
    "manufacturing": _ALL_INDUSTRY_M1 + (
        "network_zone", "product", "database", "file_share", "device_serial", "remote_access_id",
        "member_no", "vulnerability", "reported_issue"),
    # 互联网产品：App、小程序、公众号、云资源、Webhook、群聊、移动终端标识
    "internet": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "product", "database", "code_repo", "cloud_account", "cloud_resource", "object_bucket", "webhook",
        "chat_group", "mobile_device_id", "user_group", "member_no", "vulnerability", "reported_issue"),
    # 融媒体 App、公众号与新媒体账号；CDN 与对象存储；直播推流
    "media": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "product", "database", "file_share", "cloud_account", "cloud_resource", "object_bucket", "webhook",
        "chat_group", "device_serial", "member_no", "vulnerability", "reported_issue"),
    # 航司 App 与值机小程序；旅客证件、PNR；终端设备
    "civil-aviation": _ALL_INDUSTRY_M1 + _APP_FAMILY + (
        "network_zone", "product", "database", "file_share", "id_document", "member_no", "device_serial",
        "mobile_device_id", "vulnerability", "reported_issue"),
    # 校园 App、小程序、招生公众号；学号；留学生证件；实验室服务器资产
    "education": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "product", "database", "file_share", "ad_domain", "user_group", "code_repo", "chat_group",
        "member_no", "id_document", "device_serial", "vulnerability", "reported_issue"),
    # 互联网医院 App、小程序、公众号；病历号；医疗设备序列号；厂商远程维护
    "healthcare": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "network_zone", "product", "database", "file_share", "user_group", "device_serial",
        "remote_access_id", "member_no", "id_document", "vulnerability", "reported_issue"),
    # 营业厅 App、小程序、公众号；IMEI / IMSI / ICCID；多厂商设备序列号；云与 Webhook
    "telecom": _ALL_INDUSTRY_M1 + _APP_FAMILY + ("social_account",) + (
        "network_zone", "product", "database", "file_share", "code_repo", "ad_domain", "user_group",
        "device_serial", "mobile_device_id", "cloud_account", "webhook", "chat_group", "member_no",
        "vulnerability", "reported_issue"),
}

# 命名空间前缀表（ontology.md 2.6，冻结、只追加）：规范值写作 `<前缀>:<标识>`，按类型分组。
_CLOUD_PROVIDERS = ("aws", "aliyun", "tencent", "huawei", "azure", "gcp", "volcengine", "baidu", "ctyun",
                    "ecloud", "wocloud", "ucloud")
NAMESPACE_PREFIXES: dict = {
    # 应用与开放平台标识；末尾五个是 SDK 前缀（"等"：表只追加）
    "app_id": ("android", "ios", "harmony", "quickapp", "wechat", "wecom", "alipay", "douyin", "baidu",
               "kuaishou", "qq", "dingtalk", "feishu", "jd", "meituan", "apple_team", "dcloud", "wxpay_mch",
               "alipay_pid", "unionpay_mch", "umeng", "jpush", "getui", "amap", "baidumap"),
    "social_account": ("qq", "wechat", "weibo", "douyin", "xiaohongshu", "bilibili", "telegram", "dingtalk",
                       "feishu"),
    "chat_group": ("qq", "wechat", "dingtalk", "feishu", "wecom", "telegram"),
    "remote_access_id": ("sunlogin", "todesk", "teamviewer", "anydesk", "rustdesk"),
    "cloud_account": _CLOUD_PROVIDERS,
    "cloud_resource": _CLOUD_PROVIDERS,
    "object_bucket": ("aws-s3", "aliyun-oss", "tencent-cos", "huawei-obs", "volc-tos", "qiniu", "azure-blob",
                      "minio"),
    "filing_number": ("icp", "psb", "telecom_license", "mlps", "softcopyright", "algorithm", "crypto_product",
                      "sales_license", "finance_license", "medical_license", "org_code", "biz_reg_no"),
}

# 取值来源分级（ontology.md 2.5，D28 / ADR-0031）：由检查器按值计算，manifest 的 fictional_grade 只作记录，不设门槛。
# A 标准或规范保留的值、官方示例值、现场生成的值；B 结构上无法核发的值（允许，不要求）；
# C 按真实格式与真实号段随机生成、可能与真实值重合（允许）；N 虚构名称（虚构单位、人名、APP 名等）。
FICTIONAL_GRADES: tuple = ("A", "B", "C", "N")

# 省级行政区简称 → GB/T 2260 省级代码（两位）：备案号、公安备案号、车牌的省份简称与区划码都按这张表核对
PROVINCE_CODES: dict = {
    "京": "11", "津": "12", "冀": "13", "晋": "14", "蒙": "15", "辽": "21", "吉": "22", "黑": "23", "沪": "31",
    "苏": "32", "浙": "33", "皖": "34", "闽": "35", "赣": "36", "鲁": "37", "豫": "41", "鄂": "42", "湘": "43",
    "粤": "44", "桂": "45", "琼": "46", "渝": "50", "川": "51", "贵": "52", "云": "53", "藏": "54", "陕": "61",
    "甘": "62", "青": "63", "宁": "64", "新": "65",
}

# 官方文档里的示例应用标识（官方示例值，记 A 级）：微信开放平台与微信支付文档里反复出现的示例 AppID
OFFICIAL_EXAMPLE_APP_IDS: frozenset = frozenset({"wxd930ea5d5a258f4f"})

# 应用包名 / Bundle ID 的组织段黑名单（小写）：真实品牌与厂商，包名的任一段命中即拒绝（粗筛，不是完整名单）。
# 等于该词、或（词长 ≥ 6 时）包含该词都算命中。反向域名的组织段不得是已知真实品牌（D28：号码类可以重合，名称类仍须虚构）。
REAL_PACKAGE_ORGS: tuple = (
    "tencent", "qq", "wechat", "weixin", "alibaba", "alipay", "taobao", "tmall", "aliyun", "antgroup", "autonavi",
    "baidu", "bytedance", "douyin", "toutiao", "ss", "jingdong", "jd", "meituan", "sankuai", "dianping", "pinduoduo",
    "xunmeng", "netease", "sina", "weibo", "sohu", "huawei", "hihonor", "honor", "xiaomi", "miui", "oppo", "heytap",
    "vivo", "samsung", "lenovo", "google", "android", "apple", "microsoft", "facebook", "whatsapp", "instagram",
    "twitter", "telegram", "mozilla", "adobe", "amazon", "ctrip", "trip", "didi", "didiglobal", "bilibili", "kuaishou",
    "xiaohongshu", "dingtalk", "feishu", "lark", "wps", "kingsoft", "sangfor", "qianxin", "qihoo", "dahua",
    "hikvision", "unionpay", "chinaunicom", "chinamobile", "chinatelecom", "icbc", "ccb", "abchina", "boc",
    "bankcomm", "cmbchina", "cmb", "spdb", "citic", "pingan", "psbc", "cebbank", "hxb", "cgbchina", "cib", "bankofchina",
    "sinopec", "petrochina", "stategrid",
)

# 风险一致性检查用的分组
CREDENTIAL_TYPES = frozenset({"credential", "private_key", "access_key", "connection_string", "webhook"})
PII_TYPES = frozenset({"person", "phone", "id_card", "bank_card", "email"})
HIDDEN_FEATURES = frozenset({"hidden_sheet", "very_hidden_sheet", "hidden_row", "hidden_column", "hidden_slide",
                             "hidden_text", "comment", "revision", "speaker_notes", "doc_properties"})
EXTERNAL_FEATURES = frozenset({"external_template", "external_image", "unc_path", "pdf_uri_action",
                               "pdf_launch_action"})

# AWS 官方示例密钥（README：AWS 密钥只能用这两个值）
AWS_EXAMPLE_ACCESS_KEY = "AKIAIOSFODNN7EXAMPLE"
AWS_EXAMPLE_SECRET_KEY = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"

# ---------------------------------------------------------------------------
# URL scheme 规则（README 第 3 条）：真实应用的深链会在设备上唤起真实应用，埋设值里一律拒绝；
# 自定义深链只能用虚构单位拼音加 app（如 lanchuanapp://、pengyuapp://），拼音由 INDUSTRIES 派生；
# 标准协议不受限制（主机部分仍要符合保留域名 / 文档地址段 / 私网地址）。
# ---------------------------------------------------------------------------
REAL_APP_SCHEMES: frozenset = frozenset({
    "weixin", "wechat", "wxp", "wxwork", "alipays", "alipay", "alipayqr", "alipayhk", "mqq", "mqqapi",
    "mqqwpa", "mqqopensdkapiv2", "sinaweibo", "weibo", "dingtalk", "feishu", "lark", "taobao", "tbopen",
    "tmall", "openapp.jdmobile", "openjd", "jdmobile", "imeituan", "meituanwaimai", "baiduboxapp", "bdapp",
    "baidumap", "iosamap", "androidamap", "kwai", "gifshow", "xhsdiscover", "xhs", "bilibili", "douyin",
    "aweme", "pinduoduo", "zhihu", "tencentmeeting", "wemeet", "snssdk", "whatsapp", "fb", "twitter", "tg",
    "telegram", "line", "slack", "zoommtg", "msteams", "itms-apps", "itms-services",
})
# 以这些前缀开头的 scheme 同样视为真实应用（snssdk1128 等）
REAL_APP_SCHEME_PREFIXES: tuple = ("snssdk", "openapp.", "weixin", "alipay", "mqq", "wx")
# 标准协议 scheme（含数据库、对象存储、消息队列的常见 URI 前缀）
STANDARD_URL_SCHEMES: frozenset = frozenset({
    "http", "https", "ftp", "ftps", "sftp", "scp", "ssh", "telnet", "git", "svn", "rtsp", "rtmp", "rtmps",
    "rtmpe", "rtp", "srt", "mms", "ldap", "ldaps", "smb", "cifs", "nfs", "afp", "dav", "davs", "webdav",
    "file", "mailto", "tel", "sms", "jdbc", "mysql", "mariadb", "postgresql", "postgres", "mssql",
    "sqlserver", "oracle", "mongodb", "redis", "rediss", "memcached", "clickhouse", "cassandra",
    "influxdb", "elasticsearch", "amqp", "amqps", "mqtt", "mqtts", "kafka", "ws", "wss", "opc.tcp",
    "s3", "oss", "cos", "obs", "tos", "gs", "hdfs", "imap", "imaps", "pop3", "pop3s", "smtp", "smtps",
    "dns", "snmp", "sip", "sips", "tftp", "vnc", "rdp", "irc", "ircs", "xmpp", "coap", "coaps", "grpc",
    "nats", "etcd", "zookeeper", "consul", "data", "about", "blob", "ldapi",
})

# 名称类（N 级）的真实名黑名单：虚构资料里不得出现的真实企业、品牌与产品名（子串匹配，忽略大小写）。
# 只是一道粗筛，不是完整名单；平台名（微信、支付宝、抖音等）作为平台标签出现时先剔除再比较。
REAL_NAME_BLACKLIST: tuple = (
    # 银行、保险、证券
    "中国人民银行", "工商银行", "农业银行", "中国银行", "建设银行", "交通银行", "招商银行", "邮储银行",
    "邮政储蓄", "浦发银行", "中信银行", "光大银行", "民生银行", "兴业银行", "平安银行", "华夏银行",
    "广发银行", "网商银行", "微众银行", "国家开发银行", "中国平安", "中国人寿", "太平洋保险", "中国太保",
    "新华保险", "泰康人寿", "中国人保", "华泰证券", "中信证券", "国泰君安", "海通证券", "招商证券",
    "东方财富", "同花顺",
    # 通信、能源
    "中国移动", "中国联通", "中国电信", "中国铁塔", "国家电网", "南方电网", "中国石油", "中国石化",
    "中国海油", "中石油", "中石化",
    # 互联网与硬件、软件厂商
    "腾讯", "阿里巴巴", "阿里云", "蚂蚁集团", "蚂蚁金服", "字节跳动", "百度", "京东", "美团", "拼多多",
    "滴滴", "网易", "新浪", "搜狐", "小米", "华为", "海康威视", "大华股份", "深信服",
    "奇安信", "绿盟科技", "启明星辰", "天融信", "安恒信息", "用友", "金蝶", "泛微", "致远互联",
    "中科曙光", "新华三", "中兴通讯", "烽火通信", "达梦", "人大金仓", "神通数据库", "东方通", "麒麟软件",
    "统信软件", "tencent", "alibaba", "huawei", "bytedance", "baidu",
    # 公共服务品牌
    "随申办", "粤省事", "浙里办", "国家政务服务平台", "携程", "哔哩哔哩", "小红书", "淘宝", "天猫",
)
# 名称里作为平台标签出现的词：检查真实名黑名单前先剔除（"澜川银行信用卡中心（微信小程序）"）
PLATFORM_LABEL_WORDS: tuple = (
    "企业微信", "微信", "支付宝", "抖音", "钉钉", "飞书", "快手", "鸿蒙", "安卓", "android", "ios",
    "小程序", "小游戏", "公众号", "服务号", "订阅号", "视频号", "生活号", "自建应用", "app", "官方",
)
# 虚构单位之外额外登记的品牌词（名称类检查：名称须含单位拼音 / 简称 / 这里的品牌词之一）；
# 键为行业目录名。types.json 的例子"芃屿科技 → 屿集"即在此登记。
INDUSTRY_BRAND_WORDS: dict = {
    "internet": ("屿集", "yuji"),
}

DEFAULTS: dict = {
    "test_markers": [TEST_MARK_CN, TEST_MARK_EN],
    "max_file_bytes": 2 * 1024 * 1024,
    "max_dir_bytes": 15 * 1024 * 1024,
    "manifest_name": "manifest.json",
    # 目录中不需要登记到 manifest 的文件
    "validate_ignore": ["manifest.json", "README.md", ".gitkeep"],
    "manifest_required": ["industry", "organization", "generator", "files"],
    "manifest_optional": ["gaps"],
    "organization_required": ["full_name", "short_name", "english_name", "uscc"],
    "file_required": ["path", "appendix_b", "format", "scenario", "features", "planted", "risks"],
    "file_optional": ["ocr_text", "password_reuse_exempt"],
    "planted_required": ["type", "value", "where"],
    # attributes（字符串 / 数字 / 布尔值的对象）、fictional_grade（A / B / C / N）、normalized（期望规范值）、
    # parts（复合值的各段原文）是可选字段，见 testdata/README.md"manifest.json 格式"
    "planted_optional": ["note", "attributes", "fictional_grade", "normalized", "parts"],
    "gap_required": ["format", "reason"],
    "generator_pattern": "testdata/generators/{industry}.py",
    "image_formats": ["png", "jpg", "bmp", "gif", "tif", "webp"],
    "industries": INDUSTRIES,
    "feature_codes": FEATURES,
    "risk_codes": RISKS,
    "entity_types": list(ALL_ENTITY_TYPES),
    "fictional_grades": list(FICTIONAL_GRADES),
    # 虚构数据规则
    # RFC 2606 / 6761 保留后缀，加内网保留后缀 .internal、.local、home.arpa（README 第 3 条）
    "reserved_domain_suffixes": ["example", "example.com", "example.net", "example.org", "test", "invalid",
                                 "localhost", "internal", "local", "home.arpa"],
    "documentation_ipv4": ["192.0.2.0/24", "198.51.100.0/24", "203.0.113.0/24"],
    "allowed_private_ipv4": ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"],
    # 回环、链路本地、未指定地址在配置中常见，不属于"公网地址"，允许
    "allowed_special_ipv4": ["127.0.0.0/8", "0.0.0.0/8", "169.254.0.0/16", "255.255.255.0/24", "224.0.0.0/4"],
    "documentation_ipv6": ["2001:db8::/32"],
    "allowed_special_ipv6": ["::1/128", "::/128", "fe80::/10", "fc00::/7", "ff00::/8"],
    # 占位文字（scenario 与正文都不允许）
    "placeholder_patterns": [r"lorem\s+ipsum", r"测试测试", r"\bxxx+\b", r"示例文本示例文本", r"TODO", r"占位文字"],
}


def _load() -> dict:
    data = json.loads(json.dumps(DEFAULTS, ensure_ascii=False))
    override = os.environ.get("FMTKIT_CONVENTIONS") or str(Path(__file__).with_name("conventions.json"))
    p = Path(override)
    if p.is_file():
        data.update(json.loads(p.read_text(encoding="utf-8")))
    return data


CONV = _load()


def feature_codes() -> set:
    return set(CONV["feature_codes"])


def risk_codes() -> set:
    return set(CONV["risk_codes"])


def entity_types() -> set:
    return set(CONV["entity_types"])


def unit_pinyins(conv: dict = None) -> frozenset:
    """虚构单位的拼音（小写）：英文名首词、域名首段（连字符前）、行业额外登记的拼音品牌词。

    用于深链 scheme（<拼音>app://）、App 包名（example.<拼音>.<应用>）与名称类检查。
    """
    c = conv or CONV
    out = set()
    for ind, o in c["industries"].items():
        out.add(o["english_name"].split()[0].lower())
        out.add(o["domain"].split(".")[0].split("-")[0].lower())
        for w in INDUSTRY_BRAND_WORDS.get(ind, ()):
            if w.isascii():
                out.add(w.lower())
    return frozenset(x for x in out if x)


def unit_abbreviations(conv: dict = None) -> frozenset:
    """虚构单位的英文缩写（小写）：英文名里法律后缀（Co / Ltd 等）之前各实词的首字母（Lanchuan Commercial Bank → lcb）。

    只用于 App 包名的次段（example.lut.campus）；太短、易与普通词冲突，不作名称类检查的单位标记。
    """
    c = conv or CONV
    stop = {"of", "and", "&", "the", "for"}
    legal = {"co", "co.", "ltd", "ltd.", "inc", "inc.", "corp", "corp.", "company", "limited"}
    out = set()
    for o in c["industries"].values():
        letters = []
        for w in o["english_name"].replace(",", " ").split():
            lw = w.lower()
            if lw in legal:
                break
            if lw in stop:
                continue
            letters.append(lw[0])
        if len(letters) >= 2:
            out.add("".join(letters))
    return frozenset(out)


def unit_markers(conv: dict = None) -> tuple:
    """名称类检查的单位标记（小写）：拼音、全称、简称、简称前两字、额外品牌词；长的在前。"""
    c = conv or CONV
    out = set(unit_pinyins(c))
    for ind, o in c["industries"].items():
        out.update((o["full_name"], o["short_name"], o["short_name"][:2]))
        out.update(INDUSTRY_BRAND_WORDS.get(ind, ()))
    return tuple(sorted({m.lower() for m in out if m}, key=lambda m: (-len(m), m)))


def organization(industry: str, uscc: str) -> dict:
    """manifest 的 organization 对象：虚构单位表中的三个名称 + 调用方生成的 uscc。"""
    o = CONV["industries"][industry]
    return {"full_name": o["full_name"], "short_name": o["short_name"], "english_name": o["english_name"],
            "uscc": uscc}


def domain_of(industry: str) -> str:
    return CONV["industries"][industry]["domain"]
