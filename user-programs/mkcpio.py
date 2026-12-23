# Writes a newc cpio archive: mkcpio.py out.cpio name=path ... (name/ for a directory).
import sys

out = open(sys.argv[1], "wb")
ino = 1


def ent(name, data, mode):
    global ino
    nb = name.encode() + b"\0"
    hdr = b"070701" + b"".join(
        b"%08X" % v for v in (ino, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(nb), 0)
    )
    ino += 1
    out.write(hdr + nb)
    out.write(b"\0" * ((4 - (110 + len(nb)) % 4) % 4))
    out.write(data)
    out.write(b"\0" * ((4 - len(data) % 4) % 4))


for a in sys.argv[2:]:
    name, path = a.split("=", 1)
    if name.endswith("/"):
        ent(name.rstrip("/"), b"", 0o40755)
        continue
    ent(name, open(path, "rb").read(), 0o100755)
ent("TRAILER!!!", b"", 0)
