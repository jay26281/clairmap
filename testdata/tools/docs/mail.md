## fmtkit.mail —— 邮件与网页归档（eml / mht / mhtml / html 蜜标）

> 约定对齐说明（本次合并后补充）：本文档写于对齐 testdata/README.md 之前。测试标记、manifest 字段、特征 / 风险 / 实体代码以 `testdata/tools/README.md` 第 2 节和 `fmtkit/conventions.py` 为准；文中 `ManifestBuilder`、大写旧代码（如 `PASSWORD`、`ARCHIVE`）、`password=` / `title=` / `notes=` 等写法仍可用，由兼容层 `ManifestBuilder` 自动映射成新代码，新脚本请用 `Manifest` 与小写代码。注意：加密文件的口令不再写进 manifest，必须作为 credential 埋设在语料的另一个文件里（validate 用全部 credential 值作候选口令）。

```python
from fmtkit import mail
```

MIME 结构全部手工拼装（不用 `email` 库的生成器），保证同样输入逐字节一致：

- **boundary 确定**：由各子部件内容的 SHA-256 生成（形如 `----=_Mix_<24 位十六进制>`），也可由调用方传入；
  boundary 里含 `=_`，这个序列不可能出现在 base64 / quoted-printable 编码后的内容里，因此不会与正文冲突
  （调用方自定义 boundary 时会检查冲突并抛 `ValueError`）。
- **Date** 由 `dt` 决定（naive 时间按 +08:00），**Message-ID** 可传入，默认由“主题 | 发件地址 | Date”哈希生成 `<HEX16.HEX8@发件域>`。
- **换行统一 CRLF**；整封信是 7bit ASCII（非 ASCII 头部用 RFC 2047，文件名用 RFC 2231，正文用 base64 或 quoted-printable）。
- **Content-Type 由内置扩展名表决定**（`mail.content_type_for`），不调用 `mimetypes`：Windows 上 `mimetypes` 会读注册表，结果因机器而异。

### eml(...)

```python
eml(*, subject, sender, to, cc=None, bcc=None, reply_to=None,
    text=None, html=None, attachments=(), inline_images=(),
    dt=None, message_id=None, in_reply_to=None, references=None,
    x_mailer=None, received=(), extra_headers=(), charset="utf-8",
    body_encoding="base64", boundary_seed=None, boundaries=None,
    marker=True, path=None) -> Artifact
```

| 参数 | 说明 |
|---|---|
| `subject` | 主题；非 ASCII 编码为 `=?UTF-8?B?...?=`（每个编码词 ≤ 60 字符，按字符边界切分，多个编码词折行） |
| `sender` / `to` / `cc` / `bcc` / `reply_to` | 地址：`"张三 <zhangsan@example.com>"`、`("张三", "zhangsan@example.com")` 或裸地址；可给列表。中文显示名用编码词（不加引号，符合 RFC 2047 §5）；含逗号等特殊字符的 ASCII 名自动加引号 |
| `text` / `html` | 纯文本 / HTML 正文；同时给出时生成 `multipart/alternative` |
| `attachments` | `[(文件名, 数据[, content_type])]` 或 `dict(filename=, data=, content_type=, charset=)`；数据可为 bytes / str / Artifact。中文文件名同时写 `Content-Type: ...; name="=?UTF-8?B?...?="`（RFC 2047）和 `Content-Disposition: attachment; filename*=UTF-8''%E2%80%A6`（RFC 2231，超过一行时用 `filename*0*=`、`filename*1*=` 续行，且只在字符边界处切分）。`content_type="message/rfc822"` 时按 7bit/8bit 原样嵌入（邮件中的邮件，如转发）。文本附件的 `content_type` 已带 `charset=`（如 `text/plain; charset=gbk`）时不再追加第二个 charset 参数，转文本抽取时也按它解码 |
| `inline_images` | `[dict(cid=, filename=, data=, content_type=)]`；HTML 用 `<img src="cid:...">` 引用；生成 `multipart/related; type="<根部件类型>"`，图片带 `Content-ID: <cid>` 与 `Content-Disposition: inline` |
| `received` | Received 头取值列表（最新的在前），可用 `received_header()` 生成 |
| `x_mailer` / `extra_headers` | `X-Mailer`；额外头部 `[(名, 值)]`（非 ASCII 值自动编码） |
| `charset` | 正文与编码词的字符集（`utf-8` / `gbk` / `gb18030` / `big5` …），可用来做 GBK 邮件样本 |
| `body_encoding` | 正文传输编码 `base64` / `quoted-printable` / `8bit` |
| `boundary_seed` / `boundaries` | 参与 boundary 哈希的种子；或直接指定 `{"mixed": ..., "related": ..., "alternative": ...}` |
| `marker` | 主题与正文都没有测试标记时，在正文末尾追加 `TEST_MARKER_LINE` |

结构：`multipart/mixed`（有附件时）⊃ `multipart/related`（有内嵌图片时）⊃ `multipart/alternative`（text 与 html 都有时）。
只有最外层 multipart 带 “This is a multi-part message in MIME format.” 前导文字。

返回 `Artifact(ext="eml")`：`texts` 含主题、各地址的显示名与地址、纯文本正文、HTML 可见文字与链接/alt、附件与内嵌图片文件名、
文本类附件内容（Artifact 附件并入其 texts）；`meta` 含 `message_id`、`boundaries`、`attachments`、`cids`。

```python
png = mail.placeholder_png(24, 12)
a = mail.eml(
    subject="【内部】VPN 账号开通通知", sender="张三 <zhangsan@example.com>",
    to=["李四 <lisi@example.com>"], cc=[("IT Service Desk", "itsd@example.com")],
    text="初始口令 Vpn#Test2024", html='<p>初始口令 <b>Vpn#Test2024</b></p><img src="cid:logo@example.com">',
    inline_images=[{"cid": "logo@example.com", "filename": "标志.png", "data": png}],
    attachments=[("运维账号清单（内部）.txt", "root / Adm!n@2024")],
    received=[mail.received_header(from_host="relay.example.net", from_ip="198.51.100.25",
                                   by_host="mx1.example.com", for_addr="lisi@example.com")],
    x_mailer="Microsoft Outlook 16.0", body_encoding="quoted-printable", path="out/vpn.eml")
```

### received_header(...)

`received_header(*, from_host, from_ip, by_host, dt=None, with_proto="ESMTPS", smtp_id=None, for_addr=None, helo=None) -> str`
生成 `from H (H [IP]) by B with ESMTPS id XXXX for <a@b>; <RFC 2822 日期>`。`smtp_id` 默认由参数哈希得到（确定）。
主机请用保留域名，IP 用文档地址段（192.0.2.0/24、198.51.100.0/24、203.0.113.0/24）。

### mht(...) / mhtml(...)

```python
mht(*, html, resources=(), title=None, page_url="http://intranet.example.com/docs/page.htm",
    dt=None, style="ie", charset="utf-8", html_encoding="quoted-printable",
    boundary=None, marker=True, ext="mht", path=None) -> Artifact
mhtml(**同上)   # 只是 ext 默认为 "mhtml"
```

- 顶层：`MIME-Version: 1.0`、`Content-Type: multipart/related; type="text/html"; boundary=...`。
- 第一个部件是 HTML（`Content-Location: <page_url>`），其后是资源（图片、css …），每个带绝对 URL 的 `Content-Location`；
  `resources` 的 `location` 可写相对路径，按 `page_url` 解析（HTML 里照样写相对路径即可）。可选 `content_id`。
- `style="ie"`：`From: <Saved by Windows Internet Explorer 11>`、`----=_NextPart_000_...` 边界、`X-MimeOLE`；
  `style="blink"`：`From: <Saved by Blink>`、`Snapshot-Content-Location`、`----MultipartBoundary--...----` 边界（与 Chrome 一样超过 78 字符）。
- 返回 `texts` 含标题、HTML 可见文字与链接、资源文件名、文本类资源内容；`meta["locations"]` 为全部 Content-Location。

```python
a = mail.mht(html='<html><head><title>巡检报告</title></head><body><img src="images/chart.png"></body></html>',
             resources=[("images/chart.png", mail.placeholder_png(32, 16))],
             page_url="http://intranet.example.com/reports/inspection.htm")
```

### html_page(...)（蜜标样本）

```python
html_page(*, title, paragraphs=(), body_html=None, canary_id=None, tracking_pixel=None,
          script_src=None, stylesheet=None, links=(), author=None, comment=None,
          lang="zh-CN", charset="utf-8", newline="\r\n", allow_any_host=False,
          marker=True, path=None) -> Artifact
```

- `canary_id="..."` 且未显式给出 URL 时，自动加 `<img src="https://canary.example.com/t.gif?id=<id>" width="1" height="1">`
  与 `<script src="https://canary.example.com/t.js?id=<id>">`。
- `tracking_pixel` / `script_src` / `stylesheet` / `links` 可自定义；`allow_any_host=False`（默认）时**所有外链必须指向保留域名**，否则抛 `ValueError`，防止误用真实蜜标平台域名。
- `comment` 写成 HTML 注释（可放隐藏埋设值）。返回 `texts` 含标题、段落、外链 URL、注释、作者；`meta["external_urls"]`。

### 其他

- `placeholder_png(width=16, height=16, rgb=(...)) -> bytes`：纯色 PNG（用于内嵌图片 / 资源）。
- `encode_header_value(s, charset)`、`format_address(addr, charset)`、`content_type_for(filename)`：编码工具。
- `parse_texts(data) -> list`：用 `email` 标准库（`policy.default`）解析 eml / mht，返回解码后的头部、正文文字、附件名、文本附件内容，
  并递归进入 `message/rfc822` 附件。**validate 核验 eml / mht 的埋设值时应使用它**（正文是 base64 / QP 编码的，原始字节里搜不到中文）。

### 与附录 B 的对应

| 附录 B 格式 | 函数 | 状态 |
|---|---|---|
| eml（纯文本 / HTML / alternative / 附件 / 内嵌图片 / 中文头与文件名 / Received 链 / 转发邮件） | `eml` | 完整支持 |
| mht / mhtml | `mht` / `mhtml` | 完整支持（IE 与 Chrome 两种风格） |
| html（含外链图片 / 脚本蜜标） | `html_page` | 完整支持 |
| msg（Outlook CFB） | — | 不在本模块（需 CFB 写入器，见 cfb 模块） |

### 验证（`python3 -m fmtkit._selftest.mail_check`）

- 用 `email` + `policy.default` 独立解析：零缺陷；主题、From/To/Cc/Bcc/Reply-To 显示名、Date、Message-ID、X-Mailer、2 条 Received 正确；
  `mixed > related(type=multipart/alternative) > alternative` 结构；纯文本与 HTML 正文；附件名（RFC 2231 续行 + RFC 2047 name）解码一致、内容一致；
  HTML 中所有 `cid:` 都有对应 `Content-ID`；`message/rfc822` 附件的主题与正文可解析。
- 全部 CRLF、无裸 CR/LF、全文 7bit、含编码词的行 ≤ 76 字符、eml 头部行 ≤ 78。
- mht/mhtml：`multipart/related; type="text/html"`、`MIME-Version`，HTML 中每个 `src/href`（按根部件 Content-Location 解析）都能在资源的 Content-Location 中找到。
- 同一种子两次生成逐字节一致；GBK 字符集、调用方指定 boundary、非保留域名外链被拒绝。
- `file(1)` 识别为 “RFC 822 mail”；LibreOffice 把 html 转 pdf 后 pdftotext 能抽出中文与测试标记。

### 已知限制

- LibreOffice 不渲染 MHT（会当纯文本导入），因此 mht/mhtml 只做了 `email` 库结构验证，**需在 Windows 上用 IE 模式 / Word / 资源管理器预览复测**；eml 建议用 Outlook / Foxmail / Thunderbird 打开复测附件中文名。
- 编码词放在 `name="..."` 引号内严格说不符合 RFC 2047，但这是 Outlook、Foxmail、Thunderbird 的普遍做法，各主流解析器均支持；同时提供了规范的 RFC 2231 `filename*`。
- 不做 S/MIME 签名 / 加密、TNEF（winmail.dat）、mbox。
