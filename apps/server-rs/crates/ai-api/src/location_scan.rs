use std::collections::HashMap;

use crate::location_filter::{
    check_non_place, compact_text, existing_entity_keys, location_key_from_normalized,
    normalize_location_name,
};

const MAX_LOCATIONS: usize = 20;
const MIN_NAME_CHARS: usize = 2;
const MAX_NAME_CHARS: usize = 8;
const DESCRIPTION_CHARS: usize = 60;

const LOCATION_SUFFIXES: &[&str] = &[
    "山脉", "草原", "医院", "市场", "广场", "客栈", "驿站", "码头", "洞府", "山", "峰", "岭",
    "崖", "洞", "河", "湖", "江", "海", "城", "镇", "村", "庄", "寨", "堡", "关", "店", "铺",
    "场", "站", "港", "湾", "岛", "洲", "原", "漠", "街", "路", "巷", "院", "园", "府", "宫",
    "殿", "阁", "楼", "塔", "庙", "寺", "观", "堂", "斋", "轩", "亭", "台", "桥", "校", "馆",
    "所", "厂", "坊", "潭", "溪", "涧", "泉", "井", "陵", "墓", "营", "郡", "州", "县", "市",
    "区", "宗", "派", "门", "驿",
];

const ACTION_WORDS: &[&str] = &[
    "来到", "走进", "走入", "进入", "回到", "返回", "前往", "赶往", "抵达", "到达", "离开",
    "通往", "通向", "靠近", "路过", "经过", "站在", "坐在", "停在", "越过", "穿过", "绕过",
    "沿着", "顺着", "折返", "继续", "提起", "收起", "拿着", "握着", "看到", "看见", "听见",
    "听到", "谈起", "说起", "解释", "随后", "然后", "先在", "先到", "推开", "打开", "关上",
    "走出", "放下", "拿起", "抬头", "低头", "转身", "回头", "起身", "伸手", "下山", "上山",
    "进城", "出城", "回家", "走向", "奔向", "驶向", "飞向", "爬上", "跳下", "走到", "赶来",
    "赶到", "走来", "跑去", "传到",
];

const PREDICATE_WORDS: &[&str] = &[
    "凝视", "注视", "凝望", "望着", "望向", "看着", "看向", "盯着", "瞪着", "瞥见", "瞥向",
    "瞧见", "瞄着", "打量", "端详", "观察", "扫视", "环视", "巡视", "张望", "观望", "回望",
    "仰望", "俯视", "俯瞰", "远眺", "眺望", "看见", "看到", "听到", "听见", "闻到", "嗅到",
    "察觉", "发现", "注意", "推开", "拉开", "打开", "关上", "锁上", "踹开", "踢开", "撞开",
    "砸开", "拿起", "放下", "提起", "收起", "拿出", "掏出", "拔出", "塞进", "放进", "扔到",
    "递给", "交给", "接过", "走进", "走入", "进入", "走出", "跑进", "跑出", "跳进", "跳出",
    "爬进", "爬出", "钻出", "钻进", "冲进", "冲出", "跨进", "迈进", "踏进", "闯进", "溜进",
    "潜进", "回到", "返回", "撤回", "退回", "来到", "赶到", "抵达", "到达", "前往", "赶往",
    "走向", "跑向", "奔向", "冲向", "扑向", "飞向", "驶向", "游向", "走到", "跑到", "跳到",
    "爬到", "飞到", "游到", "冲到", "停在", "站在", "坐在", "躺在", "趴在", "蹲在", "跪在",
    "靠在", "倚在", "躲在", "藏在", "待在", "留在", "住在", "守在", "跟在", "陪在", "穿过",
    "越过", "绕过", "翻过", "跨过", "走过", "跑过", "飞过", "飘过", "掠过", "经过", "路过",
    "沿着", "顺着", "面向", "面对", "背对", "朝向", "靠近", "接近", "远离", "躲开", "避开",
    "离开", "举起", "拿着", "握着", "提着", "抱着", "扛着", "背着", "牵着", "拉着", "端着",
    "捧着", "看去", "望去", "要去", "盯", "瞥", "瞧", "瞄", "看", "望", "听", "说", "想", "拿", "放",
    "推", "拉", "踹", "踢", "抓", "抱", "背", "骑", "撞", "敲", "拍", "摸", "擦", "洗", "烧",
    "杀", "砍", "刺", "射", "喊", "叫", "问", "答", "举", "提", "端", "捧", "牵", "扔", "捡",
    "搬", "转", "伸", "抬", "查", "指", "挡",
];

const LEFT_CONNECTOR_WORDS: &[&str] = &[
    "的", "了", "在", "到", "从", "往", "向", "和", "与", "是", "有", "把", "将", "给", "对",
    "跟", "为", "于", "等", "去",
];

const INVALID_INTERNAL_WORDS: &[&str] = &[
    "那个", "这个", "一座", "两条", "一条", "又从", "再从", "又到", "再到", "又往", "再往",
    "又向", "再向", "又去", "再去", "又回", "再回", "又说", "再说", "又在",
];

const ACTION_CHARACTERS: &str =
    "推踹钻踢抓跑跳走进出开关打拿放握看说笑哭站坐躺爬飞冲穿越绕转伸抬低查验指挡到来去回起落扔捡搬抱背骑撞敲拍摸擦洗烧杀砍刺射喊叫问答跃入奔驰跨翻闯踏踩登渡漂游传在从于向往往";

const COMPLEMENT_CHARACTERS: &str = "开关进出上下起来去到在过着住成了";

const GENERIC_SCAN_NAMES: &[&str] = &["房门", "站台"];

const GENERIC_OBJECT_SUFFIXES: &[&str] = &["山洞", "门口", "城门", "寨门"];

const LOCATIVE_CHARACTERS: &str = "在到从于向往";

const COMMON_SURNAMES: &str =
    "王李张刘陈杨黄赵吴周徐孙马朱胡郭何高林罗郑梁谢宋唐许韩冯邓曹彭曾肖田董袁潘于蒋蔡余杜叶程苏魏吕丁任沈姚卢姜崔钟谭陆汪范金石廖贾夏韦付方白邹孟熊秦邱江尹薛闫段雷侯龙史陶黎贺顾毛郝龚邵万钱严覃武戴莫孔向汤";

const COMPOUND_SURNAMES: &[&str] = &[
    "欧阳", "司马", "上官", "诸葛", "东方", "皇甫", "尉迟", "公孙", "慕容", "长孙", "宇文",
    "司徒", "司空", "夏侯", "令狐", "轩辕", "端木", "独孤", "南宫", "西门",
];

const SUBJECT_WORDS: &[&str] = &[
    "小少年", "中年人", "年轻人", "黑衣人", "白衣人", "灰衣人", "少年们", "他们", "她们",
    "我们", "你们", "众人", "两人", "三人", "几人", "大家", "有人", "少年", "少女", "男子",
    "女子", "男人", "女人", "老人", "老者", "老头", "老太", "青年", "孩童", "孩子", "姑娘",
    "汉子", "壮汉", "大汉", "那人", "此人", "来人", "他", "她", "它", "我", "你",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocationCandidate {
    pub(crate) name: String,
    pub(crate) description: String,
}

#[derive(Clone)]
struct Candidate {
    name: String,
    first_start: usize,
    first_end: usize,
}

enum SubjectSpanResolution {
    Unmatched,
    Place(usize, usize),
    Reject,
}

pub(crate) fn scan_locations(
    chapter_content: &str,
    existing_entities: Option<&str>,
) -> Vec<LocationCandidate> {
    if chapter_content.trim().is_empty() {
        return Vec::new();
    }

    let blocked_keys = existing_entity_keys(existing_entities);
    let compact_chapter = compact_text(chapter_content);
    let char_positions: Vec<usize> = chapter_content
        .char_indices()
        .map(|(index, _)| index)
        .collect();
    let mut by_key: HashMap<String, Candidate> = HashMap::new();

    for suffix in LOCATION_SUFFIXES {
        for (suffix_start, _) in chapter_content.match_indices(suffix) {
            let spans = extend_candidates(
                chapter_content,
                &char_positions,
                suffix_start,
                suffix,
            );
            for (start, end) in spans {
                let raw_name = &chapter_content[start..end];
                let name = normalize_scan_name(raw_name);
                if check_non_place(&name).is_some() || is_generic_scan_name(&name) {
                    continue;
                }
                let key = location_key_from_normalized(&name);
                if key.is_empty() || blocked_keys.contains(&key) {
                    continue;
                }
                let compact_name = compact_text(&name);
                if compact_name.is_empty() || !compact_chapter.contains(&compact_name) {
                    continue;
                }

                match by_key.get_mut(&key) {
                    Some(candidate) if start < candidate.first_start => {
                        candidate.first_start = start;
                        candidate.first_end = end;
                    }
                    Some(_) => {}
                    None => {
                        by_key.insert(
                            key,
                            Candidate {
                                name,
                                first_start: start,
                                first_end: end,
                            },
                        );
                    }
                }
                break;
            }
        }
    }

    let mut candidates: Vec<Candidate> = by_key.into_values().collect();
    let occurrences: HashMap<String, Vec<(usize, usize)>> = candidates
        .iter()
        .map(|candidate| {
            (
                candidate.name.clone(),
                find_occurrences(chapter_content, &candidate.name),
            )
        })
        .collect();

    let keep: Vec<bool> = candidates
        .iter()
        .map(|candidate| {
            let Some(own_occurrences) = occurrences.get(&candidate.name) else {
                return false;
            };
            !own_occurrences.iter().all(|&(start, end)| {
                candidates.iter().any(|longer| {
                    longer.name.len() > candidate.name.len()
                        && longer.name.contains(&candidate.name)
                        && occurrences.get(&longer.name).is_some_and(|longer_occurrences| {
                            longer_occurrences
                                .iter()
                                .any(|&(longer_start, longer_end)| {
                                    longer_start <= start && end <= longer_end
                                })
                        })
                })
            })
        })
        .collect();
    candidates = candidates
        .into_iter()
        .zip(keep)
        .filter_map(|(candidate, keep)| keep.then_some(candidate))
        .collect();

    candidates.sort_by(|left, right| {
        left.first_start
            .cmp(&right.first_start)
            .then_with(|| right.name.len().cmp(&left.name.len()))
    });
    candidates.truncate(MAX_LOCATIONS);

    candidates
        .into_iter()
        .map(|candidate| LocationCandidate {
            description: describe_occurrence(
                chapter_content,
                candidate.first_start,
                candidate.first_end,
            ),
            name: candidate.name,
        })
        .collect()
}

fn extend_candidates(
    text: &str,
    char_positions: &[usize],
    suffix_start: usize,
    suffix: &str,
) -> Vec<(usize, usize)> {
    let Ok(suffix_char_index) = char_positions.binary_search(&suffix_start) else {
        return Vec::new();
    };
    let suffix_chars = suffix.chars().count();
    let suffix_end = suffix_start + suffix.len();
    let min_extra = MIN_NAME_CHARS.saturating_sub(suffix_chars);
    let max_extra = MAX_NAME_CHARS
        .saturating_sub(suffix_chars)
        .min(suffix_char_index);
    let mut candidates = Vec::new();

    for extra in (min_extra..=max_extra).rev() {
        let left = suffix_char_index - extra;
        let start = char_positions[left];
        let raw_name = &text[start..suffix_end];
        match resolve_subject_predicate_span(text, start, suffix_end, suffix) {
            SubjectSpanResolution::Place(new_start, new_end) => {
                candidates.push((new_start, new_end));
                continue;
            }
            SubjectSpanResolution::Reject => continue,
            SubjectSpanResolution::Unmatched => {}
        }
        if !has_clean_left_boundary(text, start)
            || has_phrase_boundary_inside(raw_name, suffix)
            || starts_inside_repeated_verb(text, start, raw_name)
            || is_station_predicate_candidate(text, suffix_end, suffix, raw_name)
        {
            continue;
        }
        candidates.push((start, suffix_end));
    }
    candidates
}

fn has_clean_left_boundary(text: &str, start: usize) -> bool {
    if start == 0 {
        return true;
    }
    let prefix = &text[..start];
    if prefix.chars().next_back().is_some_and(|c| !is_name_char(c)) {
        return true;
    }
    ACTION_WORDS
        .iter()
        .chain(LEFT_CONNECTOR_WORDS)
        .any(|word| prefix.ends_with(word))
        || ends_with_general_action_phrase(prefix)
}

fn ends_with_general_action_phrase(prefix: &str) -> bool {
    let mut chars = prefix.chars().rev();
    let Some(last) = chars.next() else {
        return false;
    };
    let Some(previous) = chars.next() else {
        return false;
    };
    ACTION_CHARACTERS.contains(previous) && COMPLEMENT_CHARACTERS.contains(last)
}

fn has_phrase_boundary_inside(raw_name: &str, suffix: &str) -> bool {
    ACTION_WORDS
        .iter()
        .chain(INVALID_INTERNAL_WORDS)
        .any(|word| raw_name.contains(word))
        || SUBJECT_WORDS
            .iter()
            .any(|word| raw_name.starts_with(word))
        || has_subject_verb_pattern(raw_name, suffix)
}

fn has_subject_verb_pattern(raw_name: &str, suffix: &str) -> bool {
    let stem = raw_name.strip_suffix(suffix).unwrap_or(raw_name);
    let characters: Vec<char> = stem.chars().collect();
    for (index, character) in characters.iter().enumerate().skip(2) {
        if !ACTION_CHARACTERS.contains(*character) {
            continue;
        }
        if LOCATIVE_CHARACTERS.contains(*character) || index + 1 == characters.len() {
            return true;
        }
        let next = characters[index + 1];
        if COMPLEMENT_CHARACTERS.contains(next) || ACTION_CHARACTERS.contains(next) {
            return true;
        }
    }
    false
}

fn resolve_subject_predicate_span(
    text: &str,
    start: usize,
    end: usize,
    suffix: &str,
) -> SubjectSpanResolution {
    if !starts_at_clause_boundary(text, start) {
        return SubjectSpanResolution::Unmatched;
    }
    let raw_name = &text[start..end];
    let mut subject_lengths = person_name_lengths(raw_name);
    if let Some(length) = subject_word_prefix_length(raw_name) {
        subject_lengths.push(length);
    }
    if subject_lengths.is_empty() {
        return SubjectSpanResolution::Unmatched;
    }
    subject_lengths.sort_unstable();
    subject_lengths.dedup();
    let mut invalid_predicate = false;
    for subject_length in &subject_lengths {
        let remainder = skip_chars(raw_name, *subject_length);
        let Some(predicate) = predicate_prefix(remainder) else {
            continue;
        };
        let place_part = &remainder[predicate.len()..];
        if place_part.chars().count() < 2
            || !place_part.ends_with(suffix)
            || is_generic_scan_name(place_part)
            || check_non_place(place_part).is_some()
            || has_subject_verb_pattern(place_part, suffix)
            || contains_predicate_after_prefix(place_part, 2)
        {
            invalid_predicate = true;
            continue;
        }
        return SubjectSpanResolution::Place(end - place_part.len(), end);
    }
    if invalid_predicate {
        return SubjectSpanResolution::Reject;
    }
    SubjectSpanResolution::Unmatched
}

fn starts_at_clause_boundary(text: &str, start: usize) -> bool {
    start == 0
        || text[..start]
            .chars()
            .next_back()
            .is_some_and(|character| !is_name_char(character))
}

fn subject_word_prefix_length(raw_name: &str) -> Option<usize> {
    SUBJECT_WORDS
        .iter()
        .filter(|word| raw_name.starts_with(**word))
        .map(|word| word.chars().count())
        .max()
}

fn person_name_lengths(raw_name: &str) -> Vec<usize> {
    let characters: Vec<char> = raw_name.chars().collect();
    let mut lengths = Vec::new();
    if characters.len() >= 2 && COMMON_SURNAMES.contains(characters[0]) {
        lengths.push(2);
        if characters.len() >= 3 && !is_predicate_character(characters[2]) {
            lengths.push(3);
        }
    }
    if characters.len() >= 3
        && COMPOUND_SURNAMES
            .iter()
            .any(|surname| raw_name.starts_with(surname))
        && !is_predicate_character(characters[2])
    {
        lengths.push(3);
    }
    lengths.sort_unstable();
    lengths.dedup();
    lengths
}

fn is_predicate_character(character: char) -> bool {
    ACTION_CHARACTERS.contains(character) || COMPLEMENT_CHARACTERS.contains(character)
}

fn predicate_prefix(value: &str) -> Option<&str> {
    PREDICATE_WORDS
        .iter()
        .filter(|word| value.starts_with(**word))
        .max_by_key(|word| word.chars().count())
        .copied()
}

fn contains_predicate_after_prefix(value: &str, prefix_chars: usize) -> bool {
    let tail = skip_chars(value, prefix_chars);
    PREDICATE_WORDS.iter().any(|word| tail.contains(word))
}

fn skip_chars(value: &str, count: usize) -> &str {
    value
        .char_indices()
        .nth(count)
        .map_or("", |(index, _)| &value[index..])
}

fn normalize_scan_name(raw_name: &str) -> String {
    let normalized = normalize_location_name(raw_name);
    if raw_name.strip_prefix('于') == Some(normalized.as_str()) {
        raw_name.to_string()
    } else if let Some(remainder) = raw_name
        .strip_prefix('到')
        .filter(|remainder| {
            remainder.chars().count() >= MIN_NAME_CHARS && remainder.ends_with('站')
        })
    {
        normalize_location_name(remainder)
    } else {
        normalized
    }
}

fn starts_inside_repeated_verb(text: &str, start: usize, raw_name: &str) -> bool {
    let mut prefix_chars = text[..start].chars().rev();
    let Some(aspect) = prefix_chars.next() else {
        return false;
    };
    if !matches!(aspect, '了' | '着' | '过') {
        return false;
    }
    let Some(previous) = prefix_chars.next() else {
        return false;
    };
    raw_name.starts_with(previous) && ACTION_CHARACTERS.contains(previous)
}

fn is_station_predicate_candidate(
    text: &str,
    suffix_end: usize,
    suffix: &str,
    raw_name: &str,
) -> bool {
    if suffix != "站"
        || !text[suffix_end..]
            .chars()
            .next()
            .is_some_and(|character| matches!(character, '在' | '着' | '了' | '起' | '过' | '到'))
    {
        return false;
    }
    let stem = raw_name.strip_suffix('站').unwrap_or(raw_name);
    let stem_characters: Vec<char> = stem.chars().collect();
    SUBJECT_WORDS.iter().any(|word| stem.starts_with(word))
        || (stem_characters.len() == 2
            && COMMON_SURNAMES.contains(stem_characters[0])
            && !matches!(stem_characters[1], '家' | '氏'))
}

fn is_generic_scan_name(name: &str) -> bool {
    GENERIC_SCAN_NAMES
        .iter()
        .chain(GENERIC_OBJECT_SUFFIXES)
        .any(|generic| name.ends_with(generic))
}

fn is_name_char(character: char) -> bool {
    character.is_alphanumeric() || character == '·'
}

fn find_occurrences(text: &str, needle: &str) -> Vec<(usize, usize)> {
    text.match_indices(needle)
        .map(|(start, value)| (start, start + value.len()))
        .collect()
}

fn describe_occurrence(text: &str, start: usize, end: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let start_index = text[..start].chars().count();
    let end_index = text[..end].chars().count();

    let mut sentence_start = start_index;
    while sentence_start > 0 && !is_sentence_boundary(chars[sentence_start - 1]) {
        sentence_start -= 1;
    }
    let mut sentence_end = end_index;
    while sentence_end < chars.len() && !is_sentence_boundary(chars[sentence_end]) {
        sentence_end += 1;
    }
    if sentence_end < chars.len() && is_sentence_boundary(chars[sentence_end]) {
        sentence_end += 1;
    }

    let sentence: String = chars[sentence_start..sentence_end].iter().collect();
    let sentence = sentence.trim();
    if sentence.chars().count() <= DESCRIPTION_CHARS {
        return sentence.to_string();
    }

    let window_start = start_index.saturating_sub(20).max(sentence_start);
    let window_end = (window_start + DESCRIPTION_CHARS).min(sentence_end);
    chars[window_start..window_end]
        .iter()
        .collect::<String>()
        .trim()
        .to_string()
}

fn is_sentence_boundary(character: char) -> bool {
    matches!(character, '。' | '！' | '？' | '!' | '?' | '；' | ';' | '\n' | '\r')
}

#[cfg(test)]
mod tests {
    use super::*;

    const CASE_A: &str = "玄毒山脉前一个小少年坐在一个巨石上，嘴里面叼着一根狗尾巴草，左手撑着下颚。\n“不知道爷爷他们什么时候回来”\n小少年囔囔的的自言自语看着日落的火烧云，因为往日这个时间他的爷爷早就回来了，他也是每天傍晚来到这块巨石上等待的";

    const CASE_B: &str = "清晨，沈青与陆远离开青云山。山门旁的石阶上，青云宗弟子正在清扫落叶；主峰钟声越过云海，传到远处的落霞镇。两人先在镇上换马，随后沿官道北上，傍晚抵达黑风寨外的驿站。寨门前的黑衣人查验了路引，还问起青云帮的旧事。沈青握紧青锋剑，默念青云剑法，把灵力压入剑身。陆远提起藏经阁失窃的玉简，又说那个山洞里只剩一座城旧址般的残墙，沈家的院子早已荒废。巨石挡在岔路口，他们绕过婚礼留下的彩棚，继续赶路。他们收好玉简，继续赶路。";

    const CASE_C: &str = "清晨，林夏沿着东街走到旧货市场，又从城南旧货市场买下一只旧怀表。她说周末要去公园，再坐车到车站，随后前往圣·玛丽医院探望老师。地图上，青云山主峰与那拉提草原隔着很远。林夏把病历本塞进包里，途中经过两条街，听见有人谈起他们露营的公园；她解释，他们的营地只是临时搭在树荫下，并不属于任何一个正式地点。午后，她折返旧货市场，把怀表交给摊主修理。摊主指了指站牌，说下一班车会先到车站，再到圣·玛丽医院复诊。林夏连声道谢，随后把修好的怀表仔细收好。";

    fn names(text: &str, existing: Option<&str>) -> Vec<String> {
        scan_locations(text, existing)
            .into_iter()
            .map(|candidate| candidate.name)
            .collect()
    }

    #[test]
    fn case_a_keeps_only_the_named_mountain_range() {
        assert_eq!(names(CASE_A, None), vec!["玄毒山脉"]);
    }

    #[test]
    fn case_b_finds_named_places_without_negative_examples() {
        assert_eq!(
            names(CASE_B, None),
            vec!["青云山", "青云宗", "落霞镇", "黑风寨", "藏经阁"]
        );
    }

    #[test]
    fn case_c_finds_named_places_without_directional_or_quantity_phrases() {
        assert_eq!(
            names(CASE_C, None),
            vec![
                "东街",
                "旧货市场",
                "城南旧货市场",
                "公园",
                "车站",
                "圣·玛丽医院",
                "青云山主峰",
                "那拉提草原",
            ]
        );
    }

    #[test]
    fn normalizes_candidate_before_grounding() {
        assert_eq!(names("他前往玄毒山脉附近。", None), vec!["玄毒山脉"]);
    }

    #[test]
    fn rejects_action_phrases_and_subjects_as_location_names() {
        assert!(names("他站在门口。他推开城门。他下山。", None).is_empty());
    }

    #[test]
    fn skips_action_prefixes_to_keep_the_named_place() {
        assert_eq!(
            names("陈默推开青云客栈的门。", None),
            vec!["青云客栈"]
        );
    }

    #[test]
    fn keeps_named_places_next_to_phrase_boundaries() {
        assert_eq!(
            names(
                "玄毒山脉、青云山、落霞镇、黑风寨、藏经阁、那拉提草原、圣·玛丽医院和和平饭店都在地图上。",
                None,
            ),
            vec![
                "玄毒山脉",
                "青云山",
                "落霞镇",
                "黑风寨",
                "藏经阁",
                "那拉提草原",
                "圣·玛丽医院",
                "和平饭店",
            ]
        );
    }

    #[test]
    fn preserves_single_connector_characters_inside_proper_names() {
        assert_eq!(
            names("不周山、于家村、不夜城都在地图上。", None),
            vec!["不周山", "于家村", "不夜城"]
        );
    }

    #[test]
    fn rejects_unlisted_action_phrases_and_suffix_verb_usage() {
        assert!(
            names(
                "陈默踹开房门。林夏钻进山洞。他站在门口。陈默站在站台。林夏站在站台。",
                None,
            )
            .is_empty()
        );
    }

    #[test]
    fn keeps_station_names_before_predicate_particles() {
        assert_eq!(names("车站到了。", None), vec!["车站"]);
        assert_eq!(names("到车站了。", None), vec!["车站"]);
        assert_eq!(names("火车站到了。", None), vec!["火车站"]);
        assert_eq!(names("林夏来到车站了。", None), vec!["车站"]);
        assert_eq!(names("南站到了。", None), vec!["南站"]);
        assert_eq!(names("北京南站到了。", None), vec!["北京南站"]);
        assert_eq!(names("东站到了。", None), vec!["东站"]);
        assert_eq!(names("总站到了。", None), vec!["总站"]);
        assert_eq!(names("到贤镇到了。", None), vec!["到贤镇"]);
    }

    #[test]
    fn rejects_unlisted_verbs_and_generic_object_tails() {
        assert!(
            names(
                "陈默凝视房门。林夏望着房门。小少年凝视房门。陈默盯着房门。陈默瞥见房门。林夏钻进山洞。",
                None,
            )
            .is_empty()
        );
    }

    #[test]
    fn recovers_named_places_after_unlisted_action_phrases() {
        assert_eq!(
            names("陈默踹开青云客栈。林夏钻进落霞镇。", None),
            vec!["青云客栈", "落霞镇"]
        );
    }

    #[test]
    fn preserves_true_names_that_resemble_action_characters() {
        assert_eq!(
            names(
                "藏经阁、望江楼、听雨轩、回春堂、断桥、虎跑泉、落霞镇、青云山、那拉提草原、圣·玛丽医院、和平饭店都在地图上。",
                None,
            ),
            vec![
                "藏经阁",
                "望江楼",
                "听雨轩",
                "回春堂",
                "断桥",
                "虎跑泉",
                "落霞镇",
                "青云山",
                "那拉提草原",
                "圣·玛丽医院",
                "和平饭店",
            ]
        );
    }

    #[test]
    fn preserves_long_names_with_non_predicate_action_characters() {
        assert_eq!(
            names("广州起义纪念馆和城主府回春堂都在地图上。", None),
            vec!["广州起义纪念馆", "城主府回春堂"]
        );
    }

    #[test]
    fn preserves_long_names_that_begin_with_surname_characters() {
        assert_eq!(
            names(
                "龙虎山主峰、武当山主峰、李大钊纪念馆、陈塘关古城、朱家角古镇、武夷山国家公园、陈塘关古城景区都在地图上。",
                None,
            ),
            vec![
                "龙虎山主峰",
                "武当山主峰",
                "李大钊纪念馆",
                "陈塘关古城",
                "朱家角古镇",
                "武夷山国家公园",
                "陈塘关古城景区",
            ]
        );
    }

    #[test]
    fn strips_person_and_predicate_prefixes_to_keep_named_places() {
        assert_eq!(names("陈默凝视青云客栈。", None), vec!["青云客栈"]);
        assert_eq!(names("林夏望着青云客栈。", None), vec!["青云客栈"]);
        assert_eq!(names("陈默凝视青云山。", None), vec!["青云山"]);
        assert_eq!(names("陈默看青云山。", None), vec!["青云山"]);
        assert_eq!(names("陈默看泰山。", None), vec!["泰山"]);
    }

    #[test]
    fn strips_descriptive_subject_and_predicate_prefixes() {
        assert_eq!(names("少年凝视青云客栈。", None), vec!["青云客栈"]);
        assert_eq!(names("少女望着青云客栈。", None), vec!["青云客栈"]);
        assert_eq!(names("老人站在车站。", None), vec!["车站"]);
        assert_eq!(names("少年看泰山。", None), vec!["泰山"]);
        assert!(names("少年站在门口。", None).is_empty());
    }

    #[test]
    fn preserves_short_and_surname_like_place_names() {
        assert_eq!(
            names("陈塘关、陈家村、李家庄、和平饭店都在地图上。", None),
            vec!["陈塘关", "陈家村", "李家庄", "和平饭店"]
        );
    }

    #[test]
    fn keeps_overlapping_places_only_when_each_has_uncovered_occurrences() {
        assert_eq!(
            names(
                "青云山主峰前有旧货市场，城南旧货市场也卖旧货。",
                None
            ),
            vec!["青云山主峰", "旧货市场", "城南旧货市场"]
        );
    }

    #[test]
    fn rejects_candidates_matching_existing_characters_or_items() {
        let chapter = "陈默走进青云宗，又在藏经阁停下。";
        let json_existing =
            r#"{"characters":["青云宗"],"items":[{"name":"藏经阁"}]}"#;
        assert!(scan_locations(chapter, Some(json_existing)).is_empty());
        let text_existing = "角色: 青云宗\n物品: 藏经阁";
        assert!(scan_locations(chapter, Some(text_existing)).is_empty());
    }

    #[test]
    fn description_contains_the_first_occurrence() {
        let candidates = scan_locations(CASE_A, None);
        assert_eq!(candidates.len(), 1);
        assert!(candidates[0].description.contains("玄毒山脉"));
        assert!(candidates[0].description.chars().count() <= DESCRIPTION_CHARS);
    }
}
