"""Apply one batch of S3 UI messages to the flat locale JSON files, preserving untouched text."""
import json
import pathlib
import re
import sys

import os

root = pathlib.Path(os.environ["PHX_REPO"]) / "src" / "lib" / "i18n"
incoming = json.load(sys.stdin)
for loc, messages in incoming.items():
    p = root / f"{loc}.json"
    text = p.read_bytes().decode("utf-8")
    before = json.loads(text)
    for k, v in messages.items():
        old = before.get(k)
        if old is None:
            continue
        pat = re.compile(r'("' + re.escape(k) + r'"\s*:\s*)' + re.escape(json.dumps(old, ensure_ascii=False)))
        text, n = pat.subn(lambda m: m.group(1) + json.dumps(v, ensure_ascii=False), text)
        assert n == 1, (loc, k, n)
    pending = [(k, v) for k, v in messages.items() if k not in before]
    idx = text.rstrip().rfind("}")
    head, tail = text[:idx].rstrip(), text[idx:]
    block = ",\n".join(
        "  " + json.dumps(k, ensure_ascii=False) + ": " + json.dumps(v, ensure_ascii=False)
        for k, v in pending
    )
    text = head + ",\n" + block + "\n}\n"
    after = json.loads(text)
    assert set(after) == set(before) | {k for k, _ in pending}, loc
    p.write_bytes(text.encode("utf-8"))
    print(loc, len(before), "->", len(after), "added", len(pending))
