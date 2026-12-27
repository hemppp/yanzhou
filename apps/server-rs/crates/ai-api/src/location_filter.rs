use std::collections::HashSet;

use serde_json::Value;

const WRAPPING_PAIRS: &[(&str, &str)] = &[
    ("「", "」"),
    ("『", "』"),
    ("“", "”"),
    ("‘", "’"),
    ("《", "》"),
    ("〈", "〉"),
    ("【", "】"),
    ("[", "]"),
    ("（", "）"),
    ("(", ")"),
    ("<", ">"),
    ("{", "}"),
    ("\"", "\""),
    ("'", "'"),
];

const MOTION_PREFIXES: &[&str] = &[
    "位于", "来到", "走进", "走入", "进入", "回到", "返回", "前往", "赶往", "抵达",
    "到达", "离开", "通往", "通向", "靠近", "路过", "经过", "站在", "坐在", "停在", "在",
    "于",
];

const RELATIONAL_SUFFIXES: &[&str] = &[
    "附近", "周围", "周边", "一带", "旁边", "边上", "左边", "右边", "左侧", "右侧",
    "东边", "西边", "南边", "北边", "东侧", "西侧", "南侧", "北侧", "东面", "西面",
    "南面", "北面", "前方", "后方", "内侧", "外侧", "上方", "下方", "左右", "身边",
    "身旁", "身侧", "身后", "身前", "面前", "眼前", "脚下", "头顶", "怀里", "怀中",
    "手中", "手上", "肩上", "背上", "耳边", "脚边", "门口", "门前", "窗外", "门外",
    "屋里", "屋内", "院里", "院内", "上空", "里面", "外面", "深处", "之上", "之下",
    "之中", "以内", "以外",
];

const RELATIVE_CHECK_SUFFIXES: &[&str] = &[
    "这里", "那里", "此处", "该处", "某处", "别处", "何处", "哪里", "原地", "身边", "身旁",
    "身侧", "身后", "身前", "面前", "眼前", "脚下", "头顶", "空中", "半空", "天空", "地下",
    "地面", "水面", "水中", "水里", "窗外", "门外", "屋里", "屋内", "院里", "院内", "楼下",
    "楼上", "街上", "路上", "途中", "半路", "四周", "周围", "附近", "远处", "近处", "远方",
    "对面", "背后", "旁边", "边上", "深处", "尽头", "边缘", "角落", "东边", "西边", "南边",
    "北边", "东侧", "西侧", "南侧", "北侧", "东面", "西面", "南面", "北面", "左边", "右边",
    "左侧", "右侧", "前方", "后方", "内侧", "外侧", "上方", "下方", "左右", "怀里", "怀中",
    "手中", "手上", "肩头", "肩上", "背上", "耳边", "脚边",
];

const PERSON_WORDS: &[&str] = &[
    "众人", "人群", "路人", "行人", "士兵", "守卫", "卫兵", "仆人", "掌柜", "老板",
    "医生", "护士", "警察", "学生", "老师", "孩子", "老人", "女人", "男人", "少年",
    "少女", "青年", "敌人", "对手", "同伴", "家人", "亲人", "朋友", "客人", "顾客",
    "村民", "居民", "市民", "人们", "大家", "自己", "对方", "他们", "她们", "我们",
    "你们", "他", "她", "它", "你", "我", "老者", "老妇", "妇人", "男子", "女子",
    "孩童", "小孩", "弟子", "长老", "掌门", "宗主", "族长", "修士", "武者", "法师",
    "道士", "和尚", "尼姑", "商贩", "摊贩", "小贩", "伙计", "小二", "船夫", "车夫",
    "信使", "使者", "刺客", "杀手", "强盗", "土匪", "乞丐", "流民", "难民", "将领",
    "军官", "侍卫", "随从", "护卫", "门卫", "哨兵", "黑衣人", "白衣人", "灰衣人",
    "蒙面人", "黑袍人", "壮汉", "大汉", "侍女", "丫鬟", "仆役", "勇士", "骑士", "大夫",
    "夫人", "丈夫", "妻子", "汉子", "爷爷", "奶奶", "外公", "外婆", "父亲", "母亲", "爸爸",
    "妈妈", "哥哥", "姐姐", "弟弟", "妹妹", "儿子", "女儿", "叔叔", "阿姨", "祖父", "祖母",
    "伯父", "伯母", "叔父", "婶婶", "舅舅", "舅妈", "姑姑", "姑父", "姨妈", "姨父", "兄弟",
    "姐妹", "孙子", "孙女",
];

const PERSON_SUFFIX_MULTI: &[&str] = &[
    "众人", "人群", "路人", "行人", "士兵", "守卫", "卫兵", "仆人", "掌柜", "老板",
    "医生", "护士", "警察", "学生", "老师", "孩子", "老人", "女人", "男人", "少年",
    "少女", "青年", "敌人", "对手", "同伴", "家人", "亲人", "朋友", "客人", "顾客",
    "村民", "居民", "市民", "人们", "大家", "自己", "对方", "老者", "老妇", "妇人",
    "男子", "女子", "孩童", "小孩", "弟子", "长老", "掌门", "宗主", "族长", "修士",
    "武者", "法师", "道士", "和尚", "尼姑", "商贩", "摊贩", "小贩", "伙计", "小二",
    "船夫", "车夫", "信使", "使者", "刺客", "杀手", "强盗", "土匪", "乞丐", "流民",
    "难民", "将领", "军官", "侍卫", "随从", "护卫", "门卫", "哨兵", "侍女", "丫鬟",
    "仆役", "老爷爷", "老奶奶", "老爷子", "老太太", "老大爷", "老大娘", "老伯", "老叔",
];

const PERSON_SUFFIX_SINGLE: &[&str] = &["人", "者", "员", "兵", "士", "夫", "妇", "翁", "汉", "婆", "匠"];

const TIME_WORDS: &[&str] = &[
    "清晨", "黎明", "拂晓", "早晨", "上午", "中午", "正午", "下午", "傍晚", "黄昏",
    "夜晚", "夜里", "深夜", "半夜", "午夜", "凌晨", "白天", "黑夜", "天亮", "天黑",
    "春天", "夏天", "秋天", "冬天", "春季", "夏季", "秋季", "冬季", "季节", "当年",
    "那年", "这年", "今年", "去年", "明年", "过去", "未来", "现在", "此刻", "如今",
    "当时", "瞬间", "片刻", "不久", "从前", "后来", "雨夜", "雪夜", "风夜", "半晌",
    "良久", "许久", "须臾", "霎时", "刹那", "一瞬", "一会儿", "一时", "多时", "入夜",
    "破晓", "日出", "日落", "子时", "丑时", "寅时", "卯时", "辰时", "巳时", "午时",
    "未时", "申时", "酉时", "戌时", "亥时", "三更", "五更", "初更", "前半夜", "后半夜",
];

const TIME_SUFFIXES: &[&str] = &[
    "清晨", "黎明", "拂晓", "早晨", "上午", "中午", "正午", "下午", "傍晚", "黄昏",
    "夜晚", "夜里", "深夜", "半夜", "午夜", "凌晨", "白天", "黑夜", "天亮", "天黑",
    "春天", "夏天", "秋天", "冬天", "春季", "夏季", "秋季", "冬季", "雨夜", "雪夜",
    "风夜", "半晌", "良久", "许久", "须臾", "霎时", "刹那", "一瞬", "一会儿", "入夜",
    "破晓", "日出", "日落", "子时", "丑时", "寅时", "卯时", "辰时", "巳时", "午时",
    "未时", "申时", "酉时", "戌时", "亥时", "三更", "五更", "初更", "前半夜", "后半夜",
    "年前", "年后", "月前", "月后", "日前", "日后", "天前", "天后", "次日", "翌日",
    "第二天", "第三天", "数日后", "多年后", "这一刻", "那一刻",
];

const RELATIVE_WORDS: &[&str] = &[
    "这里", "那里", "此处", "该处", "某处", "别处", "何处", "哪里", "哪儿", "原地",
    "身边", "身旁", "身侧", "身后", "身前", "面前", "眼前", "脚下", "头顶", "空中",
    "半空", "天空", "地下", "地面", "水面", "水中", "水里", "窗外", "门外", "屋里",
    "屋内", "院里", "院内", "楼下", "楼上", "街上", "路上", "途中", "半路", "四周",
    "周围", "附近", "远处", "近处", "远方", "对面", "背后", "旁边", "边上", "深处",
    "尽头", "边缘", "角落", "中央", "中心", "中间", "内部", "外部", "门口", "门前",
    "城里", "城外", "山上", "山下", "河边", "湖边", "海边", "桥头", "桥下", "林间",
    "田间", "室内", "室外", "东边", "西边", "南边", "北边", "东侧", "西侧", "南侧",
    "北侧", "东面", "西面", "南面", "北面", "左边", "右边", "左侧", "右侧", "前方",
    "后方", "内侧", "外侧", "上方", "下方", "底下", "顶上", "怀里", "怀中", "手中",
    "手上", "肩头", "肩上", "背上", "耳边", "脚边", "全城", "满城", "里面", "外面",
    "上空", "之上", "之下", "之中", "以内", "以外", "一带", "周边",
];

const GENERIC_TERRAIN_WORDS: &[&str] = &[
    "主峰", "山峰", "山崖", "悬崖", "峭壁", "崖顶", "崖底", "松林", "树林", "竹林",
    "密林", "森林", "长街", "大街", "小巷", "山道", "山路", "石阶", "山门", "门口",
    "空地", "广场", "林间", "荒野", "旷野", "平原", "山林", "山谷", "山脚", "山顶",
    "高处", "深处", "远处", "近处", "四周", "殿内", "屋内", "巨石", "大石头", "大树",
    "草丛", "官道", "山洞", "云海", "驿站", "寨门", "城门", "岔路",
];

const EVENT_WORDS: &[&str] = &[
    "会议", "宴会", "婚礼", "葬礼", "仪式", "战斗", "战争", "战役", "冲突", "谈判",
    "交易", "拍卖会", "聚会", "酒会", "舞会", "庆典", "祭祀", "审判", "调查", "约会",
    "比赛", "考试", "任务", "事件", "事故", "案件", "危机", "阴谋", "计划", "真相",
    "秘密", "回忆", "记忆", "梦境", "幻觉", "死亡", "重生", "穿越", "觉醒", "突破",
    "晋级", "升级", "顿悟", "大战", "决战", "决斗", "厮杀", "追杀", "逃亡", "袭击",
    "伏击", "突袭", "爆炸", "火灾", "地震", "洪水", "瘟疫", "风暴", "暴乱", "叛乱",
    "起义", "革命", "法事", "丧礼", "喜宴", "寿宴", "婚宴", "晚宴", "早朝", "朝会",
    "集会", "游行", "罢工", "处决", "行刑", "祭典", "赶路", "露营",
];

const EVENT_SUFFIXES: &[&str] = &[
    "会议", "宴会", "婚礼", "葬礼", "仪式", "战斗", "战争", "战役", "冲突", "谈判",
    "拍卖会", "聚会", "酒会", "舞会", "庆典", "祭祀", "审判", "约会", "比赛", "考试",
    "任务", "事件", "事故", "案件", "危机", "阴谋", "计划", "真相", "秘密", "回忆",
    "记忆", "梦境", "幻觉", "大战", "决战", "决斗", "厮杀", "追杀", "逃亡", "袭击",
    "伏击", "突袭", "爆炸", "火灾", "地震", "洪水", "瘟疫", "风暴", "暴乱", "叛乱",
    "起义", "革命", "法事", "丧礼", "喜宴", "寿宴", "婚宴", "晚宴", "早朝", "朝会",
    "集会", "游行", "罢工", "处决", "行刑", "祭典",
];

const ORG_SUFFIXES: &[&str] = &[
    "公司", "集团", "协会", "委员会", "联盟", "政府", "军队", "部队", "帮派", "帮会",
    "帮", "派", "教", "社团", "俱乐部", "组织", "小分队", "团队", "队伍", "门派", "宗门",
    "家族", "世家", "商会", "公会", "教会", "军团", "兵团", "联军", "大军", "舰队",
    "战队", "董事会", "议会", "国会", "内阁", "朝廷",
];

const ABSTRACT_WORDS: &[&str] = &[
    "世界", "人间", "世间", "天地", "空间", "虚空", "境界", "领域", "位面", "宇宙",
    "命运", "时间", "生命", "灵魂", "意识", "精神", "内心", "心中", "脑海", "心里",
    "黑暗", "光明", "寂静", "沉默", "气息", "气场", "轮回", "天道", "大道", "法则",
    "规则", "幻象", "幻影", "潜意识", "宿命", "气数", "命数", "天意", "因果", "彼岸",
    "极乐", "虚无", "混沌", "时空", "次元", "结界", "地点", "地方", "位置", "现场",
    "目的地", "所在地", "聚集地", "集合地", "藏身处", "落脚点", "根据地",
];

const SENSORY_SUFFIXES: &[&str] = &[
    "声", "音", "气味", "味道", "气息", "杀气", "杀意", "寒意", "暖意", "光", "光晕",
    "光芒", "火光", "灯光", "烛光", "星光", "月光", "阳光", "影子", "阴影", "风", "雨",
    "雪", "雾", "霾", "烟", "烟雾", "血腥味", "香气", "闪电", "雷电", "雷声", "惊雷",
    "闷雷", "电流", "电弧", "朝露", "寒露", "露水", "晚霞", "朝霞", "彩霞", "霞光", "彩虹",
];

const OBJECT_SUFFIXES: &[&str] = &[
    "剑", "刀", "枪", "弓", "弩", "箭", "戟", "鞭", "棍", "锤", "斧", "钺", "钩", "叉",
    "锏", "棒", "匕首", "长矛", "暗器", "飞刀", "手雷", "炸弹", "甲", "盔", "盾", "袍",
    "衫", "裙", "冠", "靴", "鞋", "袜", "披风", "斗篷", "手镯", "项链", "玉佩", "戒指",
    "扳指", "面具", "吊坠", "香囊", "荷包", "玉镯", "丹药", "丹", "丸", "散", "膏", "药水",
    "药剂", "解药", "毒药", "灵药", "草药", "秘籍", "卷轴", "玉简", "竹简", "秘典", "书册",
    "典籍", "古籍", "藏宝图", "通缉令", "令牌", "信物", "虎符", "印章", "玉玺", "腰牌",
    "徽章", "宝石", "晶石", "灵石", "灵晶", "夜明珠", "金条", "钥匙", "铜镜", "古镜",
    "罗盘", "机甲", "轮椅", "无人机", "剑鞘", "丹炉", "阵盘", "符箓", "符纸", "电池", "芯片",
    "无线电", "终端", "手电", "火把", "火折子", "扳手", "算盘", "骰子",
];

const TECHNIQUE_SUFFIXES: &[&str] = &[
    "心法", "身法", "步法", "剑法", "刀法", "拳法", "掌法", "腿法", "枪法", "棍法",
    "功法", "法术", "秘术", "咒术", "符术", "神通", "剑招", "刀招", "招式", "阵法",
    "秘技", "武技", "技能", "法", "术", "诀", "谱", "招",
];

const ENERGY_SUFFIXES: &[&str] = &[
    "之力", "灵气", "真气", "灵力", "内力", "法力", "元力", "斗气", "血气", "魔气", "妖气",
    "仙气", "煞气", "邪气", "怨气", "尸气", "死气", "神识", "精神力", "气运", "机缘",
    "悟性", "根骨", "灵根", "修为", "境界", "气场", "力量", "生命值", "法力值", "战斗力",
    "攻击力", "防御力", "力", "气",
];

const DEMONSTRATIVES: &[&str] = &["这些", "那些", "这", "那", "此", "该", "某"];
const DEMONSTRATIVE_CLASSIFIERS: &[&str] = &[
    "个", "座", "条", "片", "处", "块", "栋", "幢", "家", "所", "户", "位", "层", "排",
    "列", "间", "棵", "株", "朵", "只", "匹", "头", "艘", "辆", "架", "台", "部", "本",
    "张", "支", "根", "把", "面", "扇", "堵", "道", "口", "眼", "汪", "缕", "阵", "场",
];
const PLACE_NOUNS: &[&str] = &[
    "山", "城", "村", "镇", "店", "铺", "屋", "房", "楼", "院", "园", "庙", "寺", "观",
    "殿", "阁", "塔", "桥", "河", "湖", "海", "江", "林", "谷", "洞", "岛", "州", "县",
    "市", "区", "街", "路", "巷",
];
const PRONOUN_PREFIXES: &[&str] = &["他们", "她们", "我们", "你们", "他", "她", "它", "你", "我"];
const QUANTITY_CLASSIFIERS: &[&str] = &[
    "座", "条", "片", "处", "块", "栋", "幢", "所", "个", "户", "位", "层", "排", "列",
    "队", "群", "批", "伙",
];
const WHOLE_CLASSIFIERS: &[&str] = &["个", "座", "条", "片", "处", "块", "栋", "幢", "所"];
const GENERIC_PLACE_NOUNS: &[&str] = &[
    "大道", "大街", "小巷", "村子", "镇子", "院子", "房子", "屋子", "铺子", "人家", "街口",
    "路口", "山口", "洞口", "村口", "山脚", "河边", "湖边", "海边", "城", "街", "路",
    "村", "镇", "楼", "房", "屋", "店", "院", "园", "山", "河", "湖", "海", "江", "林",
    "岛", "桥", "港", "口", "区", "市", "县", "州",
];

/// 对 `/api/ai/scan` 返回的 location 实体做确定性校验，并统一移除模型为满足
/// 地点规则而输出的 `context` 证据字段，保持实体响应形状与之前一致。
pub(crate) fn filter_scan_locations(
    result: &mut Value,
    chapter_content: &str,
    existing_entities: Option<&str>,
) {
    let Some(entities) = result.get_mut("entities").and_then(Value::as_array_mut) else {
        return;
    };

    let mut blocked_keys = existing_entity_keys(existing_entities);
    for entity in entities.iter() {
        if !matches!(
            entity.get("type").and_then(Value::as_str),
            Some("character" | "item")
        ) {
            continue;
        }
        if let Some(name) = entity.get("name").and_then(Value::as_str) {
            insert_entity_key(&mut blocked_keys, name);
        }
    }
    let compact_chapter = compact_text(chapter_content);
    let mut seen = HashSet::new();
    let original = std::mem::take(entities);
    let mut kept = Vec::with_capacity(original.len());

    for mut entity in original {
        if let Some(object) = entity.as_object_mut() {
            object.remove("context");
        }
        if entity.get("type").and_then(Value::as_str) != Some("location") {
            kept.push(entity);
            continue;
        }

        let raw_name = entity
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let name = normalize_location_name(raw_name);

        if let Some(reason) = check_non_place(&name) {
            debug_dropped(raw_name, reason);
            continue;
        }

        let key = location_key_from_normalized(&name);
        if key.is_empty() {
            debug_dropped(raw_name, "空名称");
            continue;
        }
        if blocked_keys.contains(&key) {
            debug_dropped(raw_name, "与角色/物品同名");
            continue;
        }

        let compact_name = compact_text(&name);
        if compact_name.is_empty() || !compact_chapter.contains(&compact_name) {
            debug_dropped(raw_name, "原文中找不到名称");
            continue;
        }
        if !seen.insert(key) {
            debug_dropped(raw_name, "同响应重复");
            continue;
        }

        if let Some(object) = entity.as_object_mut() {
            object.insert("name".to_string(), Value::String(name));
        }
        kept.push(entity);
    }

    *entities = kept;
}

fn debug_dropped(name: &str, reason: &str) {
    tracing::debug!(location = %name, reason, "[ai-scan] 丢弃地点候选");
}

pub(crate) fn existing_entity_keys(existing_entities: Option<&str>) -> HashSet<String> {
    let mut keys = HashSet::new();
    let Some(existing_entities) = existing_entities else {
        return keys;
    };

    if let Ok(Value::Object(object)) =
        serde_json::from_str::<Value>(existing_entities.trim())
    {
        for field in ["characters", "items"] {
            let Some(entries) = object.get(field).and_then(Value::as_array) else {
                continue;
            };
            for entry in entries {
                let name = match entry {
                    Value::String(name) => Some(name.as_str()),
                    Value::Object(object) => object.get("name").and_then(Value::as_str),
                    _ => None,
                };
                if let Some(name) = name {
                    insert_entity_key(&mut keys, name);
                }
            }
        }
        return keys;
    }

    for line in existing_entities.lines() {
        let line = line.trim_start();
        let names = line
            .strip_prefix("角色:")
            .or_else(|| line.strip_prefix("角色："))
            .or_else(|| line.strip_prefix("物品:"))
            .or_else(|| line.strip_prefix("物品："));
        let Some(names) = names else {
            continue;
        };

        for raw_name in names.split('、') {
            let name = raw_name
                .find(|character| character == '(' || character == '（')
                .map(|index| &raw_name[..index])
                .unwrap_or(raw_name);
            insert_entity_key(&mut keys, name);
        }
    }

    keys
}

fn insert_entity_key(keys: &mut HashSet<String>, name: &str) {
    let key = location_name_key(name);
    if !key.is_empty() {
        keys.insert(key);
    }
}

pub(crate) fn normalize_location_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|character| !matches!(character, '\u{200b}'..='\u{200d}' | '\u{feff}'))
        .collect();
    let mut name = strip_wrapping_pairs(cleaned.trim());
    name = strip_list_marker(&name);
    name = strip_wrapping_pairs(&name);
    name = trim_edge_punctuation(&name).to_string();
    name = strip_motion_prefix(&name);
    name = strip_relational_suffix(&name);
    name = strip_wrapping_pairs(&name);
    name = trim_edge_punctuation(&name).to_string();
    collapse_whitespace(&name)
}

fn strip_wrapping_pairs(input: &str) -> String {
    let mut value = input.trim().to_string();
    loop {
        let mut changed = false;
        for (left, right) in WRAPPING_PAIRS {
            if !value.starts_with(left) || !value.ends_with(right) {
                continue;
            }
            let minimum_length = if left == right { 2 } else { 1 };
            if value.chars().count() <= minimum_length {
                continue;
            }
            let start = left.len();
            let end = value.len().saturating_sub(right.len());
            if start > end {
                continue;
            }
            value = value[start..end].trim().to_string();
            changed = true;
        }
        if !changed {
            break;
        }
    }
    value
}

fn strip_list_marker(input: &str) -> String {
    let value = input.trim_start();
    let mut end = 0;
    let mut saw_bullet = false;
    for (index, character) in value.char_indices() {
        if is_bullet(character) {
            saw_bullet = true;
            end = index + character.len_utf8();
        } else if character.is_whitespace() {
            end = index + character.len_utf8();
        } else {
            break;
        }
    }
    if saw_bullet {
        return value[end..].trim_start().to_string();
    }

    let mut chars = value.char_indices();
    if let Some((_, opening)) = chars.next() {
        let closing = match opening {
            '（' => Some('）'),
            '(' => Some(')'),
            '【' => Some('】'),
            '[' => Some(']'),
            _ => None,
        };
        if let Some(closing) = closing {
            let mut body_end = None;
            let mut saw_number = false;
            let mut saw_trailing_space = false;
            let mut valid = true;
            for (index, character) in chars {
                if character == closing {
                    body_end = Some(index);
                    break;
                }
                if character.is_whitespace() {
                    if saw_number {
                        saw_trailing_space = true;
                    }
                    continue;
                }
                if is_chinese_or_ascii_number(character) && !saw_trailing_space {
                    saw_number = true;
                    continue;
                }
                valid = false;
                break;
            }
            if let Some(body_end) = body_end {
                if valid && saw_number {
                    return value[body_end + closing.len_utf8()..]
                        .trim_start()
                        .to_string();
                }
            }
        }
    }

    let digit_end = value
        .char_indices()
        .find(|(_, character)| !character.is_ascii_digit())
        .map(|(index, _)| index)
        .unwrap_or(value.len());
    if digit_end > 0 {
        let rest = value[digit_end..].trim_start();
        if let Some(marker) = rest.chars().next() {
            if matches!(marker, '.' | '、' | ')' | '）') {
                return rest[marker.len_utf8()..].trim_start().to_string();
            }
        }
    }

    value.to_string()
}

fn is_bullet(character: char) -> bool {
    matches!(character, '-' | '–' | '—' | '•' | '·' | '▪' | '●' | '○' | '*')
}

fn is_chinese_or_ascii_number(character: char) -> bool {
    character.is_ascii_digit() || "一二三四五六七八九十".contains(character)
}

fn trim_edge_punctuation(input: &str) -> &str {
    input.trim_matches(|character: char| {
        character.is_whitespace()
            || matches!(
                character,
                '，' | ','
                    | '、'
                    | '；'
                    | ';'
                    | '：'
                    | ':'
                    | '。'
                    | '.'
                    | '!'
                    | '！'
                    | '?'
                    | '？'
                    | '·'
                    | '・'
                    | '—'
                    | '–'
                    | '-'
                    | '#'
                    | '*'
            )
    })
}

fn strip_motion_prefix(input: &str) -> String {
    for prefix in MOTION_PREFIXES {
        if let Some(rest) = input.strip_prefix(prefix) {
            if rest.chars().count() >= 2 {
                return rest.trim_start().to_string();
            }
        }
    }
    input.to_string()
}

fn strip_relational_suffix(input: &str) -> String {
    for suffix in RELATIONAL_SUFFIXES {
        if let Some(rest) = input.strip_suffix(suffix) {
            let rest = rest.strip_suffix('的').unwrap_or(rest).trim_end();
            if rest.chars().count() >= 2 {
                return rest.to_string();
            }
            break;
        }
    }
    input.to_string()
}

fn collapse_whitespace(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut pending_space = false;
    for character in input.chars() {
        if character.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !result.is_empty() {
            result.push(' ');
        }
        result.push(character);
        pending_space = false;
    }
    result
}

fn to_half_width(input: &str) -> String {
    input
        .chars()
        .map(|character| {
            if ('\u{ff01}'..='\u{ff5e}').contains(&character) {
                char::from_u32(character as u32 - 0xfee0).unwrap_or(character)
            } else if character == '\u{3000}' {
                ' '
            } else {
                character
            }
        })
        .collect()
}

pub(crate) fn compact_text(input: &str) -> String {
    let half_width = to_half_width(input);
    half_width
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|character| {
            !character.is_whitespace()
                && !matches!(
                    character,
                    '「' | '」'
                        | '『'
                        | '』'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '"'
                        | '\''
                        | '《'
                        | '》'
                        | '〈'
                        | '〉'
                        | '【'
                        | '】'
                        | '['
                        | ']'
                        | '（'
                        | '）'
                        | '('
                        | ')'
                        | '·'
                        | '・'
                )
        })
        .collect()
}

pub(crate) fn location_key_from_normalized(name: &str) -> String {
    compact_text(name)
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

fn location_name_key(raw: &str) -> String {
    location_key_from_normalized(&normalize_location_name(raw))
}

pub(crate) fn check_non_place(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("空名称");
    }
    let length = name.chars().count();
    if length < 2 {
        return Some("名称过短");
    }
    if length > 20 {
        return Some("名称过长");
    }
    if name.chars().any(|character| {
        matches!(
            character,
            '。' | '！' | '？' | '；' | '，' | '、' | ',' | '.' | '!' | '?' | ';' | ':' | '\n' | '\r' | '\t'
        )
    }) {
        return Some("句子片段");
    }

    let lower = to_half_width(name).to_lowercase();
    if is_pure_number(&lower) {
        return Some("纯数字");
    }
    if PERSON_WORDS.contains(&name)
        || PERSON_WORDS.contains(&lower.as_str())
        || ends_with_any(name, PERSON_SUFFIX_MULTI)
        || (length >= 3 && ends_with_any(name, PERSON_SUFFIX_SINGLE))
    {
        return Some("人物/群体");
    }
    if TIME_WORDS.contains(&name)
        || ends_with_any(name, TIME_SUFFIXES)
        || has_dynamic_time_suffix(name)
    {
        return Some("时间/天气");
    }
    if RELATIVE_WORDS.contains(&name) || ends_with_any(name, RELATIVE_CHECK_SUFFIXES) {
        return Some("相对方位");
    }
    if GENERIC_TERRAIN_WORDS.contains(&name) {
        return Some("泛指地貌");
    }
    if EVENT_WORDS.contains(&name) || ends_with_any(name, EVENT_SUFFIXES) {
        return Some("事件/活动");
    }
    if ends_with_any(name, ORG_SUFFIXES) {
        return Some("组织/团体");
    }
    if ABSTRACT_WORDS.contains(&name) {
        return Some("抽象概念");
    }
    if ends_with_any(name, SENSORY_SUFFIXES) {
        return Some("感知现象");
    }
    if ends_with_any(name, OBJECT_SUFFIXES) {
        return Some("物品/器物");
    }
    if ends_with_any(name, TECHNIQUE_SUFFIXES) {
        return Some("功法招式");
    }
    if ends_with_any(name, ENERGY_SUFFIXES) {
        return Some("抽象概念");
    }
    if has_demonstrative_prefix(name) {
        return Some("指代短语");
    }
    if is_quantity_phrase(name) || is_whole_phrase(name) {
        return Some("数量短语");
    }
    if length >= 4 && name.find('的').is_some_and(|index| index > 0) {
        return Some("描述性短语");
    }

    None
}

fn ends_with_any(value: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|suffix| value.ends_with(suffix))
}

fn is_pure_number(value: &str) -> bool {
    let value = value.strip_suffix('%').unwrap_or(value);
    let (integer, fraction) = value
        .split_once('.')
        .map_or((value, None), |(integer, fraction)| (integer, Some(fraction)));
    !integer.is_empty()
        && integer.chars().all(is_cn_number_character)
        && fraction.is_none_or(|fraction| {
            !fraction.is_empty() && fraction.chars().all(|character| character.is_ascii_digit())
        })
}

fn is_cn_number_character(character: char) -> bool {
    character.is_ascii_digit()
        || "一二三四五六七八九十百千万亿两零〇".contains(character)
}

fn has_dynamic_time_suffix(name: &str) -> bool {
    for suffix in ["点半", "点整", "点"] {
        if let Some(prefix) = name.strip_suffix(suffix) {
            return !prefix.is_empty()
                && prefix
                    .chars()
                    .all(|character| character.is_ascii_digit() || "一二三四五六七八九十百".contains(character));
        }
    }
    for suffix in ["时辰", "更"] {
        if let Some(prefix) = name.strip_suffix(suffix) {
            return !prefix.is_empty()
                && prefix.chars().all(|character| {
                    character.is_ascii_digit() || "一二三四五六七八九十百".contains(character)
                });
        }
    }
    false
}

fn has_demonstrative_prefix(name: &str) -> bool {
    for prefix in DEMONSTRATIVES {
        if let Some(rest) = name.strip_prefix(prefix) {
            if DEMONSTRATIVE_CLASSIFIERS
                .iter()
                .chain(PLACE_NOUNS.iter())
                .any(|word| rest.starts_with(word))
            {
                return true;
            }
        }
    }
    for prefix in PRONOUN_PREFIXES {
        if let Some(rest) = name.strip_prefix(prefix) {
            if rest.starts_with(['的', '们', '家']) {
                return true;
            }
        }
    }
    false
}

fn is_quantity_phrase(name: &str) -> bool {
    let characters: Vec<char> = name.chars().collect();
    let mut index = usize::from(characters.first() == Some(&'第'));
    let number_start = index;
    while index < characters.len() && is_quantity_number(characters[index]) {
        index += 1;
    }
    if index == number_start {
        return false;
    }

    let rest: String = characters[index..].iter().collect();
    QUANTITY_CLASSIFIERS.iter().any(|classifier| {
        rest.strip_prefix(classifier)
            .is_some_and(|noun| GENERIC_PLACE_NOUNS.contains(&noun))
    })
}

fn is_quantity_number(character: char) -> bool {
    is_cn_number_character(character) || matches!(character, '几' | '数')
}

fn is_whole_phrase(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(['整', '满', '全']) else {
        return false;
    };
    WHOLE_CLASSIFIERS.iter().any(|classifier| {
        rest.strip_prefix(classifier)
            .is_some_and(|noun| GENERIC_PLACE_NOUNS.contains(&noun))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_wrapping_list_motion_relation_and_whitespace() {
        assert_eq!(normalize_location_name("城隍庙"), "城隍庙");
        assert_eq!(normalize_location_name("1. 城隍庙"), "城隍庙");
        assert_eq!(normalize_location_name("（ 1 ）城隍庙"), "城隍庙");
        assert_eq!(normalize_location_name("( 1 ) 城隍庙"), "城隍庙");
        assert_eq!(normalize_location_name("前往城隍庙"), "城隍庙");
        assert_eq!(normalize_location_name("城隍庙附近"), "城隍庙");
        assert_eq!(normalize_location_name("城隍庙东侧"), "城隍庙");
        assert_eq!(normalize_location_name("城隍庙楼下"), "城隍庙楼下");
        assert_eq!(normalize_location_name("圣·玛丽医院"), "圣·玛丽医院");
        assert_eq!(normalize_location_name("城隍  庙"), "城隍 庙");
        assert_eq!(location_name_key("圣·玛丽医院"), "圣玛丽医院");
        assert_eq!(location_name_key("Ａ区"), "a区");
    }

    #[test]
    fn rejects_representative_non_place_names() {
        let cases = [
            ("远处", "相对方位"),
            ("身后", "相对方位"),
            ("清晨", "时间/天气"),
            ("雨夜", "时间/天气"),
            ("婚礼", "事件/活动"),
            ("战争", "事件/活动"),
            ("青云帮", "组织/团体"),
            ("武当派", "组织/团体"),
            ("江湖门派", "组织/团体"),
            ("黑衣守卫", "人物/群体"),
            ("守夜人", "人物/群体"),
            ("爷爷", "人物/群体"),
            ("老爷爷", "人物/群体"),
            ("老奶奶", "人物/群体"),
            ("里面", "相对方位"),
            ("上空", "相对方位"),
            ("一带", "相对方位"),
            ("周边", "相对方位"),
            ("广场四周", "相对方位"),
            ("城隍庙楼下", "相对方位"),
            ("城隍庙远处", "相对方位"),
            ("那个山洞", "指代短语"),
            ("他们的营地", "指代短语"),
            ("一座城", "数量短语"),
            ("两条街", "数量短语"),
            ("沈家的院子", "描述性短语"),
            ("青锋剑", "物品/器物"),
            ("青云剑法", "功法招式"),
            ("灵力", "抽象概念"),
            ("巨石", "泛指地貌"),
            ("大石头", "泛指地貌"),
        ];
        for (name, expected_reason) in cases {
            assert_eq!(check_non_place(name), Some(expected_reason), "{name}");
        }
    }

    #[test]
    fn preserves_real_place_names() {
        for name in [
            "玄毒山脉",
            "青山村",
            "城隍庙",
            "旧货市场",
            "城南旧货市场",
            "公园",
            "车站",
            "圣·玛丽医院",
            "青云山主峰",
            "东街",
            "那拉提草原",
            "藏经阁",
            "落霞镇",
            "黑风寨",
            "城主府",
            "东城",
            "西街",
            "大雄宝殿",
            "新街口",
            "老街",
            "大石",
            "石台",
            "小河",
        ] {
            assert_eq!(check_non_place(name), None, "{name}");
        }
    }

    #[test]
    fn grounding_only_uses_chapter_content() {
        let mut title_only = json!({
            "entities": [
                {"type": "location", "name": "青山村", "description": "标题中的村庄", "context": "青山村"}
            ]
        });
        filter_scan_locations(&mut title_only, "小少年走进玄毒山脉。", None);
        assert_eq!(title_only["entities"], json!([]));

        let mut grounded = json!({
            "entities": [
                {"type": "location", "name": "玄毒山脉", "description": "山脉", "context": "小少年走进玄毒山脉"}
            ]
        });
        filter_scan_locations(&mut grounded, "小少年走进玄毒山脉。", None);
        assert_eq!(grounded["entities"][0]["name"], json!("玄毒山脉"));
    }

    #[test]
    fn rejects_names_matching_existing_characters_or_items() {
        let mut result = json!({
            "entities": [
                {"type": "location", "name": "陈默"},
                {"type": "location", "name": "玄铁匣"},
                {"type": "location", "name": "玄毒山脉"}
            ]
        });
        filter_scan_locations(
            &mut result,
            "陈默带着玄铁匣走进玄毒山脉。",
            Some("角色: 陈默(别名:默)、老陈\n物品: 玄铁匣（别名:铁匣）"),
        );
        assert_eq!(result["entities"].as_array().unwrap().len(), 1);
        assert_eq!(result["entities"][0]["name"], json!("玄毒山脉"));
    }

    #[test]
    fn parses_json_existing_characters_and_items_and_skips_malformed_json() {
        let keys = existing_entity_keys(Some(
            r#"{"characters":["陈默",{"name":"爷爷"}],"items":[{"name":"玄铁匣"},"青瓷瓶"],"locations":["玄毒山脉"]}"#,
        ));
        for name in ["陈默", "爷爷", "玄铁匣", "青瓷瓶"] {
            assert!(keys.contains(&location_name_key(name)), "{name}");
        }
        assert!(!keys.contains(&location_name_key("玄毒山脉")));
        assert!(existing_entity_keys(Some(r#"{"characters":["陈默"]"#)).is_empty());
    }

    #[test]
    fn blocks_same_response_character_and_item_names_in_both_orders() {
        let character = json!({
            "type": "character",
            "name": "陈默",
            "description": "少年",
            "mentioned": true,
            "active": true
        });
        let character_with_context = json!({
            "type": "character",
            "name": "陈默",
            "description": "少年",
            "context": "陈默打开玄铁匣",
            "mentioned": true,
            "active": true
        });
        let item = json!({
            "type": "item",
            "name": "玄铁匣",
            "description": "铁匣",
            "mentioned": false,
            "active": true
        });
        let character_location = json!({"type": "location", "name": "陈默"});
        let item_location = json!({"type": "location", "name": "玄铁匣"});
        let real_location = json!({
            "type": "location",
            "name": "玄毒山脉",
            "description": "山脉",
            "context": "陈默打开玄铁匣，望向玄毒山脉"
        });

        let orders = [
            vec![
                character_location.clone(),
                item_location.clone(),
                character_with_context.clone(),
                item.clone(),
                real_location.clone(),
            ],
            vec![
                character_with_context.clone(),
                item.clone(),
                character_location,
                item_location,
                real_location,
            ],
        ];
        for entities in orders {
            let mut result = json!({"entities": entities});
            filter_scan_locations(&mut result, "陈默打开玄铁匣，望向玄毒山脉。", None);
            let output = result["entities"].as_array().unwrap();
            let locations: Vec<&Value> = output
                .iter()
                .filter(|entity| entity["type"] == "location")
                .collect();
            assert_eq!(locations.len(), 1);
            assert_eq!(locations[0]["name"], json!("玄毒山脉"));
            assert_eq!(locations[0]["description"], json!("山脉"));
            assert!(output.iter().all(|entity| entity.get("context").is_none()));
            assert!(output.contains(&character));
            assert!(output.contains(&item));
        }
    }

    #[test]
    fn deduplicates_renames_and_strips_context_evidence() {
        let mut result = json!({
            "entities": [
                {
                    "type": "location",
                    "name": "1. 城隍庙",
                    "description": "原描述",
                    "context": "陈星来到城隍庙",
                    "mentioned": true,
                    "active": true
                },
                {
                    "type": "location",
                    "name": "城隍庙附近",
                    "description": "重复候选"
                },
                {"type": "character", "name": "陈星", "description": "少年"}
            ],
            "events": [{"title": "进城"}]
        });
        filter_scan_locations(&mut result, "陈星来到城隍庙。", None);
        let entities = result["entities"].as_array().unwrap();
        assert_eq!(entities.len(), 2);
        assert_eq!(entities[0]["name"], json!("城隍庙"));
        assert_eq!(entities[0]["description"], json!("原描述"));
        assert!(entities[0].get("context").is_none());
        assert_eq!(entities[0]["mentioned"], json!(true));
        assert_eq!(entities[0]["active"], json!(true));
        assert_eq!(entities[1], json!({"type": "character", "name": "陈星", "description": "少年"}));
        assert_eq!(result["events"], json!([{"title": "进城"}]));
    }
}
