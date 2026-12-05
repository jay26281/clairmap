"""ECMA-376 加密的 docx / xlsx / pptx（[MS-OFFCRYPTO] Agile Encryption，口令保护），以及独立解密器。

加密后的文件是 CFB 容器（不再是 zip）：
    Root Entry
    ├── \\x06DataSpaces/
    │   ├── Version                         "Microsoft.Container.DataSpaces" 1.0/1.0/1.0
    │   ├── DataSpaceMap                    EncryptedPackage → StrongEncryptionDataSpace
    │   ├── DataSpaceInfo/StrongEncryptionDataSpace     → StrongEncryptionTransform
    │   └── TransformInfo/StrongEncryptionTransform/\\x06Primary
    │                                       {FF9A3F03-56EF-4613-BDD5-5A41C1D07246}
    │                                       "Microsoft.Container.EncryptionTransform"
    ├── EncryptionInfo                      版本 4.4、flags 0x40、XML 描述（keyData / dataIntegrity / keyEncryptors）
    └── EncryptedPackage                    8 字节明文长度 + 每 4096 字节一段 AES-256-CBC，
                                            段 IV = SHA-512(keyData.saltValue + 段号 LE32)[:16]

口令密钥推导：H0 = SHA-512(salt + 口令UTF-16LE)；Hn = SHA-512(LE32(i) + Hn-1)，迭代 spinCount 次；
各用途密钥 = SHA-512(Hn + blockKey)[:32]。dataIntegrity 为对整个 EncryptedPackage 流的 HMAC-SHA512。
AES 使用 fmtkit.aes（纯 Python）。spinCount 默认 100000（hashlib 实现，约 0.1 秒，无需降低）。
"""
from __future__ import annotations

import base64
import datetime as _dt
import hashlib
import hmac
import random
import struct
from typing import Optional, Sequence

from . import aes
from .cfb import CfbReader, CfbWriter
from .common import Artifact, DEFAULT_DT, XML_DECL, ZipBuilder, save, xml_escape, TEST_MARKER_LINE

__all__ = ["encrypt_ooxml", "decrypt_ooxml", "encrypted_docx", "minimal_docx", "is_encrypted_ooxml"]

BLK_VERIFIER_INPUT = bytes.fromhex("fea7d2763b4b9e79")
BLK_VERIFIER_VALUE = bytes.fromhex("d7aa0f6d3061344e")
BLK_KEY_VALUE = bytes.fromhex("146e0be7abacd0d6")
BLK_HMAC_KEY = bytes.fromhex("5fb2ad010cb9e1f6")
BLK_HMAC_VALUE = bytes.fromhex("a0677f02b22c8433")
SEGMENT = 4096


def _unicode_lp_p4(s: str) -> bytes:
    b = s.encode("utf-16-le")
    out = struct.pack("<I", len(b)) + b
    while len(out) % 4:
        out += b"\x00"
    return out


def _dataspaces(w: CfbWriter) -> None:
    w.add_stream("\x06DataSpaces/Version",
                 _unicode_lp_p4("Microsoft.Container.DataSpaces") + struct.pack("<HHHHHH", 1, 0, 1, 0, 1, 0))
    entry = struct.pack("<II", 1, 0) + _unicode_lp_p4("EncryptedPackage") + _unicode_lp_p4("StrongEncryptionDataSpace")
    w.add_stream("\x06DataSpaces/DataSpaceMap",
                 struct.pack("<II", 8, 1) + struct.pack("<I", 4 + len(entry)) + entry)
    w.add_stream("\x06DataSpaces/DataSpaceInfo/StrongEncryptionDataSpace",
                 struct.pack("<II", 8, 1) + _unicode_lp_p4("StrongEncryptionTransform"))
    tid = _unicode_lp_p4("{FF9A3F03-56EF-4613-BDD5-5A41C1D07246}")
    primary = (struct.pack("<II", 8 + len(tid), 1) + tid + _unicode_lp_p4("Microsoft.Container.EncryptionTransform")
               + struct.pack("<HHHHHH", 1, 0, 1, 0, 1, 0)
               + struct.pack("<IIII", 0, 0, 0, 4))   # EncryptionName(空) / BlockSize / CipherMode / Reserved=4
    w.add_stream("\x06DataSpaces/TransformInfo/StrongEncryptionTransform/\x06Primary", primary)


def _derive(password: str, salt: bytes, spin: int, block: bytes, key_bytes: int = 32) -> bytes:
    h = hashlib.sha512(salt + password.encode("utf-16-le")).digest()
    for i in range(spin):
        h = hashlib.sha512(struct.pack("<I", i) + h).digest()
    k = hashlib.sha512(h + block).digest()
    return k[:key_bytes] if len(k) >= key_bytes else k + b"\x36" * (key_bytes - len(k))


def _pad16(b: bytes) -> bytes:
    return b + b"\x00" * ((-len(b)) % 16)


def encrypt_ooxml(plain_bytes: bytes, password: str, rng: Optional[random.Random] = None,
                  spin_count: int = 100000) -> bytes:
    """把一个 OOXML 包（docx/xlsx/pptx 的 zip 字节）按 Agile Encryption 加密成 CFB 容器。

    plain_bytes  明文包（zip）字节
    password     打开口令
    rng          random.Random，用于生成 salt、密钥、HMAC 密钥（传入种子化的实例以保证可重复）；None 用固定种子
    spin_count   口令迭代次数（Office 默认 100000）
    返回加密后的文件字节（扩展名仍用 docx/xlsx/pptx）
    """
    r = rng or random.Random(0x0FFC)

    def rb(n: int) -> bytes:
        return bytes(r.getrandbits(8) for _ in range(n))

    key_salt = rb(16)
    pw_salt = rb(16)
    secret = rb(32)
    verifier = rb(16)
    hmac_key = rb(64)

    # EncryptedPackage
    pkg = bytearray(struct.pack("<Q", len(plain_bytes)))
    for idx, off in enumerate(range(0, len(plain_bytes), SEGMENT)):
        seg = _pad16(plain_bytes[off:off + SEGMENT])
        iv = hashlib.sha512(key_salt + struct.pack("<I", idx)).digest()[:16]
        pkg += aes.cbc_encrypt(secret, iv, seg, pad=False)
    pkg = bytes(pkg)

    # 口令 key encryptor
    k1 = _derive(password, pw_salt, spin_count, BLK_VERIFIER_INPUT)
    k2 = _derive(password, pw_salt, spin_count, BLK_VERIFIER_VALUE)
    k3 = _derive(password, pw_salt, spin_count, BLK_KEY_VALUE)
    enc_vin = aes.cbc_encrypt(k1, pw_salt, verifier, pad=False)
    enc_vval = aes.cbc_encrypt(k2, pw_salt, _pad16(hashlib.sha512(verifier).digest()), pad=False)
    enc_key = aes.cbc_encrypt(k3, pw_salt, secret, pad=False)

    # dataIntegrity
    iv_hk = hashlib.sha512(key_salt + BLK_HMAC_KEY).digest()[:16]
    enc_hk = aes.cbc_encrypt(secret, iv_hk, _pad16(hmac_key), pad=False)
    hv = hmac.new(hmac_key, pkg, hashlib.sha512).digest()
    iv_hv = hashlib.sha512(key_salt + BLK_HMAC_VALUE).digest()[:16]
    enc_hv = aes.cbc_encrypt(secret, iv_hv, _pad16(hv), pad=False)

    b64 = lambda b: base64.b64encode(b).decode("ascii")  # noqa: E731
    common = ('saltSize="16" blockSize="16" keyBits="256" hashSize="64" cipherAlgorithm="AES" '
              'cipherChaining="ChainingModeCBC" hashAlgorithm="SHA512"')
    xml = (XML_DECL +
           '<encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" '
           'xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password" '
           'xmlns:c="http://schemas.microsoft.com/office/2006/keyEncryptor/certificate">'
           '<keyData %s saltValue="%s"/>' % (common, b64(key_salt)) +
           '<dataIntegrity encryptedHmacKey="%s" encryptedHmacValue="%s"/>' % (b64(enc_hk), b64(enc_hv)) +
           '<keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password">'
           '<p:encryptedKey spinCount="%d" %s saltValue="%s" encryptedVerifierHashInput="%s" '
           'encryptedVerifierHashValue="%s" encryptedKeyValue="%s"/>'
           % (spin_count, common, b64(pw_salt), b64(enc_vin), b64(enc_vval), b64(enc_key)) +
           '</keyEncryptor></keyEncryptors></encryption>')
    info = struct.pack("<HHI", 4, 4, 0x40) + xml.encode("utf-8")

    w = CfbWriter()
    _dataspaces(w)
    w.add_stream("EncryptionInfo", info)
    w.add_stream("EncryptedPackage", pkg)
    return w.to_bytes()


# ===========================================================================
# 独立解密器
# ===========================================================================

def is_encrypted_ooxml(data: bytes) -> bool:
    """是否为 CFB 封装的加密 OOXML（含 EncryptionInfo 与 EncryptedPackage 流）。"""
    try:
        r = CfbReader(data, strict=False)
        return r.exists("EncryptionInfo") and r.exists("EncryptedPackage")
    except Exception:
        return False


def decrypt_ooxml(data: bytes, password: str, check_integrity: bool = True) -> bytes:
    """按 [MS-OFFCRYPTO] 2.3.4.10-2.3.4.15 解密 Agile 加密文件，返回明文 zip 包字节。

    口令错误（verifier 不符）抛 ValueError；check_integrity=True 时校验 dataIntegrity HMAC。
    这是给 validate 用口令核验 planted 值的入口：fmtkit.ooxml_encrypt.decrypt_ooxml(data, password)。
    """
    import xml.etree.ElementTree as ET
    r = CfbReader(data)
    info = r.open("EncryptionInfo")
    vmaj, vmin, flags = struct.unpack_from("<HHI", info, 0)
    if (vmaj, vmin) != (4, 4) or flags != 0x40:
        raise ValueError("不是 Agile Encryption（版本 %d.%d flags 0x%X）" % (vmaj, vmin, flags))
    root = ET.fromstring(info[8:])
    ns = {"e": "http://schemas.microsoft.com/office/2006/encryption",
          "p": "http://schemas.microsoft.com/office/2006/keyEncryptor/password"}
    kd = root.find("e:keyData", ns)
    di = root.find("e:dataIntegrity", ns)
    ek = root.find("e:keyEncryptors/e:keyEncryptor/p:encryptedKey", ns)
    if kd is None or ek is None:
        raise ValueError("EncryptionInfo XML 缺少 keyData / encryptedKey")
    hname = ek.get("hashAlgorithm").replace("-", "").lower()
    hfun = lambda b: hashlib.new(hname, b).digest()  # noqa: E731
    salt = base64.b64decode(ek.get("saltValue"))
    spin = int(ek.get("spinCount"))
    kbytes = int(ek.get("keyBits")) // 8
    blk = int(ek.get("blockSize"))

    h = hfun(salt + password.encode("utf-16-le"))
    for i in range(spin):
        h = hfun(i.to_bytes(4, "little") + h)

    def key_for(block_key: bytes) -> bytes:
        k = hfun(h + block_key)
        return (k + b"\x36" * kbytes)[:kbytes]

    vin = aes.cbc_decrypt(key_for(BLK_VERIFIER_INPUT), salt, base64.b64decode(ek.get("encryptedVerifierHashInput")), unpad=False)
    vval = aes.cbc_decrypt(key_for(BLK_VERIFIER_VALUE), salt, base64.b64decode(ek.get("encryptedVerifierHashValue")), unpad=False)
    hsize = int(ek.get("hashSize"))
    if hfun(vin[:int(ek.get("saltSize"))]) != vval[:hsize]:
        raise ValueError("口令错误（verifier 校验失败）")
    secret = aes.cbc_decrypt(key_for(BLK_KEY_VALUE), salt, base64.b64decode(ek.get("encryptedKeyValue")), unpad=False)
    secret = secret[:int(kd.get("keyBits")) // 8]
    ksalt = base64.b64decode(kd.get("saltValue"))
    kh = lambda b: hashlib.new(kd.get("hashAlgorithm").replace("-", "").lower(), b).digest()  # noqa: E731
    kblk = int(kd.get("blockSize"))

    pkg = r.open("EncryptedPackage")
    total = struct.unpack_from("<Q", pkg, 0)[0]
    out = bytearray()
    body = pkg[8:]
    seg = 0
    for off in range(0, len(body), SEGMENT):
        iv = kh(ksalt + seg.to_bytes(4, "little"))[:kblk]
        out += aes.cbc_decrypt(secret, iv, body[off:off + SEGMENT], unpad=False)
        seg += 1
    if len(out) < total:
        raise ValueError("EncryptedPackage 截断")
    if check_integrity and di is not None:
        hk = aes.cbc_decrypt(secret, kh(ksalt + BLK_HMAC_KEY)[:kblk], base64.b64decode(di.get("encryptedHmacKey")), unpad=False)
        hv = aes.cbc_decrypt(secret, kh(ksalt + BLK_HMAC_VALUE)[:kblk], base64.b64decode(di.get("encryptedHmacValue")), unpad=False)
        hs = int(kd.get("hashSize"))
        calc = hmac.new(hk[:hs], pkg, kd.get("hashAlgorithm").replace("-", "").lower()).digest()
        if calc != hv[:hs]:
            raise ValueError("dataIntegrity HMAC 校验失败")
    return bytes(out[:total])


# ===========================================================================
# 便捷：最小 docx（供加密样本使用；需要完整功能时请用 fmtkit.ooxml 的 docx 写入器生成明文包）
# ===========================================================================

def minimal_docx(paragraphs: Sequence[str], title: str = "", author: str = "",
                 dt: Optional[_dt.datetime] = None) -> bytes:
    """生成一个最小但合法的 docx（document.xml + styles 省略 + core/app 属性）明文包字节。"""
    from .ooxml._opc import Package, RT_OFFICE_DOC, app_xml, core_xml
    pkg = Package(dt)
    body = "".join('<w:p><w:r><w:t xml:space="preserve">%s</w:t></w:r></w:p>' % xml_escape(p) for p in paragraphs)
    doc = (XML_DECL + '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
           '<w:body>%s<w:sectPr><w:pgSz w:w="11906" w:h="16838"/>'
           '<w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="851" w:footer="992" w:gutter="0"/>'
           '</w:sectPr></w:body></w:document>' % body)
    pkg.add_part("word/document.xml", doc,
                 "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml")
    pkg.root_rels.add(RT_OFFICE_DOC, "word/document.xml")
    pkg.add_core_app(core_xml(title=title, creator=author, created=dt, modified=dt),
                     app_xml(application="Microsoft Office Word"))
    return pkg.to_bytes()


def encrypted_docx(*, paragraphs: Sequence[str], password: str, title: str = "", author: str = "",
                   dt: Optional[_dt.datetime] = None, rng: Optional[random.Random] = None,
                   spin_count: int = 100000, plain_docx: Optional[bytes] = None, add_marker: bool = True,
                   path=None) -> Artifact:
    """生成口令加密的 docx（Agile Encryption）。

    paragraphs   正文段落（plain_docx 为 None 时用 minimal_docx 生成明文包）
    password     打开口令（记录到 meta["password"]，manifest 用 password= 登记）
    plain_docx   可选：已生成好的明文 docx/xlsx/pptx 包字节（如 fmtkit.ooxml 写入器的输出），此时 paragraphs 只用于 texts
    其余参数见 encrypt_ooxml。
    返回 Artifact(ext="docx")；texts 为明文中的文字（加密后无法直接扫描，validate 需先调用 decrypt_ooxml）
    """
    paras = list(paragraphs)
    if add_marker and not any("TEST SAMPLE - FICTIONAL DATA" in p for p in paras):
        paras.append(TEST_MARKER_LINE)
    plain = plain_docx if plain_docx is not None else minimal_docx(paras, title=title, author=author, dt=dt or DEFAULT_DT)
    data = encrypt_ooxml(plain, password, rng=rng, spin_count=spin_count)
    art = Artifact(data=data, texts=paras + [t for t in (title, author) if t], ext="docx",
                   meta={"password": password, "encrypted": "agile", "plain_size": len(plain)})
    save(art, path)
    return art
