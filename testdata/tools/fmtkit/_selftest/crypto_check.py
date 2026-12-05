"""fmtkit.crypto 的独立校验脚本。

    python3 -m fmtkit._selftest.crypto_check [输出目录]

做的事：
1. 已知测试向量：Blowfish（Schneier）、bcrypt_pbkdf（OpenBSD / pyca 向量）、Ed25519（RFC 8032）、
   ECDSA P-256 + RFC 6979、Argon2d/i/id（RFC 9106）、EVP_BytesToKey 与 PKCS#12 KDF（与 openssl 对比）。
2. 用自测 run() 生成两遍样本（同种子），比较全部文件字节一致（确定性），并打印 RSA-2048 生成耗时。
3. 对每个样本：检查测试标记与 planted 值出现在文件字节中；按格式用 openssl 交叉验证
   （rsa -check、pkey -passin、ec -check、x509 -text、verify、pkcs12 -info、DER）以及本文件中独立编写的解析器
   （openssh-key-v1、known_hosts、authorized_keys、ppk、JKS），解密一律用 `openssl enc` 而不是 fmtkit.aes。
4. 如果本机有 ssh-keygen（Windows 的 PortableGit 自带），再用 ssh-keygen -y -f / -l -f / -F 复测 OpenSSH 文件。

openssl 不存在时相关检查会跳过并提示。退出码：全部通过为 0，否则为 1。
"""
from __future__ import annotations

import base64
import hashlib
import hmac
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from .. import asn1, keycache
from ..argon2 import argon2
from ..blowfish import Blowfish, bcrypt_pbkdf
from .. import ed25519 as ed
from ..pubkey import ECKey, P256, rfc6979_k, gen_rsa_key

FAILS: list = []
OPENSSL = keycache.find_tool("openssl")
SSHKEYGEN = keycache.find_tool("ssh-keygen")
TMP = None


def ok(cond: bool, what: str, detail: str = "") -> bool:
    print(("  [OK]   " if cond else "  [FAIL] ") + what + (("  -- " + detail) if detail and not cond else ""))
    if not cond:
        FAILS.append(what)
    return cond


def ossl(args, inp: bytes = None, check: bool = True):
    """运行 openssl，返回 (rc, stdout bytes, stderr str)。"""
    r = subprocess.run([OPENSSL] + [keycache.msys_path(a) if isinstance(a, Path) else a for a in args],
                       input=inp, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    return r.returncode, r.stdout, r.stderr.decode("utf-8", "replace")


def tmpfile(name: str, data: bytes) -> Path:
    p = Path(TMP) / name
    p.write_bytes(data)
    try:
        os.chmod(p, 0o600)
    except OSError:
        pass
    return p


def openssl_dec(alg: str, key: bytes, iv: bytes, data: bytes) -> bytes:
    """用 openssl enc 独立解密（不使用 fmtkit.aes）。"""
    rc, out, err = ossl(["enc", "-d", "-" + alg, "-K", key.hex(), "-iv", iv.hex(), "-nopad"], data)
    if rc != 0:
        raise RuntimeError("openssl enc failed: " + err)
    return out


# ---------------------------------------------------------------------------
# 1. 测试向量
# ---------------------------------------------------------------------------

def vectors() -> None:
    print("== 已知测试向量 ==")
    for k, p, c in [("0000000000000000", "0000000000000000", "4EF997456198DD78"),
                    ("FFFFFFFFFFFFFFFF", "FFFFFFFFFFFFFFFF", "51866FD5B85ECB8A"),
                    ("3000000000000000", "1000000000000001", "7D856F9A613063F2"),
                    ("0123456789ABCDEF", "1111111111111111", "61F9C3802281B096")]:
        got = Blowfish(bytes.fromhex(k)).encrypt_block(bytes.fromhex(p)).hex().upper()
        ok(got == c, "Blowfish key=%s pt=%s -> %s" % (k, p, c), got)
    for pw, salt, rounds, exp in [
            (b"password", b"salt", 4, "5bbf0cc293587f1c3635555c27796598d47e579071bf427e9d8fbe842aba34d9"),
            (b"password", b"\x00", 4, "c12b566235eee04c212598970a579a67"),
            (b"\x00", b"salt", 4, "6051be18c2f4f82cbf0efee5471b4bb9")]:
        got = bcrypt_pbkdf(pw, salt, len(exp) // 2, rounds).hex()
        ok(got == exp, "bcrypt_pbkdf(%r, %r, rounds=%d)" % (pw, salt, rounds), got)
    # RFC 8032 §7.1 TEST 1..3
    for sk, pk, msg, sig in [
        ("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
         "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "",
         "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"),
        ("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
         "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "72",
         "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"),
        ("c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
         "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025", "af82",
         "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a")]:
        s, m = bytes.fromhex(sk), bytes.fromhex(msg)
        ok(ed.public_from_seed(s).hex() == pk, "Ed25519 RFC 8032 公钥 %s..." % pk[:16])
        got = ed.sign(s, m)
        ok(got.hex() == sig and ed.verify(bytes.fromhex(pk), m, got) and not ed.verify(bytes.fromhex(pk), m + b"x", got),
           "Ed25519 RFC 8032 签名 / 验签 %s..." % sig[:16])
    # RFC 6979 A.2.5 P-256 / SHA-256
    x = 0xC9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721
    key = ECKey(x)
    ok("%X" % key.x == "60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB6", "P-256 公钥 Ux (RFC 6979 A.2.5)")
    for msg, k_exp, r_exp, s_exp in [
        (b"sample", "A6E3C57DD01ABE90086538398355DD4C3B17AA873382B0F24D6129493D8AAD60",
         "EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716",
         "F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8"),
        (b"test", "D16B6AE827F17175E040871A1C7EC3500192C4C92677336EC2537ACAEE0008E0",
         "F1ABB023518351CD71D881567B1EA663ED3EFCF6C5132B354F28D3B0B7D38367",
         "019F4113742A2B14BD25926B49C649155F267E60D3814B4C0CC84250E46F0083")]:
        k = next(rfc6979_k(x, hashlib.sha256(msg).digest(), P256.n))
        r, s = key.sign_rs(msg)
        ok("%064X" % k == k_exp and "%064X" % r == r_exp and "%064X" % s == s_exp,
           "ECDSA P-256 RFC 6979 msg=%r" % msg, "k=%X r=%X s=%X" % (k, r, s))
    # RFC 9106 §5
    for v, exp in [("d", "512b391b6f1162975371d30919734294f868e3be3984f3c1a13a4db9fabe4acb"),
                   ("i", "c814d9d1dc7f37aa13f0d77f2494bda1c8de6b016dd388d29952a4c4672b6ce8"),
                   ("id", "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659")]:
        got = argon2(v, b"\x01" * 32, b"\x02" * 16, time_cost=3, memory_kib=32, parallelism=4, tag_len=32,
                     secret=b"\x03" * 8, ad=b"\x04" * 12).hex()
        ok(got == exp, "Argon2%s RFC 9106 测试向量" % v, got)
    if OPENSSL:
        from ..pki import evp_bytes_to_key, pkcs12_kdf
        salt = bytes.fromhex("0102030405060708")
        rc, out, err = ossl(["enc", "-aes-256-cbc", "-P", "-md", "md5", "-S", salt.hex(), "-pass", "pass:Fake@2024"])
        txt = out.decode()
        kk, iv = evp_bytes_to_key(b"Fake@2024", salt, 32, 16)
        ok(rc == 0 and ("key=" + kk.hex().upper()) in txt and ("iv =" + iv.hex().upper()) in txt,
           "EVP_BytesToKey(MD5) 与 openssl enc -P 一致", txt + err)
        bmp = ("Fake@2024".encode("utf-16-be") + b"\x00\x00").hex()
        rc, out, err = ossl(["kdf", "-keylen", "32", "-kdfopt", "digest:SHA256", "-kdfopt", "hexpass:" + bmp,
                             "-kdfopt", "hexsalt:" + salt.hex(), "-kdfopt", "iter:2048", "-kdfopt", "id:3",
                             "PKCS12KDF"])
        if rc == 0:
            got = out.decode().strip().replace(":", "").lower()
            ok(got == pkcs12_kdf("Fake@2024", salt, 3, 2048, 32).hex(), "PKCS#12 KDF 与 openssl kdf PKCS12KDF 一致", got)
        else:
            print("  [SKIP] openssl kdf PKCS12KDF 不可用：" + err.strip()[:100])


# ---------------------------------------------------------------------------
# 2. 独立解析器
# ---------------------------------------------------------------------------

class Reader:
    def __init__(self, b: bytes):
        self.b, self.i = b, 0

    def take(self, n: int) -> bytes:
        if self.i + n > len(self.b):
            raise ValueError("truncated")
        r = self.b[self.i:self.i + n]
        self.i += n
        return r

    def u32(self) -> int:
        return int.from_bytes(self.take(4), "big")

    def string(self) -> bytes:
        return self.take(self.u32())

    def mpint(self) -> int:
        b = self.string()
        if b and b[0] & 0x80:
            raise ValueError("negative mpint")
        if len(b) > 1 and b[0] == 0 and not b[1] & 0x80:
            raise ValueError("non-minimal mpint")
        return int.from_bytes(b, "big")

    def rest(self) -> bytes:
        return self.b[self.i:]


def parse_pub_blob(blob: bytes) -> dict:
    r = Reader(blob)
    t = r.string().decode()
    if t == "ssh-ed25519":
        d = {"type": t, "pub": r.string()}
    elif t == "ssh-rsa":
        d = {"type": t, "e": r.mpint(), "n": r.mpint()}
    elif t == "ecdsa-sha2-nistp256":
        d = {"type": t, "curve": r.string().decode(), "Q": r.string()}
    else:
        raise ValueError("unknown key type " + t)
    if r.rest():
        raise ValueError("trailing bytes in public blob")
    return d


def parse_openssh_private(data: bytes, password: str = None) -> dict:
    """独立的 openssh-key-v1 解析（解密用 openssl enc -aes-256-ctr）。"""
    text = data.decode("utf-8")
    BEGIN, END = "-----BEGIN OPENSSH PRIVATE KEY-----\n", "-----END OPENSSH PRIVATE KEY-----\n"
    if not text.startswith(BEGIN):
        raise ValueError("file must start with BEGIN line (OpenSSH requirement)")
    endpos = text.index("\n" + END) + 1
    b64 = "".join(text[len(BEGIN):endpos].split())
    blob = base64.b64decode(b64, validate=True)
    if not blob.startswith(b"openssh-key-v1\x00"):
        raise ValueError("bad magic")
    r = Reader(blob[15:])
    cipher, kdf, kdfopts = r.string().decode(), r.string().decode(), r.string()
    n = r.u32()
    if n != 1:
        raise ValueError("nkeys != 1")
    pub = r.string()
    enc = r.string()
    if r.rest():
        raise ValueError("trailing data")
    res = {"cipher": cipher, "kdf": kdf, "pub_blob": pub, "trailer": text[endpos + len(END):]}
    if kdf == "bcrypt":
        kr = Reader(kdfopts)
        salt, rounds = kr.string(), kr.u32()
        res.update(salt=salt, rounds=rounds)
        if cipher != "aes256-ctr":
            raise ValueError("unexpected cipher " + cipher)
        kiv = bcrypt_pbkdf(password.encode(), salt, 48, rounds)
        plain = openssl_dec("aes-256-ctr", kiv[:32], kiv[32:], enc)
        bs = 16
    elif kdf == "none" and cipher == "none":
        plain, bs = enc, 8
    else:
        raise ValueError("unsupported kdf/cipher")
    if len(plain) % bs:
        raise ValueError("private section not block aligned")
    pr = Reader(plain)
    c1, c2 = pr.u32(), pr.u32()
    res["checkint_equal"] = c1 == c2
    t = pr.string().decode()
    res["type"] = t
    if t == "ssh-ed25519":
        res["pub"] = pr.string()
        res["priv"] = pr.string()
    elif t == "ssh-rsa":
        for f in ("n", "e", "d", "iqmp", "p", "q"):
            res[f] = pr.mpint()
    elif t == "ecdsa-sha2-nistp256":
        res["curve"] = pr.string().decode()
        res["Q"] = pr.string()
        res["d"] = pr.mpint()
    res["comment"] = pr.string().decode()
    pad = pr.rest()
    res["padding_ok"] = pad == bytes(range(1, len(pad) + 1)) and len(pad) < bs
    return res


def split_options(line: str):
    """authorized_keys / known_hosts 行的字段切分（引号内空格不切）。"""
    out, cur, q = [], "", False
    for ch in line:
        if ch == '"':
            q = not q
        if ch in " \t" and not q:
            if cur:
                out.append(cur)
                cur = ""
            continue
        cur += ch
    if cur:
        out.append(cur)
    return out


def der_pkcs1(n, e, d, p, q) -> bytes:
    dp, dq, qi = d % (p - 1), d % (q - 1), pow(q, -1, p)
    return asn1.seq(*[asn1.integer(x) for x in (0, n, e, d, p, q, dp, dq, qi)])


def parse_ppk(text: str) -> dict:
    lines = text.replace("\r\n", "\n").split("\n")
    i = 0
    hdr = {}
    m = re.match(r"PuTTY-User-Key-File-(\d): (.*)$", lines[0])
    if not m:
        raise ValueError("bad ppk header")
    hdr["version"], hdr["alg"] = int(m.group(1)), m.group(2)
    i = 1
    while i < len(lines) and lines[i]:
        k, _, v = lines[i].partition(": ")
        if k in ("Public-Lines", "Private-Lines"):
            cnt = int(v)
            hdr[k] = base64.b64decode("".join(lines[i + 1:i + 1 + cnt]))
            i += 1 + cnt
            continue
        hdr[k] = v
        i += 1
    return hdr


def jks_recover(prot: bytes, password: str) -> bytes:
    pw = password.encode("utf-16-be")
    salt, enc, check = prot[:20], prot[20:-20], prot[-20:]
    stream, dg = b"", salt
    while len(stream) < len(enc):
        dg = hashlib.sha1(pw + dg).digest()
        stream += dg
    plain = bytes(a ^ b for a, b in zip(enc, stream))
    if hashlib.sha1(pw + plain).digest() != check:
        raise ValueError("JKS key protector check failed")
    return plain


def parse_jks(data: bytes, password: str) -> list:
    if hashlib.sha1(password.encode("utf-16-be") + b"Mighty Aphrodite" + data[:-20]).digest() != data[-20:]:
        raise ValueError("JKS integrity digest mismatch")
    r = Reader(data[:-20])
    if r.u32() != 0xFEEDFEED or r.u32() != 2:
        raise ValueError("bad JKS magic/version")
    n = r.u32()
    out = []

    def utf():
        ln = int.from_bytes(r.take(2), "big")
        return r.take(ln).decode("utf-8")

    for _ in range(n):
        tag = r.u32()
        alias = utf()
        ts = int.from_bytes(r.take(8), "big")
        if tag == 2:
            if utf() != "X.509":
                raise ValueError("cert type")
            out.append({"tag": 2, "alias": alias, "ts": ts, "cert": r.string()})
        elif tag == 1:
            epki = r.string()
            chain = []
            for _ in range(r.u32()):
                if utf() != "X.509":
                    raise ValueError("cert type")
                chain.append(r.string())
            out.append({"tag": 1, "alias": alias, "ts": ts, "epki": epki, "chain": chain})
        else:
            raise ValueError("bad tag")
    if r.rest():
        raise ValueError("trailing")
    return out


# ---------------------------------------------------------------------------
# 3. 样本校验
# ---------------------------------------------------------------------------

def gen(outdir: Path) -> dict:
    from ..manifest import ManifestBuilder
    from . import crypto as st
    mb = ManifestBuilder(outdir, "finance-bank")
    st.run(mb, random.Random(20240520))
    mb.write()
    doc = json.loads(json.dumps(mb.doc))
    for e in doc["files"]:            # 口令不写进 manifest，只在本检查脚本里带上
        if e["path"] in mb.passwords:
            e["password"] = mb.passwords[e["path"]]
    return doc


def check_samples(root: Path, doc: dict) -> None:
    from . import crypto as st
    from ..conventions import TEST_MARKER
    files = {e["path"]: e for e in doc["files"]}
    print("== 测试标记与 planted 值（文件字节内可检索）==")
    for path, e in files.items():
        data = (root / path).read_bytes()
        if "password_required" in e["features"] and path.endswith((".pfx", ".p12")):
            continue            # 证书袋已加密：字节里看不到，下文用 openssl 解开后再核对
        ok(TEST_MARKER.encode() in data, "测试标记 %s" % path)
        for p in e["planted"]:
            ok(p["value"].encode("utf-8") in data, "planted %r in %s" % (p["value"], path))

    if not OPENSSL:
        print("  [SKIP] 未找到 openssl，跳过 openssl 交叉验证")
        return
    P = lambda name: root / "crypto" / name  # noqa: E731

    print("== 私钥（openssl）==")
    for name in ("rsa_pkcs1.pem", "rsa_pkcs8.key", "ca.key", "server.key"):
        rc, out, err = ossl(["rsa", "-check", "-noout", "-in", P(name)])
        ok(rc == 0 and b"RSA key ok" in out, "openssl rsa -check %s" % name, err)
    for name in ("rsa_pkcs1_aes128.pem", "rsa_pkcs1_aes256.pem", "rsa_pkcs8_encrypted.pem"):
        pw = files["crypto/" + name]["password"]
        rc, out, err = ossl(["rsa", "-check", "-noout", "-in", P(name), "-passin", "pass:" + pw])
        ok(rc == 0 and b"RSA key ok" in out, "openssl rsa -check -passin %s" % name, err)
        rc2, _, _ = ossl(["pkey", "-noout", "-in", P(name), "-passin", "pass:wrong-password"])
        ok(rc2 != 0, "错误口令无法打开 %s" % name)
    rc, out, err = ossl(["pkey", "-in", P("rsa_pkcs8_encrypted.pem"), "-passin", "pass:" + st.PW])
    rc2, out2, _ = ossl(["pkey", "-in", P("rsa_pkcs8.key")])
    ok(rc == 0 and out == out2, "PKCS#8 加密 / 未加密解出同一私钥")
    for name in ("ec_p256.pem", "server_ec.key"):
        rc, out, err = ossl(["ec", "-check", "-noout", "-in", P(name)])
        ok(rc == 0 and "EC Key valid" in err + out.decode(), "openssl ec -check %s" % name, err)
    rc, out, err = ossl(["ec", "-check", "-noout", "-in", P("ec_p256_pkcs8_encrypted.pem"), "-passin", "pass:" + st.PW])
    ok(rc == 0, "openssl ec -check -passin ec_p256_pkcs8_encrypted.pem", err)
    rc, out, err = ossl(["pkey", "-noout", "-text", "-in", P("ed25519_pkcs8.pem")])
    ok(rc == 0 and b"ED25519 Private-Key" in out, "openssl pkey ed25519_pkcs8.pem", err)
    for name in ("rsa_pkcs1_aes128.pem", "rsa_pkcs1_aes256.pem"):
        txt = P(name).read_text(encoding="utf-8")
        ok("Proc-Type: 4,ENCRYPTED" in txt and re.search(r"DEK-Info: AES-(128|256)-CBC,[0-9A-F]{32}", txt) is not None,
           "传统加密头 %s" % name)

    print("== 证书（openssl）==")
    for name in ("ca.crt", "ca.pem", "server.crt", "ca_ec.crt", "server_ec.crt"):
        rc, out, err = ossl(["x509", "-in", P(name), "-noout", "-text"])
        ok(rc == 0 and b"Version: 3" in out, "openssl x509 -text %s" % name, err)
    for name in ("ca.cer", "ca.der", "server.der"):
        rc, out, err = ossl(["x509", "-inform", "DER", "-in", P(name), "-noout", "-fingerprint", "-sha256"])
        pem = "server.crt" if name.startswith("server") else "ca.crt"
        rc2, out2, _ = ossl(["x509", "-in", P(pem), "-noout", "-fingerprint", "-sha256"])
        ok(rc == 0 and out == out2, "DER %s 与 PEM %s 指纹一致" % (name, pem), err)
    for ca, srv in (("ca.crt", "server.crt"), ("ca_ec.crt", "server_ec.crt")):
        rc, out, err = ossl(["verify", "-CAfile", P(ca), P(srv)])
        ok(rc == 0 and out.strip().endswith(b"OK"), "openssl verify -CAfile %s %s" % (ca, srv), out.decode() + err)
        rc, out, err = ossl(["verify", "-CAfile", P(ca), P(ca)])
        ok(rc == 0, "CA 自签可验证 %s" % ca, err)
    rc, out, err = ossl(["verify", "-CAfile", P("ca.crt"), P("server_ec.crt")])
    ok(rc != 0, "错误 CA 验证失败（反例）")
    rc, out, err = ossl(["x509", "-in", P("server.crt"), "-noout", "-ext",
                         "basicConstraints,keyUsage,extendedKeyUsage,subjectAltName,subjectKeyIdentifier,authorityKeyIdentifier",
                         "-nameopt", "utf8", "-subject"])
    s = out.decode("utf-8")
    ok(rc == 0 and all(x in s for x in ("CA:FALSE", "Digital Signature, Key Encipherment", "TLS Web Server Authentication",
                                          "DNS:ebank." + st.DOM, "IP Address:192.0.2.10", "O=澜川商业银行股份有限公司",
                                          "OU=TEST SAMPLE - FICTIONAL DATA", "CN=ebank." + st.DOM)),
       "server.crt 扩展与 UTF-8 主题", s + err)
    rc, out, err = ossl(["x509", "-in", P("ca.crt"), "-noout", "-ext", "basicConstraints,keyUsage", "-dates"])
    s = out.decode()
    ok("CA:TRUE" in s and "Certificate Sign" in s and "notBefore=May 20 01:30:00 2024 GMT" in s
       and "notAfter=May 18 01:30:00 2034 GMT" in s, "ca.crt CA:TRUE / keyCertSign / 有效期（DEFAULT_DT 起 3650 天）", s)
    rc, out, err = ossl(["x509", "-in", P("server_ec.crt"), "-noout", "-text"])
    ok(b"ecdsa-with-SHA256" in out and b"prime256v1" in out, "server_ec.crt 为 ecdsa-with-SHA256 / P-256")
    for crt, key in (("server.crt", "server.key"), ("ca.crt", "ca.key"), ("server_ec.crt", "server_ec.key")):
        _, a, _ = ossl(["x509", "-in", P(crt), "-noout", "-pubkey"])
        _, b, _ = ossl(["pkey", "-in", P(key), "-pubout"])
        ok(a == b and a.startswith(b"-----BEGIN PUBLIC KEY"), "证书与私钥公钥匹配 %s / %s" % (crt, key))
    _, a, _ = ossl(["x509", "-in", P("server.crt"), "-noout", "-modulus"])
    _, b, _ = ossl(["rsa", "-in", P("server.key"), "-noout", "-modulus"])
    ok(a == b and a.startswith(b"Modulus="), "server.crt / server.key modulus 一致")
    rc, out, err = ossl(["crl2pkcs7", "-nocrl", "-certfile", P("fullchain.pem")])
    rc2, out2, _ = ossl(["pkcs7", "-print_certs", "-noout"], out)
    ok(rc == 0 and out2.count(b"subject=") == 2, "fullchain.pem 含 2 张证书")

    print("== PKCS#12（openssl pkcs12）==")
    for name in ("server.p12", "server.pfx", "server_ec.p12"):
        pw = files["crypto/" + name]["password"]
        rc, out, err = ossl(["pkcs12", "-info", "-in", P(name), "-passin", "pass:" + pw, "-nodes"])
        s = out.decode("utf-8", "replace") + err
        ok(rc == 0 and "MAC: sha256" in s and s.count("BEGIN CERTIFICATE") == 2 and "BEGIN PRIVATE KEY" in s
           and "friendlyName" in s and "localKeyID" in s, "openssl pkcs12 -info %s（MAC 校验通过，key+2 cert）" % name, s[-400:])
        print("         " + " | ".join(l.strip() for l in s.splitlines() if l.startswith(("MAC", "PKCS7", "Shrouded", "Certificate bag")))[:300])
        rc, out, err = ossl(["pkcs12", "-info", "-in", P(name), "-passin", "pass:WrongPass", "-nodes"])
        ok(rc != 0 and "mac verify" in (err + out.decode()).lower(), "错误口令 MAC 校验失败 %s" % name)
        _, k, _ = ossl(["pkcs12", "-in", P(name), "-passin", "pass:" + pw, "-nocerts", "-nodes"])
        _, kp, _ = ossl(["pkey", "-pubout"], k)
        _, c, _ = ossl(["pkcs12", "-in", P(name), "-passin", "pass:" + pw, "-clcerts", "-nokeys"])
        _, cp, _ = ossl(["x509", "-noout", "-pubkey"], c)
        ok(kp == cp and kp, "p12 内私钥与终端证书匹配 %s" % name)

    print("== JKS（独立解析 + openssl）==")
    for name in ("truststore.jks", "keystore.jks"):
        pw = files["crypto/" + name]["password"]
        try:
            ents = parse_jks(P(name).read_bytes(), pw)
            ok(True, "JKS 结构与 SHA-1 完整性摘要 %s（%d 条目）" % (name, len(ents)))
        except Exception as ex:  # noqa: BLE001
            ok(False, "JKS 解析 %s" % name, str(ex))
            continue
        try:
            parse_jks(P(name).read_bytes(), pw + "x")
            ok(False, "错误口令应使 JKS 摘要不匹配")
        except ValueError:
            ok(True, "错误口令 JKS 摘要不匹配 %s" % name)
        for e in ents:
            certs = [e["cert"]] if e["tag"] == 2 else e["chain"]
            for d in certs:
                rc, out, err = ossl(["x509", "-inform", "DER", "-noout", "-subject"], d)
                ok(rc == 0, "JKS 条目 %s 证书可被 openssl 解析" % e["alias"], err)
            if e["tag"] == 1:
                n = asn1.decode(e["epki"])
                ok(n[0][0].as_oid() == "1.3.6.1.4.1.42.2.17.1.1", "JKS 私钥保护算法 OID")
                plain = jks_recover(n[1].content, pw)
                rc, out, err = ossl(["pkey", "-inform", "DER", "-pubout"], plain)
                _, cp, _ = ossl(["x509", "-inform", "DER", "-noout", "-pubkey"], e["chain"][0])
                ok(rc == 0 and out == cp, "JKS PrivateKeyEntry 解密后的 PKCS#8 与证书匹配", err)

    print("== OpenSSH（独立解析，解密用 openssl enc）==")
    pubs = {}
    for name in ("id_ed25519", "id_ed25519_enc", "id_rsa", "id_rsa_enc", "id_ecdsa"):
        e = files["crypto/" + name]
        try:
            t0 = time.time()
            d = parse_openssh_private(P(name).read_bytes(), e.get("password"))
        except Exception as ex:  # noqa: BLE001
            ok(False, "解析 %s" % name, repr(ex))
            continue
        pubs[name] = d
        ok(d["checkint_equal"] and d["padding_ok"], "%s：checkint 相等、填充 1,2,3… 正确（%s/%s，%.1fs）"
           % (name, d["cipher"], d["kdf"], time.time() - t0))
        pb = parse_pub_blob(d["pub_blob"])
        if d["type"] == "ssh-ed25519":
            seed = d["priv"][:32]
            ok(d["priv"][32:] == d["pub"] == pb["pub"] == ed.public_from_seed(seed),
               "%s：ed25519 公钥 = 由私钥种子推导的公钥" % name)
            msg = b"lcbnk ssh signature test"
            sig = ed.sign(seed, msg)
            ok(ed.verify(pb["pub"], msg, sig), "%s：私钥签名、公钥验签" % name)
            pk8 = bytes.fromhex("302e020100300506032b657004220420") + seed
            rc, out, err = ossl(["pkey", "-inform", "DER", "-pubout", "-outform", "DER"], pk8)
            ok(rc == 0 and out[-32:] == pb["pub"], "%s：openssl 由种子推导出相同公钥" % name, err)
            kf = tmpfile("ed.der", pk8)
            mf = tmpfile("msg.bin", msg)
            rc, out, err = ossl(["pkeyutl", "-sign", "-rawin", "-keyform", "DER", "-inkey", kf, "-in", mf])
            ok(rc == 0 and out == sig, "%s：openssl pkeyutl 的 Ed25519 签名与 fmtkit 一致" % name, err)
        elif d["type"] == "ssh-rsa":
            ok(d["n"] == pb["n"] and d["e"] == pb["e"] and d["p"] * d["q"] == d["n"]
               and d["iqmp"] * d["q"] % d["p"] == 1, "%s：RSA 参数一致（n=p*q，iqmp）" % name)
            der = der_pkcs1(d["n"], d["e"], d["d"], d["p"], d["q"])
            rc, out, err = ossl(["rsa", "-inform", "DER", "-check", "-noout"], der)
            ok(rc == 0 and b"RSA key ok" in out, "%s：导出 PKCS#1 后 openssl rsa -check" % name, err)
        else:
            ok(d["Q"] == pb["Q"] and d["curve"] == "nistp256", "%s：ECDSA 公钥一致" % name)
            sec1 = asn1.seq(asn1.integer(1), asn1.octet(d["d"].to_bytes(32, "big")),
                            asn1.explicit(0, asn1.oid("prime256v1")), asn1.explicit(1, asn1.bitstring(d["Q"])))
            rc, out, err = ossl(["ec", "-inform", "DER", "-check", "-noout"], sec1)
            ok(rc == 0 and "EC Key valid" in err + out.decode(), "%s：导出 SEC1 后 openssl ec -check" % name, err)
            rc, out, err = ossl(["ec", "-inform", "DER", "-pubout", "-outform", "DER"], sec1)
            ok(out[-65:] == d["Q"], "%s：openssl 由 d 推导的公钥点一致" % name)
        if d["kdf"] == "bcrypt" and name == "id_ed25519_enc":
            try:
                bad = parse_openssh_private(P(name).read_bytes(), "wrong-pass")["checkint_equal"] is False
            except Exception:  # noqa: BLE001
                bad = True
            ok(bad, "%s：错误口令解密后 checkint 不一致 / 解析失败" % name)
    for name in ("id_ed25519.pub", "id_rsa.pub"):
        line = [l for l in P(name).read_text(encoding="utf-8").splitlines() if l and not l.startswith("#")][0]
        t, b64, cm = line.split(" ", 2)
        priv = pubs.get(name[:-4])
        ok(priv is not None and base64.b64decode(b64) == priv["pub_blob"] and cm == priv["comment"]
           and t == priv["type"], "%s 与私钥公钥 blob / 注释一致（%s）" % (name, cm))

    print("== known_hosts / authorized_keys（独立 HMAC）==")
    plain_lines = [l for l in P("known_hosts").read_text(encoding="utf-8").splitlines() if l and not l.startswith("#")]
    hosts = []
    for l in plain_lines:
        f = split_options(l)
        hosts += f[0].split(",")
        parse_pub_blob(base64.b64decode(f[2]))
    ok(hosts == ["bastion." + st.DOM, "203.0.113.5", "[git.%s]:2222" % st.DOM, "10.12.30.40"], "known_hosts 主机列表", str(hosts))
    hl = [l for l in P("known_hosts_hashed").read_text(encoding="utf-8").splitlines() if l and not l.startswith("#")]
    matched = []
    for l in hl:
        f = split_options(l)
        m = re.match(r"^\|1\|([A-Za-z0-9+/=]+)\|([A-Za-z0-9+/=]+)$", f[0])
        if not m:
            ok(False, "哈希格式 " + f[0])
            continue
        salt, mac = base64.b64decode(m.group(1)), base64.b64decode(m.group(2))
        ok(len(salt) == 20 and len(mac) == 20, "哈希字段 salt/HMAC 长度 20")
        for h in hosts:
            if hmac.compare_digest(hmac.new(salt, h.encode(), hashlib.sha1).digest(), mac):
                matched.append(h)
    ok(sorted(matched) == sorted(hosts), "known_hosts_hashed 每行都能用 HMAC-SHA1(salt, host) 对上明文主机", str(matched))
    ak = [l for l in P("authorized_keys").read_text(encoding="utf-8").splitlines() if l and not l.startswith("#")]
    f0 = split_options(ak[0])
    ok(f0[0] == 'from="10.12.9.0/24",no-port-forwarding,no-X11-forwarding' and f0[1] == "ssh-ed25519"
       and base64.b64decode(f0[2]) == pubs["id_ed25519"]["pub_blob"], "authorized_keys 选项与公钥")
    f1 = split_options(ak[1])
    ok(f1[0].startswith('command="/usr/local/bin/backup.sh"') and f1[1] == "ssh-rsa", "authorized_keys command= 选项")

    print("== PuTTY ppk（独立 MAC 校验，解密用 openssl enc）==")
    for name, src in (("id_ed25519.ppk", "id_ed25519"), ("id_rsa.ppk", "id_rsa"),
                      ("id_ed25519_enc.ppk", "id_ed25519"), ("id_ecdsa_v2_enc.ppk", "id_ecdsa")):
        h = parse_ppk(P(name).read_text(encoding="utf-8"))
        pw = files["crypto/" + name].get("password")
        enc = h["Encryption"]
        priv = h["Private-Lines"]
        if h["version"] == 3:
            if enc == "none":
                ckey = iv = None
                mkey = b""
            else:
                km = argon2({"Argon2id": "id"}[h["Key-Derivation"]], pw.encode(), bytes.fromhex(h["Argon2-Salt"]),
                            time_cost=int(h["Argon2-Passes"]), memory_kib=int(h["Argon2-Memory"]),
                            parallelism=int(h["Argon2-Parallelism"]), tag_len=80)
                ckey, iv, mkey = km[:32], km[32:48], km[48:]
            macf = hashlib.sha256
        else:
            pwb = (pw or "").encode()
            mkey = hashlib.sha1(b"putty-private-key-file-mac-key" + pwb).digest()
            ckey = (hashlib.sha1(b"\0\0\0\0" + pwb).digest() + hashlib.sha1(b"\0\0\0\1" + pwb).digest())[:32]
            iv = bytes(16)
            macf = hashlib.sha1
        if enc != "none":
            priv = openssl_dec("aes-256-cbc", ckey, iv, priv)

        def S(b):
            return len(b).to_bytes(4, "big") + b
        macdata = S(h["alg"].encode()) + S(enc.encode()) + S(h["Comment"].encode()) + S(h["Public-Lines"]) + S(priv)
        ok(hmac.new(mkey, macdata, macf).hexdigest() == h["Private-MAC"], "%s：Private-MAC（v%d，%s）正确" % (name, h["version"], enc))
        src_d = pubs[src]
        ok(h["Public-Lines"] == src_d["pub_blob"], "%s：公钥 blob 与 OpenSSH %s 一致" % (name, src))
        r = Reader(priv)
        if h["alg"] == "ssh-ed25519":
            seed = r.string()
            ok(seed == src_d["priv"][:32] and ed.public_from_seed(seed) == src_d["pub"], "%s：私钥种子一致" % name)
        elif h["alg"] == "ssh-rsa":
            dd, p, q, iq = r.mpint(), r.mpint(), r.mpint(), r.mpint()
            ok((dd, p, q, iq) == (src_d["d"], src_d["p"], src_d["q"], src_d["iqmp"]), "%s：RSA 私钥参数一致" % name)
        else:
            ok(r.mpint() == src_d["d"], "%s：ECDSA 私钥一致" % name)
        if enc == "none":
            ok(not r.rest(), "%s：未加密时无填充" % name)


def check_extract_keys(root: Path, doc: dict) -> None:
    """fmtkit.extract 对加密私钥的口令处理：PKCS#8 ENCRYPTED PRIVATE KEY 与带口令的 OpenSSH 私钥，
    正确口令 → decrypted=True 且抽取文本里有明文私钥块；错误口令 / 无口令 → decrypted=False，文件进 encrypted_parts。
    明文私钥块用本文件里独立编写的解析器（OpenSSH）或与未加密同一私钥比对（PKCS#8）核对，不依赖 extract 自己的判断。"""
    from .. import crypto, extract as X
    from . import crypto as st
    files = {e["path"]: e for e in doc["files"]}
    print("== extract：加密私钥的口令处理（正确 / 错误 / 无口令）==")

    def run(data: bytes, name: str, pw):
        return X.extract(data, name, pw)

    def blocks(ex, label):
        return [t for t in ex.texts if t.startswith("-----BEGIN %s-----" % label)]

    def squash(t: str) -> str:
        return "".join(t.split())

    # --- PKCS#8：同一把 RSA 私钥的加密 / 未加密版本，抽取出的明文块必须逐字相同
    enc_name, plain_name = "crypto/rsa_pkcs8_encrypted.pem", "crypto/rsa_pkcs8.key"
    data = (root / enc_name).read_bytes()
    ex = run(data, enc_name, files[enc_name]["password"])
    got = blocks(ex, "PRIVATE KEY")
    want = [t for t in X.extract((root / plain_name).read_bytes(), plain_name, None).texts if "BEGIN PRIVATE KEY" in t]
    ok(ex.encrypted and ex.decrypted and not ex.encrypted_parts and len(got) == 1 and want and
       squash(got[0]) in squash(want[0]), "PKCS#8 正确口令：解开并还原明文 BEGIN PRIVATE KEY 块（与未加密版本相同）")
    ex = run(data, enc_name, st.PW_SSH)
    ok(ex.encrypted and not ex.decrypted and ex.encrypted_parts == [enc_name] and not blocks(ex, "PRIVATE KEY"),
       "PKCS#8 错误口令：未解开，文件记入 encrypted_parts")
    ex = run(data, enc_name, None)
    ok(ex.encrypted and not ex.decrypted and ex.encrypted_parts == [enc_name] and ex.unverifiable,
       "PKCS#8 无口令：未解开，文件记入 encrypted_parts")
    ec_name = "crypto/ec_p256_pkcs8_encrypted.pem"
    ex = run((root / ec_name).read_bytes(), ec_name, st.PW)
    got = blocks(ex, "PRIVATE KEY")
    ok(ex.decrypted and not ex.encrypted_parts and len(got) == 1 and X._is_pkcs8(base64.b64decode("".join(got[0].split("-----")[2].split()))),
       "PKCS#8（EC）正确口令：解开并得到 PKCS#8 结构")

    # --- OpenSSH：自测语料里的 16 轮密钥（正确口令的 bcrypt 结果已在生成时缓存），错误口令用 1 轮的小样本以免等半分钟
    for name, plain in (("crypto/id_ed25519_enc", "crypto/id_ed25519"), ("crypto/id_rsa_enc", "crypto/id_rsa")):
        data = (root / name).read_bytes()
        ex = run(data, name, files[name]["password"])
        pems = blocks(ex, "OPENSSH PRIVATE KEY")
        ok(ex.encrypted and ex.decrypted and not ex.encrypted_parts and len(pems) == 2, "OpenSSH 正确口令：解开 %s" % name)
        if len(pems) == 2:
            a = parse_openssh_private((pems[-1] + "\n").encode(), None)
            b = parse_openssh_private((root / plain).read_bytes(), None)
            same = all(a.get(k) == b.get(k) for k in ("type", "pub", "priv", "n", "e", "d", "p", "q", "iqmp", "comment", "pub_blob"))
            ok(a["cipher"] == "none" and a["kdf"] == "none" and a["checkint_equal"] and a["padding_ok"] and same,
               "OpenSSH 还原的明文私钥块可被独立解析器读取，且与未加密的同一私钥一致：%s" % name)
        ex = run(data, name, None)
        ok(ex.encrypted and not ex.decrypted and ex.encrypted_parts == [name] and ex.unverifiable,
           "OpenSSH 无口令：未解开，文件记入 encrypted_parts：%s" % name)
    rng = random.Random(20260101)
    small = crypto.openssh_private_key(crypto.gen_ed25519_key(rng), comment="ops@x.lanchuan-bank.example",
                                       password="Small#Pw01", rounds=1, rng=rng)
    ex = run(small.data, "small_enc", "Small#Pw01")
    ok(ex.decrypted and not ex.encrypted_parts and len(blocks(ex, "OPENSSH PRIVATE KEY")) == 2, "OpenSSH（1 轮）正确口令：解开")
    ex = run(small.data, "small_enc", "Wrong#Pw01")
    ok(ex.encrypted and not ex.decrypted and ex.encrypted_parts == ["small_enc"] and len(blocks(ex, "OPENSSH PRIVATE KEY")) == 1,
       "OpenSSH（1 轮）错误口令：未解开，文件记入 encrypted_parts")
    ex = run(small.data, "small_enc", None)
    ok(ex.encrypted and not ex.decrypted and ex.encrypted_parts == ["small_enc"], "OpenSSH（1 轮）无口令：未解开，文件记入 encrypted_parts")
    # 同一份 PEM 里一把能解、一把不能解：整体不算解开
    mixed = (root / "crypto/rsa_pkcs8_encrypted.pem").read_bytes() + small.data
    ex = run(mixed, "mixed.pem", st.PW)
    ok(ex.decrypted and ex.encrypted_parts == ["mixed.pem"], "同一文件含两把加密私钥、只有一把口令对：encrypted_parts 非空（validate 会报错）")


def check_sshkeygen(root: Path, doc: dict) -> None:
    from . import crypto as st
    files = {e["path"]: e for e in doc["files"]}
    print("== ssh-keygen 复测 ==")
    if not SSHKEYGEN:
        print("  [SKIP] 未找到 ssh-keygen（Linux 容器内没有）。请在 Windows 上运行本脚本，"
              "将用 PortableGit 的 ssh-keygen -y -f / -l -f / -F 复测。")
        return
    for name in ("id_ed25519", "id_ed25519_enc", "id_rsa", "id_rsa_enc", "id_ecdsa"):
        e = files["crypto/" + name]
        src = root / "crypto" / name
        kf = tmpfile(name, src.read_bytes())
        r = subprocess.run([SSHKEYGEN, "-y", "-P", e.get("password") or "", "-f", keycache.msys_path(kf)],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        out = r.stdout.decode().strip()
        pub_file = root / "crypto" / (name.replace("_enc", "") + ".pub")
        expect = None
        if pub_file.exists():
            expect = [l for l in pub_file.read_text(encoding="utf-8").splitlines() if l and not l.startswith("#")][0]
        okk = r.returncode == 0 and (expect is None or out.split()[:2] == expect.split()[:2])
        ok(okk, "ssh-keygen -y -f %s" % name, r.stderr.decode())
    for name in ("id_ed25519.pub", "id_rsa.pub"):
        r = subprocess.run([SSHKEYGEN, "-l", "-f", keycache.msys_path(root / "crypto" / name)],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        ok(r.returncode == 0, "ssh-keygen -l -f %s：%s" % (name, r.stdout.decode().strip()), r.stderr.decode())
    for kh in ("known_hosts", "known_hosts_hashed"):
        r = subprocess.run([SSHKEYGEN, "-F", "bastion." + st.DOM, "-f", keycache.msys_path(root / "crypto" / kh)],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        ok(r.returncode == 0 and (b"bastion" in r.stdout or b"|1|" in r.stdout), "ssh-keygen -F bastion.<域名> -f %s" % kh,
           r.stderr.decode())


def main(argv=None) -> int:
    global TMP
    argv = sys.argv[1:] if argv is None else argv
    out = Path(argv[0]) if argv else Path(tempfile.gettempdir()) / "fmtkit_crypto_check"
    out.mkdir(parents=True, exist_ok=True)
    TMP = tempfile.mkdtemp(prefix="fmtkit_crypto_tmp_")
    os.environ.setdefault("FMTKIT_CACHE", str(out / "cache"))
    print("openssl:", OPENSSL or "（未找到）", "| ssh-keygen:", SSHKEYGEN or "（未找到）")
    print("缓存目录:", keycache.cache_dir())
    vectors()
    print("== RSA 生成耗时（不使用缓存）==")
    for bits in (1024, 2048, 3072):
        t0 = time.time()
        k = gen_rsa_key(random.Random(bits), bits, cache=False)
        dt = time.time() - t0
        k2 = gen_rsa_key(random.Random(bits), bits, cache=False)
        ok(k.n == k2.n and k.bits == bits, "RSA-%d 生成 %.2f 秒，同种子结果一致" % (bits, dt))
    print("== 生成样本（两遍，比较确定性）==")
    t0 = time.time()
    doc = gen(out / "a")
    t1 = time.time()
    gen(out / "b")
    t2 = time.time()
    print("  第一遍 %.1f 秒，第二遍 %.1f 秒（第二遍命中 bcrypt / Argon2 缓存）" % (t1 - t0, t2 - t1))
    same = True
    for e in doc["files"]:
        a, b = (out / "a" / e["path"]).read_bytes(), (out / "b" / e["path"]).read_bytes()
        if a != b:
            same = False
            print("  differs:", e["path"])
    ok(same, "两遍生成的 %d 个文件字节完全一致" % len(doc["files"]))
    ok((out / "a" / "manifest.json").read_bytes() == (out / "b" / "manifest.json").read_bytes(), "manifest.json 一致")
    check_samples(out / "a", doc)
    check_extract_keys(out / "a", doc)
    check_sshkeygen(out / "a", doc)
    print()
    if FAILS:
        print("失败 %d 项：" % len(FAILS))
        for f in FAILS:
            print("  - " + f)
        return 1
    print("全部通过。样本目录：%s" % (out / "a"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
