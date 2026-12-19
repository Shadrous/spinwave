#!/bin/sh
# Rebuild the .qsb files next to their GLSL sources (needs Qt Shader Tools'
# qsb on PATH). The .qsb outputs are committed, so builds don't need qsb.
set -e
cd "$(dirname "$0")/.."
for src in qml/shaders/*.frag; do
    qsb --glsl "100es,120,150" --hlsl 50 --msl 12 -o "$src.qsb" "$src"
done
