"""Regenerate the bundled Material Symbols subset from the upstream variable TTF.

Pass MaterialSymbolsRounded[FILL,GRAD,opsz,wght].ttf as the only argument.
Requires hb-shape and hb-subset (HarfBuzz).
"""
import json
from pathlib import Path
import re
import subprocess
import sys

root = Path(__file__).resolve().parent.parent
source = Path(sys.argv[1])
destination = root / "packaging/fonts/MaterialSymbolsRounded.ttf"


def shape(font, name):
    return json.loads(subprocess.check_output([
        "hb-shape", "--no-glyph-names", "--output-format=json", font, name,
    ]))


# Include quoted icon names in bindings, branches, and model entries. An
# upstream icon name shapes into a single ligature; other strings do not.
candidates = set()
for view in (root / "src/views").glob("*.rs"):
    candidates.update(re.findall(r'"([a-z][a-z0-9_]+)"', view.read_text(encoding="utf-8")))

symbols = {}
for name in sorted(candidates):
    glyphs = shape(source, name)
    if len(glyphs) == 1 and glyphs[0]["g"] != 0:
        symbols[name] = glyphs[0]["g"]

if not {"search", "play_arrow", "settings"}.issubset(symbols):
    raise RuntimeError("Input font is missing expected Material Symbols ligatures")

subprocess.run([
    "hb-subset", source,
    "--no-layout-closure",
    "--gids=" + ",".join(str(glyph) for glyph in sorted(set(symbols.values()))),
    "--text=" + "".join(sorted(set("".join(symbols)))),
    "--variations=GRAD=0,opsz=24,wght=400:500",
    "--output-file=" + str(destination),
], check=True)
for name in symbols:
    glyphs = shape(destination, name)
    if len(glyphs) != 1 or glyphs[0]["g"] == 0:
        raise RuntimeError(f"Subset is missing the {name} ligature")
print(f"Bundled {len(symbols)} ligatures in {destination.stat().st_size:,} bytes")
