"""images 模块自测：每种截图类型 + 扫描件 + 每种格式（png/jpg/bmp/gif/tif/webp）各一个样本。

图片无法从文件文本核验埋设值，planted 一律 verify=False，ocr_text 取自 Artifact.meta["ocr_lines"]；
run() 会断言每个 planted.value 都出现在 ocr_lines 中，且 TEST_MARKER 也画进了图片。
"""
from __future__ import annotations

import random

from fmtkit import images
from fmtkit.common import TEST_MARKER
from fmtkit.manifest import ManifestBuilder, planted


def _add(mb: ManifestBuilder, rel: str, art, title: str, features, risks, plants):
    lines = art.meta["ocr_lines"]
    joined = "\n".join(lines)
    for p in plants:
        assert p["value"] in joined, "planted 值未出现在 ocr_lines：%r (%s)" % (p["value"], rel)
    assert TEST_MARKER in joined, "测试标记未画进图片：%s" % rel
    fmt = rel.rsplit(".", 1)[1]
    note = "渲染后端：%s" % art.meta["backend"]
    if not art.meta.get("cjk_rendered", True):
        note += "；纯 Python 回退，图片中的中文为占位方块，ocr_text 为原文"
    mb.add(rel, art, format=fmt, title=title, features=features, risks=risks, planted=plants,
           ocr_text=lines, notes=note)


def run(mb: ManifestBuilder, rng: random.Random) -> None:
    """为 images 模块生成样本并登记 manifest。"""
    # 1. 多行文字图片（PNG）
    a = images.render_text([
        "【内部】数据库连接信息（虚构）",
        "jdbc:mysql://10.20.3.15:3306/crm?user=crm_app&password=Fake#Crm2024",
        "运维值班电话：13800001234（虚构）",
    ], fmt="png", width=900, size=20)
    _add(mb, "images/note_dbconn.png", a, "多行文字图片：数据库连接串便签", ["OCR"],
         ["CONNECTION_STRING", "PASSWORD", "PHONE"],
         [planted("CONNECTION_STRING", "jdbc:mysql://10.20.3.15:3306/crm?user=crm_app&password=Fake#Crm2024",
                  location="图片第 2 行", entity="URL", verify=False),
          planted("PASSWORD", "Fake#Crm2024", location="图片第 2 行", entity="PASSWORD", verify=False),
          planted("PHONE", "13800001234", location="图片第 3 行", entity="PHONE", verify=False)])

    # 2. 终端截图：PowerShell（PNG）
    a = images.terminal_screenshot([
        ("PS C:\\Users\\ops_admin> ", "Get-Content .\\deploy\\db.ini", [
            "[database]", "host = 10.20.3.15", "user = sa", "password = Sa#Fake2024!   ; 生产库口令（虚构）"]),
        ("PS C:\\Users\\ops_admin> ",
         "net use \\\\fs01.corp.example.com\\backup /user:CORP\\svc_backup Bak@Fake2024", ["命令成功完成。"]),
    ], title="管理员: Windows PowerShell", fmt="png")
    _add(mb, "images/terminal_powershell.png", a, "终端截图：PowerShell 查看配置与映射共享", ["OCR", "UNC_PATH"],
         ["PASSWORD", "INTERNAL_TOPOLOGY"],
         [planted("PASSWORD", "Sa#Fake2024!", location="终端输出 db.ini", entity="PASSWORD", verify=False),
          planted("PASSWORD", "Bak@Fake2024", location="net use 命令行", entity="PASSWORD", verify=False),
          planted("INTERNAL_TOPOLOGY", "\\\\fs01.corp.example.com\\backup", location="net use 命令行",
                  entity="FILE_PATH", verify=False)])

    # 3. 终端截图：Linux（GIF）
    a = images.terminal_screenshot([
        ("root@db01:~# ", "mysql -uroot -p'Fake#Root2024' -h 10.0.3.4 -e 'show databases;'", [
            "mysql: [Warning] Using a password on the command line interface can be insecure.",
            "+--------------------+", "| Database           |", "+--------------------+", "| hr_payroll         |",
            "+--------------------+"]),
        ("root@db01:~# ", "cat /root/.ssh/authorized_keys | wc -l", ["3"]),
        ("root@db01:~# ", None, None),
    ], theme="linux", title="root@db01: ~", fmt="gif", width=900, min_rows=10)
    _add(mb, "images/terminal_linux.gif", a, "终端截图：Linux 命令行带口令登录 MySQL", ["OCR"],
         ["PASSWORD", "INTERNAL_TOPOLOGY"],
         [planted("PASSWORD", "Fake#Root2024", location="mysql 命令行 -p 参数", entity="PASSWORD", verify=False),
          planted("INTERNAL_TOPOLOGY", "10.0.3.4", location="mysql -h", entity="IP", verify=False)])

    # 4. 登录界面（JPEG，密码明文显示）
    a = images.login_screen("澜川银行统一身份认证平台", "zhang.wei", "Zw@Fake2024", password_masked=False,
                            url="https://sso.example.com/cas/login", subtitle="Unified Identity Authentication",
                            org="澜川商业银行股份有限公司", footer="技术支持：信息科技部 运维热线 6620", captcha="K7Q2",
                            error="用户名或密码错误，还可尝试 4 次", fmt="jpg")
    _add(mb, "images/login_sso.jpg", a, "登录界面截图：SSO 登录页（密码明文显示）", ["OCR"],
         ["PASSWORD", "PERSONAL_INFO"],
         [planted("PASSWORD", "Zw@Fake2024", location="密码框（明文）", entity="PASSWORD", verify=False),
          planted("PERSONAL_INFO", "zhang.wei", location="用户名框", entity="ACCOUNT", verify=False),
          planted("ORG", "澜川商业银行股份有限公司", location="品牌区抬头（footer 另给出时 org 画在这里）", entity="ORG")])

    # 5. 表格截图：后台页面（BMP）
    a = images.table_screenshot([
        ["主机名", "管理 IP", "系统", "管理员账号", "口令"],
        ["db-prod-01", "10.20.3.15", "CentOS 7.9", "root", "Db@Fake2024"],
        ["app-prod-02", "10.20.3.22", "Windows Server 2019", "Administrator", "Win#Fake2024"],
        ["fw-core-01", "10.20.0.1", "FortiOS 7.0", "admin", "Fw!Fake2024"],
    ], title="生产环境服务器台账（测试能源集团，虚构）", footer="共 3 条  第 1/1 页", fmt="bmp")
    _add(mb, "images/table_servers.bmp", a, "表格截图：服务器台账（含口令列）", ["OCR", "TABLE"],
         ["PASSWORD", "INTERNAL_TOPOLOGY"],
         [planted("PASSWORD", "Db@Fake2024", location="表格第 2 行 口令列", entity="PASSWORD", verify=False),
          planted("PASSWORD", "Win#Fake2024", location="表格第 3 行 口令列", entity="PASSWORD", verify=False),
          planted("INTERNAL_TOPOLOGY", "10.20.0.1", location="表格第 4 行", entity="IP", verify=False)])

    # 6. 表格截图：Excel 窗口（TIFF）
    a = images.table_screenshot([
        ["姓名", "部门", "手机号", "身份证号"],
        ["张三", "财务部", "13900001111", "110101199001011237"],
        ["李四", "人事部", "13900002222", "310101198502023458"],
    ], style="excel", filename="员工通讯录.xlsx", sheet_name="通讯录", fmt="tif")
    _add(mb, "images/excel_contacts.tif", a, "表格截图：Excel 员工通讯录（个人信息）", ["OCR", "TABLE"],
         ["PERSONAL_INFO", "PHONE", "ID_NUMBER"],
         [planted("PHONE", "13900001111", location="B2:C2", entity="PHONE", verify=False),
          planted("ID_NUMBER", "110101199001011237", location="D2", entity="ID_NUMBER", verify=False),
          planted("person", "李四", "A3（OCR）"), planted("phone", "13900002222", "C3（OCR）"),
          planted("id_card", "310101198502023458", "D3（OCR）")])

    # 7. 聊天窗口截图（PNG）
    a = images.chat_screenshot([
        ("李工", "2024-05-20 09:30", "堡垒机账号给你开好了：ops_liu / Bastion@Fake2024", False),
        ("刘洋", "2024-05-20 09:31", "收到，地址是 https://jump.example.com 吗？", True),
        ("李工", "2024-05-20 09:31", "对。VPN 用 vpn.example.net，预共享密钥 PSK-Fake-7781，别外传。", False),
        ("刘洋", "2024-05-20 09:33", "好的，马上处理。", True),
    ], title="运维交接群(5)", fmt="png")
    _add(mb, "images/chat_handover.png", a, "聊天窗口截图：群聊中发送堡垒机账号与 VPN 密钥", ["OCR"],
         ["PASSWORD", "VPN_CONFIG"],
         [planted("PASSWORD", "Bastion@Fake2024", location="聊天消息 1", entity="PASSWORD", verify=False),
          planted("VPN_CONFIG", "PSK-Fake-7781", location="聊天消息 3", entity="KEY", verify=False)])

    # 8. 监控大屏（WebP）
    a = images.dashboard_screenshot("测试能源集团 数据中心运维监控", [
        {"title": "核心交换机 CPU", "value": "73.5", "unit": "%", "series": [42, 48, 55, 61, 58, 66, 73.5],
         "status": "warn", "note": "core-sw-01  10.20.0.2"},
        {"title": "在线用户数", "value": 1284, "unit": "人", "series": [820, 960, 1105, 1284], "kind": "bar",
         "labels": ["06:00", "08:00", "10:00", "12:00"]},
        {"title": "未处理告警", "value": 3, "unit": "条", "status": "crit", "note": ["db-prod-01 磁盘 92%",
                                                                              "SNMP community: public_fake"]},
        {"title": "备份成功率", "value": "99.2", "unit": "%", "series": [98.1, 99.0, 98.7, 99.4, 99.2], "status": "ok"},
    ], subtitle="IT 运维中心", fmt="webp")
    _add(mb, "images/dashboard_dc.webp", a, "监控大屏截图：数据中心运维", ["OCR"],
         ["SNMP_COMMUNITY", "INTERNAL_TOPOLOGY"],
         [planted("SNMP_COMMUNITY", "public_fake", location="未处理告警面板说明", entity="PASSWORD", verify=False),
          planted("INTERNAL_TOPOLOGY", "10.20.0.2", location="核心交换机面板", entity="IP", verify=False)])

    # 9. 模拟扫描件（JPEG，轻微旋转 + 噪点 + 印章）
    a = images.scanned_document([
        "各部门：",
        "    根据《信息安全管理办法》，现将生产数据库应急账号通知如下（虚构测试数据）：",
        "    账号：dba_emergency    口令：Emg#Fake2024",
        "    堡垒机地址：10.20.1.8，仅限故障处置时使用，使用后须立即报备。",
        "",
        "    联系人：王敏，电话 13700003333。",
        "",
        "                                                澜川商业银行股份有限公司信息中心",
        "                                                2024 年 5 月 20 日",
    ], rng, fmt="jpg", title="关于生产数据库应急账号的通知", seal="澜川商业银行股份有限公司", footer="第 1 页 共 1 页",
        width=1000)
    _add(mb, "images/scan_notice.jpg", a, "模拟扫描件：应急账号通知（盖章、倾斜、噪点）", ["OCR", "SCANNED_PAGE"],
         ["PASSWORD", "CONFIDENTIAL_DOC", "PHONE"],
         [planted("PASSWORD", "Emg#Fake2024", location="正文第 3 行", entity="PASSWORD", verify=False),
          planted("PHONE", "13700003333", location="正文联系人", entity="PHONE", verify=False)])
