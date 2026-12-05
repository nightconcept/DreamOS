# Fonts

The terminal font stack. Each font keeps its license next to it.

| Folder | Font | Version | License | Source |
|---|---|---|---|---|
| `JetBrainsMono/` | JetBrains Mono, variable, regular and italic | v2.304 | SIL OFL 1.1 (`OFL.txt`) | https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip |
| `SymbolsNerdFont/` | Symbols Nerd Font Mono | v3.5.1 | MIT (`LICENSE`) | https://github.com/ryanoasis/nerd-fonts/releases/download/v3.5.1/NerdFontsSymbolsOnly.zip |

The releases ship these fonts as TTF (`fonts/variable/JetBrainsMono[wght].ttf`,
`JetBrainsMono-Italic[wght].ttf` and `SymbolsNerdFontMono-Regular.ttf`). They
were converted to woff2 unchanged with fontTools 4.69.1 (`TTFont.flavor =
"woff2"`). The emoji font is the system one and is not shipped.

Symbols Nerd Font bundles glyphs from other icon sets (for example Codicons,
CC BY 4.0). Their licenses are listed in the nerd-fonts repository:
https://github.com/ryanoasis/nerd-fonts/blob/master/LICENSE
