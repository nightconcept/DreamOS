# xterm.js

Vendored unchanged from the npm packages. No bundler: the `.mjs` files load as
they are. Each package keeps its license next to it.

| File | Package | Version | License file |
|---|---|---|---|
| `xterm.mjs`, `xterm.css` | `@xterm/xterm` | 6.0.0 | `LICENSE` |
| `addon-fit.mjs` | `@xterm/addon-fit` | 0.11.0 | `LICENSE-addon-fit` |
| `addon-unicode11.mjs` | `@xterm/addon-unicode11` | 0.9.0 | `LICENSE-addon-unicode11` |
| `addon-web-links.mjs` | `@xterm/addon-web-links` | 0.12.0 | `LICENSE-addon-web-links` |
| `addon-webgl.mjs` | `@xterm/addon-webgl` | 0.19.0 | `LICENSE-addon-webgl` |

Source: `npm pack <package>@<version>`, then the `lib/*.mjs` file (and `css/xterm.css`).

`xterm.css` has hard-coded colors (`#000`, `#FFF`). Do not edit it. `web/style.css`
overrides each one with a semantic token, and a browser test fails if a new
vendored version adds a color rule that is not overridden.
