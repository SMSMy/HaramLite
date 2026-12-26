# م٢/و٢ — أداة الخطّ وحدها (بلا استخراج): تقليم GSUB ثم subset.
#
# **لماذا التقليم أولاً**: إغلاق الsubset عبر ligatures يجلب **كل** الأيقونات
# (كل الأحرف محفوظة لِأسمائنا فتُستوفى مكوّنات كل ligature) — قِيس: 975KB
# من 1.13MB بلا تقليم. التقليم يحذف مدخلات ligature التي لا تُ spelling
# أسماءنا، فيسحب الsubset عيناً أيقوناتنا وحدها (قِيس: 12KB).
#
# الاستعمال: python scripts/icons-subset-font.py <source.woff2> <out.woff2> <icon1> <icon2> ...
from __future__ import annotations

import os
import sys

from fontTools import subset  # type: ignore[import-untyped]
from fontTools.ttLib import TTFont  # type: ignore[import-untyped]


def main() -> int:
    if len(sys.argv) < 4:
        print("الاستعمال: python scripts/icons-subset-font.py <source> <out> <icon...>", file=sys.stderr)
        return 2
    src, out = sys.argv[1], sys.argv[2]
    icons = set(sys.argv[3:])
    if not os.path.isfile(src):
        print(f"الخطّ الأصلي غائب: {src}", file=sys.stderr)
        return 2

    f = TTFont(src)
    cmap = f.getBestCmap()
    rev = {g: chr(cp) for cp, g in cmap.items()}

    pruned = 0
    gsub = f["GSUB"].table
    for lookup in gsub.LookupList.Lookup:
        for st in lookup.SubTable:
            # ExtensionSubst يغلّف الجدول الحقيقي (الخاصية ExtSubTable).
            inner = getattr(st, "ExtSubTable", st)
            ligs = getattr(inner, "ligatures", None)
            if not ligs:
                continue
            for first, entries in list(ligs.items()):
                c0 = rev.get(first)
                if c0 is None:
                    continue
                keep = []
                for lig in entries:
                    seq = c0 + "".join(rev.get(g, "?") for g in lig.Component)
                    if seq in icons:
                        keep.append(lig)
                    else:
                        pruned += 1
                if keep:
                    ligs[first] = keep
                else:
                    del ligs[first]
            if not ligs:
                inner.ligatures = {}
    print(f"ligature entries pruned: {pruned}")

    opts = subset.Options()
    opts.layout_features = ["*"]
    opts.flavor = "woff2"
    ss = subset.Subsetter(options=opts)
    ss.populate(text=" ".join(sorted(icons)))
    ss.subset(f)
    f.save(out)
    print(f"subset bytes: {os.path.getsize(out)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
