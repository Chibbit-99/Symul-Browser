#!/usr/bin/python3 -I
"""Bundle the existing reviewed archive parser into an offline install.sh."""

import sys
from pathlib import Path

sources = Path(__file__).resolve().parent
verifier = (sources / "verify-linux-preview.py").read_text()
verifier, guard = verifier.rsplit('\nif __name__ == "__main__":', 1)
if guard.strip() != "main()":
    raise ValueError("Unexpected verifier entry point")
installer = (sources / "install-linux-user.py").read_text()
output = Path(sys.argv[1])
with output.open("x") as script:
    script.write("#!/bin/sh\nset -eu\numask 077\nexec /usr/bin/python3 -I - \"$@\" <<'SYMUL_INSTALL_PY'\n")
    script.write(verifier)
    script.write("\n" + installer + "\ninstall_main()\nSYMUL_INSTALL_PY\n")
output.chmod(0o755)
