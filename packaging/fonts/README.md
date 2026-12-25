The bundled font is a subset of [Google Material Symbols Rounded](https://github.com/google/material-design-icons/blob/master/variablefont/MaterialSymbolsRounded%5BFILL%2CGRAD%2Copsz%2Cwght%5D.ttf), distributed under Apache 2.0. The subset retains Spinwave's icon ligatures, outline and fill variants, and weights 400 through 500 at optical size 24 and grade 0.

After adding an icon to `src/views/`, download the upstream variable TTF and run `python3 packaging/subset-icons.py /path/to/font.ttf` with HarfBuzz installed.
