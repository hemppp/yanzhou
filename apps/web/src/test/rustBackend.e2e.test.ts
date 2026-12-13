// 前端数据层 → Rust 后端联调（无 DOM 交互，但走真实的前端 API 客户端与 service）。
//
// 默认跳过；设置 RUST_E2E_BASE_URL 指向运行中的后端后执行：
//   VITE_API_BASE_URL=http://127.0.0.1:3830/api \
//   RUST_E2E_BASE_URL=http://127.0.0.1:3830 \
//   pnpm --filter @novel/web exec vitest run src/test/rustBackend.e2e.test.ts
//
// 它验证的是 UI 实际使用的 `@novel-plugins/data-core` 服务层，而不是直接 curl：
// 请求头（X-Project-Id）、`{data}` 解包、错误包装都与浏览器里一致。

import { beforeAll, describe, expect, it } from 'vitest';
import { registerProjectIdGetter } from '@novel-plugins/data-core/api/apiClient';
import {
  deleteChapter,
  deleteCharacter,
  listTrashedChapters,
  loadChapters,
  loadCharacters,
  loadProjects,
  restoreChapter,
  saveChapter,
  saveCharacter,
  saveProject,
  updateChapter,
  updateCharacter,
  updateProject,
} from '@novel-plugins/data-core/data/databaseService';

const BASE = process.env.RUST_E2E_BASE_URL;
const suite = BASE ? describe : describe.skip;

suite('前端数据层 → Rust 后端', () => {
  let projectId = '';

  beforeAll(() => {
    // 浏览器里由项目 store 注册；这里直接注入当前项目，模拟 UI 的项目作用域。
    registerProjectIdGetter(() => projectId);
  });

  it('项目与章节 CRUD、回收站还原全部经前端服务层完成', async () => {
    const now = Date.now();
    const project = await saveProject({
      id: `e2e-${now}`,
      userId: 'local-user',
      name: '端到端联调',
      currentWordCount: 0,
      createdAt: now,
      updatedAt: now,
    });
    expect(project).not.toBeNull();
    projectId = project!.id;
    expect(project!.name).toBe('端到端联调');

    const projects = await loadProjects();
    expect(projects.some((item) => item.id === projectId)).toBe(true);

    await updateProject(projectId, { name: '端到端联调（改名）' });
    const renamed = (await loadProjects()).find((item) => item.id === projectId);
    expect(renamed?.name).toBe('端到端联调（改名）');

    const chapter = await saveChapter({
      id: `chapter-${now}`,
      projectId,
      title: '第一章',
      content: '<p>你好</p>',
      order: 0,
      wordCount: 2,
      status: 'draft',
      createdAt: now,
      updatedAt: now,
      // 前端类型没有 storyTime；这里刻意多传一个未知字段，验证后端与 TS 一样忽略它。
      storyTime: '1999',
    } as unknown as Parameters<typeof saveChapter>[0]);
    expect(chapter).not.toBeNull();
    expect(chapter!.order).toBe(1);
    expect((chapter as unknown as Record<string, unknown>).storyTime).toBeUndefined();

    const chapters = await loadChapters(projectId);
    expect(chapters).toHaveLength(1);
    expect(chapters[0]!.title).toBe('第一章');
    expect((chapters[0] as unknown as Record<string, unknown>).storyTime).toBeNull();

    // 后端在章节增删改后应同步主库项目总字数（书架字数）。
    expect((await loadProjects()).find((item) => item.id === projectId)?.currentWordCount).toBe(2);

    await updateChapter(chapter!.id, { title: '第一章（修订）' });
    const updated = (await loadChapters(projectId))[0]!;
    expect(updated.title).toBe('第一章（修订）');

    await deleteChapter(chapter!.id);
    expect(await loadChapters(projectId)).toHaveLength(0);
    expect((await listTrashedChapters(projectId)).map((item) => item.id)).toContain(
      chapter!.id,
    );
    expect((await loadProjects()).find((item) => item.id === projectId)?.currentWordCount).toBe(0);

    const restored = await restoreChapter(chapter!.id);
    expect(restored?.id).toBe(chapter!.id);
    expect((await loadChapters(projectId)).map((item) => item.id)).toContain(chapter!.id);
    expect((await loadProjects()).find((item) => item.id === projectId)?.currentWordCount).toBe(2);

    // 通用实体服务（character）同样走前端 ApiClient + X-Project-Id。
    const character = await saveCharacter({
      id: `char-${now}`,
      projectId,
      name: '林砚',
      aliases: ['阿砚'],
      states: [],
      relations: [],
      chapters: [1],
      tags: [],
      createdAt: now,
      updatedAt: now,
    });
    expect(character).not.toBeNull();
    expect((await loadCharacters(projectId)).map((item) => item.id)).toContain(character!.id);

    await updateCharacter(character!.id, { name: '林砚（改名）' });
    const renamedCharacter = (await loadCharacters(projectId)).find(
      (item) => item.id === character!.id,
    );
    expect(renamedCharacter?.name).toBe('林砚（改名）');

    await deleteCharacter(character!.id);
    expect((await loadCharacters(projectId)).map((item) => item.id)).not.toContain(
      character!.id,
    );
  });
});
