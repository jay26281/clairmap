"""fmtkit：clairmap 测试数据（testdata/）的文件格式工具包（只依赖 Python 标准库）。

模块一览见 testdata/tools/README.md。常用入口：
    from fmtkit import textfmt, ooxml, pdf, images, mail, archive, crypto, other, cfb
    from fmtkit.manifest import Manifest, planted
"""
from __future__ import annotations

__version__ = "0.1.0"

from .common import Artifact, DEFAULT_DT, TEST_MARKER, TEST_MARKER_LINE  # noqa: F401
