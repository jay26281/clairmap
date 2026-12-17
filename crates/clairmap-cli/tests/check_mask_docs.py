"""核对规范的遮挡清单。参数为同一工作树构建的 clairmap 可执行文件。"""

from pathlib import Path
import re
import subprocess
import sys


def main(binary):
    root = Path(__file__).resolve().parents[3]
    document = (root / "docs/specs/command-api.md").read_text(encoding="utf-8")
    section = document.partition("### 15.5 ")[2].partition("\n### ")[0]
    expected = {
        label: "、".join(re.findall(r"`([^`]+)`", commands))
        for label, commands in re.findall(r"^\| ([^|]+?) \| ([^|]+?) \|$", section, re.M)
        if "`" in commands
    }
    help_text = subprocess.check_output(
        [str(Path(binary).resolve()), "config", "set", "--help"], encoding="utf-8"
    )
    labels = ("可遮挡，可用 --reveal 查看原值", "只遮挡", "按原值交付资料内容的入口")
    actual = dict(re.findall(r"^  ([^：\n]+)：(.+)$", help_text, re.M))
    if set(expected) != set(labels) or any(
        actual.get(label) != expected[label] for label in labels
    ):
        sys.exit("command-api.md 第 15.5 节和 clairmap config set --help 的遮挡清单不一致")
    print("遮挡清单一致")


if __name__ == "__main__":
    main(sys.argv[1])
