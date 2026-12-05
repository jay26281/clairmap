"""fmtkit.crypto 的“首次生成后缓存复用”与外部工具（openssl / ssh-keygen）定位。

缓存
----
慢操作（纯 Python 的 bcrypt_pbkdf、Argon2、≥3072 位 RSA 素数生成）以及调用外部工具的结果，
按“参数哈希”缓存成文件，保证重复运行时快速且字节一致（缓存命中与重新计算结果完全相同，
因为这些计算本身是确定性的；缓存只是加速）。

- 缓存目录：环境变量 FMTKIT_CACHE；未设置时为 <testdata/tools>/.fmtkit-cache/
  （即 fmtkit 包目录的上一级下的 .fmtkit-cache）。
- FMTKIT_CACHE=off（或 0 / none / disable）关闭缓存。
- 缓存键：sha256(JSON([kind, params]))，文件名 <kind>-<键前 32 位十六进制>.bin。
- 缓存文件可随时删除；删除后会重新计算。

外部工具
--------
fmtkit 的所有产物都由纯 Python 生成，不依赖外部工具。find_tool / run_tool 只用于：
可选的交叉验证（如在 Windows 上用 ssh-keygen -y -f 复测 OpenSSH 私钥）以及调用方的扩展。
Windows 上依次查找 %LOCALAPPDATA%\\Programs\\PortableGit\\usr\\bin\\<name>.exe、
%ProgramFiles%\\Git\\usr\\bin\\<name>.exe，再查 PATH；其他平台只查 PATH。
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
from pathlib import Path
from typing import Callable, Optional, Sequence

__all__ = ["cache_dir", "cache_enabled", "cached", "find_tool", "run_tool", "msys_path"]

_OFF = {"off", "0", "none", "disable", "disabled", "false", "no"}


def cache_enabled() -> bool:
    """缓存是否启用（FMTKIT_CACHE=off 时关闭）。"""
    return os.environ.get("FMTKIT_CACHE", "").strip().lower() not in _OFF


def cache_dir() -> Path:
    """当前缓存目录（不保证已存在）。"""
    env = os.environ.get("FMTKIT_CACHE", "").strip()
    if env and env.lower() not in _OFF:
        return Path(env)
    return Path(__file__).resolve().parent.parent / ".fmtkit-cache"


def _key(kind: str, params: dict) -> str:
    blob = json.dumps([kind, params], sort_keys=True, ensure_ascii=True, default=_default)
    return hashlib.sha256(blob.encode("ascii")).hexdigest()


def _default(o):
    if isinstance(o, (bytes, bytearray)):
        return {"__bytes__": bytes(o).hex()}
    raise TypeError("cannot hash %r" % type(o))


def cached(kind: str, params: dict, compute: Callable[[], bytes], enabled: Optional[bool] = None,
           validate: Optional[Callable[[bytes], bool]] = None) -> bytes:
    """按参数缓存 compute() 的结果字节。

    kind      类别（如 "bcrypt_pbkdf"），用于文件名
    params    决定结果的全部参数（可含 bytes）；其 JSON 的 sha256 为缓存键
    compute   无参函数，返回 bytes
    enabled   None 表示跟随 cache_enabled()；False 强制不用缓存
    validate  可选校验函数；缓存内容校验失败时重新计算并覆盖
    """
    use = cache_enabled() if enabled is None else enabled
    if not use:
        return compute()
    d = cache_dir()
    f = d / ("%s-%s.bin" % (kind, _key(kind, params)[:32]))
    try:
        if f.is_file():
            data = f.read_bytes()
            if validate is None or validate(data):
                return data
    except OSError:
        pass
    data = compute()
    try:
        d.mkdir(parents=True, exist_ok=True)
        tmp = f.with_suffix(".tmp%d" % os.getpid())
        tmp.write_bytes(data)
        os.replace(tmp, f)
    except OSError:
        pass  # 缓存写失败不影响结果
    return data


def find_tool(name: str) -> Optional[str]:
    """查找外部工具（"openssl" / "ssh-keygen" / "keytool" 等），找不到返回 None。"""
    if os.name == "nt":
        cands = []
        la = os.environ.get("LOCALAPPDATA")
        if la:
            cands.append(Path(la) / "Programs" / "PortableGit" / "usr" / "bin" / (name + ".exe"))
        for pf in (os.environ.get("ProgramFiles"), os.environ.get("ProgramW6432")):
            if pf:
                cands.append(Path(pf) / "Git" / "usr" / "bin" / (name + ".exe"))
        for c in cands:
            if c.is_file():
                return str(c)
    return shutil.which(name)


def msys_path(p) -> str:
    """把 Windows 路径转换成 MSYS 工具（Git 自带的 ssh-keygen 等）也能接受的正斜杠形式。

    C:\\Users\\a\\k  ->  C:/Users/a/k   （MSYS 运行时能识别盘符正斜杠形式，且避免反斜杠被当作转义）
    """
    s = str(p)
    return s.replace("\\", "/") if os.name == "nt" else s


def run_tool(name: str, args: Sequence[str], input: Optional[bytes] = None, *, cache: Optional[bool] = False,
             cache_params: Optional[dict] = None, timeout: int = 120) -> bytes:
    """运行外部工具并返回 stdout；cache=True 时按 (name, args, input, cache_params) 缓存结果。

    找不到工具时抛 FileNotFoundError；返回码非 0 时抛 subprocess.CalledProcessError。
    """
    exe = find_tool(name)
    if not exe:
        raise FileNotFoundError(name)

    def go() -> bytes:
        r = subprocess.run([exe] + list(args), input=input, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                           timeout=timeout)
        if r.returncode != 0:
            raise subprocess.CalledProcessError(r.returncode, [exe] + list(args), r.stdout, r.stderr)
        return r.stdout

    if not cache:
        return go()
    params = {"args": list(args), "input": input or b"", "extra": cache_params or {}}
    return cached("tool-" + name, params, go, enabled=None)
