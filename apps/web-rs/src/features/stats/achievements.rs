//! 成就徽章定义与判定。
//!
//! 对齐 React 版 `stats/AchievementBadge.tsx` 的 12 个徽章与
//! `hooks/useAchievements.ts` 的判定条件。差异：
//! - 图标用 emoji 代替 lucide 图标（本模块不引图标库）；
//! - 已解锁状态写 `novelmuse_achievements`（与 React 版同一个 localStorage 键），
//!   结构为 `[{ "id": "...", "unlockedAt": 1234567890 }]`，保证两边可互读。

use serde::{Deserialize, Serialize};

use crate::features::settings::storage::{storage_get, storage_set};

use super::models::{Chapter, Character, Foreshadow, OutlineNode, StatsSummary};

/// React 版使用的 localStorage 键。
pub const ACHIEVEMENTS_KEY: &str = "novelmuse_achievements";

/// 单条已解锁记录（与 React 版同构）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnlockedAchievement {
    pub id: String,
    #[serde(rename = "unlockedAt", default)]
    pub unlocked_at: i64,
}

/// 一个徽章定义。
#[derive(Debug, Clone, Copy)]
pub struct AchievementDef {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// emoji 图标（替代 lucide 图标）。
    pub icon: &'static str,
    /// 解锁后的圆形底色调（Tailwind class，取自 React 版 `bgColor`）。
    pub bg_class: &'static str,
}

/// 全部 12 个徽章，顺序与 React 版一致。
pub const ALL_ACHIEVEMENTS: &[AchievementDef] = &[
    AchievementDef {
        id: "first_chapter",
        title: "开篇之作",
        description: "完成第一个章节",
        icon: "📖",
        bg_class: "bg-blue-500/10",
    },
    AchievementDef {
        id: "ten_thousand_words",
        title: "初露锋芒",
        description: "累计写作达到 1 万字",
        icon: "✒️",
        bg_class: "bg-cyan-500/10",
    },
    AchievementDef {
        id: "fifty_thousand_words",
        title: "渐入佳境",
        description: "累计写作达到 5 万字",
        icon: "📈",
        bg_class: "bg-teal-500/10",
    },
    AchievementDef {
        id: "hundred_thousand_words",
        title: "大作已成",
        description: "累计写作达到 10 万字",
        icon: "⭐",
        bg_class: "bg-amber-500/10",
    },
    AchievementDef {
        id: "seven_day_streak",
        title: "一周坚持",
        description: "连续写作 7 天",
        icon: "🔥",
        bg_class: "bg-orange-500/10",
    },
    AchievementDef {
        id: "thirty_day_streak",
        title: "月度写手",
        description: "连续写作 30 天",
        icon: "🔥",
        bg_class: "bg-red-500/10",
    },
    AchievementDef {
        id: "all_chapters_outlined",
        title: "胸有成竹",
        description: "所有章节都已关联大纲节点",
        icon: "🎯",
        bg_class: "bg-emerald-500/10",
    },
    AchievementDef {
        id: "character_complete",
        title: "人物档案馆",
        description: "创建 5 个角色档案",
        icon: "🏅",
        bg_class: "bg-violet-500/10",
    },
    AchievementDef {
        id: "foreshadow_resolved",
        title: "伏笔大师",
        description: "回收了 3 个伏笔",
        icon: "🏅",
        bg_class: "bg-purple-500/10",
    },
    AchievementDef {
        id: "first_export",
        title: "初次导出",
        description: "首次导出项目",
        icon: "📖",
        bg_class: "bg-pink-500/10",
    },
    AchievementDef {
        id: "night_owl",
        title: "深夜写手",
        description: "在凌晨 0-4 点间完成写作",
        icon: "🕐",
        bg_class: "bg-indigo-500/10",
    },
    AchievementDef {
        id: "early_bird",
        title: "早起鸟",
        description: "在早上 5-7 点间完成写作",
        icon: "🕐",
        bg_class: "bg-yellow-500/10",
    },
];

/// 读取已解锁列表；损坏数据按空处理。
pub fn read_unlocked() -> Vec<UnlockedAchievement> {
    let Some(raw) = storage_get(ACHIEVEMENTS_KEY) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<UnlockedAchievement>>(&raw).unwrap_or_default()
}

fn write_unlocked(list: &[UnlockedAchievement]) {
    if let Ok(raw) = serde_json::to_string(list) {
        storage_set(ACHIEVEMENTS_KEY, &raw);
    }
}

/// 当前连续写作天数：按章节 `updatedAt`（有正文的章节）去重后的日期，
/// 从「今天或昨天」开始向前连续计数。与 React 版 `useAchievements` 同口径。
pub fn consecutive_days(chapters: &[Chapter]) -> i64 {
    if chapters.is_empty() {
        return 0;
    }
    let mut dates: Vec<String> = chapters
        .iter()
        .filter(|chapter| chapter.updated_at > 0)
        .filter_map(|chapter| iso_date(chapter.updated_at))
        .collect();
    dates.sort();
    dates.dedup();
    dates.reverse();
    let Some(start) = dates.first() else {
        return 0;
    };

    let today = String::from(js_sys::Date::new_0().to_iso_string());
    let yesterday = {
        let date = js_sys::Date::new_0();
        date.set_date(date.get_date() - 1);
        String::from(date.to_iso_string())
    };
    let today_str = iso_part(&today);
    let yesterday_str = iso_part(&yesterday);
    if start.as_str() != today_str && start.as_str() != yesterday_str {
        return 0;
    }

    // 从最近一天向前逐日比对；用 JS Date 做日期减一天，避免手写日历。
    let mut streak = 0i64;
    let mut cursor = parse_iso(start);
    for date in &dates {
        let Some(cursor_date) = cursor else { break };
        if iso_date_from_js(&cursor_date).as_deref() == Some(date.as_str()) {
            streak += 1;
            cursor_date.set_date(cursor_date.get_date() as u32 - 1);
            cursor = Some(cursor_date);
        } else {
            break;
        }
    }
    streak
}

fn iso_part(iso: &str) -> &str {
    iso.split('T').next().unwrap_or(iso)
}

fn iso_date(ms: i64) -> Option<String> {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64));
    Some(iso_part(&String::from(date.to_iso_string())).to_string())
}

fn parse_iso(date: &str) -> Option<js_sys::Date> {
    // `YYYY-MM-DD` → 本地零点的 Date。
    let mut parts = date.split('-');
    let year: u32 = parts.next()?.parse().ok()?;
    let month: i32 = parts.next()?.parse().ok()?;
    let day: i32 = parts.next()?.parse().ok()?;
    Some(js_sys::Date::new_with_year_month_day(year, month - 1, day))
}

fn iso_date_from_js(date: &js_sys::Date) -> Option<String> {
    Some(iso_part(&String::from(date.to_iso_string())).to_string())
}

/// 依据当前数据判定哪些徽章应解锁，并把新解锁项写回 localStorage。
///
/// 返回**本次新解锁**的徽章 id（用于提示）。与 React 版一致，只增不减。
pub fn check_and_unlock(
    summary: &StatsSummary,
    chapters: &[Chapter],
    characters: &[Character],
    nodes: &[OutlineNode],
    foreshadows: &[Foreshadow],
) -> Vec<&'static str> {
    let mut unlocked = read_unlocked();
    let has = |id: &str| unlocked.iter().any(|item| item.id == id);

    let total_words = summary.total_words;
    let streak = consecutive_days(chapters);
    let completed_chapters = chapters.iter().filter(|chapter| chapter.word_count > 0).count();
    let resolved = foreshadows
        .iter()
        .filter(|item| item.status == "payed_off")
        .count();

    let all_outlined = !chapters.is_empty()
        && !nodes.is_empty()
        && {
            let linked: std::collections::HashSet<&str> = nodes
                .iter()
                .flat_map(|node| node.linked_chapter_ids.iter().map(String::as_str))
                .collect();
            chapters.iter().all(|chapter| linked.contains(chapter.id.as_str()))
        };

    let mut newly: Vec<&'static str> = Vec::new();
    let mut consider = |id: &'static str, condition: bool| {
        if condition && !has(id) {
            newly.push(id);
        }
    };
    consider("first_chapter", completed_chapters >= 1);
    consider("ten_thousand_words", total_words >= 10_000);
    consider("fifty_thousand_words", total_words >= 50_000);
    consider("hundred_thousand_words", total_words >= 100_000);
    consider("seven_day_streak", streak >= 7);
    consider("thirty_day_streak", streak >= 30);
    consider("character_complete", characters.len() >= 5);
    consider("foreshadow_resolved", resolved >= 3);
    consider("all_chapters_outlined", all_outlined);

    if !newly.is_empty() {
        let now = js_sys::Date::now() as i64;
        for id in &newly {
            unlocked.push(UnlockedAchievement {
                id: (*id).to_string(),
                unlocked_at: now,
            });
        }
        write_unlocked(&unlocked);
    }
    newly
}
