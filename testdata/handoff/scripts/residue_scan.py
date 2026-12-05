"""residue_scan.py：全语料扫描"工具包默认值残留"——元数据、二进制字段与文本里的默认时间，以及 lcbnk 等串扰。

背景：fmtkit 所有写入器的时间默认值是 fmtkit.common.DEFAULT_DT = 2024-05-20 09:30:00（naive，按 DEFAULT_TZ +08:00 理解，
即 UTC 2024-05-20 01:30:00）。行业脚本应当给每个带时间参数的写入器传业务时间线上的时间；漏传的写入器会把这个默认值
写进文件的二进制字段或元数据里，而"抽取文本"看不到这些位置。本脚本逐文件、递归进入容器，检查下列机制。

用法（在解压后的根目录运行；只用 Python 标准库与 fmtkit，只读，不改动任何文件，务必加 -I）
  只读的范围：不写语料、不写 fmtkit 目录（已关闭 .pyc 缓存）、不联网；唯一写入的是 --json 指定的输出文件，另外 7z 外部回退与 sqlite 抽取
  会在系统临时目录里建临时文件，用完即删。

  交接包布局（根目录含 scripts/、testdata/tools/、testdata/corpus/<行业>/ 与 reference/corpus/<行业>/）：
    python -I scripts/residue_scan.py testdata/corpus/<行业>              # 只检查你生成的某个行业
    python -I scripts/residue_scan.py testdata/corpus                     # 检查你生成的全部行业
    python -I scripts/residue_scan.py reference/corpus                    # 检查我方参考副本（对照用）
    自测：python -I scripts/residue_selftest.py
  本仓库布局（testdata/handoff/scripts/ 下）：
    python -I testdata/handoff/scripts/residue_scan.py testdata/corpus
    自测：python -I testdata/handoff/scripts/residue_selftest.py

  python -I scripts/residue_scan.py <语料根目录或某个行业目录> [--json 输出文件] [--tools <fmtkit 所在目录>]
                                    [--jobs N] [--only 机制,机制] [--quiet] [--show-legit] [--extra-leaks]
                                    [--files 相对路径,相对路径]（仅单个行业目录） [--encodings] [--fingerprints]

    <语料根目录>  内含若干 <行业>/manifest.json 的目录（如 testdata/corpus）；也可以直接给某个行业目录。
    --tools       fmtkit 包所在的目录（含 fmtkit/__init__.py）。默认从本脚本所在目录往上逐级找，取第一个含
                  fmtkit/__init__.py 的 <目录>/testdata/tools 或 <目录>/tools（两种布局都能自动找到）。
    --jobs        并行进程数（默认 min(CPU 数, 6)）。
    --only        只输出这些机制（逗号分隔，名称见下表）；退出码也只按这些机制的非白名单命中判断。
    --show-legit  逐条打印白名单命中（附中文理由）；不加则只给条数。
    --fingerprints  另列"工具包指纹"（只报告，不计入退出码）：PDF Info 的 Producer/Creator、ODF 的 meta:generator、
                  OFD DocInfo 的 Creator/CreatorVersion、drawio 的 host/agent、邮件/msg 的 Message-ID 里带 fmtkit 的位置。
                  刻意放进去的测试标记（sqlite 的 test_sample_marker、pptx 的 fmtkit-marker 形状、
                  "TEST SAMPLE - FICTIONAL DATA" 行）不在这几处，不会列出。
    退出码：1 = 还有非白名单命中；0 = 没有命中，或只有白名单命中；2 = 参数或环境问题（找不到 fmtkit、目录不存在或没有 manifest、
            manifest 读不了、一个可扫描的文件都没有）。
            指纹（--fingerprints）永远不影响退出码。

两级判断
    exact_default=True   正好是默认值对应的编码（09:30 本地 / 01:30Z / FILETIME 133606422000000000 / Unix 1716168600 ……）；
                         只有日期、没有时刻的字段（OFD 的 CreationDate、pptx 页脚 2024/5/20）按"默认值的日期写法"算 True，value 里注明。
                         fake_pem（见下）命中也按 True 算：它就是 fmtkit 的 fake_pem 默认产物。
    exact_default=False  同一天（2024-05-20，UTC 或 +08:00 任一视角）的其他时刻——说明有人手工传了这一天，需人工判断。
                         注意"UTC 视角"含前一天的 16:00-23:59Z（= +08:00 的 2024-05-20 00:00-07:59，本地午夜写法 datetime(2024,5,20) 的结果）。
    所有"瞬间类"字段（证书有效期、PNG tIME、gzip/tar/zip 扩展时间、FILETIME、Unix 毫秒、带时区的 ISO/RFC 2822 串）
    一律按瞬间判断：UTC 视角或 +08:00 视角的日期任一落在 2024-05-20 即算同一天。

机制名（hit["mechanism"]）
    zip_member_mtime zip_extra_time tar_mtime gzip_mtime 7z_time rar_mtime
    pdf_info pdf_xmp pdf_date_string
    image_exif png_time image_xmp image_text
    cfb_dir_filetime cfb_summary cfb_userprops word_dop msg_prop
    jks_entry x509_time kdbx_time
    ooxml_core ooxml_app ooxml_custom docx_revision odf_meta odf_content ofd_date vsdx_meta xml_attr xlsx_serial
    drawio_modified rtf_creatim har_started mime_date_header mime_received_date
    fake_pem                                            （PEM 外形但内容不是 DER：fmtkit 的 fake_pem 默认产物，见 scan_fake_pem）
    raw_text raw_ascii raw_utf16le raw_binary          （兜底：按字节找默认值的各种写法，已被上面机制解释的不重复报）
    text ocr_text filename                              （文本残留：抽取文本、manifest 的 ocr_text、文件名）
text / ocr_text 的 field 是模式名：date_iso date_compact date_en date_utc_prev der_time epoch copyright_2024 lcbnk pct2
（--extra-leaks 另有 lanchuan_ref）。date_utc_prev 是"UTC 写法的北京时间午夜"：2024-05-19 16:00-23:59（含 RFC 2822 的 19 May 2024 16-23:..）。

白名单（WHITELIST）
    已确认是有意为之的少数条目（如 healthcare 的业务时间 2024-05-20 14:00、finance-bank 自己的缩写 lcbnk、
    printf/bat/MobaXterm 里的 %%）按"行业 + 文件路径 + 机制 + 字段 + 取值模式"逐条登记，命中后标 legit 并写中文理由；
    只要同一文件里出现不符合该取值模式的新残留，仍然照常报告。加 --show-legit 查看全部白名单命中。

默认时间在各机制里的精确编码（DEFAULT_DT = 2024-05-20 09:30:00 +08:00）见 ENCODINGS（--encodings 打印）。

已知局限
    1. 不做像素 OCR：图片里画出来的文字只能靠 manifest 的 ocr_text 字段检查，没有 ocr_text 的图片内容未核对。
    2. 加密私钥（ENCRYPTED PRIVATE KEY、加密 OpenSSH 私钥、带 Proc-Type/DEK-Info 头的传统加密 PEM，当前语料共 4 个，
       如 keys/payfe_sign_enc.pem）不解密：这些格式本身没有时间字段，逐个口令试解又要跑纯 Python 的 bcrypt/PBKDF2，
       代价太高；它们会列在"未覆盖 / 需注意"里。
    3. 语料里没有出现过的格式（例如 RAR4、MDB/EVTX/二进制 plist 等）只走字节兜底（raw_*）：
       找默认值的 FILETIME、Unix 毫秒与 ASCII/UTF-16 日期写法，不解析内部结构。
    4. 只在 Windows 上测过（本机时区不是 +08:00）。本脚本的判断不依赖本机时区；唯一例外是 7z 头无法解析时
       回退调用 7-Zip 命令行（见 _7z_external）：7-Zip 按本机时区打印时间，脚本换算成 UTC 再判断，
       换算有歧义（夏令时、换算失败）的值只标"需人工核对"，不给 exact 结论；找不到 7-Zip 时列入"未覆盖"。
    5. 只报告默认值残留，不判断业务内容是否合理；白名单之外的命中都需要人工判断。
"""
from __future__ import annotations

import argparse
import base64
import collections
import datetime as _dt
import io
import json
import multiprocessing
import os
import pathlib
import re
import struct
import subprocess
import sys
import tarfile
import unicodedata
import uuid
import zipfile
import zlib

# 只读：不让 Python 往 fmtkit 所在目录（对方的 testdata/tools）写 __pycache__。
# 并行扫描用 spawn 起子进程，子进程会重新导入本模块，这里的赋值在子进程里同样生效。
sys.dont_write_bytecode = True

try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:  # noqa: BLE001
    pass

HERE = pathlib.Path(__file__).resolve().parent


def find_tools(start=None):
    """找 fmtkit 所在的目录：从 start（默认本脚本所在目录）起逐级往上，每一级先试 <目录>/testdata/tools，
    再试 <目录>/tools，取第一个含 fmtkit/__init__.py 的；都没有返回 None。
    交接包里脚本在 <包根>/scripts/，fmtkit 在 <包根>/testdata/tools；本仓库里脚本在 testdata/handoff/scripts/，
    fmtkit 在 testdata/tools：两种布局都能找到。"""
    d = pathlib.Path(start or HERE).resolve()
    for cur in [d] + list(d.parents):
        for sub in (("testdata", "tools"), ("tools",)):
            cand = cur.joinpath(*sub)
            if (cand / "fmtkit" / "__init__.py").is_file():
                return cand
    return None


UTC = _dt.timezone.utc
TZ8 = _dt.timezone(_dt.timedelta(hours=8))
DEF_LOCAL = _dt.datetime(2024, 5, 20, 9, 30, 0)
DEF_UTC = _dt.datetime(2024, 5, 20, 1, 30, 0, tzinfo=UTC)
DEF_DAY = _dt.date(2024, 5, 20)
DEF_UNIX = 1716168600
DEF_FILETIME = 133606422000000000
EPOCH1601 = _dt.datetime(1601, 1, 1, tzinfo=UTC)
UNIX_LO, UNIX_HI = 1716134400, 1716249600          # 2024-05-19T16:00Z（+08 当日 00:00）到 2024-05-21T00:00Z

ENCODINGS = {
    "zip_member_mtime": "zip 本地头/中央目录 DOS 时间（本地时间）：date_time=(2024,5,20,9,30,0)；字节 c0 4b b4 58（time=0x4BC0, date=0x58B4）；秒数向下取偶。docx/xlsx/pptx/odt/ods/odp/vsdx/ofd/jar/apk 等都是 zip",
    "tar_mtime": "tar 成员 mtime = Unix 秒 1716168600（UTC 01:30:00，按 +08:00 换算），头部八进制 14622523630",
    "gzip_mtime": "gzip 头 MTIME（偏移 4，小端 u32）= 1716168600（字节 98 a7 4a 66）；dt 参数省略时 gzip_file/tar_gz 取 DEFAULT_DT",
    "7z_time": "7z kMTime（0x14）FILETIME = 133606422000000000（小端 005c053b55aada01）；seven_zip_py 与 bsdtar 路径都按 dt 写；dt 省略即 DEFAULT_DT；头无法解析时回退 7z.exe l -slt，它按本机时区打印，需换算成 UTC 再判断（_classify_7z_local）",
    "rar_mtime": "RAR5 文件头 mtime = Unix u32 1716168600（小端 98a74a66）",
    "pdf_info": "Info 字典 /CreationDate /ModDate = D:20240520093000+08'00'（pdf_date）；PdfBuilder.info(created=,modified=) 缺省即 DEFAULT_DT；加密 PDF 里这两个串是密文，需解密后读",
    "pdf_xmp": "fmtkit 不写 XMP；扫描 xmp:CreateDate / ModifyDate / MetadataDate 与任意 ISO 值",
    "image_exif": "fmtkit 的图片编码器（raster.py）与 GDI+ 都不写 EXIF/tIME；扫描 TIFF 306 DateTime、EXIF 36867/36868、GPS 29，字符串 '2024:05:20 09:30:00'",
    "png_time": "PNG tIME 块（UTC，7 字节：年 2 字节大端、月日时分秒）；fmtkit 不写",
    "cfb_dir_filetime": "CFB 目录项 CTime/MTime（偏移 100/108，小端 FILETIME）= 133606422000000000；CfbWriter(dt=None) 时全 0（msg/doc/xls/vba 默认不传 dt，故为 0，不命中）",
    "cfb_summary": "\\x05SummaryInformation 属性 12(create_dtm) 13(lastsave_dtm) 11(last printed)，VT_FILETIME(0x40) = 133606422000000000；doc/xls/et 的 dt= / modified= 缺省即 DEFAULT_DT；summary_information() 总是写这两个属性",
    "word_dop": ".doc 的 Dop.dttmCreated/dttmRevised（Table 流内 fcDop+20/+24，DTTM 位域：分6|时5|日5|月4|年-1900 9|星期3）= 0x27C5A25E（字节 5ea2c527），本地时间",
    "msg_prop": "msg __properties_version1.0 里 PT_SYSTIME(0x0040) 属性（0x0039 ClientSubmitTime、0x0E06 MessageDeliveryTime、0x3007 CreationTime、0x3008 LastModificationTime）= FILETIME 133606422000000000；msg() 的 dt 缺省即 DEFAULT_DT；同时 007D 传输头里有 Date: Mon, 20 May 2024 09:30:00 +0800",
    "jks_entry": "JKS 每个条目的 8 字节大端毫秒时间戳 = 1716168600000（0000018f939ea9c0）；jks(dt=) 缺省即 DEFAULT_DT",
    "x509_time": "证书 Validity 是 UTC 瞬间：UTCTime 240520013000Z（17 0d …）或 GeneralizedTime 20240520013000Z（18 0f …）；pki.certificate(not_before=) 缺省即 DEFAULT_DT；本地午夜 not_before=datetime(2024,5,20) 写成 240519160000Z（UTC 前一天 16:00，同一天但不 exact）；not_after = not_before + days，所以只有 notBefore 命中；p12/pfx 的证书包在加密的 SafeContents 里，用 manifest 里的口令解密后读",
    "fake_pem": "PEM 块（CERTIFICATE/X509 CRL/CERTIFICATE REQUEST/NEW CERTIFICATE REQUEST/PRIVATE KEY/RSA|EC|DSA PRIVATE KEY/ENCRYPTED PRIVATE KEY/PUBLIC KEY/RSA PUBLIC KEY）base64 解码后首字节不是 0x30 或 DER 长度对不上 = fmtkit opsfmt.fake_pem 的随机字节外形（write_ovpn 的 ca/cert/key 缺省）；有 Proc-Type/DEK-Info 头的传统加密 PEM、OPENSSH PRIVATE KEY、OpenVPN Static key V1、PGP、PuTTY 不检查",
    "kdbx_time": "KDBX3 XML 里 CreationTime/LastModificationTime/LastAccessTime/ExpiryTime/LocationChanged 与 Meta 各 *Changed = 2024-05-20T01:30:00Z；KDBX4 为 base64(int64 自 0001-01-01 起的秒数 63851765400)",
    "ooxml_core": "docProps/core.xml 的 dcterms:created / dcterms:modified = 2024-05-20T01:30:00Z（w3cdtf：naive 按 +08:00 换算成 UTC）；DocxBuilder/XlsxBuilder/PptxBuilder 的 dt= 缺省即 DEFAULT_DT；zip 条目时间同时为 09:30:00",
    "ooxml_custom": "docProps/custom.xml 的 vt:filetime 同 w3cdtf（UTC 01:30:00Z）",
    "docx_revision": "批注/修订的 w:date = 2024-05-20T09:30:00Z（_wdate：naive 本地时间直接加 Z，与 Word 实际行为一致）",
    "odf_meta": "meta.xml 的 meta:creation-date / dc:date = 2024-05-20T09:30:00（iso_local，无时区，本地时间）；批注 dc:date、单元格 office:date-value 同写法",
    "ofd_date": "OFD.xml 的 ofd:CreationDate = 2024-05-20（xs:date，只有日期）；ModDate 默认不写",
    "vsdx_meta": "vsdx 的 docProps/core.xml 同 ooxml_core",
    "drawio_modified": "<mxfile modified=\"2024-05-20T01:30:00.000Z\">（按 +08:00 换算成 UTC）",
    "rtf_creatim": "{\\creatim\\yr2024\\mo5\\dy20\\hr9\\min30\\sec0} 与 \\revtim（本地时间，月日时分不补零）",
    "har_started": "HAR startedDateTime = 2024-05-20T09:30:00.000+08:00（第 i 条 +i 秒；write_har(dt=) 缺省 DEFAULT_DT）",
    "mime_date_header": "eml / mht 的 Date: Mon, 20 May 2024 09:30:00 +0800（rfc2822）；mail.eml(dt=)、mail.mht(dt=) 缺省 DEFAULT_DT；Received 头 '; ' 后同写法（received_header(dt=) 缺省）",
    "xlsx_serial": "xlsx 单元格序列号 45432（2024-05-20）或 45432.395833…（09:30）；文本抽取时按单元格格式显示成日期",
    "text/date": "文本写法：2024-05-20、2024/5/20（PowerPoint 页脚）、20240520、2024年5月20日、May 20 2024、Mon, 20 May 2024、Mon May 20 2024（Cisco 配置头）；sqlite 的 test_sample_marker.generated_at = '2024-05-20 09:30:00'；VRP 头 !Last configuration was updated at 2024-05-20 09:30:00+08:00；日志 ts_of(None)=as_dt(None)；UTC 写法的北京时间午夜 2024-05-19 16:00-23:59（date_utc_prev，RFC 2822 的 19 May 2024 16-23:..）",
    "text/epoch": "FinalShell connect_config 等的毫秒时间戳 1716168600000；Unix 秒 1716168600",
    "text/other": "images.login_screen 页脚 Copyright © 2024（dt 年份来源）；dashboard_screenshot 右上角 2024-05-20 09:30:00（OCR 文本）；write_log(marker='record') 的 source 'lcbnk'",
}

# --------------------------------------------------------------------------------------
# 白名单：已确认是有意为之的少数条目
# --------------------------------------------------------------------------------------
# 每条 = (行业, 文件路径正则, 机制, 字段正则 或 None, 取值正则 或 None, 中文理由)
#   行业     与命中所属行业目录名完全相同
#   文件路径 对"顶层文件的相对路径"做 fullmatch（容器内成员归属其顶层文件）
#   机制     与 hit["mechanism"] 完全相同
#   字段     对 hit 的 field 做 fullmatch；None = 不限
#   取值     对命中时的取值串（text 类是 "匹配串 | …上下文…"）做 search；None = 不限
# 匹配发生在每个命中产生的当下（Collector.add），所以同一文件里出现不符合"取值"模式的新残留，仍按普通命中报告、影响退出码。
# 不要在这里加"以后可能出现"的条目；新增白名单必须先确认那是有意为之。

def _p(path):
    return re.escape(path)


_MOBA_CTX = r"^\d%% \| …[!-~]*…$"      # MobaXterm 会话行：上下文全是不含空格的可见 ASCII（% 分隔的数字/主机名/用户名/配色），没有空格与中文
_BAT_CTX = r"%date:~\d+,\d%%date:~\d"                # .bat 里 %date:~0,4%%date:~5,2% 取日期片段：命中的 \d%% 正好是相邻两个变量引用之间的那个 %%
_MOBA_WHY = "MobaXterm 会话文件的 % 分隔符（…%用户名%%-1%-1%%%%%0%0%0%%%…），不是 printf 转义残留"
_BAT_WHY = "批处理里 %date:~0,4%%date:~5,2% 取日期片段，%% 是相邻的两个变量引用，不是转义残留"

WHITELIST = [
    # ---- healthcare：业务时间线本来就在 2024 年，下面几处是有意设定的业务内容
    ("healthcare", _p("台账/院感监测终端与账号台账.ods"), "zip_member_mtime", None, r"^2024-05-20 14:00:00 ",
     "healthcare 台账导出时间是有意设定的业务时间 2024-05-20 14:00（不是默认值 09:30），zip 成员时间随之为 14:00"),
    ("healthcare", _p("台账/院感监测终端与账号台账.ods"), "odf_meta", r"meta:creation-date|dc:date", r"^2024-05-20T14:00:00$",
     "healthcare 台账的 meta:creation-date 是有意设定的业务时间 2024-05-20T14:00:00（不是默认值 09:30）"),
    ("healthcare", _p("台账/院感监测终端与账号台账.ods"), "odf_content", r"dc:date|office:date-value", r"^2024-05-20T14:00:00$",
     "healthcare 台账里的批注/单元格日期 2024-05-20T14:00:00 是有意设定的业务时间（与 meta:creation-date 一致）"),
    ("healthcare", _p("台账/院感监测终端与账号台账.ods"), "text", "date_iso", r"2024-05-20T14:00:00",
     "healthcare 台账里的单元格日期 2024-05-20T14:00:00 是有意设定的业务时间"),
    ("healthcare", _p("台账/体检中心VIP客户回访名单.et"), "text", "date_iso", r"^2024-05-20 \| (?!.*(?:0?9:30|01:30|093000))",
     "healthcare 回访名单里随机生成的业务日期 2024-05-20（只有日期、后面没有 09:30 时刻）"),
    ("healthcare", _p("培训/PACS影像系统运维培训.pptx"), "ocr_text", "copyright_2024", r"Copyright © 2024",
     "healthcare 业务时间线在 2024 年，登录页截图页脚的版权年份 2024 是业务内容，不是默认值残留"),
    # ---- finance-bank：lcbnk 是澜川银行自己的缩写（其余行业里出现才是串扰）
    ("finance-bank", r".*", "text", "lcbnk", None,
     "lcbnk 是 finance-bank 自己的缩写（澜川银行），在本行业出现是正常的；其他行业出现才是串扰"),
    # ---- % 的合法用法：.bat 的 %date:~0,4%%date:~5,2%
    ("civil-aviation", _p("归档/值机终端补丁/2026Q3柜台终端补丁包.zip"), "text", "pct2", _BAT_CTX, _BAT_WHY + "（zip 内的 .bat）"),
    ("civil-aviation", _p("运行控制/签派终端/startup.bat"), "text", "pct2", _BAT_CTX, _BAT_WHY),
    ("energy", _p("SCADA/工程师站/映射历史共享.bat"), "text", "pct2", _BAT_CTX, _BAT_WHY),
    ("securities", _p("脚本/营业部终端/branch_logon.bat"), "text", "pct2", _BAT_CTX, _BAT_WHY),
    # ---- % 的合法用法：Ruby 的 format 字符串 "%.0f ... 90%%"（printf 里 %% 输出一个 %）
    ("healthcare", _p("源码/运维脚本/pacs_storage_report.rb"), "text", "pct2", r"90%% 严重阈值",
     "Ruby format 字符串里的 90%%：printf 里 %% 输出字面的 %，是写法正确的格式串，不是转义残留"),
    # ---- % 的合法用法：MobaXterm 会话文件
    ("civil-aviation", _p("远程运维/MobaXterm/穹翼航空运维会话.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("education", _p("远程运维/MobaXterm/网络中心运维会话.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("energy", _p("远程运维/MobaXterm/澄江电厂运维会话.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("finance-bank", _p("远程工具/MobaXterm/MobaXterm.ini"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("government", _p("运维/会话/MobaXterm.ini"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("healthcare", _p("远程运维/会话/MobaXterm.ini"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("insurance", _p("远程运维/MobaXterm/恒岳人寿运维会话.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("internet", _p("SRE/MobaXterm/SRE生产会话.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("manufacturing", _p("设备动力部/集成商交接/璟拓驻场维护书签.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("media", _p("远程运维/MobaXterm/泱声传媒运维会话.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("securities", _p("远程运维/MobaXterm/交易运维会话.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
    ("telecom", _p("远程运维/MobaXterm/沧澜分公司网管会话.mxtsessions"), "text", "pct2", _MOBA_CTX, _MOBA_WHY),
]


def whitelist_reason(industry, rel, mech, field, value):
    """命中是否在白名单里；是则返回中文理由，否则返回空串。"""
    for ind, frel, wmech, wfield, wval, why in WHITELIST:
        if ind != industry or wmech != mech or not re.fullmatch(frel, rel):
            continue
        if wfield is not None and not re.fullmatch(wfield, field or ""):
            continue
        if wval is not None and not re.search(wval, value or "", re.S):
            continue
        return why
    return ""


FINGERPRINTS = False        # --fingerprints：另列工具包指纹（只报告，不计入退出码）；main()/_init() 设置

# --------------------------------------------------------------------------------------
# 时间判定
# --------------------------------------------------------------------------------------

def cls_instant(u):
    """UTC 感知时间 -> (同一天?, 精确默认值?)；同一天按 UTC 或 +08:00 任一视角。"""
    if u is None:
        return False, False
    u = u.replace(microsecond=0)
    exact = (u == DEF_UTC)
    day = (u.date() == DEF_DAY) or (u.astimezone(TZ8).date() == DEF_DAY)
    return day or exact, exact


def cls_wall(naive):
    """墙上时间（无时区，按本地 +08:00 理解）：同一天？正好 09:30:00？
    只用于本来就是本地墙上时间的字段（DTTM、RTF、OLE 日期、无时区的 ISO 串）；
    UTC 写成的瞬间（证书、PNG tIME、带 Z 的串）必须走 cls_instant，不能只比日历日。"""
    naive = naive.replace(microsecond=0)
    return naive.date() == DEF_DAY, naive == DEF_LOCAL


def ft_to_utc(ft):
    if not ft:
        return None
    try:
        return EPOCH1601 + _dt.timedelta(microseconds=ft // 10)
    except OverflowError:
        return None


def unix_to_utc(sec):
    try:
        return _dt.datetime.fromtimestamp(sec, UTC)
    except (OverflowError, OSError, ValueError):
        return None


def fmt_dt(d):
    if d is None:
        return "?"
    if d.tzinfo is None:
        return d.strftime("%Y-%m-%d %H:%M:%S")
    return d.strftime("%Y-%m-%d %H:%M:%S%z")


ISO_RE = re.compile(
    r"(?<!\d)(\d{4})[-:/.](\d{1,2})[-:/.](\d{1,2})"
    r"(?:[T\s_]+(\d{1,2})[:](\d{2})(?:[:](\d{2}))?(?:[.,]\d+)?)?\s*(Z|[+-]\d{2}:?\d{2})?")


_MONTHS = {m: i for i, m in enumerate(("jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"), 1)}
RFC_RE = re.compile(r"(?<!\d)(\d{1,2})\s+(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[a-z]*\.?,?\s+(\d{4})\s+(\d{1,2}):(\d\d)(?::(\d\d))?"
                    r"\s*(Z|GMT|UTC?|[+-]\d{4})?")


def classify_rfc(s):
    """RFC 2822 / HTTP 风格的日期串（"19 May 2024 16:00:00 +0000"、"Mon, 20 May 2024 09:30:00 GMT"）。
    返回 (同一天?, exact?, 说明) 或 None。无时区按本地 +08:00 墙上时间理解；GMT/UT/UTC/Z 与 ±hhmm 按瞬间判断。"""
    m = RFC_RE.search(s)
    if not m:
        return None
    try:
        base = _dt.datetime(int(m.group(3)), _MONTHS[m.group(2).lower()], int(m.group(1)), int(m.group(4)), int(m.group(5)),
                            int(m.group(6) or 0))
    except ValueError:
        return None
    tz = m.group(7)
    if tz is None:
        day, ex = cls_wall(base)
        return day, ex, "无时区"
    if tz[0] in "+-":
        off = _dt.timedelta(hours=int(tz[1:3]), minutes=int(tz[3:5]))
        aware = base.replace(tzinfo=_dt.timezone(off if tz[0] == "+" else -off))
    else:
        aware = base.replace(tzinfo=UTC)
    day, ex = cls_instant(aware.astimezone(UTC))
    return day, ex, "带时区"


def date_ym(s):
    """取出串里第一个日期的 (年, 月)，ISO 或 RFC 2822 写法都认；没有返回 None（给"观察值"表用）。"""
    m = ISO_RE.search(s)
    if m:
        return int(m.group(1)), int(m.group(2))
    m = RFC_RE.search(s)
    if m:
        return int(m.group(3)), _MONTHS[m.group(2).lower()]
    return None


def classify_iso(s, zlocal=False):
    """解析 ISO / EXIF / 'YYYY-MM-DD HH:MM:SS' 串（没有 ISO 日期时再试 RFC 2822 写法）。
    返回 (同一天?, exact?, 说明) 或 None（日期解析失败）。
    zlocal=True：带 Z 的值其实是本地时间（Word 的 w:date）。"""
    m = ISO_RE.search(s)
    if not m:
        return classify_rfc(s)
    try:
        y, mo, d = int(m.group(1)), int(m.group(2)), int(m.group(3))
        hh = int(m.group(4)) if m.group(4) is not None else None
        mi = int(m.group(5)) if m.group(5) is not None else 0
        ss = int(m.group(6)) if m.group(6) is not None else 0
        tz = m.group(7)
        if hh is None:
            if (y, mo, d) == (2024, 5, 20):
                return True, True, "仅日期"
            return False, False, ""
        if hh > 23 or mi > 59 or ss > 59:
            return None
        base = _dt.datetime(y, mo, d, hh, mi, ss)
    except ValueError:
        return None
    if tz is None:
        day, ex = cls_wall(base)
        return day, ex, "无时区"
    if tz == "Z":
        if zlocal:
            day, ex = cls_wall(base)
            return day, ex, "Z 但按本地时间写（w:date）"
        day, ex = cls_instant(base.replace(tzinfo=UTC))
        return day, ex, "UTC"
    sign = 1 if tz[0] == "+" else -1
    digits = tz[1:].replace(":", "")
    off = _dt.timedelta(hours=int(digits[:2]), minutes=int(digits[2:4]))
    aware = base.replace(tzinfo=_dt.timezone(sign * off))
    day, ex = cls_instant(aware.astimezone(UTC))
    return day, ex, "带偏移"


def classify_pdf_date(s):
    m = re.match(r"D:(\d{4})(\d\d)?(\d\d)?(\d\d)?(\d\d)?(\d\d)?([Zz+\-])?(?:(\d\d)'?)?(?:(\d\d)'?)?", s)
    if not m:
        return None
    try:
        y = int(m.group(1))
        mo = int(m.group(2) or 1)
        d = int(m.group(3) or 1)
        base = _dt.datetime(y, mo, d, int(m.group(4) or 0), int(m.group(5) or 0), int(m.group(6) or 0))
    except ValueError:
        return None
    sg = m.group(7)
    if sg in (None,):
        day, ex = cls_wall(base)
        return day, ex, base
    if sg in "Zz":
        return cls_instant(base.replace(tzinfo=UTC)) + (base,)
    off = _dt.timedelta(hours=int(m.group(8) or 0), minutes=int(m.group(9) or 0))
    off = off if sg == "+" else -off
    return cls_instant(base.replace(tzinfo=_dt.timezone(off)).astimezone(UTC)) + (base,)


# --------------------------------------------------------------------------------------
# 命中收集
# --------------------------------------------------------------------------------------

class Collector:
    def __init__(self, industry, rel):
        self.industry = industry
        self.rel = rel
        self.rows = {}
        self.not_cov = []
        self.obs = collections.Counter()   # (机制, 年-月) -> 个数：解析器实际读到的时间取值（证明解析器没有静默失败）
        self.pending = []          # 兜底（raw_*）候选，等抽取文本出来后再决定要不要报
        self.explained = collections.defaultdict(list)   # member -> 结构化机制已报的原始串/数
        self.tc = ""
        self.pem_seen = set()      # 已核对过的 PEM 块（类型, 正文摘要），同一块在原始文本与抽取文本里只查一次
        self.fps = []              # --fingerprints：工具包指纹（只报告，不进命中表）

    def fp(self, member, kind, field, value):
        """记录一个工具包指纹（--fingerprints）；不加该选项时 FINGERPRINTS 为假，调用点已跳过。"""
        row = {"industry": self.industry, "file": member, "kind": kind, "field": field, "value": value[:120]}
        if not any(r["file"] == member and r["kind"] == kind and r["value"] == row["value"] for r in self.fps):
            self.fps.append(row)

    def add(self, member, mech, field, value, exact, n=1, n_exact=None, note="", legit=False, raw=None):
        if not legit:
            why = whitelist_reason(self.industry, self.rel, mech, field, value)
            if why:
                legit, note = True, "白名单：" + why
        key = (member, mech, bool(legit))
        ne = (n if exact else 0) if n_exact is None else n_exact
        r = self.rows.get(key)
        if r is None:
            r = {"industry": self.industry, "file": member, "mechanism": mech, "fields": [], "values": [],
                 "n": 0, "n_exact": 0, "note": note, "legit": bool(legit)}
            self.rows[key] = r
        r["n"] += n
        r["n_exact"] += ne
        if field and field not in r["fields"] and len(r["fields"]) < 6:
            r["fields"].append(field)
        if value not in r["values"] and len(r["values"]) < 3:
            r["values"].append(value)
        if note and note not in r["note"]:
            r["note"] = (r["note"] + "；" if r["note"] else "") + note
        if raw is not None:
            self.explained[member].append(raw)

    def seen(self, mech, y, mo=None):
        """记录解析器读到的一个时间值（年-月）；y 可以是 datetime/date。"""
        try:
            if mo is None:
                y, mo = y.year, y.month
            self.obs[(mech, "%04d-%02d" % (y, mo))] += 1
        except Exception:  # noqa: BLE001
            self.obs[(mech, "无效")] += 1

    def skip(self, member, why):
        self.not_cov.append("%s：%s" % (member, why))


def member_name(rel, name):
    if name == rel or name.startswith(rel + "!"):
        return name
    return rel + "!" + name


# --------------------------------------------------------------------------------------
# 容器：zip / tar / gzip / 7z / rar
# --------------------------------------------------------------------------------------

def _iter_extra(extra):
    i = 0
    while i + 4 <= len(extra):
        tag, sz = struct.unpack("<HH", extra[i:i + 4])
        yield tag, extra[i + 4:i + 4 + sz]
        i += 4 + sz


def scan_zip(c, member, data):
    try:
        zf = zipfile.ZipFile(io.BytesIO(data))
    except Exception as e:  # noqa: BLE001
        c.skip(member, "zip 无法打开（%s）" % e)
        return
    total = 0
    same_day = collections.Counter()          # 2024-05-20 的 (时, 分, 秒) -> 条目数；09:30:00 是默认值，其余是同一天的其他时刻
    extra_hits = collections.Counter()
    for zi in zf.infolist():
        total += 1
        y, mo, d, h, mi, s = zi.date_time
        c.seen("zip_member_mtime", y, mo)
        if (y, mo, d) == (2024, 5, 20):
            same_day[(h, mi, s)] += 1
        for tag, body in _iter_extra(zi.extra or b""):
            vals = []
            if tag == 0x5455 and body:
                fl, pos = body[0], 1
                for bit in (1, 2, 4):
                    if fl & bit and pos + 4 <= len(body):
                        vals.append(unix_to_utc(struct.unpack("<I", body[pos:pos + 4])[0]))
                        pos += 4
            elif tag == 0x000A and len(body) >= 8:
                pos = 4
                while pos + 4 <= len(body):
                    at, asz = struct.unpack("<HH", body[pos:pos + 4])
                    if at == 1 and asz >= 24:
                        for k in range(3):
                            vals.append(ft_to_utc(struct.unpack("<Q", body[pos + 4 + 8 * k:pos + 12 + 8 * k])[0]))
                    pos += 4 + asz
            for v in vals:
                dd, ee = cls_instant(v)
                if dd:
                    extra_hits[(fmt_dt(v), ee)] += 1
    for (h, mi, s), n in sorted(same_day.items()):
        is_def = (h, mi, s) == (9, 30, 0)
        # 每个不同的时刻单独一行，白名单只能放行它认得的那个时刻，同一个 zip 里别的时刻照常报
        val = "2024-05-20 %02d:%02d:%02d%s 共 %d/%d 个条目" % (h, mi, s, "（DOS 本地，默认值）" if is_def else "", n, total)
        c.add(member, "zip_member_mtime", "ZipInfo.date_time", val, is_def, n=n, raw="2024-05-20")
    for (v, e), n in extra_hits.items():
        c.add(member, "zip_extra_time", "extra 0x5455/0x000A", v, e, n=n)


def scan_tar(c, member, data):
    try:
        tf = tarfile.open(fileobj=io.BytesIO(data), mode="r:")
        members = tf.getmembers()
    except Exception as e:  # noqa: BLE001
        c.skip(member, "tar 无法打开（%s）" % e)
        return
    total = ex = day = 0
    sample = None
    for ti in members:
        total += 1
        cands = [("mtime", ti.mtime)]
        for k in ("atime", "ctime", "mtime"):
            if k in (ti.pax_headers or {}):
                try:
                    cands.append(("pax." + k, float(ti.pax_headers[k])))
                except ValueError:
                    pass
        for k, v in cands:
            u = unix_to_utc(v)
            if u:
                c.seen("tar_mtime", u)
            dd, ee = cls_instant(u)
            if dd:
                if ee:
                    ex += 1
                else:
                    day += 1
                    sample = sample or fmt_dt(u)
    if ex or day:
        c.add(member, "tar_mtime", "TarInfo.mtime", "2024-05-20T01:30:00Z（Unix 1716168600）" if ex else sample,
              ex > 0, n=ex + day, n_exact=ex, note="共 %d 个成员" % total)


def scan_gzip(c, member, data):
    if len(data) < 10 or data[:2] != b"\x1f\x8b":
        return
    mt = struct.unpack("<I", data[4:8])[0]
    if not mt:
        c.obs[("gzip_mtime", "MTIME=0")] += 1
    if mt:
        u = unix_to_utc(mt)
        c.seen("gzip_mtime", u)
        dd, ee = cls_instant(u)
        if dd:
            c.add(member, "gzip_mtime", "gzip 头 MTIME", "%d = %s" % (mt, fmt_dt(u)), ee)


def _7z_times(data, password):
    from fmtkit import extract as X
    if data[:6] != b"7z\xbc\xaf\x27\x1c":
        raise ValueError("不是 7z")
    sz = X.SevenZip.__new__(X.SevenZip)
    sz.data, sz.password, sz.problems, sz.files, sz.encrypted = data, password, [], [], False
    nofs, nsize, _ = struct.unpack("<QQI", data[12:32])
    hb = data[32 + nofs:32 + nofs + nsize]
    if nsize == 0:
        return [], {}
    r = X._B(hb)
    t = r.byte()
    guard = 0
    while t == 0x17:
        guard += 1
        if guard > 4:
            raise ValueError("编码头嵌套过多")
        si = sz._streams_info(r)
        hb = b"".join(sz._unpack_all(si))
        r = X._B(hb)
        t = r.byte()
    if t != 0x01:
        raise ValueError("未知头类型")
    t = r.byte()
    if t == 0x02:
        while r.byte() != 0:
            r.bytes(r.num())
        t = r.byte()
    if t == 0x03:
        sz._streams_info(r)
        t = r.byte()
    if t == 0x04:
        sz._streams_info(r)
        t = r.byte()
    names, times = [], {}
    if t == 0x05:
        n = r.num()
        while True:
            pt = r.byte()
            if pt == 0:
                break
            size = r.num()
            body = X._B(r.bytes(size))
            if pt == 0x11:
                body.byte()
                names = body.b[body.p:].decode("utf-16-le").split("\x00")[:n]
            elif pt in (0x12, 0x13, 0x14):
                alldef = body.byte()
                defined = [True] * n if alldef else X._bits(body, n)
                body.byte()
                times[pt] = [body.u64() if defined[i] else None for i in range(n)]
    return names, times


def _find_7z_exe():
    """找能执行 `l -slt` 的 7-Zip 命令行。先问 fmtkit.extract.find_7z_tool()（它也可能返回 bsdtar / tar.exe，
    那些不支持 -slt，所以只认文件名以 7z 开头的），再依次试 7zz、7za、7z（PATH）与 Windows 默认安装路径。"""
    import shutil
    cands = []
    try:
        from fmtkit import extract as X
        tool = X.find_7z_tool() if hasattr(X, "find_7z_tool") else None
        if tool:
            cands.append(tool[0])
    except Exception:  # noqa: BLE001
        pass
    for name in ("7zz", "7za", "7z"):
        w = shutil.which(name)
        if w:
            cands.append(w)
    for var in ("ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"):
        base = os.environ.get(var)
        if base:
            cands.append(os.path.join(base, "7-Zip", "7z.exe"))
    cands.append(r"C:\Program Files\7-Zip\7z.exe")
    for cand in cands:
        if cand and os.path.isfile(cand) and os.path.basename(cand).lower().startswith("7z"):
            return cand
    return None


def _7z_external(data, password):
    """7z 头无法自行解析时的回退：调用 7-Zip 的 `l -slt` 取出 Modified/Created/Accessed 的字符串。
    返回 [(种类, "YYYY-MM-DD HH:MM:SS"), ...]；没有 7-Zip 或调用失败返回 None。
    注意：7-Zip 打印的是**本机时区**的墙上时间（不是 +08:00），要用 _classify_7z_local 换算后再判断。"""
    exe = _find_7z_exe()
    if not exe:
        return None
    import tempfile
    with tempfile.TemporaryDirectory(prefix="rs7z_") as td:
        fp = os.path.join(td, "in.7z")
        with open(fp, "wb") as f:
            f.write(data)
        cmd = [exe, "l", "-slt", "-y"] + (["-p" + password] if password else []) + [fp]
        try:
            out = subprocess.run(cmd, stdin=subprocess.DEVNULL, capture_output=True, timeout=60).stdout.decode("utf-8", "replace")
        except Exception:  # noqa: BLE001
            return None
    res = []
    for m in re.finditer(r"(?m)^(Modified|Created|Accessed) = (\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)", out):
        res.append((m.group(1), m.group(2)))
    return res


def _classify_7z_local(s):
    """把 7-Zip 打印的本机时区墙上时间换算成 UTC 瞬间再判断。返回 (同一天?, exact?, 需人工核对?, 说明)。
    两种换算都试：按那一天的时区规则（datetime.astimezone，含夏令时），以及按当前时区偏移（Windows 版 7-Zip
    用 FileTimeToLocalFileTime，只认当前偏移）。两者一致才给出确定结论；不一致、或本机换算失败时，
    只要字符串日期在 2024-05-19..21 之间就标"需人工核对"，不做 exact 判断。"""
    import time
    try:
        naive = _dt.datetime.strptime(s, "%Y-%m-%d %H:%M:%S")
    except ValueError:
        return False, False, False, ""
    near = _dt.date(2024, 5, 19) <= naive.date() <= _dt.date(2024, 5, 21)
    cands = []
    try:
        cands.append(naive.astimezone(UTC))
    except (OverflowError, OSError, ValueError):
        pass
    try:
        off = -(time.altzone if time.localtime().tm_isdst > 0 else time.timezone)
        cands.append(naive.replace(tzinfo=_dt.timezone(_dt.timedelta(seconds=off))).astimezone(UTC))
    except (OverflowError, OSError, ValueError):
        pass
    if not cands:
        return near, False, near, "本机时区换算失败，需人工核对" if near else ""
    cls = {cls_instant(u) for u in cands}
    if len(cls) == 1:
        dd, ee = next(iter(cls))
        return dd, ee, False, "7-Zip 按本机时区显示，已换算为 UTC %s" % fmt_dt(cands[0])
    dd = any(d for d, _e in cls)
    return dd or near, False, dd or near, "本机时区换算有歧义（夏令时），需人工核对" if (dd or near) else ""


def scan_7z(c, member, data, pw):
    try:
        names, times = _7z_times(data, pw)
    except Exception as e:  # noqa: BLE001
        res = _7z_external(data, pw)
        if res is None:
            c.skip(member, "7z 头无法读取（%s），也没有可用的 7z.exe 交叉核对" % e)
            return
        manual = 0
        for kind, s in res:
            dd, ee, man, note = _classify_7z_local(s)
            if dd:
                c.add(member, "7z_time", "7z.exe l -slt " + kind, s + "（本机时区）", ee and not man, note=note)
            if man:
                manual += 1
        if manual:
            c.skip(member, "7z 时间经 7z.exe 回退读取，本机时区换算有歧义，%d 个值需人工核对" % manual)
        return
    for pt, vals in times.items():
        lab = {0x12: "kCTime", 0x13: "kATime", 0x14: "kMTime"}[pt]
        for i, v in enumerate(vals):
            if v is None:
                continue
            u = ft_to_utc(v)
            if u:
                c.seen("7z_time", u)
            dd, ee = cls_instant(u)
            if dd:
                c.add(member, "7z_time", lab, "%d = %s" % (v, fmt_dt(u)), ee)
                break


def _rar_vint(d, p):
    v = sh = 0
    while True:
        b = d[p]
        p += 1
        v |= (b & 0x7F) << sh
        sh += 7
        if not b & 0x80:
            return v, p


def scan_rar(c, member, data):
    if data[:8] != b"Rar!\x1a\x07\x01\x00":
        c.skip(member, "RAR4 或未知版本，时间字段未解析")
        return
    pos = 8
    seen = 0
    try:
        while pos + 7 < len(data):
            p = pos + 4
            hsz, p = _rar_vint(data, p)
            hs, he = p, p + hsz
            htype, q = _rar_vint(data, hs)
            hflags, q = _rar_vint(data, q)
            extra = dsz = 0
            if hflags & 1:
                extra, q = _rar_vint(data, q)
            if hflags & 2:
                dsz, q = _rar_vint(data, q)
            if htype in (2, 3):
                ff, q = _rar_vint(data, q)
                _u, q = _rar_vint(data, q)
                _a, q = _rar_vint(data, q)
                times = []
                if ff & 2:
                    times.append(("mtime", unix_to_utc(struct.unpack("<I", data[q:q + 4])[0])))
                    q += 4
                if ff & 4:
                    q += 4
                _ci, q = _rar_vint(data, q)
                _ho, q = _rar_vint(data, q)
                nl, q = _rar_vint(data, q)
                q += nl
                if extra:
                    e = he - extra
                    while e < he:
                        rs, e2 = _rar_vint(data, e)
                        rend = e2 + rs
                        rt, e3 = _rar_vint(data, e2)
                        if rt == 3:
                            fl, e3 = _rar_vint(data, e3)
                            for bit, nm in ((2, "mtime"), (4, "ctime"), (8, "atime")):
                                if fl & bit:
                                    if fl & 1:
                                        times.append((nm, unix_to_utc(struct.unpack("<I", data[e3:e3 + 4])[0])))
                                        e3 += 4
                                    else:
                                        times.append((nm, ft_to_utc(struct.unpack("<Q", data[e3:e3 + 8])[0])))
                                        e3 += 8
                        e = rend
                for nm, u in times:
                    if u:
                        c.seen("rar_mtime", u)
                    dd, ee = cls_instant(u)
                    if dd:
                        seen += 1
                        c.add(member, "rar_mtime", "RAR5 文件头 " + nm, fmt_dt(u), ee)
            pos = he + dsz
            if htype == 5:
                break
    except (IndexError, struct.error):
        c.skip(member, "RAR5 头解析中断")


# --------------------------------------------------------------------------------------
# PDF
# --------------------------------------------------------------------------------------

def scan_pdf(c, member, data, pw):
    from fmtkit import extract as X
    try:
        doc = X.PDFDoc(data, pw)
    except Exception as e:  # noqa: BLE001
        c.skip(member, "PDF 无法解析（%s）" % e)
        return
    if doc.encrypted and not doc.crypt:
        c.skip(member, "PDF 已加密且没有可用口令：Info 的 CreationDate/ModDate 是密文，未核对")
        return
    info_ref = doc.trailer.get("Info")
    info_num = info_ref.num if hasattr(info_ref, "num") else None
    enc_ref = doc.trailer.get("Encrypt")
    enc_num = enc_ref.num if hasattr(enc_ref, "num") else None

    def strings(o, d=0):
        if d > 40:
            return
        if isinstance(o, X.PStr):
            yield None, o
        elif isinstance(o, list):
            for x in o:
                yield from strings(x, d + 1)
        elif isinstance(o, dict):
            for k, v in o.items():
                if k in ("ID", "O", "U", "OE", "UE", "Perms"):
                    continue
                if isinstance(v, X.PStr):
                    yield k, v
                else:
                    for kk, vv in strings(v, d + 1):
                        yield (kk or k), vv

    try:
        objs = list(doc.all_objects())
    except Exception as e:  # noqa: BLE001
        c.skip(member, "PDF 对象遍历失败（%s）" % e)
        return
    for num, o in objs:
        if num == enc_num:
            continue
        d = o.d if isinstance(o, X.PStream) else o
        if isinstance(d, dict):
            for k, v in strings(d):
                try:
                    s = X.pdf_text_string(bytes(v))
                except Exception:  # noqa: BLE001
                    continue
                if FINGERPRINTS and num == info_num and k in ("Producer", "Creator") and "fmtkit" in s.lower():
                    c.fp(member, "pdf_producer" if k == "Producer" else "pdf_creator", "Info /" + k, s)
                if s.startswith("D:") and re.match(r"D:\d{4}", s):
                    r = classify_pdf_date(s)
                    if r:
                        c.seen("pdf_info" if (num == info_num or k in ("CreationDate", "ModDate")) else "pdf_date_string", r[2])
                    if r and r[0]:
                        mech = "pdf_info" if (num == info_num or k in ("CreationDate", "ModDate")) else "pdf_date_string"
                        c.add(member, mech, "/%s" % k, s, r[1], raw=s[2:10])
            if isinstance(o, X.PStream) and (d.get("Type") == "Metadata" or d.get("Subtype") == "XML"):
                try:
                    xmp = doc.stream_data(o).decode("utf-8", "replace")
                except Exception:  # noqa: BLE001
                    continue
                _xmp_scan(c, member, xmp, "pdf_xmp")
                if FINGERPRINTS:
                    for m in re.finditer(r"<(pdf:Producer|xmp:CreatorTool)[^>]*>([^<]*)<", xmp):
                        if "fmtkit" in m.group(2).lower():
                            c.fp(member, "pdf_producer" if m.group(1) == "pdf:Producer" else "pdf_creator", "XMP " + m.group(1), m.group(2).strip())


def _xmp_scan(c, member, xmp, mech):
    for m in re.finditer(r"<([\w:.-]+)[^>]*>\s*(\d{4}-\d\d-\d\d[^<]*)</", xmp):
        r = classify_iso(m.group(2))
        if r and r[0]:
            c.add(member, mech, m.group(1), m.group(2).strip(), r[1], raw=m.group(2)[:10])
    for m in re.finditer(r"([\w]+:[\w.-]+)\s*=\s*\"(\d{4}-\d\d-\d\d[^\"]*)\"", xmp):
        r = classify_iso(m.group(2))
        if r and r[0]:
            c.add(member, mech, m.group(1), m.group(2).strip(), r[1], raw=m.group(2)[:10])


# --------------------------------------------------------------------------------------
# 图片
# --------------------------------------------------------------------------------------

_TIFF_NAMES = {306: "DateTime", 36867: "DateTimeOriginal", 36868: "DateTimeDigitized", 29: "GPSDateStamp",
               0x9010: "OffsetTime", 0x0132: "DateTime"}
_TYPE_SIZE = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4, 10: 8, 11: 4, 12: 8}


def _tiff_scan(c, member, tiff, label):
    bo = tiff[:2]
    e = "<" if bo == b"II" else (">" if bo == b"MM" else None)
    if e is None or len(tiff) < 8:
        return
    off = struct.unpack(e + "I", tiff[4:8])[0]
    queue, seen = [(off, "IFD0")], set()
    while queue and len(seen) < 32:
        off, nm = queue.pop(0)
        if off in seen or off < 8 or off + 2 > len(tiff):
            continue
        seen.add(off)
        n = struct.unpack(e + "H", tiff[off:off + 2])[0]
        for i in range(min(n, 512)):
            ent = tiff[off + 2 + 12 * i:off + 14 + 12 * i]
            if len(ent) < 12:
                break
            tag, typ, cnt = struct.unpack(e + "HHI", ent[:8])
            val = ent[8:12]
            size = _TYPE_SIZE.get(typ, 1) * cnt
            if size <= 4:
                raw = val[:size]
            else:
                o = struct.unpack(e + "I", val)[0]
                raw = tiff[o:o + size]
            if tag in (0x8769, 0x8825, 0xA005, 0x014A) and typ in (4, 13):
                queue.append((struct.unpack(e + "I", val)[0], "sub"))
            if typ == 2:
                s = raw.split(b"\x00")[0].decode("latin-1")
                r = classify_iso(s) if re.search(r"\d{4}[:\-]\d\d[:\-]\d\d", s) else None
                if r:
                    mm = ISO_RE.search(s)
                    c.seen("image_exif", int(mm.group(1)), int(mm.group(2)))
                if r and r[0]:
                    c.add(member, "image_exif", "%s %s(%d)" % (label, _TIFF_NAMES.get(tag, "tag"), tag), s, r[1], raw=s[:10])
            elif tag == 700:
                _xmp_scan(c, member, raw.decode("utf-8", "replace"), "image_xmp")
        nxt_off = off + 2 + 12 * n
        if nxt_off + 4 <= len(tiff):
            nxt = struct.unpack(e + "I", tiff[nxt_off:nxt_off + 4])[0]
            if nxt:
                queue.append((nxt, "next"))


def _exif_blob(c, member, blob, label):
    if blob.startswith(b"Exif\x00\x00"):
        blob = blob[6:]
    _tiff_scan(c, member, blob, label)


def _gif_comments(c, member, d):
    """按块结构走一遍 GIF，只读注释扩展（0x21 0xFE）与应用扩展里的文本（XMP 等）。"""
    if len(d) < 13 or d[:3] != b"GIF":
        return
    p = 13
    if d[10] & 0x80:
        p += 3 * (1 << ((d[10] & 7) + 1))
    while p < len(d):
        b = d[p]
        if b == 0x3B:
            return
        if b == 0x21 and p + 2 <= len(d):
            label = d[p + 1]
            p += 2
            body = b""
            if label == 0xFF and p < len(d):
                p += 1 + d[p]                       # 应用标识块
            while p < len(d) and d[p]:
                body += d[p + 1:p + 1 + d[p]]
                p += 1 + d[p]
            p += 1
            if label in (0xFE, 0xFF):
                s = body.decode("latin-1")
                if re.search(r"\d{4}[:\-/]\d\d[:\-/]\d\d", s):
                    r = classify_iso(s)
                    if r and r[0]:
                        c.add(member, "image_text", "GIF 扩展 0x%02X" % label, s[:60], r[1])
        elif b == 0x2C and p + 10 <= len(d):
            lct = d[p + 9]
            p += 10
            if lct & 0x80:
                p += 3 * (1 << ((lct & 7) + 1))
            p += 1
            while p < len(d) and d[p]:
                p += 1 + d[p]
            p += 1
        else:
            return


def scan_image(c, member, data, kind):
    try:
        if kind == "jpeg":
            i = 2
            while i + 4 <= len(data) and data[i] == 0xFF:
                mk = data[i + 1]
                if mk in (0xD8, 0x01) or 0xD0 <= mk <= 0xD7:
                    i += 2
                    continue
                if mk in (0xD9, 0xDA):
                    break
                ln = struct.unpack(">H", data[i + 2:i + 4])[0]
                seg = data[i + 4:i + 2 + ln]
                i += 2 + ln
                if mk == 0xE1 and seg.startswith(b"Exif\x00\x00"):
                    _exif_blob(c, member, seg, "JPEG APP1")
                elif mk == 0xE1 and seg.startswith(b"http://ns.adobe.com/xap/1.0/"):
                    _xmp_scan(c, member, seg[29:].decode("utf-8", "replace"), "image_xmp")
                elif mk == 0xFE:
                    s = seg.decode("latin-1")
                    r = classify_iso(s) if re.search(r"\d{4}[:\-/]\d\d[:\-/]\d\d", s) else None
                    if r and r[0]:
                        c.add(member, "image_text", "JPEG COM", s[:60], r[1])
        elif kind == "tiff":
            _tiff_scan(c, member, data, "TIFF")
        elif kind == "png":
            p = 8
            while p + 8 <= len(data):
                ln = struct.unpack(">I", data[p:p + 4])[0]
                tp = data[p + 4:p + 8]
                body = data[p + 8:p + 8 + ln]
                p += 12 + ln
                if tp == b"tIME" and len(body) == 7:
                    y, mo, d, h, mi, s = struct.unpack(">HBBBBB", body)
                    try:
                        dd, ee = cls_instant(_dt.datetime(y, mo, d, h, mi, s, tzinfo=UTC))      # tIME 是 UTC 瞬间
                    except ValueError:
                        continue
                    c.seen("png_time", y, mo)
                    if dd:
                        c.add(member, "png_time", "tIME(UTC)", "%04d-%02d-%02d %02d:%02d:%02d" % (y, mo, d, h, mi, s), ee)
                elif tp in (b"tEXt", b"zTXt", b"iTXt"):
                    key, _, rest = body.partition(b"\x00")
                    txt = rest
                    if tp == b"zTXt" and rest:
                        try:
                            txt = zlib.decompress(rest[1:])
                        except zlib.error:
                            txt = b""
                    elif tp == b"iTXt" and len(rest) >= 2:
                        cf = rest[0]
                        rest2 = rest[2:]
                        _lang, _, rest2 = rest2.partition(b"\x00")
                        _tk, _, rest2 = rest2.partition(b"\x00")
                        txt = zlib.decompress(rest2) if cf else rest2
                    s = txt.decode("utf-8", "replace")
                    if key == b"XML:com.adobe.xmp":
                        _xmp_scan(c, member, s, "image_xmp")
                    elif re.search(r"\d{4}[:\-/]\d\d[:\-/]\d\d", s):
                        r = classify_iso(s)
                        if r and r[0]:
                            c.add(member, "image_text", "PNG %s %s" % (tp.decode(), key.decode("latin-1")), s[:60], r[1])
                elif tp == b"eXIf":
                    _tiff_scan(c, member, body, "PNG eXIf")
        elif kind == "webp":
            p = 12
            while p + 8 <= len(data):
                tp = data[p:p + 4]
                ln = struct.unpack("<I", data[p + 4:p + 8])[0]
                body = data[p + 8:p + 8 + ln]
                p += 8 + ln + (ln & 1)
                if tp == b"EXIF":
                    _exif_blob(c, member, body, "WebP EXIF")
                elif tp == b"XMP ":
                    _xmp_scan(c, member, body.decode("utf-8", "replace"), "image_xmp")
        elif kind == "gif":
            _gif_comments(c, member, data)
    except (struct.error, IndexError, zlib.error, ValueError) as e:
        c.skip(member, "%s 元数据解析中断（%s）" % (kind, e))


# --------------------------------------------------------------------------------------
# CFB（doc / xls / et / msg / vbaProject.bin）
# --------------------------------------------------------------------------------------

_FMTID_SUMMARY = uuid.UUID("F29F85E0-4FF9-1068-AB91-08002B27B3D9")
_PIDSI = {11: "last_printed", 12: "create_dtm", 13: "lastsave_dtm"}
_MSG_TAGS = {0x0039: "ClientSubmitTime", 0x0E06: "MessageDeliveryTime", 0x3007: "CreationTime",
             0x3008: "LastModificationTime", 0x0015: "StartDate", 0x0017: "x", 0x0048: "x", 0x0049: "x"}


def _propsets(b):
    out = []
    if len(b) < 48 or struct.unpack("<H", b[:2])[0] != 0xFFFE:
        return out
    n = struct.unpack("<I", b[24:28])[0]
    for i in range(min(n, 4)):
        fm = b[28 + i * 20:44 + i * 20]
        off = struct.unpack("<I", b[44 + i * 20:48 + i * 20])[0]
        if off + 8 > len(b):
            continue
        _sz, np_ = struct.unpack("<II", b[off:off + 8])
        fid = uuid.UUID(bytes_le=fm)
        for j in range(min(np_, 1024)):
            q = off + 8 + 8 * j
            if q + 8 > len(b):
                break
            pid, po = struct.unpack("<II", b[q:q + 8])
            p = off + po
            if p + 8 > len(b):
                continue
            vt = struct.unpack("<H", b[p:p + 2])[0]
            if vt == 0x40 and p + 12 <= len(b):
                out.append((fid, pid, vt, struct.unpack("<Q", b[p + 4:p + 12])[0]))
            elif vt == 0x07 and p + 12 <= len(b):
                out.append((fid, pid, vt, struct.unpack("<d", b[p + 4:p + 12])[0]))
            elif vt in (0x1E, 0x1F) and p + 8 <= len(b):
                ln = struct.unpack("<I", b[p + 4:p + 8])[0]
                raw = b[p + 8:p + 8 + (ln * 2 if vt == 0x1F else ln)]
                s = raw.decode("utf-16-le", "replace") if (vt == 0x1F or raw[:1] == b"\x00" or len(raw) > 1 and raw[1:2] == b"\x00") else raw.decode("latin-1")
                out.append((fid, pid, vt, s.rstrip("\x00")))
    return out


def scan_cfb(c, member, data, kind):
    from fmtkit import extract as X
    try:
        cf = X.CFB(data)
    except Exception as e:  # noqa: BLE001
        c.skip(member, "CFB 无法解析（%s）" % e)
        return
    # 目录项 FILETIME
    try:
        dstart = struct.unpack("<I", data[48:52])[0]
        ddata = b"".join(cf._sector(s) for s in cf.chain(dstart, "目录"))
        for i in range(len(ddata) // 128):
            e = ddata[i * 128:(i + 1) * 128]
            if e[66] == 0:
                continue
            ct, mt = struct.unpack("<QQ", e[100:116])
            nlen = struct.unpack("<H", e[64:66])[0]
            nm = e[:max(0, min(nlen, 64) - 2)].decode("utf-16-le", "replace")
            for lab, v in (("CTime", ct), ("MTime", mt)):
                if v:
                    u = ft_to_utc(v)
                    if u:
                        c.seen("cfb_dir_filetime", u)
                    dd, ee = cls_instant(u)
                    if dd:
                        c.add(member, "cfb_dir_filetime", "%s of %r" % (lab, nm), "%d = %s" % (v, fmt_dt(u)), ee, raw=v)
    except Exception as e:  # noqa: BLE001
        c.skip(member, "CFB 目录时间读取失败（%s）" % e)
    names = {p.rsplit("/", 1)[-1]: p for p in cf.streams}
    for path, sd in cf.streams.items():
        leaf = path.rsplit("/", 1)[-1]
        if FINGERPRINTS and leaf.startswith(("__substg1.0_1035", "__substg1.0_007D")):
            # msg 的 PidTagInternetMessageId（0x1035）与传输头（0x007D）里的 Message-ID
            txt = (sd.decode("utf-16-le", "replace") if leaf.upper().endswith("001F") else sd.decode("latin-1")).replace("\x00", "")
            for m in re.finditer(r"(?im)(?:^|message-id:[ \t]*)(<fmtkit\.[^>\r\n]*>?)", txt):
                c.fp(member, "message_id", "msg 0x%s Message-ID" % leaf[12:16], m.group(1))
        if leaf.startswith("\x05"):
            for fid, pid, vt, val in _propsets(sd):
                u = None
                label = ""
                if vt == 0x40:
                    if fid == _FMTID_SUMMARY and pid == 10:
                        continue
                    u = ft_to_utc(val)
                    if u:
                        c.seen("cfb_summary", u)
                    label = "%s PIDSI %d %s" % (leaf.strip("\x05"), pid, _PIDSI.get(pid, "")) if fid == _FMTID_SUMMARY else "%s pid %d" % (leaf.strip("\x05"), pid)
                    mech = "cfb_summary" if fid == _FMTID_SUMMARY or "Summary" in leaf else "cfb_userprops"
                    dd, ee = cls_instant(u)
                    if dd:
                        c.add(member, mech, label, "%d = %s" % (val, fmt_dt(u)), ee, raw=val)
                elif vt == 0x07:
                    try:
                        u = (_dt.datetime(1899, 12, 30) + _dt.timedelta(days=val))
                    except (OverflowError, ValueError):
                        continue
                    dd, ee = cls_wall(u)
                    if dd:
                        c.add(member, "cfb_userprops", "%s pid %d VT_DATE" % (leaf.strip("\x05"), pid), fmt_dt(u), ee)
                elif isinstance(val, str) and re.search(r"2024[-/.:]0?5[-/.:]0?20|20240520", val):
                    c.add(member, "cfb_userprops", "%s pid %d" % (leaf.strip("\x05"), pid), val[:60], True, raw=val[:8])
        elif leaf == "__properties_version1.0":
            parts = path.split("/")
            if len(parts) == 1:
                hdr = 32
            elif parts[-2].startswith(("__recip", "__attach")):
                hdr = 8
            else:
                hdr = 24
            for k in range(hdr, len(sd) - 15, 16):
                tag, _fl, val = struct.unpack("<IIQ", sd[k:k + 16])
                if tag & 0xFFFF == 0x0040 and val:
                    u = ft_to_utc(val)
                    if u:
                        c.seen("msg_prop", u)
                    dd, ee = cls_instant(u)
                    if dd:
                        c.add(member, "msg_prop", "0x%04X %s" % (tag >> 16, _MSG_TAGS.get(tag >> 16, "")),
                              "%d = %s" % (val, fmt_dt(u)), ee, raw=val)
    # Word Dop
    if "WordDocument" in names:
        try:
            wd = cf.streams[names["WordDocument"]]
            flags = struct.unpack("<H", wd[0x0A:0x0C])[0]
            tbl = cf.streams.get("1Table" if flags & 0x200 else "0Table")
            fc, lcb = struct.unpack("<II", wd[154 + 31 * 8:154 + 31 * 8 + 8])
            if tbl is not None and lcb >= 28 and fc + 28 <= len(tbl):
                for lab, off in (("dttmCreated", 20), ("dttmRevised", 24)):
                    v = struct.unpack("<I", tbl[fc + off:fc + off + 4])[0]
                    mi, hh, dd_, mo, yr = v & 0x3F, (v >> 6) & 0x1F, (v >> 11) & 0x1F, (v >> 16) & 0xF, ((v >> 20) & 0x1FF) + 1900
                    try:
                        w = _dt.datetime(yr, mo, dd_, hh, mi)
                    except ValueError:
                        continue
                    day, ex = cls_wall(w)
                    c.seen("word_dop", w)
                    if day:
                        c.add(member, "word_dop", "Dop." + lab, "%s（DTTM 0x%08X）" % (fmt_dt(w), v), ex, raw=v)
        except Exception as e:  # noqa: BLE001
            c.skip(member, "Word Dop 读取失败（%s）" % e)


# --------------------------------------------------------------------------------------
# 证书 / JKS / KDBX / p12
# --------------------------------------------------------------------------------------

_DER_TIME = re.compile(rb"\x17\x0d(\d{12})Z|\x18\x0f(\d{14})Z")


def der_times(c, member, blob, label="DER"):
    idx = 0
    for m in _DER_TIME.finditer(blob):
        idx += 1
        s = (m.group(1) or m.group(2)).decode("ascii")
        try:
            if len(s) == 12:
                yy = int(s[:2])
                dtv = _dt.datetime((2000 if yy < 50 else 1900) + yy, int(s[2:4]), int(s[4:6]), int(s[6:8]), int(s[8:10]), int(s[10:12]))
            else:
                dtv = _dt.datetime(int(s[:4]), int(s[4:6]), int(s[6:8]), int(s[8:10]), int(s[10:12]), int(s[12:14]))
        except ValueError:
            continue
        # 证书时间是 UTC 瞬间：UTC 视角或 +08:00 视角的日期任一落在 2024-05-20 都算同一天。
        # 本地午夜写法 datetime(2024,5,20) 在证书里是 240519160000Z（UTC 前一天 16:00），只比 UTC 日历日会漏掉。
        dd, ee = cls_instant(dtv.replace(tzinfo=UTC))
        c.seen("x509_time", dtv)
        if dd:
            c.add(member, "x509_time", "%s 时间 #%d" % (label, idx), s + "Z", ee, raw=s[:6] if len(s) == 12 else s[2:8])


def pem_der_times(c, member, text):
    for m in re.finditer(r"-----BEGIN ([A-Z0-9 ]+)-----(.*?)-----END \1-----", text, re.S):
        if "CERT" in m.group(1) or "CRL" in m.group(1) or "PKCS7" in m.group(1):
            try:
                der = base64.b64decode(re.sub(r"[^A-Za-z0-9+/=]", "", m.group(2)))
            except Exception:  # noqa: BLE001
                continue
            der_times(c, member, der, "PEM " + m.group(1))


def scan_jks(c, member, data):
    try:
        ver = struct.unpack(">I", data[4:8])[0]
        n = struct.unpack(">I", data[8:12])[0]
        p = 12
        for _ in range(n):
            tag = struct.unpack(">I", data[p:p + 4])[0]
            p += 4
            al = struct.unpack(">H", data[p:p + 2])[0]
            alias = data[p + 2:p + 2 + al].decode("utf-8", "replace")
            p += 2 + al
            ms = struct.unpack(">Q", data[p:p + 8])[0]
            p += 8
            u = unix_to_utc(ms / 1000.0)
            if u:
                c.seen("jks_entry", u)
            dd, ee = cls_instant(u)
            if dd:
                c.add(member, "jks_entry", "alias %s" % alias, "%d ms = %s" % (ms, fmt_dt(u)), ee, raw=ms)

            def utf():
                nonlocal p
                ln = struct.unpack(">H", data[p:p + 2])[0]
                p += 2 + ln

            if tag == 1:
                kl = struct.unpack(">I", data[p:p + 4])[0]
                p += 4 + kl
                nc = struct.unpack(">I", data[p:p + 4])[0]
                p += 4
                for _c in range(nc):
                    if ver == 2:
                        utf()
                    cl = struct.unpack(">I", data[p:p + 4])[0]
                    p += 4 + cl
            elif tag == 2:
                if ver == 2:
                    utf()
                cl = struct.unpack(">I", data[p:p + 4])[0]
                p += 4 + cl
            else:
                c.skip(member, "JKS/JCEKS 条目类型 %d：条目时间戳之后的条目未逐个解析" % tag)
                break
    except (struct.error, IndexError):
        c.skip(member, "JKS 条目解析中断")
    der_times(c, member, data, "JKS 内证书")


def _kdbx_time(tag, text):
    t = (text or "").strip()
    if not t:
        return None
    if re.match(r"\d{4}-\d\d-\d\dT", t):
        r = classify_iso(t)
        return r
    if re.fullmatch(r"[A-Za-z0-9+/]{11}=", t):
        try:
            secs = struct.unpack("<q", base64.b64decode(t))[0]
            u = (_dt.datetime(1, 1, 1) + _dt.timedelta(seconds=secs)).replace(tzinfo=UTC)
            dd, ee = cls_instant(u)
            return dd, ee, "KDBX4 base64 秒数 %d" % secs
        except Exception:  # noqa: BLE001
            return None
    return None


def scan_kdbx(c, member, data, pw):
    from fmtkit import extract as X
    if pw is None:
        c.skip(member, "KDBX 没有可用口令，条目时间在加密载荷里，未核对")
        return
    try:
        xml = X.kdbx_decrypt(data, pw)
    except Exception as e:  # noqa: BLE001
        c.skip(member, "KDBX 解密失败（%s）" % e)
        return
    root = X.xml_parse(xml)
    for el in root.iter():
        tag = X._local(el.tag)
        if len(list(el)) == 0 and (tag.endswith("Time") or tag.endswith("Changed")):
            r = _kdbx_time(tag, el.text)
            if r:
                mm = ISO_RE.search(el.text or "")
                if mm:
                    c.seen("kdbx_time", int(mm.group(1)), int(mm.group(2)))
                else:
                    c.obs[("kdbx_time", "base64 秒数")] += 1
            if r and r[0]:
                c.add(member, "kdbx_time", tag, (el.text or "").strip(), r[1], raw=(el.text or "")[:10])


_P12_CAPTURE = []


def scan_p12(c, member, data, pw):
    """p12 的证书包在加密的 SafeContents 里：用 extract 内部的解密函数解开后找 DER 时间。"""
    from fmtkit import extract as X
    der_times(c, member, data, "p12 外层")
    if pw is None:
        c.skip(member, "PKCS#12 没有可用口令，加密 SafeContents 里的证书有效期未核对")
        return
    orig = X._pbes2_decrypt
    cap = []

    def spy(alg, enc, password):
        out = orig(alg, enc, password)
        cap.append(out)
        return out
    X._pbes2_decrypt = spy
    try:
        ex = X.Extraction(password=pw)
        X._extract_p12(data, member, ex)
    finally:
        X._pbes2_decrypt = orig
    for blob in cap:
        der_times(c, member, blob, "p12 解密后")
    if not cap:
        c.skip(member, "PKCS#12 没有解出加密 SafeContents（口令不符或算法不支持）")


# --------------------------------------------------------------------------------------
# 文本类（xml / html / json / mime / drawio / rtf / text / pem）
# --------------------------------------------------------------------------------------

_XML_PAIR_ATTR = re.compile(r"([\w:.-]+)\s*=\s*([\"'])([^\"'<>]{0,200})\2")
_XML_PAIR_ELEM = re.compile(r"<([\w:.-]+)(?:\s[^>]*)?>([^<]{4,120})</\1>")
# 日期粗筛：值里出现默认日期的各种写法才进一步分类。除了 2024-05-20 本身，还要放行"UTC 写法的北京时间午夜"：
# 2024-05-19 16:00-23:59Z（= +08:00 的 2024-05-20 00:00-07:59，本地午夜 datetime(2024,5,20) 换成 UTC 的结果），
# 以及 RFC 2822 的 "19 May 2024 16-23:.." 与紧凑写法 20240519T16xxxx。
_UTC_PREV_SRC = (r"(?<!\d)2024-05-19[T ](?:1[6-9]|2[0-3]):"
                 r"|(?<!\d)19\s+May\s+2024\s+(?:1[6-9]|2[0-3]):"
                 r"|(?<!\d)20240519T?(?:1[6-9]|2[0-3])\d{4}(?!\d)")
_QUICK_DATE = re.compile(r"2024[-:/.]\s?0?5[-:/.]\s?0?20|20240520|(?<!\d)2024[-/.]5[-/.]20(?!\d)|May\s+20,?\s+2024|20\s+May\s+2024|"
                         + _UTC_PREV_SRC)
# "是不是一个真正的日期字段"：属性名/元素名里带日期含义。正文里碰巧长得像日期的文字不算（算 text 机制的观察值）。
_DATEISH = re.compile(r"date|time|stamp|created|modified|updated|expire|printed|birth|since|until|valid", re.I)
_BODY_MECHS = frozenset({"docx_revision", "odf_content", "ofd_date", "vsdx_meta", "xml_attr"})   # 部件里混着正文
_META_MECHS = frozenset({"ooxml_core", "ooxml_app", "ooxml_custom", "odf_meta"})                  # 整个部件都是元数据


def _is_date_field(local, is_attr, mech):
    """属性/元素名是否是真正的日期字段。w:date、w16cex:dateUtc、w:fullDate、office:date-value、dc:date、
    CreationDate、startedDateTime、createdAt……算；docx 里只认属性（<w:t> 里的正文不算）。"""
    if not (_DATEISH.search(local) or re.search(r"[a-z]At$", local) or local.lower() in ("dt", "ts", "ctime", "mtime", "atime")):
        return False
    return is_attr or mech != "docx_revision"


def _decode_text(data):
    from fmtkit import extract as X
    dec = X.decode_text(data)
    return dec[0] if dec else data.decode("utf-8", "replace")


def _xml_mech(low):
    base = low.rsplit("/", 1)[-1]
    if low.endswith("docprops/core.xml"):
        return "ooxml_core"
    if low.endswith("docprops/app.xml"):
        return "ooxml_app"
    if low.endswith("docprops/custom.xml"):
        return "ooxml_custom"
    if base == "meta.xml":
        return "odf_meta"
    if low.startswith("word/") or "/word/" in low:
        return "docx_revision"
    if "ofd" in low or low.startswith("doc_"):          # OFD 的页面也叫 Content.xml，要在 ODF 的 content.xml 之前判断
        return "ofd_date"
    if base == "content.xml" or base == "styles.xml":
        return "odf_content"
    if low.startswith("visio/") or "/visio/" in low:
        return "vsdx_meta"
    return "xml_attr"


def _xml_fingerprints(c, member, text, path_low):
    """--fingerprints：ODF meta.xml 的 meta:generator、OFD.xml 的 DocInfo Creator/CreatorVersion 里带 fmtkit 的值。"""
    base = path_low.rsplit("/", 1)[-1]
    if base == "meta.xml":
        for m in re.finditer(r"<meta:generator>([^<]*)</meta:generator>", text):
            if "fmtkit" in m.group(1).lower():
                c.fp(member, "odf_generator", "meta:generator", m.group(1).strip())
    elif base == "ofd.xml":
        for tag, kind in (("Creator", "ofd_creator"), ("CreatorVersion", "ofd_creator_version")):
            for m in re.finditer(r"<(?:[\w.-]+:)?%s>([^<]*)</(?:[\w.-]+:)?%s>" % (tag, tag), text):
                if "fmtkit" in m.group(1).lower():
                    c.fp(member, kind, "ofd:" + tag, m.group(1).strip())


def scan_xml_part(c, member, text, path_low):
    mech = _xml_mech(path_low)
    if FINGERPRINTS:
        _xml_fingerprints(c, member, text, path_low)
    pairs = [(m.group(1), m.group(3), True) for m in _XML_PAIR_ATTR.finditer(text)] + \
            [(m.group(1), m.group(2), False) for m in _XML_PAIR_ELEM.finditer(text)]
    for k, v, is_attr in pairs:
        if not _QUICK_DATE.search(v) and not re.match(r"\s*\d{4}-\d\d-\d\d", v):
            continue
        r = classify_iso(v, zlocal=(mech == "docx_revision"))
        # 观察值表：只把"真正的日期字段"记到该机制名下（元数据部件里的取值都算）；正文里长得像日期的文字记到 text
        real = mech in _META_MECHS or _is_date_field(k.rsplit(":", 1)[-1], is_attr, mech)
        if r:
            ym = date_ym(v)
            if ym:
                c.seen(mech if real else "text", ym[0], ym[1])
        if not r or not r[0]:
            continue
        note = r[2] if r[2] == "仅日期" else ""
        if mech in _META_MECHS or (real and mech != "xml_attr"):
            c.add(member, mech, k, v.strip(), r[1], note=note, raw=v.strip()[:10])
        else:
            # 正文里的日期：交给文本机制（抽取文本里有就不重复报；抽取文本里没有才单独报 xml_attr，不会漏）
            c.pending.append((member, "xml_attr", k, v.strip(), r[1], v.strip()))
    if path_low.rsplit("/", 1)[-1].startswith("sheet") and "xl/" in path_low:
        for m in re.finditer(r"<v>(45432(?:\.\d+)?)</v>", text):
            frac = float(m.group(1)) - 45432
            ex = abs(frac - (9 * 3600 + 30 * 60) / 86400.0) < 1e-6
            c.pending.append((member, "xlsx_serial", "sheet <v>", m.group(1), ex, m.group(1)))


# --------------------------------------------------------------------------------------
# fake_pem：PEM 外形但内容不是 DER（fmtkit 的 fake_pem 默认产物，如 write_ovpn 的 ca/cert/key 缺省）
# --------------------------------------------------------------------------------------

_PEM_BLOCK = re.compile(r"-----BEGIN ([A-Z0-9 ]+)-----(.*?)-----END \1-----", re.S)
# 只检查这些类型；OPENSSH PRIVATE KEY、OpenVPN Static key V1、PGP armor、PuTTY ppk 不在表内，自然跳过
_FAKE_PEM_LABELS = frozenset({"CERTIFICATE", "X509 CRL", "CERTIFICATE REQUEST", "NEW CERTIFICATE REQUEST", "PRIVATE KEY",
                              "RSA PRIVATE KEY", "EC PRIVATE KEY", "DSA PRIVATE KEY", "ENCRYPTED PRIVATE KEY",
                              "PUBLIC KEY", "RSA PUBLIC KEY"})
_PEM_RFC1421_HDR = re.compile(r"(?i)(?:Proc-Type|DEK-Info)\s*:")


def _der_minimal(der):
    """最小 DER 检查：首字节 0x30（SEQUENCE），长度是最短编码，且头+内容长度正好等于总长。返回 (通过?, 说明)。"""
    if len(der) < 2:
        return False, "只有 %d 字节" % len(der)
    if der[0] != 0x30:
        return False, "首字节 0x%02X 不是 DER SEQUENCE(0x30)" % der[0]
    b = der[1]
    if b < 0x80:
        n, hdr = b, 2
    else:
        k = b & 0x7F
        if k == 0 or k > 4 or len(der) < 2 + k:
            return False, "SEQUENCE 长度编码非法（0x%02X）" % b
        n = int.from_bytes(der[2:2 + k], "big")
        hdr = 2 + k
        if n < 0x80 or der[2] == 0:
            return False, "SEQUENCE 长度不是最短编码"
    if hdr + n != len(der):
        return False, "SEQUENCE 声明总长 %d 与实际 %d 字节不符" % (hdr + n, len(der))
    return True, ""


def scan_fake_pem(c, member, text):
    """text 里的 PEM 块（CERTIFICATE、各种 PRIVATE/PUBLIC KEY、CSR、CRL）：base64 解码后不是 DER SEQUENCE 就报 fake_pem。
    有 RFC 1421 头（Proc-Type/DEK-Info，传统加密 PEM）的块跳过。同一个块在原始文本与抽取文本里各出现一次只报一次。"""
    import hashlib
    if "\\n" in text:        # JSON / properties 里内嵌的 PEM 常把换行写成字面的 \n（反斜杠加 n）
        text = text.replace("\\r\\n", "\n").replace("\\n", "\n")
    for m in _PEM_BLOCK.finditer(text):
        label, body = m.group(1), m.group(2)
        if label not in _FAKE_PEM_LABELS or _PEM_RFC1421_HDR.search(body):
            continue
        clean = re.sub(r"\s+", "", body)
        key = (label, hashlib.sha1(clean.encode("utf-8", "replace")).hexdigest())
        if key in c.pem_seen:
            continue
        c.pem_seen.add(key)
        c.obs[("fake_pem", "PEM 块(已检查)")] += 1
        try:
            der = base64.b64decode(clean, validate=True)
        except Exception:  # noqa: BLE001
            c.add(member, "fake_pem", "PEM " + label, "%s：base64 无法解码（%d 字符）" % (label, len(clean)), False,
                  note="PEM 正文不是合法 base64，需人工核对")
            continue
        ok, why = _der_minimal(der)
        if not ok:
            c.add(member, "fake_pem", "PEM " + label, "%s %d 字节：%s" % (label, len(der), why), True,
                  note="PEM 外形但内容不是 DER（fmtkit fake_pem 默认产物）")


def scan_textual(c, member, data, kind, name_low):
    text = _decode_text(data)
    if kind == "mime" or name_low.endswith((".eml", ".mht", ".mhtml")):
        for m in re.finditer(r"(?im)^((?:resent-)?date|delivery-date|x-[a-z-]*date):[ \t]*(.+)$", text):
            try:
                import email.utils
                u = email.utils.parsedate_to_datetime(m.group(2).strip())
            except Exception:  # noqa: BLE001
                continue
            if u.tzinfo is None:
                u = u.replace(tzinfo=UTC)
            dd, ee = cls_instant(u.astimezone(UTC))
            c.seen("mime_date_header", u)
            if dd:
                c.add(member, "mime_date_header", m.group(1), m.group(2).strip(), ee, raw="20 May 2024")
        for m in re.finditer(r";[ \t]*((?:Mon|Tue|Wed|Thu|Fri|Sat|Sun),\s+\d{1,2}\s+[A-Z][a-z]{2}\s+\d{4}\s+\d\d:\d\d:\d\d\s+[+-]\d{4})", text):
            try:
                import email.utils
                u = email.utils.parsedate_to_datetime(m.group(1))
            except Exception:  # noqa: BLE001
                continue
            if u.tzinfo is None:           # "-0000"（未知时区）解析成无时区值：按 UTC，绝不能让 astimezone 用本机时区
                u = u.replace(tzinfo=UTC)
            dd, ee = cls_instant(u.astimezone(UTC))
            c.seen("mime_received_date", u)
            if dd:
                c.add(member, "mime_received_date", "Received", m.group(1), ee, raw="20 May 2024")
    if FINGERPRINTS:
        for m in re.finditer(r"(?im)^message-id:[ \t]*(<fmtkit\.[^>\r\n]*>?)", text):
            c.fp(member, "message_id", "Message-ID", m.group(1))
    if kind == "drawio" or "<mxfile" in text[:600]:
        for m in re.finditer(r"<mxfile[^>]*\smodified=\"([^\"]+)\"", text):
            r = classify_iso(m.group(1))
            mm = ISO_RE.search(m.group(1))
            if mm:
                c.seen("drawio_modified", int(mm.group(1)), int(mm.group(2)))
            if r and r[0]:
                c.add(member, "drawio_modified", "mxfile@modified", m.group(1), r[1], raw=m.group(1)[:10])
        if FINGERPRINTS:
            tag = re.search(r"<mxfile\b[^>]*>", text)
            if tag:
                for attr, fkind in (("host", "drawio_host"), ("agent", "drawio_agent")):
                    mm = re.search(r"\s%s=\"([^\"]*)\"" % attr, tag.group(0))
                    if mm and "fmtkit" in mm.group(1).lower():
                        c.fp(member, fkind, "mxfile@" + attr, mm.group(1))
    if kind == "rtf" or text.lstrip()[:5] == "{\\rtf":
        for m in re.finditer(r"\\(creatim|revtim|printim|buptim)\\yr(\d+)\\mo(\d+)\\dy(\d+)(?:\\hr(\d+))?(?:\\min(\d+))?(?:\\sec(\d+))?", text):
            try:
                w = _dt.datetime(int(m.group(2)), int(m.group(3)), int(m.group(4)), int(m.group(5) or 0), int(m.group(6) or 0), int(m.group(7) or 0))
            except ValueError:
                continue
            dd, ee = cls_wall(w)
            c.seen("rtf_creatim", w)
            if dd:
                c.add(member, "rtf_creatim", "\\" + m.group(1), fmt_dt(w), ee, raw="2024")
    if '"startedDateTime"' in text:
        for m in re.finditer(r"\"startedDateTime\"\s*:\s*\"([^\"]+)\"", text):
            r = classify_iso(m.group(1))
            mm = ISO_RE.search(m.group(1))
            if mm:
                c.seen("har_started", int(mm.group(1)), int(mm.group(2)))
            if r and r[0]:
                c.add(member, "har_started", "startedDateTime", m.group(1), r[1], raw=m.group(1)[:10])
    if "-----BEGIN " in text:
        pem_der_times(c, member, text)
        scan_fake_pem(c, member, text)
    if kind in ("xml", "html") or name_low.endswith((".xml", ".rels", ".vml", ".ofd")):
        scan_xml_part(c, member, text, name_low)
    elif _QUICK_DATE.search(text):
        for m in _QUICK_DATE.finditer(text):
            c.pending.append((member, "raw_text", "text", text[max(0, m.start() - 12):m.end() + 14].replace("\n", " "), None, m.group(0)))
            break


# --------------------------------------------------------------------------------------
# 兜底：按字节找默认值的各种写法（只对没有专门解析器、也不是被递归展开的容器的成员）
# --------------------------------------------------------------------------------------

_NET_ASCII = re.compile(rb"2024[-:/.]0?5[-:/.]0?20|(?<!\d)20240520|May\s+20,?\s+2024|20\s+May\s+2024"
                        rb"|(?<!\d)240520[0-9]{6}Z|(?<!\d)240519(?:1[6-9]|2[0-3])[0-9]{4}Z|" + _UTC_PREV_SRC.encode("ascii"))
_FT_BYTES = struct.pack("<Q", DEF_FILETIME)
_MS_BE = struct.pack(">Q", DEF_UNIX * 1000)
_MS_LE = struct.pack("<Q", DEF_UNIX * 1000)
_U32_LE = struct.pack("<I", DEF_UNIX)
_TEXTUAL_KINDS = frozenset({"xml", "html", "json", "mime", "drawio", "text", "pem", "ppk", "rtf"})
_ARCHIVE_KINDS = frozenset({"zip", "docx", "docm", "xlsx", "xlsm", "xlsb", "pptx", "pptm", "vsdx", "vsdm", "ooxml", "odt", "ods",
                            "odp", "odg", "odf", "ofd", "jar", "epub", "tar", "tgz", "tbz2", "txz", "gzip", "bz2", "xz", "7z", "rar",
                            "ooxml-encrypted", "pdf"})


def raw_net(c, member, data, kind):
    if kind in _ARCHIVE_KINDS or kind in _TEXTUAL_KINDS:
        return
    ex = c.explained.get(member, [])

    def explained(tok):
        if isinstance(tok, str):
            return any(isinstance(x, str) and tok and (tok in x or x in tok) for x in ex)
        return tok in ex
    for m in _NET_ASCII.finditer(data):
        tok = m.group(0).decode("ascii", "replace")
        if not explained(tok):
            c.pending.append((member, "raw_ascii", "bytes", data[max(0, m.start() - 10):m.end() + 12].decode("latin-1").replace("\n", " "), None, tok))
            break
    if b"2\x000\x002\x004\x00" in data:
        s = data.decode("utf-16-le", "ignore")
        m = _QUICK_DATE.search(s)
        if m and not explained(m.group(0)):
            c.pending.append((member, "raw_utf16le", "bytes", s[max(0, m.start() - 10):m.end() + 12].replace("\n", " "), None, m.group(0)))
    for lab, pat, val in (("FILETIME LE", _FT_BYTES, DEF_FILETIME), ("毫秒 BE", _MS_BE, DEF_UNIX * 1000), ("毫秒 LE", _MS_LE, DEF_UNIX * 1000)):
        if pat in data and not explained(val) and val not in ex:
            c.add(member, "raw_binary", lab, "%d @0x%X" % (val, data.find(pat)), True, raw=val)
    if kind in ("binary", "evtx", "mdb", "accdb", "kdb", "bplist", "cfb") and _U32_LE in data:
        c.add(member, "raw_binary", "Unix u32 LE", "%d @0x%X" % (DEF_UNIX, data.find(_U32_LE)), True, note="4 字节，可能是巧合，需人工核对")


# --------------------------------------------------------------------------------------
# 文本残留
# --------------------------------------------------------------------------------------

TEXT_PATS = [
    ("date_iso", re.compile(r"(?<!\d)2024\s*[-/.年]\s*0?5\s*[-/.月]\s*0?20(?!\d)")),
    ("date_compact", re.compile(r"(?<!\d)20240520(?:\d{6})?(?!\d)")),
    ("date_en", re.compile(r"\bMay\.?\s+0?20(?:st|th)?,?\s+2024\b|\b0?20(?:th)?\s+May\.?,?\s+2024\b|\b20[-/]May[-/]2024\b", re.I)),
    ("date_utc_prev", re.compile(_UTC_PREV_SRC)),
    ("der_time", re.compile(r"(?<!\d)(?:20)?(?:240520\d{6}|240519(?:1[6-9]|2[0-3])\d{4})Z")),
    ("copyright_2024", re.compile(r"(?:©|\(c\)|Copyright|版权所有)[^\n]{0,40}?2024", re.I)),
    ("pct2", re.compile(r"\d%%")),
]
_EPOCH_RE = re.compile(r"(?<![\d.])(1716[12]\d{5}|1716[12]\d{8})(?!\d)")
_LEAK_PATS = [("lcbnk", re.compile(r"lcbnk", re.I))]
# --extra-leaks：澜川银行相关字样（保险、证券里作为合作银行出现是合法的业务引用，需人工判断）
_EXTRA_LEAK_PATS = [("lanchuan_ref", re.compile(r"lanchuan|澜川", re.I))]
EXTRA_LEAKS = False
_TIME_AFTER = re.compile(r"^[\sT_.,]*(?:(09|9)[:：](30)(?:[:：]00)?|0930(?:00)?|(01)[:：](30)(?:[:：]00)?|013000|9时30分|09时30分)")
_ANY_TIME_AFTER = re.compile(r"^[\sT_.,]*\d{1,2}[:：时]\d{2}")


def text_residue(text):
    """text 是整段抽取文本或 ocr_text；返回行：(模式, 匹配串, 上下文, exact)。白名单在 Collector.add 里统一判断。"""
    out = []
    if not text:
        return out
    t = unicodedata.normalize("NFKC", text)
    for name, rx in TEXT_PATS:
        for m in rx.finditer(t):
            ctx = t[max(0, m.start() - 24):m.end() + 24].replace("\n", " ")
            after = t[m.end():m.end() + 24]
            if name in ("pct2", "copyright_2024", "date_utc_prev"):
                ex = False
            elif name == "der_time":
                ex = bool(re.fullmatch(r"(?:20)?240520013000Z", m.group(0)))
            elif name == "date_compact":
                ex = (len(m.group(0)) == 8) or m.group(0)[8:] in ("093000", "013000")
            else:
                if _TIME_AFTER.match(after):
                    ex = True
                elif _ANY_TIME_AFTER.match(after):
                    ex = False
                else:
                    ex = True      # 仅日期：默认值的日期写法
            out.append((name, m.group(0), ctx, ex))
            if len(out) > 400:
                return out
    for m in _EPOCH_RE.finditer(t):
        v = int(m.group(1))
        sec = v if v < 10 ** 11 else v / 1000.0
        if UNIX_LO <= sec < UNIX_HI:
            out.append(("epoch", m.group(0), t[max(0, m.start() - 24):m.end() + 24].replace("\n", " "), abs(sec - DEF_UNIX) < 1))
    # lcbnk 在所有行业里都查；finance-bank 自己的缩写由白名单放行（--show-legit 可见）
    for name, rx in _LEAK_PATS + (_EXTRA_LEAK_PATS if EXTRA_LEAKS else []):
        for m in rx.finditer(t):
            out.append((name, m.group(0), t[max(0, m.start() - 24):m.end() + 24].replace("\n", " "), False))
            if len(out) > 400:
                return out
    return out


def timeline_of(text):
    cnt = collections.Counter()
    t = unicodedata.normalize("NFKC", text or "")
    for m in re.finditer(r"(?<!\d)(20\d\d)\s*[-/.年]\s*(0?[1-9]|1[0-2])(?![\d])", t):
        cnt["%s-%02d" % (m.group(1), int(m.group(2)))] += 1
    return cnt


# --------------------------------------------------------------------------------------
# 单文件扫描
# --------------------------------------------------------------------------------------

def scan_member(c, member, data, kind, pw):
    low = member.rsplit("!", 1)[-1].lower()
    try:
        if kind in ("zip", "docx", "docm", "xlsx", "xlsm", "xlsb", "pptx", "pptm", "vsdx", "vsdm", "ooxml", "odt", "ods", "odp",
                    "odg", "odf", "ofd", "jar", "epub"):
            scan_zip(c, member, data)
        elif kind == "tar":
            scan_tar(c, member, data)
        elif kind in ("gzip", "tgz"):
            scan_gzip(c, member, data)
        elif kind == "7z":
            scan_7z(c, member, data, pw)
        elif kind == "rar":
            scan_rar(c, member, data)
        elif kind == "pdf":
            scan_pdf(c, member, data, pw)
        elif kind in ("png", "jpeg", "gif", "bmp", "tiff", "webp"):
            scan_image(c, member, data, kind)
        elif kind in ("cfb", "doc", "xls", "ppt", "msg", "vba", "ooxml-encrypted"):
            scan_cfb(c, member, data, kind)
        elif kind in ("jks", "jceks"):
            scan_jks(c, member, data)
        elif kind == "kdbx":
            scan_kdbx(c, member, data, pw)
        elif kind == "pkcs12":
            scan_p12(c, member, data, pw)
        elif kind == "der":
            der_times(c, member, data, "DER")
        elif kind in ("xml", "html", "json", "mime", "drawio", "text", "pem", "ppk", "rtf") or low.endswith((".xml", ".rels")):
            scan_textual(c, member, data, kind, low)
        elif low.endswith((".xml", ".rels", ".vml")):
            scan_textual(c, member, data, "xml", low)
        if kind == "binary":
            der_times(c, member, data, "binary 内 DER")
        raw_net(c, member, data, kind)
    except Exception as e:  # noqa: BLE001
        c.skip(member, "扫描 %s 时出错（%s: %s）" % (kind, type(e).__name__, e))


def _extract_with_pw(X, data, rel, c_factory, cands, cctx, kind, budget=90.0):
    """先不带口令；加密且没解开时，按候选口令逐个试（顺序同 validate：登记它的埋设项提到该文件的排前面）。"""
    import time
    c = c_factory()
    ex = X.extract(data, rel, None, member_hook=lambda n, d, k: scan_member(c, member_name(rel, n), d, k, None))
    scan_member(c, rel, data, kind, None)
    if not ex.encrypted or (ex.decrypted and not ex.encrypted_parts):
        return c, ex, None
    if kind in ("text", "pem", "ppk", "binary") or rel.lower().endswith((".ppk", ".pem", ".key")):
        return c, ex, None        # 私钥口令每试一次要做一次纯 Python bcrypt，且这些文件里没有时间字段
    base = rel.rsplit("/", 1)[-1]
    first = [v for v in cands if rel in cctx.get(v, "") or base in cctx.get(v, "")]
    order = first + [v for v in cands if v not in first]
    t0 = time.time()
    for pw in order:
        if time.time() - t0 > budget:
            break
        try:
            ex2 = X.extract(data, rel, pw, member_hook=None)
        except Exception:  # noqa: BLE001
            continue
        if ex2.decrypted and not ex2.encrypted_parts:
            c2 = c_factory()
            ex3 = X.extract(data, rel, pw, member_hook=lambda n, d, k: scan_member(c2, member_name(rel, n), d, k, pw))
            scan_member(c2, rel, data, kind, pw)
            return c2, ex3, pw
    return c, ex, None


def scan_file(job):
    industry, root, ent, cands, cctx = job
    rel = ent["path"]
    here = {"hits": [], "not_cov": [], "timeline": collections.Counter(), "rel": rel, "industry": industry,
            "obs": collections.Counter(), "fps": []}
    try:
        from fmtkit import extract as X
        data = (pathlib.Path(root) / rel).read_bytes()
        kind = X.sniff(data, rel)
        c, ex, pw = _extract_with_pw(X, data, rel, lambda: Collector(industry, rel), cands, cctx, kind)
    except Exception as e:  # noqa: BLE001
        here["not_cov"].append("%s：扫描失败（%s: %s）" % (rel, type(e).__name__, e))
        return here
    c.not_cov.extend("%s：加密内容未解开，其中的元数据未核对" % p for p in ex.encrypted_parts)
    tc = "\n".join(ex.texts)
    ocr = ent.get("ocr_text")
    ocr = "\n".join(str(x) for x in ocr) if isinstance(ocr, list) else (ocr or "")
    c.tc = tc + "\n" + ocr
    # 兜底候选：抽取文本里已经有的，交给文本机制
    for member, mech, field, value, exact, tok in c.pending:
        if tok and tok in c.tc and mech in ("raw_text", "raw_ascii", "raw_utf16le", "xml_attr"):
            continue
        if mech in ("raw_text", "raw_ascii", "raw_utf16le"):
            exact = bool(re.search(r"09:30|0930|01:30", value))
        c.add(member, mech, field, value, bool(exact))
    # 抽取文本里的 PEM 块（docx/pdf 等把 PEM 拆成段落的情形；与原始文本里已核对过的同一块不重复报）
    if "-----BEGIN " in tc:
        scan_fake_pem(c, rel, tc)
    # 文本残留
    # 证书的有效期已经由 x509_time 按结构报过：抽取文本里同一个 DER 时间串（240520013000Z）不再作为 text 重复报
    has_x509 = any(k[1] == "x509_time" for k in c.rows)
    for src, mech in ((tc, "text"), (ocr, "ocr_text")):
        for name, tok, ctx, ex_ in text_residue(src):
            if name == "der_time" and has_x509 and mech == "text":
                continue
            c.add(rel, mech, name, "%s | …%s…" % (tok, ctx), ex_)
    for part in [rel] + [m for m, _k, _s in ex.members]:
        r = _QUICK_DATE.search(part)
        if r:
            c.add(part if part != rel else rel, "filename", "路径/成员名", part, True)
    here["timeline"] = timeline_of(tc + "\n" + ocr)
    here["obs"] = c.obs
    here["fps"] = c.fps
    for r in c.rows.values():
        r["value"] = r["values"][0] + ("（另 %d 种取值）" % (len(r["values"]) - 1) if len(r["values"]) > 1 else "") + (
            " ×%d 处，其中 exact %d" % (r["n"], r["n_exact"]) if r["n"] > 1 else "")
        r["exact_default"] = r["n_exact"] > 0
        r["field"] = "; ".join(r.pop("fields"))
        r.pop("values")
        here["hits"].append(r)
    here["not_cov"].extend(c.not_cov)
    return here


# --------------------------------------------------------------------------------------
# 主流程
# --------------------------------------------------------------------------------------

def find_industries(root):
    root = pathlib.Path(root)
    if (root / "manifest.json").is_file():
        return [(root.name, root)]
    out = []
    for d in sorted(root.iterdir()):
        if d.is_dir() and (d / "manifest.json").is_file():
            out.append((d.name, d))
    return out


def main(argv=None):
    global EXTRA_LEAKS, FINGERPRINTS
    ap = argparse.ArgumentParser(description="全语料扫描工具包默认值残留（默认时间 2024-05-20 09:30 +08:00、lcbnk 等）")
    ap.add_argument("root", nargs="?", help="语料根目录或某个行业目录")
    ap.add_argument("--json", help="把逐条命中与汇总写成 JSON")
    ap.add_argument("--tools", help="fmtkit 所在目录（含 fmtkit/__init__.py）；默认从脚本所在目录往上找 <目录>/testdata/tools 或 <目录>/tools")
    ap.add_argument("--jobs", type=int, default=0)
    ap.add_argument("--only", help="只输出这些机制（逗号分隔）；退出码也只按这些机制的非白名单命中判断")
    ap.add_argument("--quiet", action="store_true", help="只打印汇总，不逐条打印命中")
    ap.add_argument("--show-legit", action="store_true", help="逐条打印白名单命中（附中文理由）")
    ap.add_argument("--encodings", action="store_true", help="打印各机制里默认时间的精确编码后退出")
    ap.add_argument("--files", help="只扫这些相对路径（逗号分隔，仅单个行业目录时有效）")
    ap.add_argument("--extra-leaks", action="store_true", help="另查澜川/lanchuan 字样（非 finance-bank 行业；合作银行等业务引用需人工判断）")
    ap.add_argument("--fingerprints", action="store_true",
                    help="另列工具包指纹（PDF Producer/Creator、ODF generator、OFD Creator、drawio host/agent、Message-ID 里带 fmtkit）；只报告，不计入退出码")
    a = ap.parse_args(argv)
    if a.encodings:
        for k, v in ENCODINGS.items():
            print("%-18s %s" % (k, v))
        return 0
    if not a.root:
        ap.error("需要语料根目录")
    tools = pathlib.Path(a.tools).resolve() if a.tools else find_tools()
    if tools is None or not (pathlib.Path(tools) / "fmtkit" / "__init__.py").is_file():
        if a.tools:
            print("找不到 fmtkit：--tools 指向的目录 %s 里没有 fmtkit/__init__.py。" % a.tools, file=sys.stderr)
        else:
            print("找不到 fmtkit：已从脚本所在目录 %s 起逐级向上查找 <目录>/testdata/tools 与 <目录>/tools（需含 fmtkit/__init__.py），都没有。\n"
                  "请用 --tools 指向含 fmtkit/ 的目录，或把本脚本放在 <包根>/scripts/ 下（包根里有 testdata/tools/fmtkit/）。" % HERE,
                  file=sys.stderr)
        return 2
    tools = str(tools)
    sys.path.insert(0, tools)
    try:
        from fmtkit import extract as X  # noqa: F401
    except ImportError as e:
        print("无法导入 fmtkit（%s）：请确认 %s 里的 fmtkit 完整、Python 版本满足要求。" % (e, tools), file=sys.stderr)
        return 2
    EXTRA_LEAKS = a.extra_leaks
    FINGERPRINTS = a.fingerprints
    if not pathlib.Path(a.root).is_dir():
        print("语料目录不存在或不是目录：%s" % a.root, file=sys.stderr)
        return 2
    inds = find_industries(a.root)
    if not inds:
        print("%s 下没有 manifest.json" % a.root, file=sys.stderr)
        return 2
    jobs = []
    notes = []
    per_ind_total = {}
    for ind, d in inds:
        try:
            man = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
            files = man["files"]
        except (OSError, ValueError, KeyError, TypeError) as e:
            print("读取 %s 失败（%s: %s）" % (d / "manifest.json", type(e).__name__, e), file=sys.stderr)
            return 2
        cands, cctx = [], {}
        for e in files:
            for p in e.get("planted") or []:
                if isinstance(p, dict) and p.get("type") == "credential" and isinstance(p.get("value"), str) and p["value"]:
                    cctx[p["value"]] = (cctx.get(p["value"], "") + " " + " ".join(str(p.get(k) or "") for k in ("where", "note"))).strip()
                    if p["value"] not in cands:
                        cands.append(p["value"])
        listed = {e["path"] for e in files}
        for p in d.rglob("*"):
            if p.is_file():
                rp = p.relative_to(d).as_posix()
                if rp != "manifest.json" and rp not in listed:
                    notes.append("%s/%s：磁盘上有、manifest 未登记（未扫描）" % (ind, rp))
        sel = set(a.files.split(",")) if a.files else None
        per_ind_total[ind] = 0
        for e in files:
            if sel and e["path"] not in sel:
                continue
            if not (d / e["path"]).is_file():
                notes.append("%s/%s：manifest 登记但磁盘上没有" % (ind, e["path"]))
                continue
            per_ind_total[ind] += 1
            jobs.append((ind, str(d), e, cands, cctx))
    if not jobs:
        # 一个文件都没扫到不能当成"干净"（退出码 0）：多半是目录给错了、文件没拷全，或 --files 没匹配上
        print("没有可扫描的文件：manifest 登记的文件在磁盘上都找不到，或 --files 没有匹配项。", file=sys.stderr)
        for s_ in notes[:10]:
            print("  " + s_, file=sys.stderr)
        return 2
    nj = a.jobs or min(os.cpu_count() or 2, 6)
    results = []
    if nj > 1 and len(jobs) > 1:
        ctx = multiprocessing.get_context("spawn")
        with ctx.Pool(nj, initializer=_init, initargs=(tools, a.extra_leaks, a.fingerprints)) as pool:
            for i, r in enumerate(pool.imap_unordered(scan_file, jobs, chunksize=2), 1):
                results.append(r)
                if i % 100 == 0:
                    print("  已扫描 %d/%d" % (i, len(jobs)), file=sys.stderr)
    else:
        for r in map(scan_file, jobs):
            results.append(r)
    hits, timelines, not_cov = [], collections.defaultdict(collections.Counter), list(notes)
    fps = []
    observed = collections.defaultdict(lambda: collections.defaultdict(collections.Counter))   # 机制 -> 行业 -> 年月 -> 个数
    for r in results:
        for (mech_, ym_), n_ in r["obs"].items():
            observed[mech_][r["industry"]][ym_] += n_
        hits.extend(r["hits"])
        fps.extend(r.get("fps", []))
        not_cov.extend(r["not_cov"])
        timelines[r["industry"]].update(r["timeline"])
    only = set(a.only.split(",")) if a.only else None
    if only:
        hits = [h for h in hits if h["mechanism"] in only]
    hits.sort(key=lambda h: (h["industry"], h["mechanism"], h["file"]))
    fps.sort(key=lambda f: (f["industry"], f["kind"], f["file"], f["field"]))
    # ---- 汇总
    print("== 扫描 %d 个行业、%d 个文件；默认时间 %s +08:00 = %s" % (len(inds), len(jobs), DEF_LOCAL, DEF_UTC.isoformat()))
    print("\n== 业务时间线（抽取文本里最常见的年月，括号内为出现次数）")
    for ind, _d in inds:
        top = timelines[ind].most_common(6)
        print("  %-14s %s" % (ind, ", ".join("%s(%d)" % kv for kv in top) or "（没有年月）"))
    mechs = sorted({h["mechanism"] for h in hits if not h["legit"]})
    print("\n== 各机制命中文件数（非白名单；括号内 exact 的文件数）")
    head = "  %-18s" % "机制" + "".join("%-9s" % ind[:8] for ind, _ in inds) + " 合计"
    print(head)
    for m in mechs:
        row, tot, tote = "  %-18s" % m, 0, 0
        for ind, _d in inds:
            fs = {h["file"].split("!")[0] for h in hits if h["mechanism"] == m and h["industry"] == ind and not h["legit"]}
            fe = {h["file"].split("!")[0] for h in hits if h["mechanism"] == m and h["industry"] == ind and not h["legit"] and h["exact_default"]}
            row += "%-9s" % ("%d(%d)" % (len(fs), len(fe)) if fs else "-")
            tot += len(fs)
            tote += len(fe)
        print(row + " %d(%d)" % (tot, tote))
    print("\n== 各机制实际读到的时间取值（证明解析器真的读到了值；括号内为个数，按年月取前 4；"
          "docx_revision/odf_content/xml_attr 等只数真正的日期属性/字段，正文里长得像日期的文字记在 text；fake_pem 为已检查的 PEM 块数）")
    for m in sorted(observed):
        allc = collections.Counter()
        for ind_c in observed[m].values():
            allc.update(ind_c)
        inds_with = [i for i, _d in inds if observed[m].get(i)]
        print("  %-18s 共 %d 个值，%d 个行业；%s" % (m, sum(allc.values()), len(inds_with),
                                           ", ".join("%s(%d)" % kv for kv in allc.most_common(4))))
        for i, _d in inds:
            ic = observed[m].get(i)
            if ic and len(inds) > 1 and not a.quiet:
                print("      %-14s %s" % (i, ", ".join("%s(%d)" % kv for kv in ic.most_common(3))))
    legit = [h for h in hits if h["legit"]]
    bad = [h for h in hits if not h["legit"]]
    if not a.quiet:
        print("\n== 命中明细（%d 条，另有白名单 %d 条）" % (len(bad), len(legit)))
        for h in bad + (legit if a.show_legit else []):
            print("  [%s] %s | %s | %s | %s%s%s%s" % (h["industry"], h["file"], h["mechanism"], h["field"], h["value"],
                                                     " | EXACT" if h["exact_default"] else "",
                                                     " | LEGIT" if h["legit"] else "", " | " + h["note"] if h["note"] else ""))
    if legit and not a.show_legit:
        print("\n== 白名单命中（legit，仍列出）：%d 条，加 --show-legit 逐条打印" % len(legit))
    fp_summary = {}
    if a.fingerprints:
        print("\n== 工具包指纹（--fingerprints；只报告，不计入退出码）：内容里带 fmtkit 字样的位置，按文件数")
        kinds = sorted({f["kind"] for f in fps})
        if not kinds:
            print("  （没有）")
        else:
            print("  %-20s" % "类型" + "".join("%-9s" % ind[:8] for ind, _ in inds) + " 合计")
            for k in kinds:
                row, tot = "  %-20s" % k, 0
                fp_summary[k] = {}
                for ind, _d in inds:
                    n = len({f["file"].split("!")[0] for f in fps if f["kind"] == k and f["industry"] == ind})
                    fp_summary[k][ind] = n
                    row += "%-9s" % (n if n else "-")
                    tot += n
                print(row + " %d" % tot)
            if not a.quiet:
                print("  明细（%d 条）：" % len(fps))
                for f in fps:
                    print("  [%s] %s | %s | %s | %s" % (f["industry"], f["file"], f["kind"], f["field"], f["value"]))
    print("\n== 未覆盖 / 需注意（%d 条）" % len(not_cov))
    for s in not_cov[:80]:
        print("  " + s)
    if len(not_cov) > 80:
        print("  …其余 %d 条见 JSON" % (len(not_cov) - 80))
    if a.json:
        summary = {}
        for m in mechs:
            summary[m] = {ind: len({h["file"].split("!")[0] for h in hits if h["mechanism"] == m and h["industry"] == ind and not h["legit"]})
                          for ind, _ in inds}
        doc = {"tool": "residue_scan.py", "root": str(a.root), "default_dt": "2024-05-20T09:30:00+08:00", "encodings": ENCODINGS,
               "industries": {ind: {"files": per_ind_total.get(ind, 0), "timeline": timelines[ind].most_common(12)} for ind, _ in inds},
               "summary": summary,
               "observed": {m: {i: dict(c_.most_common(12)) for i, c_ in d_.items()} for m, d_ in observed.items()},
               "hits": hits, "not_covered": not_cov}
        if a.fingerprints:
            doc["fingerprints"] = fps                      # 单独的键：不计入退出码，也不在 hits 里
            doc["fingerprint_summary"] = fp_summary
        pathlib.Path(a.json).write_text(json.dumps(doc, ensure_ascii=False, indent=1), encoding="utf-8")
        print("\n已写入 %s" % a.json)
    return 1 if bad else 0


def _init(tools, extra=False, fingerprints=False):
    global EXTRA_LEAKS, FINGERPRINTS
    EXTRA_LEAKS = extra
    FINGERPRINTS = fingerprints
    sys.path.insert(0, tools)
    try:
        sys.stdout.reconfigure(encoding="utf-8")
    except Exception:  # noqa: BLE001
        pass


if __name__ == "__main__":
    sys.exit(main())
