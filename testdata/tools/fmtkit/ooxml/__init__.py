"""OOXML 写入器：docx/docm（docx.py）、xlsx/xlsm（xlsx.py）、pptx/pptm（pptx.py）。"""
from __future__ import annotations

from . import _opc  # noqa: F401

try:
    from .docx import *  # noqa: F401,F403
except ImportError:  # pragma: no cover - 模块尚未完成时
    pass
try:
    from .xlsx import *  # noqa: F401,F403
except ImportError:  # pragma: no cover
    pass
try:
    from .pptx import *  # noqa: F401,F403
except ImportError:  # pragma: no cover
    pass
