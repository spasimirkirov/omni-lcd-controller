# PawnIO modules

`AMDFamily17.bin` and `IntelMSR.bin` are unmodified, signed files from
[PawnIO.Modules 0.2.12](https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12),
which also has their source code (`AMDFamily17.p`, `IntelMSR.p`). They are licensed under
the GNU LGPL 2.1, see `COPYING`. The PawnIO driver only accepts modules with the signature
of its author.

The driver itself is not in this repository. `scripts/package.sh` downloads the official
installer, compares its checksum, and puts it into the optional
*CPU temperature* installer.
