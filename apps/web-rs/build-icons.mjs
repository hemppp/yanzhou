#!/usr/bin/env node
// 把 lucide-react 的图标数据抽成 Rust 源码（路径指令表）。
//
// 为什么不在运行时读 lucide：图标是**静态数据**，构建期抽出来编译进 WASM
// 比运行时动态 import 更小更快，也不需要 React。
//
// 用法：node apps/web-rs/build-icons.mjs
// 产物：apps/web-rs/src/components/icons.rs（生成文件，勿手改）
import fs from 'node:fs';
import path from 'node:path';

const here = import.meta.dirname;
const repoRoot = path.resolve(here, '..', '..');
const iconDir = path.join(repoRoot, 'node_modules', 'lucide-react', 'dist', 'esm', 'icons');

// 只抽壳层实际用到的图标（注册表面板的 icon 名 → lucide 文件名）。
const ICONS = [
  ['users', 'users'],
  ['map-pin', 'map_pin'],
  ['network', 'network'],
  ['clock', 'clock'],
  ['align-left', 'align_left'],
  ['sticky-note', 'sticky_note'],
  ['book-open', 'book_open'],
  ['bar-chart-3', 'bar_chart_3'],
  ['coins', 'coins'],
  ['lightbulb', 'lightbulb'],
  ['database', 'database'],
  ['download', 'download'],
  ['wand-2', 'wand_2'],
  ['workflow', 'workflow'],
  ['message-square', 'message_square'],
  ['messages-square', 'messages_square'],
  ['shield-check', 'shield_check'],
  ['activity', 'activity'],
  ['book-open-text', 'book_open_text'],
  ['pen-tool', 'pen_tool'],
  ['settings', 'settings'],
  ['arrow-left', 'arrow_left'],
  ['moon', 'moon'],
  ['sun', 'sun'],
  ['search', 'search'],
  ['plus', 'plus'],
  ['trash-2', 'trash_2'],
  ['x', 'x'],
  ['send', 'send'],
  ['map', 'map'],
  ['clipboard-list', 'clipboard_list'],
  ['zap', 'zap'],
  ['type', 'type'],
  ['sparkles', 'sparkles'],
  ['book-marked', 'book_marked'],
  ['calendar', 'calendar'],
  ['bookmark', 'bookmark'],
  ['highlighter', 'highlighter'],
  ['construction', 'construction'],
  ['wrench', 'wrench'],
  ['ellipsis', 'ellipsis'],
  ['github', 'github'],
  ['chevron-left', 'chevron_left'],
  ['chevron-right', 'chevron_right'],
  ['chevron-down', 'chevron_down'],
  ['compass', 'compass'],
  ['keyboard', 'keyboard'],
  ['plug', 'plug'],
  ['maximize-2', 'maximize_2'],
  ['minimize-2', 'minimize_2'],
  ['pen-line', 'pen_line'],
  ['trash-2', 'trash_2_dup'],
];

/** 跟随 `export { default } from './x.js'` 别名到真实文件。 */
function resolveAlias(file) {
  const source = fs.readFileSync(file, 'utf8');
  const match = source.match(/export\s*\{\s*default\s*\}\s*from\s*'\.\/([^']+)'/);
  if (!match) return { source, file };
  const next = path.join(path.dirname(file), match[1]);
  return resolveAlias(next);
}

/** 从 lucide 源文件里取出 [tag, attrs] 数组字面量。 */
function parseIcon(source) {
  const start = source.indexOf('createLucideIcon(');
  if (start < 0) throw new Error('找不到 createLucideIcon');
  const arrStart = source.indexOf('[', start);
  // 用括号配对找到数组结束位置。
  let depth = 0;
  let end = arrStart;
  for (let i = arrStart; i < source.length; i += 1) {
    const ch = source[i];
    if (ch === '[') depth += 1;
    else if (ch === ']') {
      depth -= 1;
      if (depth === 0) {
        end = i;
        break;
      }
    }
  }
  const literal = source.slice(arrStart, end + 1);
  // 源文件是合法 JS 字面量（含 key 字段），直接 eval 最省事且安全（本地可信文件）。
  // eslint-disable-next-line no-new-func
  return new Function(`return ${literal};`)();
}

const rustEscape = (s) => s.replace(/\\/g, '\\\\').replace(/"/g, '\\"');

const lines = [
  '//! 图标路径表（由 `apps/web-rs/build-icons.mjs` 从 lucide-react 生成，勿手改）。',
  '//!',
  '//! 每条 = (图标名, 子元素列表)；子元素是 `(标签, [(属性名, 值)])`。',
  '',
  'pub type IconPath = (&\'static str, &\'static [(&\'static str, &\'static str)]);',
  '',
  '/// 按 lucide 名（kebab-case）查图标路径。',
  'pub fn icon_paths(name: &str) -> Option<&\'static [IconPath]> {',
  '    ICONS.iter().find(|(key, _)| *key == name).map(|(_, paths)| *paths)',
  '}',
  '',
  'pub const ICONS: &[(&str, &[IconPath])] = &[',
];

for (const [file, rustName] of ICONS) {
  // 部分图标名是别名（bar-chart-3 → chart-column），跟随到真实定义。
  const { source } = resolveAlias(path.join(iconDir, `${file}.js`));
  const nodes = parseIcon(source);
  const entries = nodes
    .map(([tag, attrs]) => {
      const pairs = Object.entries(attrs)
        .filter(([key]) => key !== 'key')
        .map(([key, value]) => `("${rustEscape(key)}", "${rustEscape(String(value))}")`)
        .join(', ');
      return `            ("${tag}", &[${pairs}]),`;
    })
    .join('\n');
  lines.push(`    ("${file}", &[`);
  lines.push(entries);
  lines.push('    ]),');
  // rustName 保留给未来按 Rust 标识符引用；当前只用 kebab 名。
  void rustName;
}

lines.push('];');
lines.push('');

const out = path.join(here, 'src', 'components', 'icons.rs');
fs.writeFileSync(out, lines.join('\n'));
console.log(`[web-rs] icons.rs → ${out} (${ICONS.length} icons)`);
