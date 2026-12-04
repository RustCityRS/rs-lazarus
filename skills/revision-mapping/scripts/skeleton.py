"""Write WORK/skel-<rev>.tsv with `lazarus init-mapping`: every class, field and method under its
Fernflower default name, plus the applet parameters the client reads (with the jav_config.ws
beside the jar, if any). Useful to see how much a revision has, and as the start of a new mapping.

usage: python skeleton.py REV [REV ...]
"""
import subprocess
import sys
from collections import Counter

from common import WORK, client_dir, lazarus_exe, read_rows

for rev in sys.argv[1:]:
    out = WORK / f"skel-{rev}.tsv"
    subprocess.run([str(lazarus_exe()), "init-mapping", str(client_dir(rev) / "client.jar"), "-o", str(out)],
                   check=True, stdout=subprocess.DEVNULL)
    print(rev, dict(Counter(r[0] for r in read_rows(out))))
