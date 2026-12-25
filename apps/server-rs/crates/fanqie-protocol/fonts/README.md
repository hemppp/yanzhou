# Fanqie Font Mapping

`src/font_map.rs` is generated data, not a hand-maintained table.

## Official input

- URL: https://lf6-awef.bytetos.com/obj/awesome-font/c/dc027189e0ba4cd.woff2
- Fetched: 2026-12-24
- Size: 47,564 bytes
- SHA-256: `60e1f33d3513967fc0ef35cf2aafbfd062a3cbffb53cd405a8a60b2ab1834bd4`

The font was downloaded from the public Fanqie reader page and is not
distributed as a binary in this crate. Only the generated mapping is stored.

## Regeneration

The offline generator reads the WOFF2 cmap and resolves each mapped PUA glyph
against a reference font by glyph shape. It does not use a copied PUA map.

Reference and tool versions used for the checked-in table:

- Source Han Sans CN Normal:
  `https://github.com/adobe-fonts/source-han-sans/raw/release/SubsetOTF/CN/SourceHanSansCN-Normal.otf`
  (SHA-256 `9fc9ad5b64f086a2b342087865623923c216e346f879142a84df37c7ffd323c5`)
- fontkit: `3.1.1`
- raster size: `N=48`

Preparation:

```text
npm install fontkit
# Download the WOFF2 above and a Source Han Sans CN Normal OTF locally.
```

Run from `apps/server-rs/crates/fanqie-protocol`:

```text
node tools/gen_font_map.mjs \
  --font /path/to/dc027189e0ba4cd.woff2 \
  --reference /path/to/SourceHanSansCN-Normal.otf \
  --output src/font_map.rs
```

If `fontkit` is installed outside the current project, set
`FONTKIT_PATH` to its entry module path. A Noto Sans SC reference can be
added with `--noto /path/to/NotoSansSC-VF.ttf`; it is optional.

The generated table is sorted by PUA code point, contains 362 entries for the
recorded font revision, and is decoded at runtime with binary search. The
checked-in table resolves U+E442 as `士`; `N=48` is the smallest tested raster
that disambiguates `士` from `土`. A full regeneration with the inputs above
produced **byte-identical** output:

- `src/font_map.rs` SHA-256:
  `a8643faea7e20df832d4922af56a6d0855bede36351beac39a8ac4f375094481`
- entries: 362 / 362, diff = 0

The generator consumes only the official WOFF2 and the local reference font
listed above. It does not read any TypeScript mapping table or the legacy
`ai-api` font mapping; those files are not generation inputs.
