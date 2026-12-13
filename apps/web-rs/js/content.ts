// HTML 文本工具：与旧 React 版
// `apps/plugins/shared/data-core/src/editor/entityDetector.ts` 保持完全同口径。
//
// 字数必须沿用 `htmlToText(html).length`，不要改用 `editor.getText().length`
// 或 CharacterCount，否则与历史章节的 wordCount 不一致。

/** 将 HTML 章节内容转换为纯文本（保留段落换行，解码常见实体）。 */
export function htmlToText(html: string): string {
  if (!html) return '';
  const text = html
    .replace(/<br\s*\/?>/gi, '\n')
    .replace(/<\/p>/gi, '\n')
    .replace(/<\/div>/gi, '\n')
    .replace(/<\/li>/gi, '\n')
    .replace(/<[^>]+>/g, '')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&nbsp;/g, ' ')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&#(\d+);/g, (_, code) => String.fromCharCode(Number(code)));
  return text;
}

/** 判断内容是否不含任何 HTML 标签（即纯文本）。 */
export function isPlainText(content: string): boolean {
  return !/<\/?[a-zA-Z][^>]*>/.test(content);
}

function escapeHtml(text: string): string {
  return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

/** 纯文本 → 段落 HTML；`\n\n` 分段、单 `\n` 换行。 */
export function plainTextToHtml(text: string): string {
  if (!text) return '';
  const normalized = text.replace(/\r\n?/g, '\n');
  const paragraphs = normalized
    .split(/\n{2,}/)
    .map((p) => p.replace(/^\n+|\n+$/g, ''))
    .filter((p) => p !== '');
  if (paragraphs.length === 0) return '';
  return paragraphs
    .map((para) => `<p>${escapeHtml(para).replace(/\n/g, '<br>')}</p>`)
    .join('');
}

/** 注入编辑器前的安全转换：纯文本 → HTML；已是 HTML 原样返回。 */
export function ensureHtmlContent(content: string): string {
  if (!content) return '';
  return isPlainText(content) ? plainTextToHtml(content) : content;
}

/** 旧版字数口径：htmlToText(html).length。 */
export function htmlToTextLength(html: string): number {
  return htmlToText(html).length;
}
