use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::Value;

const MAX_CHARACTERS: usize = 20;
const MAX_ALIAS_MATCHES: usize = 50;
const MAX_ALIASES_PER_CHARACTER: usize = 50;
const MAX_NAME_CHARS: usize = 20;
const MAX_ALGORITHM_NAME_CHARS: usize = 12;
const MIN_NAME_CHARS: usize = 2;
const MIN_ALIAS_CHARS: usize = 2;
const DESCRIPTION_CHARS: usize = 60;
const CONTEXT_CHARS: usize = 120;
const MAX_EXISTING_CHARACTERS: usize = 500;

const COMMON_SURNAMES: &str =
    "王李张刘陈杨黄赵吴周徐孙马朱胡郭何高林罗郑梁谢宋唐许韩冯邓曹彭曾肖田董袁潘于蒋蔡余杜叶程苏魏吕丁任沈姚卢姜崔钟谭陆汪范金石廖贾夏韦付方白邹孟熊秦邱江尹薛闫段雷侯龙史陶黎贺顾毛郝龚邵万钱严覃武戴莫孔向汤";

const COMPOUND_SURNAMES: &[&str] = &[
    "欧阳", "司马", "上官", "诸葛", "东方", "皇甫", "尉迟", "公孙", "慕容", "长孙", "宇文",
    "司徒", "司空", "夏侯", "令狐", "轩辕", "端木", "独孤", "南宫", "西门",
];

const GENERIC_PERSON_WORDS: &[&str] = &[
    "我", "你", "他", "她", "它", "我们", "你们", "他们", "她们", "咱们", "大家", "众人",
    "有人", "别人", "那人", "此人", "这人", "来人", "某人", "谁", "自己", "本人", "对方",
    "双方", "两人", "三人", "几人", "一群人", "少年", "少女", "少男", "男子", "女子", "男人",
    "女人", "老人", "老者", "老头", "老太", "老太婆", "青年", "孩童", "孩子", "姑娘", "汉子",
    "壮汉", "大汉", "黑衣人", "白衣人", "灰衣人", "青衣人", "蒙面人", "中年人", "年轻人",
    "小少年", "小丫头", "少年们", "小家伙", "小子", "丫头", "爷爷", "奶奶", "外公", "外婆",
    "父亲", "母亲", "爹", "娘", "爸爸", "妈妈", "哥哥", "姐姐", "弟弟", "妹妹", "叔叔", "阿姨",
    "伯伯", "婶婶", "舅舅", "姑姑", "师傅", "师父", "师兄", "师姐", "师弟", "师妹", "师叔",
    "师伯", "长老", "掌门", "宗主", "城主", "村长", "掌柜", "小二", "店小二", "老板", "大夫",
    "郎中", "先生", "小姐", "公子", "少爷", "夫人", "太太", "大人", "陛下", "殿下", "将军",
    "队长", "医生", "老师", "同学", "朋友", "兄弟", "大哥", "大姐", "老伴", "妻子", "丈夫",
    "娘子", "夫君", "相公", "前辈", "阁下", "妃子", "皇后", "皇帝", "太子", "王爷", "守卫",
    "卫兵", "士兵", "村民", "居民", "弟子", "徒弟", "徒儿", "猎户", "铁匠", "店员", "伙计",
    "船夫", "车夫", "信使", "刺客", "杀手", "强盗", "土匪", "乞丐", "流民", "难民", "侍卫",
    "随从", "护卫", "门卫", "哨兵", "侍女", "丫鬟", "父女", "父子", "母女", "母子", "女朋友",
    "男朋友", "女友", "男友", "群臣", "百姓", "人们", "老汉", "好人", "坏人", "路人", "行人",
    "陌生人", "旁人", "外人", "敌人", "仇人", "主人", "客人", "下人", "仆人", "商人", "猎人",
    "凡人", "仙人", "高人", "贵人", "小人",
];

const PERSON_SUFFIXES: &[&str] = &[
    "将军", "队长", "医生", "老师", "公子", "小姐", "夫人", "大人", "掌柜", "老板", "师父",
    "师兄", "师姐", "师弟", "师妹", "长老", "掌门", "宗主", "前辈", "阁下", "殿下", "陛下",
    "姑娘", "少爷", "先生", "太太", "阿姨", "叔叔", "大爷", "大娘", "老头", "老者", "少年",
    "少女", "汉子", "大汉", "壮汉", "男子", "女子", "男人", "女人", "孩子", "孩童", "师傅",
    "弟子", "徒弟", "徒儿", "猎户", "铁匠", "守卫", "卫兵", "士兵", "村民", "居民", "刺客",
    "杀手", "强盗", "土匪", "乞丐", "流民", "难民", "侍卫", "随从", "护卫", "门卫", "哨兵",
    "侍女", "丫鬟", "伙计", "船夫", "车夫", "信使",
];

const NON_PERSON_OBJECTS: &[&str] = &[
    "巨石", "大石头", "石头", "长剑", "短剑", "宝剑", "刀剑", "玉佩", "玄铁匣", "青瓷瓶",
    "铁匣", "木匣", "狗尾巴草", "长草", "野草", "炉火", "火焰", "天色", "村口", "城门口",
    "山崖", "松林", "青山村", "玄毒山脉", "黑风寨", "青云宗", "藏经阁", "酒楼", "客栈",
    "草庐", "城门", "山口", "房子", "院子",
];

const NON_NAME_PHRASES: &[&str] = &[
    "没有", "不再", "不能", "不会", "不敢", "不肯", "不想", "不知", "不见", "不由", "不禁",
    "忍不住", "只好", "只能", "已经", "正在", "还在", "仍在", "准备", "打算", "继续", "开始",
    "终于", "突然", "忽然", "随即", "立刻", "马上", "顿时", "大声", "小声", "一起", "一同",
    "一边", "然后", "接着", "于是",
];

const NON_ALIAS_DESCRIPTORS: &[&str] = &[
    "天才", "废物", "妖孽", "恶魔", "魔鬼", "煞星", "杀神", "第一", "最强", "传奇", "英雄",
    "救世主", "神童", "奇才", "高手", "大师", "宗师", "美人", "美女", "丑八怪", "胖子",
    "瘦子", "高个子", "矮子", "大个子", "小个子",
];

const STRONG_PLACE_SUFFIXES: &[&str] = &[
    "山脉", "村庄", "山庄", "村", "镇", "城", "寨", "堡", "关", "店", "铺", "场", "站", "港",
    "湾", "岛", "洲", "街", "路", "巷", "院", "园", "府", "宫", "殿", "阁", "楼", "塔", "庙",
    "寺", "观", "堂", "斋", "轩", "亭", "台", "桥", "宗", "派", "门", "驿",
];

const NATURAL_PLACE_SUFFIXES: &[&str] = &[
    "山", "峰", "岭", "崖", "洞", "河", "湖", "江", "海", "原", "漠", "林", "潭", "溪", "涧",
    "泉", "井", "陵", "墓", "营", "郡", "州", "县", "市", "区",
];

const LOCATIVE_SUFFIXES: &[&str] = &[
    "里", "外", "上", "下", "中", "内", "旁", "边", "口", "前", "后", "间",
];

// 单字后缀（兵/士/夫/丹/石/火/草…）会误伤「李丹」「张兵」这类常见姓名，
// 只保留多字词/整词否决（士兵、丹药、石头、老汉…）。
const OBJECT_SUFFIXES: &[&str] = &[
    "匕首", "披风", "斗篷", "手镯", "项链", "玉佩", "戒指", "扳指", "面具", "吊坠", "香囊",
    "荷包", "玉镯", "丹药", "药水", "药剂", "解药", "毒药", "灵药", "草药", "秘籍", "卷轴",
    "玉简", "竹简", "秘典", "书册", "典籍", "古籍", "藏宝图", "通缉令", "令牌", "信物", "虎符",
    "印章", "玉玺", "腰牌", "徽章", "宝石", "晶石", "灵石", "灵晶", "夜明珠", "金条", "钥匙",
    "铜镜", "古镜", "罗盘",
];

const ACTION_WORDS: &[&str] = &[
    "说道", "问道", "答道", "笑道", "喝道", "叫道", "喊道", "低声道", "沉声道", "开口道",
    "应道", "摇了摇头", "点了点头", "叹了口气", "皱了皱眉", "笑了笑", "说", "道", "问", "答",
    "喊", "叫", "喝", "笑", "骂", "叹", "嘀咕", "低语", "开口", "皱眉", "点头", "摇头",
    "冷笑", "沉默", "愣住", "怔住", "停住", "转身", "抬头", "低头", "起身", "伸手", "看向",
    "望向", "看着", "盯着", "走来", "走进", "走出", "来到", "回到", "拿起", "放下",
];

/// 副词/方式词：不作为动作锚点（避免「老树缓缓摇晃」这类描写产出角色候选），
/// 也不截断动作串起点（「陈默低声说」应回溯到姓名）；紧贴动作词前的副词由
/// `trim_trailing_adverbs` 跳过；仍参与「名字里不能夹带动作词」判定。
const ADVERB_WORDS: &[&str] = &[
    "低声", "沉声", "高声", "轻声", "冷声", "厉声", "柔声", "缓缓", "猛然", "忽然", "连忙",
    "急忙", "赶紧", "快步", "大步", "轻轻", "默默", "微微",
];

/// 明确言语动词：阿/小/老前缀候选的名字用字不在白名单时，只有紧跟这些
/// 言语动作才接受（如「小柱子说」）；摇头/点头/皱眉/笑 等非言语动作不放行，
/// 避免「老树摇头」「小猫点头」这类拟人描写产出角色。
const SPEECH_ACTION_WORDS: &[&str] = &[
    "说道", "问道", "答道", "笑道", "喝道", "叫道", "喊道", "低声道", "沉声道", "开口道",
    "应道", "说", "道", "问", "答", "喊", "叫", "喝", "骂", "叹", "嘀咕", "低语", "开口",
];

/// 阿/小/老 前缀候选的名字用字白名单（常见名字用字 + 数字排行）。
const PREFIX_NAME_CHARS: &str = "一二三四五六七八九十伟芳娜敏静丽强磊军洋勇艳杰娟涛明超秀霞平刚桂英华玉萍红玲芬燕彬斌鑫辉鹏飞龙凤梅兰竹菊莲荷香春冬雪秋月夏雨风云海波宁康健乐欣悦怡然思远志豪俊轩浩宇涵萱诺彤萌甜珍宝珍珠翠芝蕙心慧聪颖美佳嘉琪琦瑶琳璐珊瑞瑜瑾璇莹洁纯真善德仁礼智信雄少华国栋建永福贵财旺发来添光耀星辉亮祖荣昌盛兴隆安康泰和顺平婉妍姝媛嫣薇蕾蕊茜芸琴书诗韵雅淑贤惠娴婷";

const ALIAS_MARKERS: &[&str] = &[
    "被称作", "被称为", "被叫做", "又叫做", "又名", "又叫", "也叫", "又称", "也称", "外号",
    "绰号", "别号", "别称", "乳名", "小名", "表字", "别名", "唤作", "叫做", "人称", "字", "号",
];

const PREFIX_ALIAS_MARKERS: &[&str] = &["大家称", "众人称", "世人称"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ExistingCharacter {
    pub(crate) name: String,
    pub(crate) aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CharacterCandidate {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AliasMatchCandidate {
    pub(crate) primary_name: String,
    pub(crate) aliases: Vec<String>,
    pub(crate) context: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CharacterScanResult {
    pub(crate) entities: Vec<CharacterCandidate>,
    pub(crate) alias_matches: Vec<AliasMatchCandidate>,
}

#[derive(Debug, Clone)]
struct ExistingEntry {
    canonical_name: String,
}

#[derive(Debug, Clone, Default)]
struct ExistingIndex {
    entries: Vec<ExistingEntry>,
    by_key: HashMap<String, usize>,
}

#[derive(Debug, Clone)]
struct NameSpan {
    name: String,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone)]
struct AliasObservation {
    primary: NameSpan,
    alias: String,
    context: String,
    order: usize,
}

#[derive(Debug, Clone)]
struct CandidateState {
    name: String,
    first_start: usize,
    first_end: usize,
    aliases: Vec<String>,
}

#[derive(Debug, Clone)]
struct AliasMatchState {
    primary_name: String,
    aliases: Vec<String>,
    context: String,
    first_start: usize,
}

#[derive(Debug, Clone)]
struct MarkerHit {
    marker: &'static str,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone)]
struct CarryAlias {
    primary: NameSpan,
    alias_key: String,
    alias_end: usize,
}

pub(crate) fn parse_existing_characters(value: Option<&Value>) -> Vec<ExistingCharacter> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for item in items.iter().take(MAX_EXISTING_CHARACTERS) {
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(name) = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| {
                !name.is_empty() && name.chars().count() <= MAX_NAME_CHARS
            })
        else {
            continue;
        };
        let aliases = object
            .get("aliases")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|alias| {
                        (MIN_ALIAS_CHARS..=MAX_NAME_CHARS).contains(&alias.chars().count())
                    })
                    .take(MAX_ALIASES_PER_CHARACTER)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        result.push(ExistingCharacter {
            name: name.to_string(),
            aliases,
        });
    }
    result
}

pub(crate) fn scan_characters(
    chapter_content: &str,
    existing: &[ExistingCharacter],
) -> CharacterScanResult {
    let text = chapter_content.trim();
    if text.is_empty() {
        return CharacterScanResult::default();
    }

    let existing_index = build_existing_index(existing);
    let mut observations = collect_alias_observations(text, &existing_index);
    observations.sort_by_key(|observation| observation.order);

    let mut claimed_alias_keys = HashSet::new();
    for observation in &observations {
        let primary_key = person_key(&observation.primary.name);
        let alias_key = person_key(&observation.alias);
        if !alias_key.is_empty() && alias_key != primary_key {
            claimed_alias_keys.insert(alias_key);
        }
    }

    let mut candidates: HashMap<String, CandidateState> = HashMap::new();
    for observation in &observations {
        record_candidate(
            &mut candidates,
            &existing_index,
            observation.primary.name.clone(),
            observation.primary.start,
            observation.primary.end,
        );
    }
    collect_action_candidates(
        text,
        &existing_index,
        &claimed_alias_keys,
        &mut candidates,
    );

    let candidate_keys: HashSet<String> = candidates.keys().cloned().collect();
    let mut alias_matches: HashMap<(String, String), AliasMatchState> = HashMap::new();
    // 全局别名归属表：别名 person_key → 已占用它的角色主键（已有角色或本次候选）。
    // 同一别名只归第一个（按出现顺序）解析到它的角色，冲突别名丢弃，保证确定性。
    let mut alias_owner: HashMap<String, String> = HashMap::new();

    for observation in &observations {
        let primary_key = person_key(&observation.primary.name);
        let alias_key = person_key(&observation.alias);
        if primary_key.is_empty()
            || alias_key.is_empty()
            || alias_key == primary_key
            || !is_safe_alias(&observation.alias, &observation.primary.name)
        {
            continue;
        }

        let existing_idx = existing_index.by_key.get(&primary_key).copied();
        if existing_idx.is_none() && !candidate_keys.contains(&primary_key) {
            continue;
        }
        // 别名不得是任何已有角色的名字/别名，也不得是另一候选的主名。
        if existing_index.by_key.contains_key(&alias_key) {
            continue;
        }
        if candidate_keys
            .iter()
            .any(|key| key == &alias_key && key != &primary_key)
        {
            continue;
        }
        let owner_key = existing_idx
            .map(|idx| person_key(&existing_index.entries[idx].canonical_name))
            .unwrap_or_else(|| primary_key.clone());
        if alias_owner
            .get(&alias_key)
            .is_some_and(|owner| owner != &owner_key)
        {
            continue;
        }

        if let Some(existing_idx) = existing_idx {
            let entry = &existing_index.entries[existing_idx];
            let key = (primary_key.clone(), alias_key.clone());
            let state = alias_matches.entry(key).or_insert_with(|| AliasMatchState {
                primary_name: truncate_chars(&entry.canonical_name, MAX_NAME_CHARS),
                aliases: Vec::new(),
                context: observation.context.clone(),
                first_start: observation.primary.start,
            });
            push_unique(&mut state.aliases, observation.alias.clone());
            alias_owner.entry(alias_key).or_insert(owner_key);
            continue;
        }

        let Some(candidate) = candidates.get_mut(&primary_key) else {
            continue;
        };
        push_unique(&mut candidate.aliases, observation.alias.clone());
        alias_owner.entry(alias_key).or_insert(owner_key);
    }

    let mut candidate_states: Vec<CandidateState> = candidates.into_values().collect();
    candidate_states.sort_by(|left, right| {
        left.first_start
            .cmp(&right.first_start)
            .then_with(|| right.name.chars().count().cmp(&left.name.chars().count()))
            .then_with(|| left.name.cmp(&right.name))
    });
    let entities = candidate_states
        .into_iter()
        .take(MAX_CHARACTERS)
        .map(|mut candidate| {
            candidate.aliases.truncate(MAX_ALIASES_PER_CHARACTER);
            CharacterCandidate {
                name: candidate.name,
                description: describe_segment(
                    text,
                    candidate.first_start,
                    candidate.first_end,
                    DESCRIPTION_CHARS,
                ),
                aliases: candidate.aliases,
            }
        })
        .collect();

    let mut aliases: Vec<AliasMatchState> = alias_matches.into_values().collect();
    aliases.sort_by(|left, right| {
        left.first_start
            .cmp(&right.first_start)
            .then_with(|| left.primary_name.cmp(&right.primary_name))
    });
    let alias_matches = aliases
        .into_iter()
        .take(MAX_ALIAS_MATCHES)
        .map(|mut state| {
            state.aliases.truncate(MAX_ALIASES_PER_CHARACTER);
            AliasMatchCandidate {
                primary_name: state.primary_name,
                aliases: state.aliases,
                context: truncate_chars(&state.context, CONTEXT_CHARS),
            }
        })
        .collect();

    CharacterScanResult {
        entities,
        alias_matches,
    }
}

pub(crate) fn filter_scan_characters(
    data: &mut Value,
    chapter_content: &str,
    existing_entities: Option<&str>,
) {
    let Some(object) = data.as_object_mut() else {
        return;
    };

    let character_names: HashSet<String> = object
        .get("entities")
        .and_then(Value::as_array)
        .map(|entities| {
            entities
                .iter()
                .filter(|entity| entity.get("type").and_then(Value::as_str) == Some("character"))
                .filter_map(|entity| entity.get("name").and_then(Value::as_str))
                .map(person_key)
                .filter(|key| !key.is_empty())
                .collect()
        })
        .unwrap_or_default();

    // 已有角色（name + aliases）的 person_key → 归属角色主键；既用于 aliasMatches
    // 主名接地，也用于跨角色别名冲突判定。
    let existing_owner = existing_character_keys(existing_entities);
    // 本次响应里已分配给某角色的别名：别名 person_key → 角色主键。
    let mut assigned_owner: HashMap<String, String> = HashMap::new();

    if let Some(entities) = object.get_mut("entities").and_then(Value::as_array_mut) {
        for entity in entities.iter_mut() {
            let Some(entity_object) = entity.as_object_mut() else {
                continue;
            };
            let entity_type = entity_object
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if entity_type != "character" {
                entity_object.remove("aliases");
                continue;
            }
            let name = entity_object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            if name.is_empty() {
                entity_object.insert("aliases".to_string(), Value::Array(Vec::new()));
                continue;
            }
            let own_key = person_key(&name);
            let forbidden = alias_forbidden_keys(
                &own_key,
                &character_names,
                &existing_owner,
                &assigned_owner,
            );
            let aliases = clean_aliases(
                entity_object.get("aliases"),
                &name,
                chapter_content,
                &forbidden,
            );
            for alias in &aliases {
                assigned_owner
                    .entry(person_key(alias))
                    .or_insert_with(|| own_key.clone());
            }
            entity_object.insert(
                "aliases".to_string(),
                Value::Array(aliases.into_iter().map(Value::String).collect()),
            );
        }
    }

    let raw_matches = object
        .get("aliasMatches")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let compact_chapter = normalize_match_text(chapter_content);
    let mut seen_pairs = HashSet::new();
    let mut filtered_matches = Vec::new();

    for raw in raw_matches {
        if filtered_matches.len() >= MAX_ALIAS_MATCHES {
            break;
        }
        let Some(raw_object) = raw.as_object() else {
            continue;
        };
        if raw_object.get("aliasType").and_then(Value::as_str) != Some("alias_match") {
            continue;
        }
        let Some(primary_name) = raw_object
            .get("primaryName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let primary_key = person_key(primary_name);
        if primary_key.is_empty()
            || (!compact_chapter.contains(&normalize_match_text(primary_name))
                && !existing_owner.contains_key(&primary_key))
        {
            continue;
        }

        let forbidden = alias_forbidden_keys(
            &primary_key,
            &character_names,
            &existing_owner,
            &assigned_owner,
        );
        let mut aliases = clean_aliases(
            raw_object.get("aliases"),
            primary_name,
            chapter_content,
            &forbidden,
        );
        aliases.retain(|alias| seen_pairs.insert((primary_key.clone(), person_key(alias))));
        if aliases.is_empty() {
            continue;
        }
        for alias in &aliases {
            assigned_owner
                .entry(person_key(alias))
                .or_insert_with(|| primary_key.clone());
        }
        let context = raw_object
            .get("context")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        filtered_matches.push(serde_json::json!({
            "aliasType": "alias_match",
            "primaryName": primary_name,
            "aliases": aliases,
            "context": truncate_chars(context, 200),
        }));
    }

    object.insert("aliasMatches".to_string(), Value::Array(filtered_matches));
}

pub(crate) fn normalize_match_text(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut last_was_space = true;
    for character in value.chars() {
        let mapped = match character {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => {
                char::from_u32(character as u32 - 0xFEE0).unwrap_or(character)
            }
            '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' => continue,
            other => other,
        };
        for lower in mapped.to_lowercase() {
            if lower.is_whitespace() {
                if !last_was_space {
                    output.push(' ');
                    last_was_space = true;
                }
            } else {
                output.push(lower);
                last_was_space = false;
            }
        }
    }
    output.trim().to_string()
}

pub(crate) fn person_key(value: &str) -> String {
    normalize_match_text(value)
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect::<String>()
}

pub(crate) fn is_safe_alias(alias: &str, primary_name: &str) -> bool {
    let alias = alias.trim().trim_matches(is_wrapping_quote);
    let count = alias.chars().count();
    if !(MIN_ALIAS_CHARS..=MAX_NAME_CHARS).contains(&count)
        || !alias.chars().all(is_name_character)
        || !alias.chars().any(|character| character.is_alphabetic())
        || person_key(alias) == person_key(primary_name)
        || normalize_match_text(alias) == normalize_match_text(primary_name)
    {
        return false;
    }
    if alias.contains('的')
        || generic_person_word(alias).is_some()
        || ends_with_any(alias, STRONG_PLACE_SUFFIXES)
        || suffix_without_surname(alias, NATURAL_PLACE_SUFFIXES)
        || ends_with_any(alias, LOCATIVE_SUFFIXES)
        || ends_with_any(alias, OBJECT_SUFFIXES)
        || NON_PERSON_OBJECTS.iter().any(|word| alias.contains(word))
        || NON_ALIAS_DESCRIPTORS.iter().any(|word| alias.contains(word))
    {
        return false;
    }
    true
}

fn build_existing_index(existing: &[ExistingCharacter]) -> ExistingIndex {
    let mut index = ExistingIndex::default();
    for character in existing.iter().take(MAX_EXISTING_CHARACTERS) {
        let name = character.name.trim();
        if name.is_empty() {
            continue;
        }
        let mut keys = HashSet::new();
        let name_key = person_key(name);
        if !name_key.is_empty() {
            keys.insert(name_key);
        }
        for alias in character
            .aliases
            .iter()
            .map(|alias| alias.trim())
            .filter(|alias| !alias.is_empty())
            .take(MAX_ALIASES_PER_CHARACTER)
        {
            let key = person_key(alias);
            if !key.is_empty() {
                keys.insert(key);
            }
        }
        let entry_idx = index.entries.len();
        for key in &keys {
            index.by_key.entry(key.clone()).or_insert(entry_idx);
        }
        index.entries.push(ExistingEntry {
            canonical_name: name.to_string(),
        });
    }
    index
}

fn collect_alias_observations(text: &str, existing: &ExistingIndex) -> Vec<AliasObservation> {
    let mut hits = marker_hits(text, ALIAS_MARKERS);
    hits.extend(marker_hits(text, PREFIX_ALIAS_MARKERS));
    hits.sort_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then_with(|| right.end.cmp(&left.end))
    });

    let mut observations = Vec::new();
    let mut consumed_until = 0;
    let mut carry: Option<CarryAlias> = None;
    // 别名 key → (主名, 该别名在正文中的结束位置)：用于「又名阿默，人称阿疏」这类回指。
    let mut alias_primaries: HashMap<String, (NameSpan, usize)> = HashMap::new();

    for hit in hits {
        if hit.start < consumed_until {
            continue;
        }
        consumed_until = hit.end;

        let mut left = left_name_run(text, hit.start, true).and_then(|(run_start, run_end)| {
            let run_key = person_key(&text[run_start..run_end]);
            if let Some((primary, alias_end)) = alias_primaries.get(&run_key) {
                if *alias_end == run_end && !contains_sentence_break(&text[*alias_end..hit.start]) {
                    return Some(primary.clone());
                }
            }
            choose_name_span(
                &text[run_start..run_end],
                run_start,
                existing,
                true,
                false,
                false,
            )
            .filter(|span| !contains_sentence_break(&text[span.end..hit.start]))
        });
        if matches!(hit.marker, "字" | "号") {
            if let (Some(previous), Some(current)) = (&carry, &left) {
                if person_key(&current.name) == previous.alias_key
                    && !contains_sentence_break(&text[previous.alias_end..hit.start])
                {
                    left = Some(previous.primary.clone());
                }
            }
        }
        // `大家称/众人称/世人称` 的 marker 在 primary 之前，必须走前缀解析；
        // 不能把 marker 后紧跟的 primary 误当成左侧名字的别名。
        let mut parsed = if PREFIX_ALIAS_MARKERS.contains(&hit.marker) {
            parse_prefix_alias(text, hit.end, existing)
        } else {
            left.as_ref().and_then(|primary| {
                let alias = right_name_after(text, hit.end)?;
                if !alias_is_usable(&alias.name, &primary.name) {
                    return None;
                }
                Some((primary.clone(), alias))
            })
        };

        if parsed.is_none() && hit.marker == "人称" {
            parsed = parse_prefix_alias(text, hit.end, existing);
        }

        if parsed.is_none() && (hit.marker == "字" || hit.marker == "号") {
            if let Some(previous) = &carry {
                if !contains_sentence_break(&text[previous.alias_end..hit.start]) {
                    if let Some(alias) = right_name_after(text, hit.end) {
                        if alias_is_usable(&alias.name, &previous.primary.name) {
                            parsed = Some((previous.primary.clone(), alias));
                        }
                    }
                }
            }
        }

        let Some((primary, alias)) = parsed else {
            continue;
        };
        let alias_key = person_key(&alias.name);
        let context_start = primary.start.min(hit.start);
        let context_end = alias.end.max(hit.end);
        observations.push(AliasObservation {
            primary: primary.clone(),
            alias: alias.name,
            context: describe_segment(text, context_start, context_end, CONTEXT_CHARS),
            order: hit.start,
        });
        alias_primaries.insert(alias_key.clone(), (primary.clone(), alias.end));

        if hit.marker == "字" || hit.marker == "号" {
            carry = Some(CarryAlias {
                primary,
                alias_key,
                alias_end: alias.end,
            });
        }
    }

    observations.extend(collect_reverse_alias_observations(text, existing));
    observations.sort_by_key(|observation| observation.order);
    observations
}

fn collect_reverse_alias_observations(
    text: &str,
    existing: &ExistingIndex,
) -> Vec<AliasObservation> {
    const REVERSE_SUFFIXES: &[&str] = &[
        "的外号", "的绰号", "的小名", "的乳名", "的别名", "的表字", "的字", "的号",
    ];
    let mut result = Vec::new();
    for marker in REVERSE_SUFFIXES {
        for (marker_start, _) in text.match_indices(marker) {
            let Some(primary) = left_name_span(text, marker_start, existing, true) else {
                continue;
            };
            let before_primary = text[..primary.start].trim_end();
            let Some(copula) = ["是", "乃", "即"]
                .into_iter()
                .find(|copula| before_primary.ends_with(copula))
            else {
                continue;
            };
            let copula_start = before_primary.len() - copula.len();
            let Some(alias) = left_name_span(text, copula_start, existing, true) else {
                continue;
            };
            if !alias_is_usable(&alias.name, &primary.name) {
                continue;
            }
            result.push(AliasObservation {
                context: describe_segment(
                    text,
                    alias.start,
                    marker_start + marker.len(),
                    CONTEXT_CHARS,
                ),
                primary,
                alias: alias.name,
                order: alias.start,
            });
        }
    }
    result
}

fn parse_prefix_alias(
    text: &str,
    marker_end: usize,
    existing: &ExistingIndex,
) -> Option<(NameSpan, NameSpan)> {
    let mut cursor = skip_spaces_and_punctuation(text, marker_end);
    let (primary, after_primary) = read_name_span(text, cursor, 12)?;
    if !name_is_usable(&primary.name, existing) {
        return None;
    }
    cursor = skip_spaces(text, after_primary);
    let connector = ["叫做", "叫", "为", "是", "作", "做"]
        .into_iter()
        .find(|connector| text[cursor..].starts_with(connector))?;
    cursor = skip_spaces_and_punctuation(text, cursor + connector.len());
    let (alias, _) = read_name_span(text, cursor, MAX_ALGORITHM_NAME_CHARS)?;
    if !alias_is_usable(&alias.name, &primary.name) {
        return None;
    }
    Some((primary, alias))
}

fn marker_hits(text: &str, markers: &'static [&'static str]) -> Vec<MarkerHit> {
    let mut hits = Vec::new();
    for marker in markers {
        for (start, _) in text.match_indices(marker) {
            hits.push(MarkerHit {
                marker,
                start,
                end: start + marker.len(),
            });
        }
    }
    hits
}

fn left_name_run(text: &str, boundary: usize, stop_at_alias_marker: bool) -> Option<(usize, usize)> {
    let mut end = boundary;
    while end > 0 {
        let character = text[..end].chars().next_back()?;
        if character.is_whitespace()
            || is_wrapping_quote(character)
            || is_clause_punctuation(character)
        {
            end -= character.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }

    let mut start = end;
    let mut remaining = MAX_ALGORITHM_NAME_CHARS;
    while start > 0 && remaining > 0 {
        if stop_at_alias_marker && ends_with_alias_marker(&text[..start]) {
            break;
        }
        remaining -= 1;
        let character = text[..start].chars().next_back()?;
        if !is_name_character(character) || is_grammar_boundary(character) {
            break;
        }
        start -= character.len_utf8();
    }
    if start == end {
        return None;
    }
    Some((start, end))
}

fn left_name_span(
    text: &str,
    boundary: usize,
    existing: &ExistingIndex,
    allow_short_run_fallback: bool,
) -> Option<NameSpan> {
    let (start, end) = left_name_run(text, boundary, false)?;
    choose_name_span(
        &text[start..end],
        start,
        existing,
        allow_short_run_fallback,
        false,
        false,
    )
}

/// 判断 text 是否以某个别名标记词结尾（避免把「又名」残留的「名」并入左侧名字）。
fn ends_with_alias_marker(text: &str) -> bool {
    ALIAS_MARKERS
        .iter()
        .chain(PREFIX_ALIAS_MARKERS.iter())
        .any(|marker| text.ends_with(marker))
}

fn choose_name_span(
    run: &str,
    absolute_start: usize,
    existing: &ExistingIndex,
    allow_short_run_fallback: bool,
    action_anchor: bool,
    speech_action: bool,
) -> Option<NameSpan> {
    let mut boundaries: Vec<usize> = run.char_indices().map(|(index, _)| index).collect();
    boundaries.push(run.len());
    let count = boundaries.len() - 1;
    if count < MIN_NAME_CHARS {
        return None;
    }

    let mut best: Option<(i32, usize, NameSpan)> = None;
    // 动作锚点只收 2–4 字姓名/称呼；长串极易把「没有回」「不再说」等
    // 动作短语尾部拼成假名字。纯 ASCII 姓名与显式别名句式不受 4 字限制。
    let ascii_run = run.chars().all(|character| character.is_ascii_alphanumeric());
    let max_len = count.min(if action_anchor && !ascii_run {
        4
    } else {
        MAX_ALGORITHM_NAME_CHARS
    });
    for length in MIN_NAME_CHARS..=max_len {
        let start_index = count - length;
        let start_in_run = boundaries[start_index];
        let candidate = run[start_in_run..].trim_matches(is_wrapping_quote);
        if candidate.is_empty() {
            continue;
        }
        let key = person_key(candidate);
        let existing_match = existing.by_key.contains_key(&key);
        let evidence = action_anchor && speech_action;
        if !existing_match && !is_person_name_candidate_with(candidate, evidence) {
            continue;
        }

        let surname = starts_with_compound_surname(candidate);
        let single_surname = starts_with_common_surname(candidate);
        let prefix_name = starts_with_common_name_prefix(candidate)
            && (prefix_name_is_plausible(candidate) || evidence);
        let whole_short_run = allow_short_run_fallback && start_index == 0 && count <= 4;
        let ascii_name = start_index == 0
            && candidate
                .chars()
                .all(|character| character.is_ascii_alphanumeric())
            && candidate
                .chars()
                .any(|character| character.is_ascii_alphabetic());
        if action_anchor
            && !(surname || single_surname || prefix_name || whole_short_run || ascii_name)
        {
            continue;
        }
        if !action_anchor
            && !(surname
                || single_surname
                || prefix_name
                || whole_short_run
                || existing_match
                || ascii_name)
        {
            continue;
        }

        let mut score = 0;
        if existing_match {
            score += 100;
        }
        if surname {
            score += 12;
        } else if single_surname {
            score += 8;
        }
        if prefix_name {
            score += 5;
        }
        if whole_short_run {
            score += 3;
        }
        score -= length as i32;

        let span = NameSpan {
            name: candidate.to_string(),
            start: absolute_start + start_in_run,
            end: absolute_start + start_in_run + candidate.len(),
        };
        let replace = match &best {
            None => true,
            Some((best_score, best_length, _)) => {
                score > *best_score || (score == *best_score && length > *best_length)
            }
        };
        if replace {
            best = Some((score, length, span));
        }
    }
    best.map(|(_, _, span)| span)
}

fn collect_action_candidates(
    text: &str,
    existing: &ExistingIndex,
    claimed_alias_keys: &HashSet<String>,
    candidates: &mut HashMap<String, CandidateState>,
) {
    let mut hits: Vec<(usize, usize)> = Vec::new();
    for action in ACTION_WORDS {
        for (start, _) in text.match_indices(action) {
            hits.push((start, start + action.len()));
        }
    }
    // 只保留未被更长动作词包含的命中，避免「说道」同时命中「说」「道」后
    // 把「陈道说」这类由相邻动作字拼出的假名字收进候选。
    hits.sort_unstable();
    hits.dedup();
    // 按起点升序、同起点长词优先扫描；reach 记录已见过的最大终点。
    // 与前一个命中区间重叠的命中（start < reach，如「冷笑道」同时命中「冷笑」「笑道」）
    // 直接丢弃，确保一个动作位置只保留一个锚点，避免产出「陈默冷」这类残缺候选。
    hits.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| left.1.cmp(&right.1))
    });
    let mut reach = 0;
    let mut maximal: Vec<(usize, usize)> = Vec::new();
    for (start, end) in hits {
        if start < reach {
            continue;
        }
        reach = end;
        maximal.push((start, end));
    }
    for (action_start, action_end) in maximal {
        let action_word: &str = &text[action_start..action_end];
        let speech_action = SPEECH_ACTION_WORDS.contains(&action_word);
        let run_start = action_run_start(text, action_start);
        if run_start == action_start {
            continue;
        }
        // 先试完整 run（如「陈微微」本身是姓名）；完整串不合法时，再逐级去掉
        // 紧贴动作词前的副词/方式词重试（如「陈默低声」→「陈默」）。
        let mut run_ends = vec![action_start];
        let mut run_end = action_start;
        while let Some(word) = trailing_adverb(text, run_start, run_end) {
            run_end -= word.len();
            if run_end > run_start {
                run_ends.push(run_end);
            }
        }
        let mut accepted: Option<NameSpan> = None;
        for run_end in run_ends {
            let run = &text[run_start..run_end];
            if !action_run_has_candidate_start(run) {
                continue;
            }
            let Some(span) = choose_name_span(run, run_start, existing, true, true, speech_action)
            else {
                continue;
            };
            let key = person_key(&span.name);
            if claimed_alias_keys.contains(&key)
                || existing.by_key.contains_key(&key)
                || !is_person_name_candidate_with(&span.name, speech_action)
            {
                continue;
            }
            accepted = Some(span);
            break;
        }
        let Some(span) = accepted else {
            continue;
        };
        record_candidate(candidates, existing, span.name, span.start, span.end);
    }
}

fn action_run_has_candidate_start(run: &str) -> bool {
    run.char_indices().any(|(index, character)| {
        if character == '阿'
            || character == '小'
            || character == '老'
            || character.is_ascii_alphabetic()
            || common_surname_set().contains(&character)
        {
            return true;
        }
        starts_with_compound_surname(&run[index..])
    })
}

fn action_run_start(text: &str, action_start: usize) -> usize {
    let mut start = action_start;
    let mut remaining = MAX_ALGORITHM_NAME_CHARS;
    while start > 0 && remaining > 0 {
        remaining -= 1;
        if let Some(last) = text[..start].chars().next_back() {
            if let Some(words) = action_words_ending_with(last) {
                if let Some(word) = words
                    .iter()
                    .filter(|word| text[..start].ends_with(**word))
                    .max_by_key(|word| word.len())
                {
                    return start - word.len();
                }
            }
        }
        let character = text[..start].chars().next_back().unwrap();
        if !is_name_character(character) || is_grammar_boundary(character) {
            break;
        }
        start -= character.len_utf8();
    }
    start
}

fn record_candidate(
    candidates: &mut HashMap<String, CandidateState>,
    existing: &ExistingIndex,
    name: String,
    start: usize,
    end: usize,
) {
    let key = person_key(&name);
    if key.is_empty() || existing.by_key.contains_key(&key) {
        return;
    }
    match candidates.get_mut(&key) {
        Some(candidate) => {
            if start < candidate.first_start
                || (start == candidate.first_start
                    && name.chars().count() > candidate.name.chars().count())
            {
                candidate.name = name;
                candidate.first_start = start;
                candidate.first_end = end;
            }
        }
        None => {
            candidates.insert(
                key,
                CandidateState {
                    name,
                    first_start: start,
                    first_end: end,
                    aliases: Vec::new(),
                },
            );
        }
    }
}

fn is_person_name_candidate(name: &str) -> bool {
    is_person_name_candidate_with(name, false)
}

/// `speech_action` 为真表示名字紧跟明确言语动作（说/道/问/答/喊/叫/喝/骂/叹/嘀咕/低语/开口…），
/// 此时阿/小/老前缀候选即使名字用字不在白名单里也接受（如「小柱子说」）；
/// 摇头/点头/皱眉/笑 等非言语动作不再放行。
fn is_person_name_candidate_with(name: &str, speech_action: bool) -> bool {
    let name = name.trim().trim_matches(is_wrapping_quote);
    let count = name.chars().count();
    if !(MIN_NAME_CHARS..=MAX_ALGORITHM_NAME_CHARS).contains(&count)
        || !name.chars().all(is_name_character)
        || !name.chars().any(|character| character.is_alphabetic())
        || name.contains('的')
        || name.chars().last().is_some_and(is_action_tail)
        || NON_NAME_PHRASES.iter().any(|phrase| name.contains(phrase))
        || action_like_words().any(|word| {
            word.chars().count() >= 2 && name.contains(word) && !adverb_given_name_covers(name, word)
        })
    {
        return false;
    }
    if starts_with_common_name_prefix(name) && !prefix_name_is_plausible(name) && !speech_action {
        return false;
    }
    if generic_person_word(name).is_some()
        || NON_PERSON_OBJECTS.iter().any(|word| name.contains(word))
        || ends_with_any(name, PERSON_SUFFIXES)
        || ends_with_any(name, STRONG_PLACE_SUFFIXES)
        || ends_with_any(name, LOCATIVE_SUFFIXES)
        || ends_with_any(name, OBJECT_SUFFIXES)
    {
        return false;
    }

    let surname_like = starts_with_common_surname(name) || starts_with_compound_surname(name);
    if !surname_like && ends_with_any(name, NATURAL_PLACE_SUFFIXES) {
        return false;
    }
    if !surname_like
        && name
            .chars()
            .next()
            .is_some_and(|character| "他她它我你这那某众一两几每各".contains(character))
    {
        return false;
    }
    true
}

fn alias_is_usable(alias: &str, primary_name: &str) -> bool {
    is_safe_alias(alias, primary_name)
}

fn name_is_usable(name: &str, existing: &ExistingIndex) -> bool {
    existing.by_key.contains_key(&person_key(name)) || is_person_name_candidate(name)
}

fn generic_person_word(name: &str) -> Option<&'static str> {
    GENERIC_PERSON_WORDS
        .iter()
        .copied()
        .find(|word| name == *word || (word.chars().count() >= 2 && name.contains(word)))
}

fn starts_with_common_surname(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|character| common_surname_set().contains(&character))
}

fn starts_with_compound_surname(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|character| compound_surname_initials().contains(&character))
        && COMPOUND_SURNAMES
            .iter()
            .any(|surname| name.starts_with(surname))
}

fn common_surname_set() -> &'static HashSet<char> {
    static SET: OnceLock<HashSet<char>> = OnceLock::new();
    SET.get_or_init(|| COMMON_SURNAMES.chars().collect())
}

fn compound_surname_initials() -> &'static HashSet<char> {
    static SET: OnceLock<HashSet<char>> = OnceLock::new();
    SET.get_or_init(|| {
        COMPOUND_SURNAMES
            .iter()
            .filter_map(|surname| surname.chars().next())
            .collect()
    })
}

/// 紧贴 `end` 前的副词/方式词（如「低声」「缓缓」「微微」）；用于在完整 run
/// 不合法时逐级回退，使「陈默低声说」收束为「陈默」，同时保留「陈微微」这类姓名。
fn trailing_adverb(text: &str, run_start: usize, end: usize) -> Option<&'static str> {
    ADVERB_WORDS
        .iter()
        .copied()
        .filter(|word| text[run_start..end].ends_with(word))
        .max_by_key(|word| word.len())
}

/// 叠字副词词形也可能是名字本身（「陈微微」「林默默」「欧阳轻轻」）：
/// 当 `word` 恰好是「姓氏 + 叠字」中的叠字名部分时，不按「名字夹带副词」否决。
fn adverb_given_name_covers(name: &str, word: &str) -> bool {
    if !ADVERB_WORDS.contains(&word) {
        return false;
    }
    let mut characters = word.chars();
    let (Some(first), Some(second)) = (characters.next(), characters.next()) else {
        return false;
    };
    if first != second || characters.next().is_some() {
        return false;
    }
    let Some(prefix) = name.strip_suffix(word) else {
        return false;
    };
    let mut prefix_characters = prefix.chars();
    let Some(first_prefix) = prefix_characters.next() else {
        return false;
    };
    if prefix_characters.next().is_none() {
        return common_surname_set().contains(&first_prefix);
    }
    COMPOUND_SURNAMES.iter().any(|surname| *surname == prefix)
}

fn action_words_ending_with(character: char) -> Option<&'static [&'static str]> {
    static MAP: OnceLock<HashMap<char, Vec<&'static str>>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map: HashMap<char, Vec<&'static str>> = HashMap::new();
        for word in ACTION_WORDS.iter().copied() {
            if word.chars().count() < 2 {
                continue;
            }
            if let Some(last) = word.chars().next_back() {
                map.entry(last).or_default().push(word);
            }
        }
        map
    })
    .get(&character)
    .map(Vec::as_slice)
}

fn starts_with_common_name_prefix(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|character| matches!(character, '阿' | '小' | '老'))
        && characters.next().is_some()
}

/// 阿/小/老 之后必须是常见名字用字或姓氏（如「小婉」「老陈」），
/// 否则只有人物专属动作证据才接受——避免「老树」「小猫」被当成角色。
fn prefix_name_is_plausible(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !matches!(first, '阿' | '小' | '老') {
        return false;
    }
    let rest: Vec<char> = characters.collect();
    if rest.is_empty() || rest.len() > 2 {
        return false;
    }
    if !rest
        .iter()
        .all(|character| is_cjk(*character) || character.is_ascii_alphabetic())
    {
        return false;
    }
    rest.iter().any(|character| {
        PREFIX_NAME_CHARS.contains(*character) || common_surname_set().contains(character)
    })
}

/// 动作锚点词 + 副词/方式词（用于「名字里不能夹带动作词」判定）。
fn action_like_words() -> impl Iterator<Item = &'static str> {
    ACTION_WORDS.iter().chain(ADVERB_WORDS.iter()).copied()
}

fn suffix_without_surname(name: &str, suffixes: &[&str]) -> bool {
    !starts_with_common_surname(name)
        && !starts_with_compound_surname(name)
        && ends_with_any(name, suffixes)
}

fn ends_with_any(value: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|suffix| value.ends_with(suffix))
}

fn is_action_tail(character: char) -> bool {
    "的是了着过在把被给和与向从到说走来去又便就都也很更最".contains(character)
}

fn is_name_character(character: char) -> bool {
    character.is_alphanumeric() || character == '·'
}

fn is_cjk(character: char) -> bool {
    matches!(
        character as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

fn is_grammar_boundary(character: char) -> bool {
    "的了着过地得是在从向与和跟对把将被给让叫使为有就也都又便却而且则因所其之等字号称作，。！？!?；;：:、,.()（）[]【】《》<>「」『』“”‘’\"'".contains(character)
}

fn is_clause_punctuation(character: char) -> bool {
    "，。！？!?；;：:、,.()（）[]【】《》<>".contains(character)
}

fn is_wrapping_quote(character: char) -> bool {
    "「」『』“”‘’\"'`".contains(character)
}

fn skip_spaces(value: &str, mut cursor: usize) -> usize {
    while cursor < value.len() {
        let character = value[cursor..].chars().next().unwrap();
        if !character.is_whitespace() {
            break;
        }
        cursor += character.len_utf8();
    }
    cursor
}

fn skip_spaces_and_punctuation(value: &str, mut cursor: usize) -> usize {
    while cursor < value.len() {
        let character = value[cursor..].chars().next().unwrap();
        if !character.is_whitespace()
            && !is_wrapping_quote(character)
            && !is_clause_punctuation(character)
        {
            break;
        }
        cursor += character.len_utf8();
    }
    cursor
}

fn right_name_after(value: &str, marker_end: usize) -> Option<NameSpan> {
    let cursor = skip_spaces_and_punctuation(value, marker_end);
    read_name_span(value, cursor, MAX_ALGORITHM_NAME_CHARS).map(|(span, _)| span)
}

fn read_name_span(value: &str, start: usize, max_chars: usize) -> Option<(NameSpan, usize)> {
    if start >= value.len() {
        return None;
    }
    let mut end = start;
    let mut count = 0;
    for (offset, character) in value[start..].char_indices() {
        if !is_name_character(character) || is_grammar_boundary(character) || count >= max_chars {
            break;
        }
        end = start + offset + character.len_utf8();
        count += 1;
    }
    if end == start {
        return None;
    }
    let name = value[start..end].trim_matches(is_wrapping_quote).to_string();
    let len = name.len();
    Some((
        NameSpan {
            name,
            start,
            end: start + len,
        },
        start + len,
    ))
}

fn contains_sentence_break(value: &str) -> bool {
    value
        .chars()
        .any(|character| matches!(character, '。' | '！' | '？' | '!' | '?' | '\n'))
}

fn describe_segment(text: &str, start: usize, end: usize, max_chars: usize) -> String {
    let start = clamp_char_boundary(text, start);
    let end = clamp_char_boundary(text, end).max(start);
    let mut left = start;
    while left > 0 {
        let character = text[..left].chars().next_back().unwrap();
        if matches!(character, '。' | '！' | '？' | '!' | '?' | '；' | ';' | '\n') {
            break;
        }
        left -= character.len_utf8();
    }
    let mut right = end;
    while right < text.len() {
        let character = text[right..].chars().next().unwrap();
        right += character.len_utf8();
        if matches!(character, '。' | '！' | '？' | '!' | '?' | '；' | ';' | '\n') {
            break;
        }
    }
    let sentence = text[left..right].trim();
    if sentence.chars().count() <= max_chars {
        return sentence.to_string();
    }

    let relative_start = text[left..start].chars().count();
    let focus_len = text[start..end].chars().count().max(1);
    let window_start = relative_start.saturating_sub(max_chars.saturating_sub(focus_len) / 2);
    let window_end = (window_start + max_chars).min(sentence.chars().count());
    sentence
        .chars()
        .skip(window_start)
        .take(window_end.saturating_sub(window_start))
        .collect::<String>()
        .trim()
        .to_string()
}

fn clamp_char_boundary(value: &str, mut index: usize) -> usize {
    index = index.min(value.len());
    while index > 0 && !value.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    value.chars().take(max_chars).collect()
}

fn push_unique(values: &mut Vec<String>, value: String) {
    let key = person_key(&value);
    if key.is_empty()
        || values.len() >= MAX_ALIASES_PER_CHARACTER
        || values.iter().any(|existing| person_key(existing) == key)
    {
        return;
    }
    values.push(value);
}

/// 解析 `existing_entities`（JSON 或 `角色: 陈默(别名:默哥)、…` 文本），
/// 返回 person_key → 归属角色主键（角色规范名的 person_key）。
fn existing_character_keys(existing_entities: Option<&str>) -> HashMap<String, String> {
    let Some(existing_entities) = existing_entities else {
        return HashMap::new();
    };
    let mut result = HashMap::new();
    if let Ok(Value::Object(object)) = serde_json::from_str::<Value>(existing_entities.trim()) {
        if let Some(characters) = object.get("characters").and_then(Value::as_array) {
            for character in characters {
                let Some(name) = character.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let owner = person_key(name);
                if owner.is_empty() {
                    continue;
                }
                insert_existing_name(&mut result, name, &owner);
                if let Some(aliases) = character.get("aliases").and_then(Value::as_array) {
                    for alias in aliases.iter().filter_map(Value::as_str) {
                        insert_existing_name(&mut result, alias, &owner);
                    }
                }
            }
        }
        return result;
    }

    for line in existing_entities.lines() {
        let line = line.trim_start();
        let Some(entries) = line
            .strip_prefix("角色:")
            .or_else(|| line.strip_prefix("角色："))
        else {
            continue;
        };
        for raw in entries.split('、') {
            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }
            let name_end = raw
                .find(|character| matches!(character, '(' | '（'))
                .unwrap_or(raw.len());
            let name = raw[..name_end].trim();
            let owner = person_key(name);
            if owner.is_empty() {
                continue;
            }
            insert_existing_name(&mut result, name, &owner);

            let alias_start = ["(别名:", "(别名：", "（别名:", "（别名："]
                .into_iter()
                .find_map(|prefix| raw.find(prefix).map(|index| index + prefix.len()));
            let Some(alias_start) = alias_start else {
                continue;
            };
            let alias_end = raw[alias_start..]
                .find(|character| matches!(character, ')' | '）'))
                .map(|offset| alias_start + offset)
                .unwrap_or(raw.len());
            for alias in raw[alias_start..alias_end].split(['/', '、', ',', '，']) {
                insert_existing_name(&mut result, alias, &owner);
            }
        }
    }
    result
}

fn insert_existing_name(result: &mut HashMap<String, String>, name: &str, owner: &str) {
    let name = name.trim();
    let key = person_key(name);
    if !key.is_empty() {
        result.entry(key).or_insert_with(|| owner.to_string());
    }
}

/// 计算某个角色（`own_key`）不能占用的别名集合：其他 AI 角色的主名、
/// 其他已有角色的名字/别名，以及本次响应里已经分配给其他角色的别名。
fn alias_forbidden_keys(
    own_key: &str,
    character_names: &HashSet<String>,
    existing_owner: &HashMap<String, String>,
    assigned_owner: &HashMap<String, String>,
) -> HashSet<String> {
    let mut forbidden: HashSet<String> = character_names
        .iter()
        .filter(|key| key.as_str() != own_key)
        .cloned()
        .collect();
    let own_existing_owner = existing_owner.get(own_key);
    for (key, owner) in existing_owner {
        if key == own_key {
            continue;
        }
        if own_existing_owner.is_some() && Some(owner) == own_existing_owner {
            continue;
        }
        forbidden.insert(key.clone());
    }
    for (key, owner) in assigned_owner {
        if owner != own_key {
            forbidden.insert(key.clone());
        }
    }
    forbidden
}

fn clean_aliases(
    raw: Option<&Value>,
    primary_name: &str,
    chapter_content: &str,
    forbidden_keys: &HashSet<String>,
) -> Vec<String> {
    let Some(items) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let compact_chapter = normalize_match_text(chapter_content);
    let primary_key = person_key(primary_name);
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for alias in items.iter().filter_map(Value::as_str) {
        let alias = alias.trim().trim_matches(is_wrapping_quote);
        if alias.is_empty() {
            continue;
        }
        let key = person_key(alias);
        if key.is_empty()
            || key == primary_key
            || forbidden_keys.contains(&key)
            || !is_safe_alias(alias, primary_name)
            || !compact_chapter.contains(&normalize_match_text(alias))
            || !seen.insert(key)
        {
            continue;
        }
        result.push(alias.to_string());
        if result.len() >= MAX_ALIASES_PER_CHARACTER {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_and_builds_person_keys() {
        assert_eq!(
            normalize_match_text("　陈 默\u{200B}，ＯＫ  "),
            "陈 默,ok"
        );
        assert_eq!(person_key("圣·玛丽"), "圣玛丽");
        assert_eq!(person_key(" 陈-默 "), "陈默");
    }

    #[test]
    fn alias_safety_rejects_generic_terms_and_accepts_nicknames() {
        for alias in [
            "少年",
            "黑衣人",
            "爷爷",
            "铁匠",
            "女朋友",
            "他",
            "青云宗",
            "藏经阁",
            "大嗓门",
            "天才",
        ] {
            assert!(!is_safe_alias(alias, "陈默"), "{alias}");
        }
        for alias in ["默哥", "小陈", "青姐", "虎子", "玉面狐狸", "李老四", "及时雨"] {
            assert!(is_safe_alias(alias, "陈默"), "{alias}");
        }
        assert!(!is_safe_alias("陈默", "陈默"));
        assert!(is_safe_alias(&"默".repeat(20), "陈默"));
        assert!(!is_safe_alias(&"默".repeat(21), "陈默"));
    }

    #[test]
    fn scans_explicit_character_and_alias_patterns() {
        let result = scan_characters(
            "诸葛亮走进草庐，诸葛亮字孔明，号卧龙。宋江走进酒楼，宋江绰号及时雨。陈默，人称默哥。大家称沈青为青姐。",
            &[],
        );
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert!(names.contains(&"诸葛亮"), "{names:?}");
        assert!(names.contains(&"宋江"), "{names:?}");
        assert!(names.contains(&"陈默"), "{names:?}");
        let zhuge = result
            .entities
            .iter()
            .find(|entity| entity.name == "诸葛亮")
            .unwrap();
        assert_eq!(zhuge.aliases, vec!["孔明", "卧龙"]);
        let chen = result
            .entities
            .iter()
            .find(|entity| entity.name == "陈默")
            .unwrap();
        assert_eq!(chen.aliases, vec!["默哥"]);
        let shen = result
            .entities
            .iter()
            .find(|entity| entity.name == "沈青")
            .unwrap();
        assert_eq!(shen.aliases, vec!["青姐"]);
    }

    #[test]
    fn existing_alias_gets_alias_match_instead_of_duplicate_entity() {
        let result = scan_characters(
            "陈默，人称默哥，走进客栈。默哥坐下。",
            &[ExistingCharacter {
                name: "陈默".into(),
                aliases: vec![],
            }],
        );
        assert!(result.entities.iter().all(|entity| entity.name != "陈默"));
        assert_eq!(result.alias_matches.len(), 1);
        assert_eq!(result.alias_matches[0].primary_name, "陈默");
        assert_eq!(result.alias_matches[0].aliases, vec!["默哥"]);
    }

    #[test]
    fn known_alias_is_not_returned_as_new_character() {
        let result = scan_characters(
            "默哥走进客栈，四下看了看。",
            &[ExistingCharacter {
                name: "陈默".into(),
                aliases: vec!["默哥".into()],
            }],
        );
        assert!(result.entities.is_empty());
        assert!(result.alias_matches.is_empty());
    }

    #[test]
    fn rejects_pronouns_roles_places_and_descriptions() {
        let result = scan_characters(
            "少年站在山崖边，黑衣人从松林里走出。那人冷笑。爷爷叹了口气，女朋友拉着他。",
            &[],
        );
        assert!(result.entities.is_empty(), "{:?}", result.entities);
    }

    #[test]
    fn long_unpunctuated_runs_are_bounded() {
        let repeated_action = "说".repeat(100_000);
        let result = scan_characters(&repeated_action, &[]);
        assert!(result.entities.is_empty());

        let text = format!("{}走进客栈。", "前".repeat(100_000));
        let result = scan_characters(&text, &[]);
        assert!(result.entities.is_empty(), "{:?}", result.entities);
    }

    #[test]
    fn ai_filter_keeps_safe_grounded_aliases_only() {
        let mut data = json!({
            "entities": [
                {"type":"character","name":"陈默","aliases":["默哥","「默哥」","少年","陈星"]},
                {"type":"character","name":"陈星"},
                {"type":"item","name":"玄铁匣","aliases":["默哥"]}
            ],
            "aliasMatches": [
                {"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥","少年","陈默"],"context":"陈默，人称默哥"},
                {"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥"],"context":"重复"},
                {"aliasType":"alias_match","primaryName":"苏婉","aliases":["婉姐"],"context":"无依据"}
            ]
        });
        filter_scan_characters(&mut data, "陈默，人称默哥。陈星走来。少年站着。", None);
        assert_eq!(data["entities"][0]["aliases"], json!(["默哥"]));
        assert_eq!(data["entities"][1]["aliases"], json!([]));
        assert!(data["entities"][2].get("aliases").is_none());
        assert_eq!(data["aliasMatches"].as_array().unwrap().len(), 1);
        assert_eq!(data["aliasMatches"][0]["aliases"], json!(["默哥"]));
    }

    #[test]
    fn ai_filter_accepts_primary_from_existing_prompt() {
        let mut data = json!({
            "entities": [],
            "aliasMatches": [
                {"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥"],"context":"默哥来了"}
            ]
        });
        filter_scan_characters(&mut data, "默哥来了。", Some("角色: 陈默(别名:默哥)"));
        assert_eq!(data["aliasMatches"][0]["primaryName"], "陈默");
        assert_eq!(data["aliasMatches"][0]["aliases"], json!(["默哥"]));
    }

    #[test]
    fn ai_filter_enforces_alias_limits_context_and_dedupe() {
        let aliases: Vec<String> = (1..=55).map(|index| format!("默{index}")).collect();
        let long_alias = "默".repeat(21);
        let chapter = format!(
            "陈默 少年 {} {}",
            aliases.join(" "),
            long_alias
        );

        let mut matches = vec![
            json!({"aliasType":"other","primaryName":"陈默","aliases":["默1"],"context":"类型错误"}),
            json!({"aliasType":"alias_match","primaryName":"陈默","aliases":["陈默"],"context":"与主名相同"}),
            json!({"aliasType":"alias_match","primaryName":"陈默","aliases":["少年"],"context":"泛称"}),
            json!({"aliasType":"alias_match","primaryName":"陈默","aliases":[long_alias],"context":"超长别名"}),
            json!({"aliasType":"alias_match","primaryName":"陈默","aliases":[42],"context":"非字符串"}),
        ];
        for (index, alias) in aliases.iter().enumerate() {
            let context = if index == 0 {
                "上".repeat(300)
            } else {
                format!("陈默，人称{alias}")
            };
            matches.push(json!({
                "aliasType": "alias_match",
                "primaryName": "陈默",
                "aliases": [alias],
                "context": context
            }));
        }
        // 同一 (primary, alias) 的重复行必须去重。
        matches.push(json!({
            "aliasType": "alias_match",
            "primaryName": "陈默",
            "aliases": ["默1"],
            "context": "重复"
        }));

        let mut entity_aliases = aliases.iter().cloned().collect::<Vec<_>>();
        entity_aliases.extend((56..=60).map(|index| format!("默{index}")));
        entity_aliases.push("少年".into());
        entity_aliases.push("陈默".into());
        let mut data = json!({
            "entities": [
                {"type":"character","name":"陈默","aliases":entity_aliases},
                {"type":"item","name":"玄铁匣","aliases":["默1"]}
            ],
            "aliasMatches": matches
        });

        filter_scan_characters(&mut data, &chapter, None);

        let entity_aliases = data["entities"][0]["aliases"].as_array().unwrap();
        assert_eq!(entity_aliases.len(), 50);
        assert!(entity_aliases.iter().all(|alias| {
            let alias = alias.as_str().unwrap();
            alias.chars().count() >= 2 && alias.chars().count() <= 20
        }));
        assert!(data["entities"][1].get("aliases").is_none());

        let matches = data["aliasMatches"].as_array().unwrap();
        assert_eq!(matches.len(), 50);
        assert_eq!(matches[0]["aliases"], json!(["默1"]));
        assert_eq!(matches[0]["context"].as_str().unwrap().chars().count(), 200);
        assert!(matches.iter().all(|item| item["aliasType"] == "alias_match"));
        let mut pairs = HashSet::new();
        for item in matches {
            for alias in item["aliases"].as_array().unwrap() {
                assert!(pairs.insert(alias.as_str().unwrap().to_string()));
            }
        }
        assert!(!pairs.contains("少年"));
        assert!(!pairs.contains("陈默"));
        assert!(!pairs.contains(&long_alias));
    }

    #[test]
    fn ai_filter_matches_qa_alias_cases() {
        let cases = [
            (
                "AI-A01",
                "陈默，人称默哥。",
                None,
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥"],"context":"陈默，人称默哥"}]),
                json!([{"primaryName":"陈默","aliases":["默哥"]}]),
            ),
            (
                "AI-A02",
                "陈默走了进来。",
                None,
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥"],"context":"无依据"}]),
                json!([]),
            ),
            (
                "AI-A03",
                "陈默，人称陈默。",
                None,
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["陈默"],"context":"陈默，人称陈默"}]),
                json!([]),
            ),
            (
                "AI-A04",
                "陈默的爷爷来了。",
                None,
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["爷爷"],"context":"陈默的爷爷来了"}]),
                json!([]),
            ),
            (
                "AI-A05",
                "陈默是一名铁匠。",
                None,
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["铁匠"],"context":"陈默是一名铁匠"}]),
                json!([]),
            ),
            (
                "AI-A06",
                "陈默看着他。",
                None,
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["他"],"context":"陈默看着他"}]),
                json!([]),
            ),
            (
                "AI-A07",
                "青云宗弟子陈默走进藏经阁。",
                None,
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["青云宗"],"context":"青云宗弟子陈默"}]),
                json!([]),
            ),
            (
                "AI-A08",
                "苏婉来了。",
                None,
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥"],"context":"无依据"}]),
                json!([]),
            ),
            (
                "AI-A09",
                "默哥来了。",
                Some("角色: 陈默(别名:默哥)"),
                json!([{"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥"],"context":"默哥来了"}]),
                json!([{"primaryName":"陈默","aliases":["默哥"]}]),
            ),
            (
                "AI-A10",
                "陈默，人称默哥。",
                None,
                json!([
                    {"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥"],"context":"陈默，人称默哥"},
                    {"aliasType":"alias_match","primaryName":"陈默","aliases":["默哥"],"context":"重复"}
                ]),
                json!([{"primaryName":"陈默","aliases":["默哥"]}]),
            ),
        ];
        for (id, chapter, existing, matches, expected) in cases {
            let mut data = json!({"entities": [], "aliasMatches": matches});
            filter_scan_characters(&mut data, chapter, existing);
            let actual = data["aliasMatches"].as_array().unwrap();
            let expected = expected.as_array().unwrap();
            assert_eq!(actual.len(), expected.len(), "{id}: {data}");
            for (actual, expected) in actual.iter().zip(expected) {
                assert_eq!(actual["primaryName"], expected["primaryName"], "{id}: {data}");
                for alias in expected["aliases"].as_array().unwrap() {
                    assert!(
                        actual["aliases"].as_array().unwrap().contains(alias),
                        "{id}: {data}"
                    );
                }
            }
        }

        // AI-A11：实体别名混入泛称只保留合法项。
        let mut data = json!({
            "entities": [
                {"type":"character","name":"陈默","aliases":["默哥","少年"],"description":"陈默，人称默哥"}
            ]
        });
        filter_scan_characters(&mut data, "陈默，人称默哥。少年走了过来。", None);
        assert_eq!(data["entities"][0]["aliases"], json!(["默哥"]));
    }

    #[test]
    fn prefix_nicknames_need_plausible_name_chars_or_person_actions() {
        // 反例：普通景物/动物 + 副词、方式动作或非言语动作（摇头/点头/走进/抬头），不得产出角色。
        let result = scan_characters("村口的老树缓缓摇晃。小猫走了进来。小狗抬头看着他。", &[]);
        assert!(result.entities.is_empty(), "{:?}", result.entities);
        let result = scan_characters("老树摇头。小猫点头。", &[]);
        assert!(result.entities.is_empty(), "{:?}", result.entities);

        // 正例：阿/小/老 + 常见名字用字（或姓氏）+ 言语/动作证据。
        let result = scan_characters("老陈说道：“走。”小婉笑了。阿福点头。", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["老陈", "小婉", "阿福"], "{names:?}");

        // 名字用字不在白名单时，只有明确言语动词（说/道/问/答/喊/叫/喝/骂/叹/嘀咕/低语/开口…）可作证据。
        let result = scan_characters("小柱子说：“走。”", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert!(names.contains(&"小柱子"), "{names:?}");
    }

    #[test]
    fn adverb_before_action_does_not_hide_name() {
        for text in [
            "陈默低声说：“走。”",
            "陈默沉声说：“走。”",
            "陈默缓缓开口。",
            "陈默微微点头。",
            "陈默轻轻说。",
        ] {
            let result = scan_characters(text, &[]);
            let names: Vec<&str> = result
                .entities
                .iter()
                .map(|entity| entity.name.as_str())
                .collect();
            assert_eq!(names, vec!["陈默"], "{text}: {names:?}");
        }
    }

    #[test]
    fn overlapping_action_words_do_not_produce_partial_names() {
        let result = scan_characters("陈默冷笑道：“好。”", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["陈默"], "{names:?}");

        // 既有 说 / 道 / 笑道 / 说道 回归。
        let result = scan_characters(
            "陈默说道：“走。”苏婉笑道：“好。”林疏道：“嗯。”",
            &[],
        );
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["陈默", "苏婉", "林疏"], "{names:?}");
    }

    #[test]
    fn common_names_with_single_char_suffix_are_not_rejected() {
        let result = scan_characters("李丹说道：“好。”张兵点头。", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["李丹", "张兵"], "{names:?}");

        // 多字词/整词仍然否决。
        for name in ["士兵", "丹药", "石头", "老汉"] {
            assert!(!is_person_name_candidate(name), "{name}");
        }
        for name in ["李丹", "张兵", "老陈", "小婉", "阿福"] {
            assert!(is_person_name_candidate(name), "{name}");
        }
    }

    #[test]
    fn ascii_names_and_aliases_are_supported() {
        let result = scan_characters("Bob说道：“走。”陈默，人称Boss。", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert!(names.contains(&"Bob"), "{names:?}");
        let chen = result
            .entities
            .iter()
            .find(|entity| entity.name == "陈默")
            .unwrap();
        assert_eq!(chen.aliases, vec!["Boss"]);
        assert!(is_safe_alias("Boss", "陈默"));
        assert!(!is_safe_alias("123", "陈默"));
        assert!(!is_person_name_candidate("123"));
    }

    #[test]
    fn alias_is_owned_by_one_character_only() {
        let result = scan_characters("陈默，又名阿默。林疏，又名阿默。", &[]);
        let chen = result
            .entities
            .iter()
            .find(|entity| entity.name == "陈默")
            .unwrap();
        assert_eq!(chen.aliases, vec!["阿默"]);
        let lin = result
            .entities
            .iter()
            .find(|entity| entity.name == "林疏")
            .unwrap();
        assert!(lin.aliases.is_empty(), "{:?}", lin.aliases);
    }

    #[test]
    fn ai_filter_uses_global_alias_ownership() {
        // 已有角色 陈默：AI 给林疏别名「陈默」必须被过滤。
        let mut data = json!({
            "entities": [
                {"type":"character","name":"林疏","aliases":["陈默","阿默"]},
                {"type":"character","name":"陈默","aliases":[]}
            ],
            "aliasMatches": []
        });
        filter_scan_characters(
            &mut data,
            "林疏来了，陈默来了，阿默也来了。",
            Some("角色: 陈默(别名:默哥)"),
        );
        assert_eq!(data["entities"][0]["aliases"], json!(["阿默"]), "{data}");

        // 同一响应里两个角色抢同一个别名：先出现的拿到，后者丢弃。
        let mut data = json!({
            "entities": [
                {"type":"character","name":"林疏","aliases":["阿默"]},
                {"type":"character","name":"苏婉","aliases":["阿默"]}
            ],
            "aliasMatches": [
                {"aliasType":"alias_match","primaryName":"陈默","aliases":["阿默"],"context":"陈默，又名阿默"}
            ]
        });
        filter_scan_characters(&mut data, "林疏，又名阿默。苏婉来了。陈默来了。", None);
        assert_eq!(data["entities"][0]["aliases"], json!(["阿默"]), "{data}");
        assert_eq!(data["entities"][1]["aliases"], json!([]), "{data}");
        assert_eq!(data["aliasMatches"], json!([]), "{data}");
    }

    #[test]
    fn existing_character_input_is_length_bounded() {
        let long_name = "长".repeat(30);
        let long_alias = "别".repeat(30);
        let value = json!([
            {"name": long_name, "aliases": ["默哥"]},
            {"name": "陈默", "aliases": [long_alias, "默哥", "单"]},
            {"name": "  ", "aliases": []}
        ]);
        let parsed = parse_existing_characters(Some(&value));
        assert_eq!(parsed.len(), 1, "{parsed:?}");
        assert_eq!(parsed[0].name, "陈默");
        assert_eq!(parsed[0].aliases, vec!["默哥"]);
    }

    #[test]
    fn reduplicated_adverb_forms_can_be_given_names() {
        let result = scan_characters(
            "陈微微说：“走。”林默默说：“嗯。”王轻轻说：“好。”赵缓缓说：“来。”",
            &[],
        );
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["陈微微", "林默默", "王轻轻", "赵缓缓"], "{names:?}");

        // 姓名 + 副词作状语时，仍取姓名。
        let result = scan_characters("陈微微低声说：“走。”", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["陈微微"], "{names:?}");

        let result = scan_characters("老陈低声说：“走。”", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["老陈"], "{names:?}");
    }

    #[test]
    fn alias_chains_do_not_leave_marker_residue_names() {
        let result = scan_characters("林疏，又名阿默，人称阿疏。", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["林疏"], "{names:?}");
        assert_eq!(result.entities[0].aliases, vec!["阿默", "阿疏"]);
        assert!(!names.iter().any(|name| name.contains("名阿默")), "{names:?}");

        let result = scan_characters("陈默，又名默哥，人称默爷。", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["陈默"], "{names:?}");
        assert_eq!(result.entities[0].aliases, vec!["默哥", "默爷"]);

        // 已有角色：新别名进入 aliasMatches（每个别名一行），不新建角色。
        let result = scan_characters(
            "林疏，又名阿默，人称阿疏。",
            &[ExistingCharacter {
                name: "林疏".into(),
                aliases: vec![],
            }],
        );
        assert!(result.entities.is_empty(), "{:?}", result.entities);
        let matched: Vec<&str> = result
            .alias_matches
            .iter()
            .flat_map(|item| item.aliases.iter().map(String::as_str))
            .collect();
        assert_eq!(matched.len(), 2, "{:?}", result.alias_matches);
        assert!(
            matched.contains(&"阿默") && matched.contains(&"阿疏"),
            "{:?}",
            result.alias_matches
        );
    }

}
