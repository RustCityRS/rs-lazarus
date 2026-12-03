"""Attribute each async method to the seed its first-reason chain ends at (from LAZARUS_ASYNC_REPORT)."""
import os, re, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import work_path
from collections import Counter
lines = open(work_path(sys.argv[1]), encoding='utf8').read().splitlines()
start = next(i for i, l in enumerate(lines) if l.startswith('all async methods with reasons'))
reason = {}
for l in lines[start + 1:]:
    m = re.match(r'^\s+(\S+)\s+<-\s+(.*)$', l)
    if not m:
        continue
    k, r = m.groups()
    reason[k] = None if r.strip() == 'seed' else (r.split('calls ', 1)[1].strip() if 'calls ' in r else r.strip())
seeds_kind = {}
for l in lines:
    m = re.match(r'^\s+(\S+\(.*?\)\S*)\s+\[(.*)\]$', l)
    if m:
        seeds_kind[m.group(1)] = m.group(2)
blame = Counter()
for k in reason:
    seen = set(); cur = k
    while reason.get(cur) is not None and cur not in seen:
        seen.add(cur); cur = reason[cur]
    blame[cur] += 1
for seed, n in blame.most_common(int(sys.argv[2]) if len(sys.argv) > 2 else 25):
    print(f'{n:5}  {seed}  [{seeds_kind.get(seed, "?")}]')
