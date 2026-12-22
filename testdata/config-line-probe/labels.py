"""按初验标签脚本的口径，找出两头都有未交代行的文档。"""

import json


def loss_labels(base, head):
    def missing(path):
        rows = (json.loads(line) for line in path.read_text(encoding="utf-8").splitlines())
        return {row["name"]: bool(row["missing"]) for row in rows}

    old, new = missing(base), missing(head)
    assert old.keys() == new.keys()
    assert sum(old.values()) == 111 and sum(new.values()) == 174
    return {name: (old[name], old[name] and new[name]) for name in old}
