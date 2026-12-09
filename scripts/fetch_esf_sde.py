#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only
"""Downloads EVEShip.fit's sde.dat for the fit simulator's known-value tests.

Picks the newest @eveshipfit/sde release with the major version the engine reads (the same one
crates/esi-engine/src/dogma_file.rs pins), checks the tarball against the registry's sha512
integrity value, and writes package/dist/sde.dat to the given path.

    python3 scripts/fetch_esf_sde.py /tmp/sde.dat
    SOVREL_ESF_SDE=/tmp/sde.dat cargo test -p core-api fitsim
"""

import base64
import hashlib
import io
import json
import sys
import tarfile
import urllib.request

REGISTRY = "https://registry.npmjs.org/@eveshipfit/sde"
MAJOR = 14
FILE = "package/dist/sde.dat"


def version_key(v):
    parts = v.split(".")
    if len(parts) != 3 or not all(p.isdigit() for p in parts):
        return None
    return tuple(int(p) for p in parts)


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: fetch_esf_sde.py OUTPUT_PATH")
    req = urllib.request.Request(REGISTRY, headers={"Accept": "application/vnd.npm.install-v1+json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        versions = json.load(r)["versions"]
    releases = [(version_key(v), v) for v in versions]
    releases = [(k, v) for k, v in releases if k and k[0] == MAJOR]
    if not releases:
        sys.exit(f"no @eveshipfit/sde release with major version {MAJOR}")
    version = max(releases)[1]
    dist = versions[version]["dist"]
    with urllib.request.urlopen(dist["tarball"], timeout=300) as r:
        tgz = r.read()
    expected = next(i for i in dist["integrity"].split() if i.startswith("sha512-"))[7:]
    if base64.b64decode(expected) != hashlib.sha512(tgz).digest():
        sys.exit("the tarball does not match the registry's sha512 integrity value")
    with tarfile.open(fileobj=io.BytesIO(tgz), mode="r:gz") as tar:
        data = tar.extractfile(FILE).read()
    with open(sys.argv[1], "wb") as out:
        out.write(data)
    print(f"@eveshipfit/sde {version}: {len(data)} bytes to {sys.argv[1]}")


if __name__ == "__main__":
    main()
