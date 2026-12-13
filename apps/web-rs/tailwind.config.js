// Rust/WASM 前端的 Tailwind 配置：复用 apps/web 的主题与插件，
// 只把 content 换成 web-rs 的 Rust 模板（class 字符串直接写在 view! 宏里）。
//
// 生成：node apps/web-rs/build.mjs（内部调用 tailwindcss CLI，cwd = 仓库根）
// 产物：apps/web-rs/dist/assets/web-rs-tailwind.css
//
// 注意：
// 1. Tailwind v3 的 content glob 按 **CLI 的当前工作目录**解析。build.mjs 从仓库根
//    调用，因此这里写仓库根相对路径；换工作目录调用会扫不到模板。
// 2. 配置由 jiti 以 CJS 方式加载，不能用 `import.meta.dirname`。

import base from '../web/tailwind.config.js';

export default {
  ...base,
  content: [
    'apps/web-rs/index.html',
    'apps/web-rs/src/**/*.rs',
    'apps/web-rs/js/**/*.ts',
  ],
};
