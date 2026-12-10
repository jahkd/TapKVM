# xterm.js (third-party, MIT)

Terminal emulator for the admin web terminal (DECISIONS.md D66). Unmodified
files from the npm registry, checked against the registry's integrity hashes:

| File | Package | Version | npm integrity |
|---|---|---|---|
| `xterm.js`, `xterm.css`, `LICENSE` | `@xterm/xterm` | 6.0.0 | `sha512-TQwDdQGtwwDt+2cgKDLn0IRaSxYu1tSUjgKarSDkUM0ZNiSRXFpjxEsvc/Zgc5kq5omJ+V0a8/kIM2WD3sMOYg==` |
| `addon-fit.js` | `@xterm/addon-fit` | 0.11.0 | `sha512-jYcgT6xtVYhnhgxh3QgYDnnNMYTcf8ElbxxFzX0IZo+vabQqSPAjC3c1wJrKB5E19VwQei89QCiZZP86DCPF7g==` |

Update: download the new `.tgz` from `https://registry.npmjs.org/@xterm/xterm/-/xterm-<v>.tgz`,
compare `sha512-$(openssl dgst -sha512 -binary <file> | base64 -w0)` with the
`dist.integrity` from `https://registry.npmjs.org/@xterm/xterm/<v>`, copy the
files above, update this table.
