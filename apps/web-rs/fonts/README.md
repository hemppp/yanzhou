# 毛笔标题字体

- `yz-brush.woff2` — **Ma Shan Zheng（马善政毛笔楷书）** 子集，约 16 KB，
  只包含落地页标题实际用到的汉字（挥笔方遒，书写壮阔篇章 / 砚舟 / 它替你做三件事 /
  开始写你的故事 / 沉浸式写作 / 知识图谱 / 伏笔与一致性）。
- 来源：<https://fonts.google.com/specimen/Ma+Shan+Zheng>
- 许可：SIL Open Font License 1.1（可随应用分发）。

需要新增标题文案时，用 Google Fonts 的 `text=` 参数重新生成子集，替换本文件即可：

```bash
curl -A "Mozilla/5.0 ... Chrome/131" --get https://fonts.googleapis.com/css2 \
  --data-urlencode "family=Ma Shan Zheng" \
  --data-urlencode "text=新的标题文案" \
  --data-urlencode "display=swap"
# 取响应里的 woff2 地址下载，保存为 yz-brush.woff2
```

`build.mjs` 会把本目录整体复制到 `dist/fonts/`，样式见
`styles/web-rs.css` 的 `@font-face`（`font-family: "YZ Brush"`）。
