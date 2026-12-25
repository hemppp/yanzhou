# Third-Party Notices

## Fanqie request signing

The 6.1.7 request-signing implementation in `src/signer.rs` and the protocol
constants in `src/signer_consts.rs` are a Rust port of the Apache-2.0 project
`ohbit/fanqie-dl`, which attributes its upstream implementation to
`Daniel4871695/-`.

- Upstream: https://github.com/ohbit/fanqie-dl
- Related attribution: https://github.com/Daniel4871695/-
- License: Apache License 2.0 (full text in `LICENSE-APACHE-2.0`)
- Upstream notice: see `NOTICE`

The Rust port changes the implementation language and API shape. It does not
change the observed signing protocol. The original notice is retained in this
directory.

## Fonts

The PUA-to-character mapping is generated data for the official Fanqie
`awesome-font` WOFF2 file. The font URL, SHA-256, reference-font details and
the offline generator are documented in `fonts/README.md`. The generated Rust
table contains no copied third-party mapping table.

The glyph comparison used by the offline generator may use Source Han Sans CN
and Noto Sans SC reference fonts. Those reference fonts are not included in
this crate and remain subject to their respective licenses (SIL Open Font
License 1.1 for Source Han Sans; Noto Sans SC under the SIL Open Font License
1.1).
