//! Auto 工作台面板的共享零件：错误 / 空态 / 状态标签 / 文本化 / 节拍卡解析。
//!
//! 这一层只做**展示口径**，不定义任何业务阈值 —— 判据一律以服务端返回为准
//! （与 React 版 health 面板同一原则：前端另写阈值会造出第二套真相）。

use leptos::prelude::*;

use crate::components::ErrorBanner;
use crate::services::ApiError;

/// 插件宿主（Bun sidecar）未启动时，反代返回 503 `SERVICE_UNAVAILABLE`。
pub fn is_unavailable(err: &ApiError) -> bool {
    err.status == 503
}

/// 统一的错误视图：503 给「AI 写作服务未启动」，其余保留后端原文。
pub fn error_view(err: ApiError) -> AnyView {
    if is_unavailable(&err) {
        return view! {
            <div class="rounded-xl border border-dashed border-border px-6 py-10 text-center">
                <div class="text-base font-medium text-foreground">"AI 写作服务未启动"</div>
                <p class="mt-2 text-sm text-muted-foreground">
                    "插件宿主（Bun sidecar）未运行，AI 写作相关接口不可用。"
                </p>
                <p class="mt-1 text-xs text-muted-foreground">
                    "启动服务后点「刷新」重试；正文阅读等非插件接口不受影响。"
                </p>
            </div>
        }
        .into_any();
    }
    view! { <ErrorBanner error=err/> }.into_any()
}

/// 面板标题栏：名称 + 说明 + 刷新。
///
/// 刷新用「递增计数器」而不是回调：各面板的数据资源把它作为响应式依赖，
/// 点一下按钮即触发重新取数（`RwSignal` 可跨线程安全地进 props）。
#[component]
pub fn PanelHeader(
    #[prop(into)] title: String,
    #[prop(into)] hint: String,
    /// 正在加载（资源尚未就绪）。
    loading: Signal<bool>,
    tick: RwSignal<u32>,
) -> impl IntoView {
    view! {
        <div class="flex shrink-0 items-center gap-2 border-b border-border/60 px-4 py-2.5">
            <span class="shrink-0 whitespace-nowrap text-sm font-semibold tracking-tight text-foreground">{title}</span>
            <span class="min-w-0 truncate text-[11px] text-muted-foreground">{hint}</span>
            <button
                type="button"
                class="ml-auto shrink-0 rounded px-2 py-0.5 text-[11px] text-muted-foreground hover:bg-muted"
                on:click=move |_| tick.update(|n| *n += 1)
            >
                {move || if loading.get() { "刷新中…" } else { "刷新" }}
            </button>
        </div>
    }
}

/// 流水线阶段状态 → 中文。
pub fn stage_status_label(status: &str) -> &'static str {
    match status {
        "idle" => "未开始",
        "running" => "进行中",
        "awaiting_user" => "等待确认",
        "approved" => "已定稿",
        "failed" => "失败",
        other => {
            // 后端若新增状态，原样显示（返回 'static 受限，这里退化为「未知」）。
            let _ = other;
            "未知"
        }
    }
}

/// 阶段状态徽标的配色（水墨灰阶，不靠色相表达语义）。
pub fn stage_status_class(status: &str) -> &'static str {
    match status {
        "approved" => "bg-foreground text-background",
        "running" => "bg-primary text-primary-foreground",
        "awaiting_user" => "border border-primary/60 text-primary",
        "failed" => "border border-destructive/60 text-destructive",
        _ => "bg-muted text-muted-foreground",
    }
}

/// 闸门决策动作 → 中文。
pub fn decision_action_label(action: &str) -> &'static str {
    match action {
        "approve" => "通过",
        "revise" => "打回",
        "reject" => "退回",
        _ => "决策",
    }
}

/// 记忆审计动作 → 中文（与后端 `memorySession.ts` 的 ACTION_LABEL 同一份口径）。
pub fn audit_action_label(action: &str) -> &'static str {
    match action {
        "assemble" => "装配",
        "read_l1" => "读全局",
        "deny_l1" => "被拒",
        "write_l2" => "写私记",
        "ingest" => "沉淀",
        "conflict" => "冲突",
        _ => "审计",
    }
}

/// 审计原因 → 中文。
pub fn audit_reason_label(reason: &str) -> &'static str {
    match reason {
        "discuss-context" => "讨论装配",
        "continuity-check" => "核对出处",
        "assemble-before-write" => "落笔前装配",
        "gate-review" => "门禁复核",
        "recall-by-need" => "按需回读",
        "ingest" => "沉淀",
        _ => "其它",
    }
}

/// 角色 id → 中文名（面板里只做兜底；服务端能给的以服务端为准）。
pub fn agent_label(agent_id: &str) -> &'static str {
    match agent_id {
        "plot-designer" => "剧情设计师",
        "character-designer" => "角色设计师",
        "continuity-keeper" => "设定管家",
        "convener" => "定稿官",
        "writer" => "写作官",
        "reviewer" => "意图复核",
        "proofreader" => "校对门",
        "orchestrator" => "编排层",
        _ => "智能体",
    }
}

/// 千分位数字。
pub fn fmt_num(value: i64) -> String {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if negative {
        format!("-{out}")
    } else {
        out
    }
}

/// 毫秒时间戳 → 本地时间。`0` 视为无值。
pub fn fmt_time(ms: i64) -> String {
    if ms <= 0 {
        return "—".to_string();
    }
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64));
    date.to_locale_string("zh-CN", &wasm_bindgen::JsValue::UNDEFINED)
        .into()
}

/// 0–1 的占比 → 百分比整数（`0.153` → `15%`），用于门槛描述。
pub fn fmt_pct_int(ratio: f64) -> String {
    format!("{}%", (ratio * 100.0).round() as i64)
}

/// 0–1 的占比 → 百分比两位小数（`0.1497` → `14.97%`）。
///
/// ★ 用两位而不是一位：`14.97%` 若只留一位会显示成 `15.0%`，
///   与「低于 15%」的判定自相矛盾（React 版实测踩过）。
pub fn fmt_pct(ratio: f64) -> String {
    format!("{:.2}%", ratio * 100.0)
}

/// HTML 正文 → 纯文本。
///
/// ★ 优先纯文本而不是 `inner_html`：正文来自模型产出，直接注入 DOM 会把
///   任意标签/脚本带进页面（XSS）。这里只做「块级标签换行 + 去标签 + 解码常见实体」，
///   足够阅读且没有执行面。正文里的空行由 `whitespace-pre-wrap` 保留。
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for ch in html.chars() {
        if in_tag {
            if ch == '>' {
                in_tag = false;
                // 取标签名：去掉开头的 `/`、结尾的 `/`，以及属性部分（`p class="x"`）。
                let name = tag
                    .trim()
                    .trim_start_matches('/')
                    .trim_end_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let block = matches!(
                    name.as_str(),
                    "p" | "div" | "br" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                        | "blockquote" | "section" | "tr"
                );
                if block && !out.ends_with('\n') {
                    out.push('\n');
                }
                tag.clear();
            } else {
                tag.push(ch);
            }
            continue;
        }
        if ch == '<' {
            in_tag = true;
            tag.clear();
            continue;
        }
        out.push(ch);
    }
    // 常见实体解码（只做单轮替换；`&amp;lt;` 这类双重编码保持原样，
    // 不在文本化层展开成真标签 —— 那等于把转义内容重新变成可注入的标记）。
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    // 折叠行尾空白，但保留空行。
    out.lines()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// 一张节拍卡（从《章节大纲与节拍卡》契约文本里抽出来的展示结构）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeatCardView {
    /// 章号（解析不出时为 0）。
    pub order: i64,
    /// 卡标题原文（如「第 3 章」）。
    pub title: String,
    /// 本章功能。
    pub purpose: String,
    /// 逐拍文本（beat 行原文，已去掉前导符号）。
    pub beats: Vec<String>,
    /// 章末钩子。
    pub hook: String,
    /// 未识别的原文行（保留内容，绝不丢）。
    pub extra: Vec<String>,
}

/// 行首是否是节拍卡标题，返回章号。
///
/// 与后端 `beats.ts` 同口径：只认**行首**的「第N章」（允许前面有 markdown 记号），
/// 避免把裁决书正文里的「第 7 章」误当成卡头。
fn card_order(line: &str) -> Option<i64> {
    let trimmed = line.trim_start_matches([' ', '\t', '#', '*', '-']);
    let rest = trimmed.strip_prefix('第')?;
    let rest = rest.trim_start();
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let after = rest[digits.len()..].trim_start();
    let Some(tail) = after.strip_prefix('章') else {
        return None;
    };
    // 卡标题后必须是分隔符或行尾（`第3章｜本章功能：…`）。
    // 先剥掉模型常见的 markdown 收尾记号（`**` / `__` / `#`），再判断分隔符。
    let tail = tail.trim_start_matches(['*', '_', '#']).trim_start();
    if tail.is_empty() || tail.starts_with(['｜', '|', '：', ':', ' ']) {
        digits.parse::<i64>().ok()
    } else {
        None
    }
}

/// 取「键：值」里的值；键不存在返回空串。
fn field_value(line: &str, key: &str) -> String {
    let Some(pos) = line.find(key) else { return String::new() };
    let rest = &line[pos + key.len()..];
    let rest = rest.trim_start_matches(['：', ':', ' ', '｜', '|']);
    rest.split(['｜', '|']).next().unwrap_or("").trim().to_string()
}

/// 解析《章节大纲与节拍卡》契约文本。
///
/// 契约形态（见后端 `roles-phase.ts` 的 CONVENER_BEATS）：
/// ```text
/// 第25章｜本章功能：xxx
///   beat1 场景：A｜目标：B｜阻碍：C｜结果：D
///   章末钩子：xxx
/// ```
/// 解析不出任何卡时返回空 Vec，由调用方原样展示文本。
pub fn parse_beat_cards(text: &str) -> Vec<BeatCardView> {
    let mut cards: Vec<BeatCardView> = Vec::new();
    let mut current: Option<BeatCardView> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(order) = card_order(line) {
            if let Some(card) = current.take() {
                cards.push(card);
            }
            let mut card = BeatCardView {
                order,
                title: line.trim_start_matches(['#', '*', '-', ' ']).to_string(),
                ..Default::default()
            };
            let purpose = field_value(line, "本章功能");
            if purpose.is_empty() {
                card.purpose = field_value(line, "功能");
            } else {
                card.purpose = purpose;
            }
            current = Some(card);
            continue;
        }
        let Some(card) = current.as_mut() else { continue };
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("beat") || line.contains("beat") || line.contains("拍") {
            card.beats.push(line.trim_start_matches(['·', '•', '-', '—', '－']).to_string());
        } else if line.starts_with("章末钩子") || line.starts_with("钩子") {
            card.hook = field_value(line, "章末钩子");
            if card.hook.is_empty() {
                card.hook = field_value(line, "钩子");
            }
        } else if line.starts_with("本章功能") || line.starts_with("功能") {
            if card.purpose.is_empty() {
                card.purpose = field_value(line, "本章功能");
                if card.purpose.is_empty() {
                    card.purpose = field_value(line, "功能");
                }
            }
        } else {
            card.extra.push(line.to_string());
        }
    }
    if let Some(card) = current.take() {
        cards.push(card);
    }
    cards
}

/// 章节体检的「首要问题」（与后端 `primaryIssue` 同序：篇幅硬门 → 重复 → 对话形态）。
pub fn primary_issue(row: &super::api::HealthRow) -> (&'static str, bool) {
    if row.length == "low" {
        ("篇幅偏短", true)
    } else if row.length == "high" {
        ("篇幅超长", true)
    } else if row.intra_dup_excessive || row.cross_dup_excessive {
        ("重复", true)
    } else if row.dialogue_low {
        ("对话过少", false)
    } else if row.dialogue_high {
        ("对话过多", false)
    } else if row.dialogue_fragmented {
        ("对话太碎", false)
    } else {
        ("合格", false)
    }
}
