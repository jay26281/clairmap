"""按初验种子重建 336 份虚构资料，和历史两头的丢行标签一起写入测试数据。"""

import argparse
import json
from pathlib import Path
import random

from labels import loss_labels

SEED = 2026122142
EXTENSIONS = ['', '.conf', '.cfg', '.cnf', '.ini', '.log', '.txt']
KINDS = ['log', 'ini', 'mixed']
RNG = random.Random(SEED)
pick = RNG.choice


def stamp():
    clock = f'{RNG.randrange(24):02}:{RNG.randrange(60):02}:{RNG.randrange(60):02}'
    return pick([clock, clock + '.501', clock + ',021', clock + 'Z', '2026-11-30 ' + clock,
                 '2026/12/02 ' + clock, '2026-02-28T' + clock + '.075-05:00',
                 '12/Dec/2026:' + clock + ' +0800', clock[:5], clock + '+02:00'])


def sample(kind):
    level = pick(['INFO', 'WARN', 'DEBUG', 'ERROR', 'TRACE'])
    tag = f'[{level}]'
    when = stamp()
    clock = f'[{when}]'
    other = f'[{stamp()}]'
    message = pick(['ok', 'start', 'retry', 'done', 'reset', 'send', 'closed'])
    semi = pick([' ; ', ';', '; ', ' ;'])
    section = '[' + pick(['db', 'cache', 'queue', 'proxy', 'server', 'worker']) + ']'
    comment = pick(['# ', '; ']) + pick(['maintenance', 'debug mode', 'run 11', 'backup'])
    sep = pick(['=', ' = ', ':', ': ', ' '])
    pair = pick(['id', 'job', 'step', 'rc']) + sep + str(RNG.randrange(1, 99))
    state = pick(['status=', 'state=', 'result:']) + pick(['pending', 'sent', 'ready'])
    event = pick([clock + ' ' + message, tag + semi + when + ';' + message,
                  tag + ' ' + message + '; next', clock + semi + message,
                  f'[{level} {when}] ; {message}', f'{when} {level} {message}'])
    if kind == 'log':
        lines = pick([[event, other, tag + ' retry', state], [tag + semi + message, other, pair],
                      [event, tag + semi + stamp() + ';done', '[OK];' + stamp() + ';stop', state],
                      [event, tag + ' ; wait', other, pair, 'next=' + stamp()],
                      [clock + semi + message, tag, other + ' retry', state],
                      [tag + semi + message, pair, other], [event, pair, state, other],
                      [event, other + ' id=31', tag + ' stop']])
    elif kind == 'ini':
        header = section + pick(['', '', semi + 'configuration', ' ; active profile'])
        lines = [header, 'port' + sep + str(RNG.randrange(1024, 65535)),
                 'timeout' + pick(['=', ' = ', ': ', ' ']) + str(RNG.randrange(10, 1000))]
        if RNG.random() < 0.55:
            lines.extend(['[schedule]', 'begin=' + when])
    else:
        lines = pick([[event, section, pair, state, other], [tag + semi + message, pair, section],
                      [event, tag, section, pair], [clock + semi + message, pair, state, tag],
                      [section, pair, event, other, state], [event, pair, state, 'retry=' + stamp()],
                      [event, other, section, pair, state], [section + semi + 'note', event, pair],
                      [pair, event, tag, state, other], [event, pair, 'DISCONNECT', state, section],
                      [tag + semi + message, other, section, pair, state]])
    if RNG.random() < 0.37:
        lines.insert(RNG.randrange(len(lines) + 1), comment)
    if RNG.random() < 0.38:
        lines.insert(RNG.randrange(len(lines) + 1), '')
    nonempty = [line for line in lines if line]
    if any(line in value for pos, line in enumerate(nonempty)
           for idx, value in enumerate(nonempty) if idx != pos):
        return None
    return pick(['\n', '\n', '\r\n']).join(lines) + pick(['', '\n'])



def generate():
    seen = set()
    for kind in KINDS:
        for seq, suffix in enumerate(RNG.sample(EXTENSIONS * 16, 112)):
            while True:
                text = sample(kind)
                if text and tuple(text.splitlines()) not in seen:
                    break
            seen.add(tuple(text.splitlines()))
            yield {"name": f"{kind}-{seq:03}{suffix}", "text": text}


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--output", required=True, type=Path)
    args.add_argument("--base-results", type=Path)
    args.add_argument("--head-results", type=Path)
    opts = args.parse_args()
    if bool(opts.base_results) != bool(opts.head_results):
        args.error("历史两头的探针记录需成对给出")
    if opts.base_results:
        labels = loss_labels(opts.base_results, opts.head_results)
    else:
        fixture = Path(__file__).with_name("inputs.jsonl")
        labels = {row["name"]: (row["lost_at_base"], row["lost_at_both"]) for row in
                  map(json.loads, fixture.read_text(encoding="utf-8").splitlines())}
    rows = list(generate())
    assert len(rows) == len(labels) == 336
    assert sum(base for base, _ in labels.values()) == 111
    assert sum(both for _, both in labels.values()) == 106
    with opts.output.open("w", encoding="utf-8", newline="\n") as out:
        for row in rows:
            row["lost_at_base"], row["lost_at_both"] = labels[row["name"]]
            print(json.dumps(row, ensure_ascii=False, separators=(",", ":")), file=out)


if __name__ == "__main__":
    main()
