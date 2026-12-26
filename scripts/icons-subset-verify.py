# م٢/و٢ — التحقق الحقيقي: كل اسم أيقونة يُحَلّ في GSUB الـsubset نفسه،
# وglyph الناتج له Outline غير فارغ — فلا بيانٌ كاذب على خطٍّ فاسد.
#
# الاستعمال: python scripts/icons-subset-verify.py <subset.woff2> <icon...>
from __future__ import annotations

import sys

from fontTools.ttLib import TTFont  # type: ignore[import-untyped]


def main() -> int:
    if len(sys.argv) < 3:
        print("الاستعمال: python scripts/icons-subset-verify.py <subset> <icon...>", file=sys.stderr)
        return 2
    path, icons = sys.argv[1], sys.argv[2:]
    f = TTFont(path)
    cmap = f.getBestCmap()
    rev = {g: chr(cp) for cp, g in cmap.items()}
    found: dict[str, str] = {}
    for lookup in f["GSUB"].table.LookupList.Lookup:
        for st in lookup.SubTable:
            ext = getattr(st, "ExtSubTable", st)
            ligs = getattr(ext, "ligatures", None)
            if not ligs:
                continue
            for first, entries in ligs.items():
                c0 = rev.get(first, "?")
                for lig in entries:
                    seq = c0 + "".join(rev.get(g, "?") for g in lig.Component)
                    found[seq] = lig.LigGlyph

    glyf = f.get("glyf")
    missing = []
    empty = []
    for name in icons:
        if name not in found:
            missing.append(name)
            continue
        if glyf is not None:
            gl = glyf[found[name]]
            comps = getattr(gl, "components", None)
            if gl.numberOfContours == 0 and not comps or comps is not None and len(comps) == 0:
                empty.append(name)
    if missing:
        print(" ".join(missing))
        return 1
    if empty:
        print("EMPTY-OUTLINE " + " ".join(empty))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
