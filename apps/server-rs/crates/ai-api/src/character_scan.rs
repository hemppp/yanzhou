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
    "王李张刘陈杨黄赵吴周徐孙马朱胡郭何高林罗郑梁谢宋唐许韩冯邓曹彭曾肖萧田董袁潘于蒋蔡余杜叶程苏魏吕丁任沈姚卢姜崔钟谭陆汪范金石廖贾夏韦付方白邹孟熊秦邱江尹薛闫段雷侯龙史陶黎贺顾毛郝龚邵万钱严覃武戴莫孔向汤";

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
    "凡人", "仙人", "高人", "贵人", "小人", "仙子", "道友", "兄台", "老祖",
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

/// 特征性称谓：在正文里作动作主体时，指代场景中的某个具体人物。
/// 只收「小+人物词」与当面称呼的亲属称谓（≥2 字）；代词、群体词、职业头衔
/// （掌柜/师父/长老/将军…）、裸泛称（少年/少女/老者/黑衣人/中年人…）仍不收录。
const APPELLATION_CANDIDATE_WORDS: &[&str] = &[
    // 小+人物词
    "小少年", "小姑娘", "小伙子", "小家伙", "小丫头", "小和尚", "小道士", "小尼姑",
    "小乞丐", "小徒弟", "小弟子", "小师妹", "小师弟", "小师兄", "小师姐", "小厮",
    "小童", "小丫鬟", "小侍女", "小书童", "小跟班", "小管家", "小少爷", "小公子",
    "小沙弥", "小道童", "小牧童",
    // 当面称呼的亲属称谓
    "爷爷", "奶奶", "外公", "外婆", "爸爸", "妈妈", "哥哥", "姐姐", "弟弟", "妹妹",
    "叔叔", "阿姨", "伯伯", "婶婶", "舅舅", "姑姑", "老爷子", "老太太", "太爷爷",
    "太奶奶",
];

/// 可以紧贴在人名后的称谓/头衔；动作回溯时先剥离这些后缀，再取前面的姓名。
/// 只放真正可作头衔的词，不包含「少年/老者/大汉」等描述性泛称，避免把
/// 「白衣少年」剥离成「白衣」这类假姓名。
const TITLE_SUFFIXES: &[&str] = &[
    "大师兄", "大师姐", "二师兄", "三师兄", "四师兄", "五师兄", "六师兄", "七师兄", "八师兄",
    "九师兄", "十师兄", "二师姐", "三师姐", "四师姐", "五师姐", "六师姐", "七师姐", "八师姐",
    "九师姐", "十师姐", "二师弟", "三师弟", "四师弟", "五师弟", "六师弟", "七师弟", "八师弟",
    "九师弟", "十师弟", "二师妹", "三师妹", "四师妹", "五师妹", "六师妹", "七师妹", "八师妹",
    "九师妹", "十师妹", "小师弟", "小师妹", "小师兄", "小师姐", "太上长老", "大长老",
    "二长老", "三长老", "四长老", "五长老", "六长老", "七长老", "八长老", "九长老", "十长老",
    "老先生", "老师傅", "老太太", "老夫人", "老爷子", "老大爷", "老大娘", "大少爷", "大小姐",
    "小少爷", "大公子", "小公子",
    "道长", "真人", "上人", "居士", "大师", "宗师", "阁主", "帮主", "门主", "庄主", "家主",
    "族长", "寨主", "舵主", "堂主", "护法", "使者", "圣女", "少主", "公子", "少爷", "小姐",
    "姑娘", "大人", "前辈", "阁下", "殿下", "陛下", "将军", "队长", "医生", "老师", "掌柜",
    "老板", "师父", "师兄", "师姐", "师弟", "师妹", "师叔", "师伯", "长老", "掌门", "宗主",
    "城主", "村长", "先生", "太太", "阿姨", "叔叔", "大爷", "大娘", "夫人",
];

/// 裸「叫」命名路径的人物主语补充词：`GENERIC_PERSON_WORDS` /
/// `DEMONSTRATIVE_PERSON_WORDS` / `TITLE_SUFFIXES` 未覆盖的亲属称谓与常见人物关系。
const PERSON_SUBJECT_WORDS: &[&str] = &[
    "儿子", "女儿", "孙子", "孙女", "外孙", "外孙女", "侄子", "侄女", "外甥", "外甥女",
    "侄儿", "孙儿", "闺女", "女婿", "儿媳", "媳妇", "养子", "养女", "义子", "义女",
    "表哥", "表弟", "表姐", "表妹", "堂哥", "堂弟", "堂姐", "堂妹", "表兄", "堂兄",
    "嫂子", "弟妹", "姐夫", "妹夫", "岳父", "岳母", "岳丈", "丈母娘", "公公", "婆婆",
    "管家", "主子", "部下", "属下", "手下", "邻居", "同伴", "伙伴", "同门", "同窗",
    "同桌", "对手", "恩人", "熟人", "生人", "亲人", "家人", "族人", "长辈", "晚辈",
    "后辈", "小辈", "平辈", "祖宗", "祖先", "新郎", "新娘", "伴郎", "伴娘",
    "学生", "学长", "班长", "组长", "同事", "室友", "上司", "下属", "房东", "司机",
    "保姆", "保镖", "秘书", "助理", "搭档", "队友", "教练", "队员", "考生", "新生",
    "歌姬", "舞姬", "女仆", "男仆", "亲随", "侍从", "家丁", "家仆", "护院",
    "老婆", "老公", "未婚妻", "未婚夫", "前妻", "前夫", "伴侣", "爱人", "恋人", "情侣",
    "青梅竹马", "白马王子", "闺蜜", "好友", "知己", "死党", "发小",
    "富翁", "老妇", "山匪", "大盗", "小卒", "小吏", "官差", "衙役", "仆役", "老农",
    "客商", "富商",
    // 第 13 轮：常见家庭、职场、社交与江湖称谓。
    "老爸", "老妈", "后妈", "干妈", "姑妈", "姨妈", "奶妈", "大妈",
    "小姨子", "小舅子", "小姑子", "小叔子", "大舅子", "大姨子", "大姑子",
    "太爷爷", "太奶奶", "曾祖父", "曾祖母", "外祖父", "外祖母", "姑父", "姑丈",
    "姨父", "姨丈", "舅父", "舅妈", "继父", "继母", "养父", "养母", "义父", "义母",
    "干爹", "干娘", "大哥", "大姐", "二哥", "二姐", "三哥", "三姐", "小弟", "小妹",
    "董事长", "主任", "校长", "厂长", "会长", "部长", "县长", "市长", "科长",
    "经理", "主管", "总监", "总裁", "领导", "上级", "下级",
    "军长", "师长", "旅长", "团长", "营长", "连长", "排长", "处长", "局长",
    "所长", "院长", "站长", "馆长", "署长", "庭长", "社长", "州长", "省长",
    "秘书长", "参谋长", "理事长", "监事长", "大队长", "中队长", "小队长",
    "厅长", "司长", "区长", "乡长", "镇长", "村长", "机长", "舰长", "车长",
    "行长", "检察长", "首长", "议长", "园长", "股长",
    "兄长", "长兄", "长姐", "家长", "酋长",
    "老大", "老二", "老三", "小三", "老乡", "孙媳", "弟媳", "媳妇儿", "老伴儿",
    "小沙弥", "沙弥", "战友", "笔友", "网友", "校友", "挚友", "同乡", "同僚",
    "高僧", "老僧", "武僧", "僧人", "禅师", "圣僧", "贫僧",
    "行脚僧", "游方僧", "苦行僧", "扫地僧",
    "乡邻", "邻里", "知音", "红颜", "初恋", "偶像", "前任",
    "发妻", "爱妻", "娇妻", "贤妻", "亡妻", "正妻", "小妾", "相好", "姘头",
    "东家", "二当家", "大当家", "镖头", "总镖头", "首领", "头领", "跟班",
    "连襟", "妯娌", "亲家", "师祖", "道侣", "剑仆", "学子",
    "顾客", "客户", "乘客", "旅客", "游客", "律师", "记者", "作家", "演员",
    "歌手", "明星", "警察", "护士", "教师", "教授", "博士", "硕士", "学士",
    "专家", "学者", "研究员", "主持人", "负责人",
];

/// 裸「叫」命名路径中可作人物主语结尾的常见单字。
const PERSON_SUBJECT_SUFFIX_CHARS: &str =
    "人女男者士师客主王侯爷娘哥姐弟妹父母兄嫂叔伯姑舅婶姨侄孙郎君妃后帝仙侠神魔圣尊童工匠兵卫官臣爸妈任友妻妾媳祖";

/// `名为/叫做/叫作` 前紧邻的主语若属于器物/功法/地点/动植物等，不当作人物介绍。
const NON_PERSON_NAMING_SUBJECT_CHARS: &str =
    "剑刀枪棍棒鞭弓箭鼎炉丹药书图曲令牌符阵法诀功兽鸟虫鱼花草树山峰河江湖海城村国岛门宗派阁楼殿宫塔石玉物宝器经卷术技琴棋画马狗猫牛鸡鸭鹅兔鹿虎狼狐蛇龙佩碑栈篷镜首棺材招掌式壁盒窗墙屋室狮铜井庙船衣酒茶桥房镇宅园池落府铺店寺观院庄猴熊象豹蜂蝶蝉蛙龟鳖虾蟹鼠狸灯钟笼盘";
const NAMING_SUBJECT_CONNECTORS: &[&str] = &[
    "名字", "名称", "取名", "起名", "定名", "改名", "命名", "被命名", "被叫做", "被称作", "被称为",
    "别名", "名字叫", "又叫做", "也叫做", "还叫做", "又名叫", "又名为", "也名为", "还名为",
    "的", "又", "也", "还", "为", "别", "名", "叫", "作", "做", "称", "取", "命", "起", "定",
    "改", "被",
];

/// 量词名物主语在「的/名字」等连接词之前常见的结尾词；与上面的单字表互补，
/// 用于覆盖「狮子/兔子/衣服」等末字无法直接判断的物件。
const NON_PERSON_NAMING_OBJECTS: &[&str] = &[
    "狮子", "兔子", "猴子", "铜钱", "水井", "庙宇", "寺庙", "船只", "衣服", "酒坛", "茶壶", "桥梁",
    "房间", "小镇", "村子", "宅院", "国家", "城池", "部落", "府邸", "店铺", "道观", "书院",
    "山庄", "园子", "花园", "秘境", "大陆", "王朝", "家族", "组织", "公司", "商店", "势力",
    "世界", "修仙界", "联盟", "城市", "学校", "旅馆", "茶馆", "饭店", "帮会", "旗帜", "令旗",
    "绝学", "神通", "武学", "此处", "此地", "此间",
    // 第 12 轮：裸「叫」与「名叫」共用的常见非人物中心词（坐骑/服饰/乐器/声音/文娱/灵根等）。
    "坐骑", "灵宠", "战宠", "宠物", "帽子", "鞋子", "靴子", "袜子", "裙子", "裤子",
    "袍子", "大衣", "长袍", "铠甲", "盔甲", "战甲", "手帕", "手绢", "丝巾", "围巾",
    "披风", "斗篷", "腰带", "带子", "绳子", "簪子", "发簪", "手镯", "手链", "项链",
    "戒指", "耳环", "佛珠", "念珠", "珠串", "袈裟", "道袍", "铜人", "铁人", "金人",
    "石人", "木人", "泥人", "纸人", "人偶", "木偶", "傀儡", "机器人", "雪人", "稻草人", "假人",
    "手套", "围脖", "护腕", "护膝", "护额", "面纱", "拂尘", "禅杖", "锡杖", "斗笠", "草帽",
    "葫芦", "药箱", "木箱", "书箱", "长笛", "玉笛", "竹笛", "蒲扇", "长裙", "软甲", "铁甲",
    "金甲", "银甲", "玉带", "发带", "丝帕",
    "笛子", "扇子", "折扇", "羽扇", "镜子", "铜镜", "梳子", "古琴", "琵琶", "二胡",
    "曲子", "歌曲", "小曲", "情歌", "歌词", "歌声", "琴声", "声音", "诗歌", "诗篇",
    "诗词", "诗句", "梦境", "美梦", "噩梦", "文章", "书信", "画卷", "书法",
    "的歌", "的诗", "的梦", "首歌",
    "灵根", "灵脉", "经脉", "根骨", "命格", "气运", "运势", "剑意", "刀意", "拳意",
    "剑道", "刀道", "拳法", "功法", "心法", "秘籍", "玉简", "卷轴", "阵盘", "阵法",
    "法宝", "法器", "灵器", "仙器", "神器", "兵器", "神兵", "武器", "丹药", "仙丹",
    "灵丹", "符箓", "符咒", "令牌", "地图", "飞舟", "飞船",
    "驴子", "骡子", "骆驼", "豹子", "鸭子", "鸽子",
    "杯子", "筷子", "勺子", "盘子", "桌子", "椅子", "凳子", "床铺", "被子", "枕头",
    "灯笼", "蜡烛", "箱子", "盒子", "袋子", "包裹", "书本", "笔墨", "纸砚", "手机",
    "电话", "汽车", "火车", "小船", "大船", "飞剑", "长剑", "短剑", "宝剑", "大刀",
    "长枪", "弓箭", "暗器", "茶杯", "酒杯",
];

/// 指示词（这/那/此）后的主语若是人物，需在「这/那/此」与命名标记之间出现
/// 人物词或人物量词；此表补充 `GENERIC_PERSON_WORDS` / `PERSON_SUFFIXES` 未覆盖
/// 的常见口语称谓，避免「这个人/这少年」被结构性物件规则误伤。
const DEMONSTRATIVE_PERSON_WORDS: &[&str] = &[
    "公主", "家伙", "小厮", "小伙", "小哥", "少侠", "大侠", "女侠", "侠客", "剑客", "刀客",
    "书生", "秀才", "小二", "伙计", "道士", "和尚", "尼姑", "修士", "武者", "法师", "教主",
    "宫主", "谷主", "峰主", "老道", "老翁", "老妪", "农夫", "渔夫", "樵夫", "木匠", "画师",
    "琴师", "药师", "医师", "厨师", "裁缝", "厮", "剑仙", "刀仙", "剑修", "刀修", "体修",
    "符修", "散修", "丹师", "炼丹师", "炼器师", "阵法师", "驯兽师", "剑圣", "刀圣", "武圣",
    "武神", "大能", "剑尊", "刀尊", "剑神", "刀神",
    "小伙子", "后生", "媳妇", "婆娘", "大嫂", "大叔", "大婶", "老太爷", "方丈", "住持",
    "王子", "王妃", "世子", "郡主", "县主", "皇子",
    "国王", "女王", "丞相", "宰相", "大臣", "官员", "县令", "知府",
    "仙子", "道友", "兄台", "老祖", "画家", "书法家", "琴家", "店家", "船长", "船员",
    "店长", "院长", "镇长", "法官", "法医", "法王", "兽医", "门生", "剑侠", "刀侠",
    "剑豪", "剑魔", "剑痴", "酒鬼", "剑灵", "剑魂", "传人", "客卿", "执事", "管事",
    "供奉", "子弟",
];

/// 第 9/10 轮新增的身份词：既可能是人物称谓（这个执事），也可能是机构/场所
/// 名词的一部分（这个执事堂/子弟营/供奉处）。仅在整词结尾命中时视为人物。
const DEMONSTRATIVE_IDENTITY_SUFFIX_WORDS: &[&str] = &[
    "传人", "客卿", "执事", "管事", "供奉", "子弟",
];

/// 机构/地点/服饰类后缀：命中时指示词主语不是人物（执事堂/子弟服/公主殿）。
const INSTITUTION_OR_PLACE_SUFFIX_CHARS: &str =
    "堂处营服殿观寺庙阁楼房院塔宫门司所庄府园店铺派宗寨堡城池";

/// 含「人/女/男」字样但实为器物的指示词主语名词；需在人物指示词判定之前命中。
const DEMONSTRATIVE_OBJECT_OVERRIDES: &[&str] = &[
    "人偶", "铜人", "铁人", "金人", "石人", "木人", "泥人", "纸人", "人皮面具", "人像", "傀儡",
];

/// 不定量词命名句中，`名叫 X 的 + 名词` 后置名词若命中这些名物，判为物件名。
const POSTFIX_NON_PERSON_OBJECT_WORDS: &[&str] = &[
    "法宝", "法器", "灵器", "仙器", "神器", "灵宝", "宝物", "宝贝", "兵器", "神兵", "武器",
    "宝剑", "长剑", "短剑", "神剑", "仙剑", "妖剑", "灵剑", "飞剑", "玉简", "卷轴", "阵盘",
    "丹炉", "丹药", "仙丹", "妖丹", "内丹", "神丹", "灵丹", "灵药", "仙草", "灵草", "玉佩",
    "玉坠", "项链", "手镯", "戒指", "储物袋", "储物戒", "乾坤袋", "秘籍", "功法", "心法",
    "神通", "绝学", "武学", "阵法", "符箓", "符咒", "令牌", "地图", "傀儡", "灵兽", "灵宠",
    "宠物", "战宠", "妖兽", "魔兽", "仙兽", "神兽", "凶兽", "异兽", "宗门", "帮派", "门派",
    "家族", "王朝", "帝国", "国家", "城池", "小镇", "村庄", "村子", "部落", "洞府", "宫殿",
    "楼阁", "山庄", "书院", "学校", "客栈", "酒楼", "茶馆", "饭馆", "店铺", "商会", "组织",
    "联盟", "军队", "势力", "帮会", "飞舟", "飞船", "秘境",
];

/// `名叫 X 的 + 名词` 后置名词中的人物职业/身份尾字；需在物件首字表之前判断，
/// 避免「剑士/店主/傀儡师」被「剑/店/傀儡」误判为物件。
const PERSON_ROLE_SUFFIX_CHARS: &str = "士者夫匠童僮手师客仙修圣尊神主侍卫奴婢工徒";

/// 可作后置名词中心词的人物身份；这些词位于属性/装备类修饰语之后时
/// （「拳法奇才」「袈裟老僧」「气运之子」），必须先于物件 starts_with 判定。
const POSTFIX_PERSON_CENTER_WORDS: &[&str] = &[
    "奇才", "天才", "鬼才", "怪才", "人才", "庸才", "才俊", "妖孽", "之子", "之女",
    "僧人", "沙弥", "学子", "强者", "弱者", "能人", "异人", "奇人", "老僧", "高僧",
    "武僧", "圣僧", "禅师", "贫僧", "行脚僧", "游方僧", "苦行僧", "扫地僧",
];

/// 含人物职业尾字但实为器物的后置名词，优先于职业尾字判定。
const POSTFIX_OBJECT_OVERRIDE_WORDS: &[&str] = &[
    "功夫", "工夫", "扶手", "把手", "拉手", "扳手", "元神", "精神", "眼神", "心神",
];

/// 人物后置名词中常见的器物尾字/词（杀人剑/人骨塔/人皮大衣/女装/男装…），
/// 用于在「人/女/男」字符判断之前识别物件。
const POSTFIX_OBJECT_SUFFIX_WORDS: &[&str] = &[
    "剑", "刀", "枪", "棍", "棒", "鞭", "弓", "箭", "塔", "台", "衣", "装", "服", "袍", "衫", "裙",
    "靴", "鞋", "帽", "袜", "带", "绳", "布", "鼓", "伞", "扇", "锅", "笛", "琵琶", "琴",
    "镜", "灯", "钟", "笼", "盘", "杖", "剑意", "剑道", "扇子", "笛子", "绳子", "鞋子", "帽子",
    "袜子", "裙子", "靴子", "腰带", "丝带", "大衣",
];

/// 紧贴人物后置名词的常见动作/描写动词（「剑士身穿白衣」「剑士手持长剑」）。
const POSTFIX_ACTION_PHRASES: &[&str] = &[
    "身穿", "身着", "身披", "头戴", "腰佩", "腰悬", "手持", "手拿", "手执", "手握",
    "脚踏", "脚穿", "骑着", "牵着", "带着", "拿着", "望着", "看着", "盯着", "笑着",
];

/// 「从此/因此/此时/此处…」等固定副词搭配中的「此」不是主语指示词。
const NON_DEMONSTRATIVE_PHRASES: &[&str] = &[
    "从此", "自此", "因此", "此时", "此处", "此外", "此间", "此后", "此前", "此乃", "此起", "此番",
    "此次", "如此", "彼此", "为此", "以此", "借此", "据此", "就此", "至此", "由此", "趁此",
    "此致", "凡此", "何此",
];

const NON_PERSON_OBJECTS: &[&str] = &[
    "巨石", "大石头", "石头", "长剑", "短剑", "宝剑", "刀剑", "玉佩", "玄铁匣", "青瓷瓶",
    "铁匣", "木匣", "狗尾巴草", "长草", "野草", "炉火", "火焰", "天色", "村口", "城门口",
    "山崖", "松林", "青山村", "玄毒山脉", "黑风寨", "青云宗", "藏经阁", "酒楼", "客栈",
    "草庐", "城门", "山口", "房子", "院子", "黑马", "白马", "黄牛", "水牛", "马车", "牛车",
    "轿子", "石桌", "石凳", "石椅", "石碑", "石像", "石柱", "石阶", "石雕", "高墙", "白墙",
    "围墙", "城墙", "院墙", "杨树", "白杨", "黄杨", "灵力", "真气", "剑气", "天劫", "境界",
    "阵法", "白衣", "黑衣", "青衣", "灰衣", "红衣", "黄衣", "蓝衣", "紫衣",
    "神兵", "棺材", "石墙", "石屋", "石人", "石狮", "金人", "金盒", "石窗", "石盒", "石门",
    "石壁", "石室", "黄狗", "白猫", "白兔", "白袍", "金衣", "人偶", "铜人", "铁人", "木人",
    "泥人", "纸人", "傀儡",
];

const NON_PERSON_MATERIAL_PREFIXES: &str =
    "石金玉木铁铜银锡铅钢陶竹纸布皮瓷黄白黑红青绿蓝紫灰粉褐棕赤";
const NON_PERSON_MATERIAL_OBJECT_SUFFIX_CHARS: &str =
    "人兽鸟灯钟笼盘墙屋室门窗盒壁袍衫裙衣帽鞋袜靴甲盔";
const NON_PERSON_DOMESTIC_ANIMAL_SUFFIX_CHARS: &str = "狗猫兔马牛羊鸡鸭鹅猪驴";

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
    "应道", "怒道", "吼道", "回答", "开口", "嘀咕", "低语", "喃喃", "喃喃道", "喃喃自语", "说",
    "道", "问", "答", "喊", "叫", "喝", "骂", "叹", "笑", "哭", "摇了摇头", "点了点头",
    "叹了口气", "皱了皱眉", "笑了笑", "抬起头", "抬起头来", "抬起了头", "低下了头",
    "低下头", "低头", "抬头", "转过身", "转过身来", "转身", "回头", "皱眉", "点头", "摇头",
    "点点头", "摇摇头", "挥挥手", "摆摆手", "招招手", "挥了挥手", "摆了摆手", "招了招手",
    "想了想", "愣了愣", "怔了怔", "顿了顿", "停了停", "愣了一下", "怔了一下", "哼了一声",
    "笑了一声", "相视一笑", "会心一笑", "莞尔一笑", "似笑非笑", "一愣", "微微一愣", "冷笑",
    "沉默", "愣住", "怔住", "停住", "深吸一口气", "深吸了一口气",
    "站在", "坐在", "躺在", "靠在", "蹲在", "趴在", "立在", "站着", "坐着", "躺着", "靠着",
    "站起身", "站起来", "站起", "坐下", "躺下", "坐了下来", "站了起来", "躺了下来",
    "蹲了下来", "跪了下来", "停了下来", "起身", "走进", "走出", "走向", "走到", "走来",
    "走入", "回到", "来到", "走去", "走了进去", "跑进", "跑出", "跑了进来", "跑了出去",
    "跑来", "跑去", "跑了过来", "冲向", "冲出", "冲进", "冲了进来", "冲了出去", "冲了过来",
    "奔向", "赶来", "赶到", "迈步", "踏入", "跨过", "看着", "看向", "望向", "望着", "盯着",
    "瞥了一眼", "看了一眼", "扫了一眼", "打量", "环顾", "凝视", "注视", "看了", "看了看",
    "伸出手", "伸手", "挥手", "摆手", "握住", "握紧", "握了握", "抓住", "拉住", "拍了拍",
    "推开门", "推门", "推开", "关上门", "关上", "拿起", "放下", "递给", "递来", "接过", "接住",
    "取出", "拿出", "掏出", "翻开", "打开", "合上", "戴上", "戴在",
];

/// 副词/方式词：不作为动作锚点（避免「老树缓缓摇晃」这类描写产出角色候选），
/// 也不截断动作串起点（「陈默低声说」应回溯到姓名）；紧贴动作词前的副词由
/// `trailing_decorator` 跳过；仍参与「名字里不能夹带动作词」判定。
const ADVERB_WORDS: &[&str] = &[
    "低声", "沉声", "高声", "轻声", "冷声", "厉声", "柔声", "缓缓", "猛然", "忽然", "连忙",
    "急忙", "赶紧", "快步", "大步", "轻轻", "默默", "微微", "淡淡", "冷冷", "静静", "慢慢",
    "匆匆", "狠狠", "紧紧", "悄悄", "偷偷", "幽幽", "喃喃", "怔怔", "呆呆", "愣愣", "傻傻",
    "苦苦", "连连", "频频", "深深", "重重", "愤愤", "恨恨", "徐徐", "渐渐", "苦笑", "冷笑",
    "微笑", "轻笑", "嗤笑", "干笑", "大笑", "狂笑", "冷哼", "轻哼", "颤声", "哑声", "大声",
    "小声", "面无表情", "不动声色", "似笑非笑", "不紧不慢", "若无其事", "漫不经心", "一本正经",
    "若有所思", "轰然", "骤然", "悄然", "陡然", "霍然", "蓦然", "倏然",
];

/// 称谓与动作之间的时间/语气副词：`他的爷爷早就回来了`、`奶奶也笑了`。
/// 单字副词只在后面确实紧跟动作词时才会被跳过，不会单独构成候选。
const APPELLATION_LEADING_ADVERBS: &[&str] = &[
    "早就", "已经", "正在", "刚刚", "一直", "总是", "常常", "经常", "每天", "每日", "平日",
    "往日", "终于", "突然", "立刻", "马上", "顿时", "不禁", "不由", "只好", "只能", "仍然",
    "还是", "只是", "一起", "一同", "连忙", "急忙", "赶紧", "正", "也", "都", "还", "又",
    "便", "就", "才", "刚",
];

/// 只作称谓动作证据、不进全局 `ACTION_WORDS` 的动作短语：
/// 「他的爷爷早就回来了」「小乞丐走了过来」「叔叔走了进来」。
/// 普通姓名候选不使用这些短语，避免「陈默快回来」被截成「陈默快」这类半截假名。
const APPELLATION_ACTION_WORDS: &[&str] = &["回来", "走了过来", "走了进来"];

/// 明确言语动词：阿/小/老前缀候选的名字用字不在白名单时，只有紧跟这些
/// 言语动作才接受（如「小柱子说」）；摇头/点头/皱眉/笑 等非言语动作不放行，
/// 避免「老树摇头」「小猫点头」这类拟人描写产出角色。
const SPEECH_ACTION_WORDS: &[&str] = &[
    "说道", "问道", "答道", "笑道", "喝道", "叫道", "喊道", "低声道", "沉声道", "开口道",
    "应道", "怒道", "吼道", "回答", "喃喃", "喃喃道", "喃喃自语", "说", "道", "问", "答", "喊",
    "叫", "喝", "骂", "叹", "嘀咕", "低语", "开口",
];

/// 阿/小/老 前缀候选的名字用字白名单（常见名字用字 + 数字排行）。
const PREFIX_NAME_CHARS: &str = "一二三四五六七八九十伟芳娜敏静丽强磊军洋勇艳杰娟涛明超秀霞平刚桂英华玉萍红玲芬燕彬斌鑫辉鹏飞龙凤梅兰竹菊莲荷香春冬雪秋月夏雨风云海波宁康健乐欣悦怡然思远志豪俊轩浩宇涵萱诺彤萌甜珍宝珍珠翠芝蕙心慧聪颖美佳嘉琪琦瑶琳璐珊瑞瑜瑾璇莹洁纯真善德仁礼智信雄少华国栋建永福贵财旺发来添光耀星辉亮祖荣昌盛兴隆安康泰和顺平婉妍姝媛嫣薇蕾蕊茜芸琴书诗韵雅淑贤惠娴婷凡炎文武峰阳辰晨逸枫尘羽泽博哲凯丹东南昊皓岚霖睿淼爽";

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
    collect_intro_candidates(
        text,
        &existing_index,
        &claimed_alias_keys,
        &mut candidates,
    );
    collect_action_candidates(
        text,
        &existing_index,
        &claimed_alias_keys,
        &mut candidates,
    );
    // 称谓候选独立收集，不参与别名归属判定，也不挤占具名候选的 20 个名额。
    let mut appellation_candidates: HashMap<String, CandidateState> = HashMap::new();
    collect_appellation_candidates(
        text,
        &existing_index,
        &claimed_alias_keys,
        &mut appellation_candidates,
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
    candidate_states.sort_by(compare_candidate_order);
    candidate_states.truncate(MAX_CHARACTERS);
    if candidate_states.len() < MAX_CHARACTERS {
        let named_keys: HashSet<String> = candidate_states
            .iter()
            .map(|candidate| person_key(&candidate.name))
            .collect();
        let mut appellations: Vec<CandidateState> = appellation_candidates
            .into_values()
            .filter(|candidate| !named_keys.contains(&person_key(&candidate.name)))
            .collect();
        appellations.sort_by(compare_candidate_order);
        let remaining = MAX_CHARACTERS - candidate_states.len();
        candidate_states.extend(appellations.into_iter().take(remaining));
        candidate_states.sort_by(compare_candidate_order);
    }
    let entities = candidate_states
        .into_iter()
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
        || ends_with_any(alias, TITLE_SUFFIXES)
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
    let non_person_named_keys = collect_non_person_named_keys(text);

    let mut observations = Vec::new();
    let mut consumed_until = 0;
    let mut carry: Option<CarryAlias> = None;
    // 别名 key → (主名, 该别名在正文中的结束位置)：用于「又名阿默，人称阿疏」这类回指。
    let mut alias_primaries: HashMap<String, (NameSpan, usize)> = HashMap::new();

    for hit in hits {
        if hit.start < consumed_until {
            continue;
        }
        if hit.marker.ends_with("叫做") {
            let non_person = intro_name_span(text, hit.end)
                .map(|span| non_person_naming_with_postfix(text, hit.start, span.end))
                .unwrap_or_else(|| non_person_naming_subject(text, hit.start));
            if non_person {
                continue;
            }
        }
        consumed_until = hit.end;

        let mut left = left_name_run(text, hit.start, true).and_then(|(run_start, run_end)| {
            let run_key = person_key(&text[run_start..run_end]);
            if let Some((primary, alias_end)) = alias_primaries.get(&run_key) {
                if *alias_end == run_end && !contains_sentence_break(&text[*alias_end..hit.start]) {
                    return Some(primary.clone());
                }
            }
            let span = choose_name_span(
                &text[run_start..run_end],
                run_start,
                existing,
                true,
                false,
                false,
            )?;
            let span = trim_name_span_trailing_predicate(span);
            (!contains_sentence_break(&text[span.end..hit.start])).then_some(span)
        });
        if let Some(span) = left.as_ref() {
            if is_person_role_noun(&span.name)
                && text[..span.start].trim_end().ends_with('的')
            {
                left = named_person_before_postfix(text, span.start, existing);
            }
        }
        let naming_call_marker =
            hit.marker.ends_with("叫做") || matches!(hit.marker, "又叫" | "也叫");
        if naming_call_marker
            && left.as_ref().is_some_and(|span| {
                text[..span.start].trim_end().ends_with('的')
                    && named_person_before_postfix(text, span.start, existing).is_none()
            })
        {
            // 「这个和尚的儿子（又/也/被）叫做白虹」是在给「…的+亲属/身份」取名，
            // 交给 intro 路径记录白虹，避免把「儿子」当作别名主名。
            continue;
        }
        if let Some((de_index, phrase)) = alias_postfix_phrase(text, hit.start) {
            match classify_naming_postfix_noun(phrase) {
                NamingPostfixKind::Object => {
                    if named_person_before_postfix_at(text, de_index, existing).is_some() {
                        continue;
                    }
                }
                NamingPostfixKind::Person => {
                    if let Some(span) = named_person_before_postfix_at(text, de_index, existing) {
                        left = Some(span);
                    }
                }
                NamingPostfixKind::Unknown => {}
            }
        }
        if left.as_ref().is_some_and(|primary| {
            let key = person_key(&primary.name);
            non_person_named_keys.contains(&key) && !existing.by_key.contains_key(&key)
        }) {
            continue;
        }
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
    let non_person_named_keys = collect_non_person_named_keys(text);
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
        // 「名叫/叫做」以及「…的孙子叫白虹」中的「叫」是命名动词，不是动作锚点，
        // 否则会在名字前产出「孙子名」「孙子」这类残缺候选。
        if action_word == "叫" && is_naming_call_anchor(text, action_start) {
            continue;
        }
        // 「问题」中的单字「问」仍可作为左侧姓名锚点（如「他问白虹问题」），
        // 但候选若带谓词尾（「白虹思考」「白虹没」）需先规范化再收录。
        let question_noun_anchor =
            action_word == "问" && text[action_start..].starts_with("问题");
        let speech_action = SPEECH_ACTION_WORDS.contains(&action_word);
        let mut run_start = action_run_start(text, action_start);
        let mut base_run_end = action_run_end_with_adverb_overlap(text, run_start, action_start);
        if run_start == action_start {
            // 「冷冷地/淡淡地/低声地」和「微笑着说/冷哼着说」中，地/着
            // 是语法边界；只有其前确实以方式副词结尾时才跳过，避免把
            // 「陈默冷静地说」误截成「陈默冷静」。
            let before_particle = if text[..action_start].ends_with('地') {
                Some(action_start - '地'.len_utf8())
            } else if text[..action_start].ends_with('着') {
                let before = action_start - '着'.len_utf8();
                ends_with_adverb_at(text, before).then_some(before)
            } else {
                None
            };
            let before_particle =
                before_particle.filter(|before| ends_with_adverb_at(text, *before));
            if let Some(before) = before_particle {
                if let Some(word) = trailing_adverb_at(text, before) {
                    base_run_end = before - word.len();
                    run_start = action_run_start(text, base_run_end);
                } else {
                    run_start = action_run_start(text, before);
                    base_run_end = before;
                }
            }
        }
        if run_start == base_run_end {
            continue;
        }
        // 先试完整 run（如「陈微微」本身是姓名）；完整串不合法时，再逐级去掉
        // 紧贴动作词前的副词/方式词或称谓（如「陈默低声」→「陈默」、
        // 「陈默道长」→「陈默」）。
        let mut run_ends = vec![base_run_end];
        let mut run_end = base_run_end;
        while let Some(word) = trailing_decorator(text, run_start, run_end) {
            run_end -= word.len();
            if run_end <= run_start {
                break;
            }
            run_ends.push(run_end);
        }
        let mut accepted: Option<NameSpan> = None;
        for run_end in run_ends {
            let run = &text[run_start..run_end];
            if !action_run_has_candidate_start(run) {
                continue;
            }
            let run_key = person_key(run);
            if !run_key.is_empty() && candidates.contains_key(&run_key) {
                break;
            }
            let Some(span) = choose_name_span(run, run_start, existing, true, true, speech_action)
            else {
                continue;
            };
            if !action_span_is_usable(&span, existing, claimed_alias_keys, speech_action) {
                continue;
            }
            accepted = Some(span);
            break;
        }
        // 介词结构会把主语和动作隔开（「萧薰儿从人群中走出」「陈默把门推开」）。
        // 只在常规回溯没有结果时，回看介词前紧邻的姓名，避免凭空扩大候选。
        if accepted.is_none() {
            accepted = prepositional_action_candidate(
                text,
                run_start,
                action_start,
                existing,
                claimed_alias_keys,
                speech_action,
            );
        }
        let Some(mut span) = accepted else {
            continue;
        };
        if question_noun_anchor {
            span = normalize_question_noun_action_span(span, text);
            if !action_span_is_usable(&span, existing, claimed_alias_keys, speech_action) {
                continue;
            }
            candidates.retain(|_, candidate| {
                !(candidate.first_start == span.start
                    && candidate.first_end < span.end
                    && span
                        .name
                        .strip_prefix(&candidate.name)
                        .is_some_and(|rest| {
                            rest.starts_with('问') && rest.chars().count() > 1
                        }))
            });
        }
        let span_key = person_key(&span.name);
        if non_person_named_keys.contains(&span_key) && !existing.by_key.contains_key(&span_key) {
            continue;
        }
        record_candidate(candidates, existing, span.name, span.start, span.end);
    }
}

/// 收集「特征性称谓」候选：`小少年/小姑娘/爷爷/奶奶…` 在句中作动作主体时
/// 视为具体人物。称谓不在 `GENERIC_PERSON_WORDS` 中放开，避免影响具名候选、
/// 别名安全与既有泛称过滤；这里只按独立词表 + 词边界 + 动作证据判定。
fn collect_appellation_candidates(
    text: &str,
    existing: &ExistingIndex,
    claimed_alias_keys: &HashSet<String>,
    candidates: &mut HashMap<String, CandidateState>,
) {
    let non_person_named_keys = collect_non_person_named_keys(text);
    for word in APPELLATION_CANDIDATE_WORDS {
        for (start, _) in text.match_indices(word) {
            let end = start + word.len();
            if !appellation_word_boundary_ok(text, start) {
                continue;
            }
            let after = &text[end..];
            if after.starts_with('们') || after.starts_with('等') {
                continue;
            }
            // 并列称谓（爷爷奶奶/爸爸妈妈/哥哥姐姐）整体不产出候选。
            if APPELLATION_CANDIDATE_WORDS
                .iter()
                .any(|other| after.starts_with(other) || text[..start].ends_with(other))
            {
                continue;
            }
            let key = person_key(word);
            if key.is_empty()
                || claimed_alias_keys.contains(&key)
                || existing.by_key.contains_key(&key)
                || non_person_named_keys.contains(&key)
            {
                continue;
            }
            if !appellation_has_action_evidence(text, end) {
                continue;
            }
            record_candidate(candidates, existing, (*word).to_string(), start, end);
        }
    }
}

/// 称谓词前的合法边界：文首、空白、句读、引号，或紧贴虚词/量词/代词/连接词。
/// 这样「老爷爷」「小小少年」「陈默小师妹」「李爷爷」不会被拆出子词。
fn appellation_word_boundary_ok(text: &str, start: usize) -> bool {
    match text[..start].chars().next_back() {
        None => true,
        Some(character) => {
            character.is_whitespace()
                || is_clause_punctuation(character)
                || is_wrapping_quote(character)
                || "的个位名他她我你它这那此和与跟及…—".contains(character)
        }
    }
}

/// 称谓后是否紧跟动作主体证据：跳过空白与最多 4 轮时间/语气副词后命中动作词；
/// 「他的爷爷叫白虹」这类命名句中的「叫」不算动作证据。
fn appellation_has_action_evidence(text: &str, word_end: usize) -> bool {
    let mut cursor = skip_spaces(text, word_end);
    for _ in 0..4 {
        if let Some(action) = longest_action_word_at(text, cursor) {
            return !(action == "叫" && is_naming_call_anchor(text, cursor));
        }
        let Some(adverb) = longest_appellation_adverb_at(text, cursor) else {
            return false;
        };
        cursor = skip_spaces(text, cursor + adverb.len());
        if let Some(particle) = text[cursor..].chars().next() {
            if particle == '地' || particle == '着' {
                cursor = skip_spaces(text, cursor + particle.len_utf8());
            }
        }
    }
    match longest_action_word_at(text, cursor) {
        Some(action) => action != "叫" || !is_naming_call_anchor(text, cursor),
        None => false,
    }
}

fn longest_action_word_at(text: &str, cursor: usize) -> Option<&'static str> {
    longest_word_at(text, cursor, ACTION_WORDS)
        .into_iter()
        .chain(longest_word_at(text, cursor, SPEECH_ACTION_WORDS))
        .chain(longest_word_at(text, cursor, APPELLATION_ACTION_WORDS))
        .max_by_key(|word| word.len())
}

fn longest_appellation_adverb_at(text: &str, cursor: usize) -> Option<&'static str> {
    longest_word_at(text, cursor, ADVERB_WORDS)
        .into_iter()
        .chain(longest_word_at(text, cursor, APPELLATION_LEADING_ADVERBS))
        .max_by_key(|word| word.len())
}

fn longest_word_at<'a>(text: &str, cursor: usize, words: &[&'a str]) -> Option<&'a str> {
    words
        .iter()
        .copied()
        .filter(|word| !word.is_empty() && text[cursor..].starts_with(word))
        .max_by_key(|word| word.len())
}

fn action_span_is_usable(
    span: &NameSpan,
    existing: &ExistingIndex,
    claimed_alias_keys: &HashSet<String>,
    speech_action: bool,
) -> bool {
    let key = person_key(&span.name);
    !key.is_empty()
        && !claimed_alias_keys.contains(&key)
        && !existing.by_key.contains_key(&key)
        && is_person_name_candidate_with(&span.name, speech_action)
}

/// 「苦笑道」「微笑道」这类句式中，动作词从「笑」开始，而「苦笑/微笑」是
/// 紧贴其前的方式副词；把重叠的那一个前字从姓名回溯区间中排除，避免残留
/// 「陈默苦」「陈默微」这类半截候选。叠字副词（「微微笑道」）仍由后续
/// trailing_decorator 完整剥离。
fn action_run_end_with_adverb_overlap(
    text: &str,
    run_start: usize,
    action_start: usize,
) -> usize {
    if action_start <= run_start {
        return action_start;
    }
    // 动作词前已经完整带着方式副词时（如「微微笑道」「冷哼道」），
    // 交给 trailing_decorator 整词剥离，避免只削掉重叠的一个字。
    if ends_with_adverb_at(text, action_start) {
        return action_start;
    }
    let Some(previous) = text[..action_start].chars().next_back() else {
        return action_start;
    };
    let Some(first_action) = text[action_start..].chars().next() else {
        return action_start;
    };
    let overlap_end = action_start - previous.len_utf8();
    if overlap_end < run_start {
        return action_start;
    }
    let mut combined = String::with_capacity(previous.len_utf8() + first_action.len_utf8());
    combined.push(previous);
    combined.push(first_action);
    if ADVERB_WORDS.contains(&combined.as_str()) {
        overlap_end
    } else {
        action_start
    }
}

fn ends_with_adverb_at(text: &str, end: usize) -> bool {
    trailing_adverb_at(text, end).is_some()
}

fn trailing_adverb_at(text: &str, end: usize) -> Option<&'static str> {
    ADVERB_WORDS
        .iter()
        .copied()
        .filter(|word| text[..end].ends_with(word))
        .max_by_key(|word| word.len())
}

fn prepositional_action_candidate(
    text: &str,
    run_start: usize,
    action_start: usize,
    existing: &ExistingIndex,
    claimed_alias_keys: &HashSet<String>,
    speech_action: bool,
) -> Option<NameSpan> {
    // 优先检查 run 起点前紧邻的介词（该介词已被 grammar boundary 截断）；
    // 再检查 run 内部最后一个介词（朝/往/替等未列入通用语法边界）。
    let before_run = text[..run_start].trim_end();
    let boundary = before_run
        .chars()
        .next_back()
        .filter(|character| is_name_preposition(*character))
        .map(|character| before_run.len() - character.len_utf8())
        .or_else(|| {
            text[run_start..action_start]
                .char_indices()
                .filter(|(_, character)| is_name_preposition(*character))
                .map(|(index, _)| run_start + index)
                .next_back()
        })?;
    let (name_start, name_end) = left_name_run(text, boundary, false)?;
    if contains_sentence_break(&text[name_end..boundary]) {
        return None;
    }
    let run = &text[name_start..name_end];
    if !action_run_has_candidate_start(run) {
        return None;
    }
    let span = choose_name_span(run, name_start, existing, true, true, speech_action)?;
    action_span_is_usable(&span, existing, claimed_alias_keys, speech_action).then_some(span)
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

fn collect_intro_candidates(
    text: &str,
    existing: &ExistingIndex,
    claimed_alias_keys: &HashSet<String>,
    candidates: &mut HashMap<String, CandidateState>,
) {
    const INTRO_MARKERS: &[&str] = &["我叫", "他叫", "她叫", "名叫", "名为", "叫做", "叫作"];
    let mut hits: Vec<(usize, usize)> = Vec::new();
    for marker in INTRO_MARKERS {
        for (start, _) in text.match_indices(marker) {
            hits.push((start, start + marker.len()));
        }
    }
    for (start, _) in text.match_indices('叫') {
        if bare_naming_call_is_intro(text, start) {
            hits.push((start, start + '叫'.len_utf8()));
        }
    }
    hits.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| left.1.cmp(&right.1))
    });
    let mut consumed_until = 0;
    for (start, end) in hits {
        if start < consumed_until {
            continue;
        }
        let marker = &text[start..end];
        let naming_marker = matches!(marker, "名叫" | "名为" | "叫做" | "叫作" | "叫");
        let Some(span) = intro_name_after(text, end) else {
            continue;
        };
        if naming_marker {
            let postfix = naming_object_postfix(text, span.end);
            let non_person = match postfix {
                NamingPostfixKind::Person => false,
                NamingPostfixKind::Object => true,
                NamingPostfixKind::Unknown => non_person_naming_subject(text, start),
            };
            if non_person {
                if postfix == NamingPostfixKind::Object {
                    consumed_until = end.max(span.end);
                }
                continue;
            }
        }
        consumed_until = end.max(span.end);
        let key = person_key(&span.name);
        if claimed_alias_keys.contains(&key) || existing.by_key.contains_key(&key) {
            continue;
        }
        record_candidate(candidates, existing, span.name, span.start, span.end);
    }
    collect_surname_given_candidates(text, existing, claimed_alias_keys, candidates);
}

/// 「叫」是否处于命名语境：`名叫`、`叫做/叫作`，或小句中 `…的…叫白虹`。
/// 这里只判断语法语境，不要求主语已通过人物白名单；动作锚点路径据此跳过命名
/// 用法的「叫」，避免把未收录称谓（如「他的老爸叫白虹」）截成半截假名。
fn is_naming_call_anchor(text: &str, call_start: usize) -> bool {
    if !text[call_start..].starts_with('叫') {
        return false;
    }
    if text[..call_start].ends_with('名') {
        return true;
    }
    let after_call = call_start + '叫'.len_utf8();
    text[after_call..].starts_with('做')
        || text[after_call..].starts_with('作')
        || is_bare_naming_call_context(text, call_start)
}

/// 裸「叫」的命名语境：本小句含「的」且后面能解析出结构化姓名。
fn is_bare_naming_call_context(text: &str, call_start: usize) -> bool {
    if text[..call_start].ends_with('名') {
        return false;
    }
    let after_call = call_start + '叫'.len_utf8();
    if text[after_call..].starts_with('做') || text[after_call..].starts_with('作') {
        return false;
    }
    let clause_start = text[..call_start]
        .char_indices()
        .rev()
        .find(|(_, character)| {
            is_clause_punctuation(*character) || is_wrapping_quote(*character)
        })
        .map(|(index, character)| index + character.len_utf8())
        .unwrap_or(0);
    let subject = text[clause_start..call_start].trim();
    subject.contains('的') && intro_name_after(text, after_call).is_some()
}

/// 裸「叫」作人物介绍：在命名语境基础上要求主语中心词可确认是人物。
fn bare_naming_call_is_intro(text: &str, call_start: usize) -> bool {
    if !is_bare_naming_call_context(text, call_start) {
        return false;
    }
    let clause_start = text[..call_start]
        .char_indices()
        .rev()
        .find(|(_, character)| {
            is_clause_punctuation(*character) || is_wrapping_quote(*character)
        })
        .map(|(index, character)| index + character.len_utf8())
        .unwrap_or(0);
    let subject = text[clause_start..call_start].trim();
    bare_naming_call_subject_is_person(subject)
}

fn bare_naming_call_subject_is_person(subject: &str) -> bool {
    let subject = subject
        .trim()
        .trim_end_matches(|character: char| "也又还都便就亦才却".contains(character))
        .trim();
    if subject.is_empty() {
        return false;
    }
    if let Some(owner) = subject
        .strip_suffix("名字")
        .or_else(|| subject.strip_suffix("名称"))
        .or_else(|| subject.strip_suffix("姓名"))
    {
        let owner = owner.trim_end().trim_end_matches('的').trim();
        return !owner.is_empty() && bare_naming_call_subject_phrase_is_person(owner);
    }
    bare_naming_call_subject_phrase_is_person(subject)
}

fn bare_naming_call_subject_phrase_is_person(phrase: &str) -> bool {
    let phrase = phrase.trim();
    if phrase.is_empty() || bare_call_subject_has_object_word(phrase) {
        return false;
    }
    let center = phrase
        .rsplit_once('的')
        .map(|(_, center)| center.trim())
        .unwrap_or(phrase);
    if center.is_empty() || bare_call_subject_has_object_word(center) {
        return false;
    }
    is_person_role_noun(center)
        || PERSON_SUBJECT_WORDS
            .iter()
            .any(|word| center.ends_with(word))
        || center
            .chars()
            .last()
            .is_some_and(|character| PERSON_SUBJECT_SUFFIX_CHARS.contains(character))
}

fn bare_call_subject_has_object_word(phrase: &str) -> bool {
    DEMONSTRATIVE_OBJECT_OVERRIDES
        .iter()
        .any(|word| phrase.ends_with(word))
        || NON_PERSON_NAMING_OBJECTS
            .iter()
            .any(|word| phrase.ends_with(word))
        || NON_PERSON_OBJECTS
            .iter()
            .any(|word| phrase.ends_with(word))
        || OBJECT_SUFFIXES
            .iter()
            .any(|word| phrase.ends_with(word))
        || POSTFIX_NON_PERSON_OBJECT_WORDS
            .iter()
            .any(|word| phrase.ends_with(word))
        || POSTFIX_OBJECT_SUFFIX_WORDS
            .iter()
            .any(|word| phrase.ends_with(word))
}

fn intro_name_after(text: &str, marker_end: usize) -> Option<NameSpan> {
    let span = trim_intro_action_suffix(intro_name_span(text, marker_end)?);
    (intro_name_is_structured(&span.name)
        && is_person_name_candidate_with(&span.name, false))
        .then_some(span)
}

fn intro_name_is_structured(name: &str) -> bool {
    let ascii_name = name
        .chars()
        .all(|character| character.is_ascii_alphanumeric())
        && name
            .chars()
            .any(|character| character.is_ascii_alphabetic());
    starts_with_common_surname(name)
        || starts_with_compound_surname(name)
        || starts_with_common_name_prefix(name)
        || ascii_name
}

fn trim_intro_action_suffix(mut span: NameSpan) -> NameSpan {
    const ACTION_SUFFIXES: &[&str] = &[
        "说道", "问道", "答道", "笑道", "喝道", "叫道", "喊道", "骂道", "叹道", "回答", "开口",
        "低语", "嘀咕", "喃喃", "说", "道", "问", "答", "喊", "叫", "喝", "骂", "叹", "笑", "哭",
    ];
    let Some(suffix) = ACTION_SUFFIXES
        .iter()
        .copied()
        .filter(|suffix| span.name.ends_with(suffix))
        .max_by_key(|suffix| suffix.len())
    else {
        return span;
    };
    let prefix = &span.name[..span.name.len() - suffix.len()];
    if prefix.chars().count() >= MIN_NAME_CHARS
        && intro_name_is_structured(prefix)
        && is_person_name_candidate_with(prefix, false)
    {
        span.name = prefix.to_string();
        span.end = span.start + span.name.len();
    }
    span
}

fn intro_name_span(text: &str, marker_end: usize) -> Option<NameSpan> {
    let cursor = skip_spaces_and_punctuation(text, marker_end);
    let (mut span, after) = read_name_span(text, cursor, 4)?;
    let trimmed = trim_intro_trailing_words(&span.name, after, text, MIN_NAME_CHARS);
    if trimmed != span.name {
        span.end = span.start + trimmed.len();
        span.name = trimmed;
    }
    Some(span)
}

const INTRO_TRAILING_WORDS: &[&str] = &[
    "今年", "今日", "今天", "明天", "昨天", "明年", "去年", "现在", "已经", "乃是", "来自",
    "本是", "原是", "生于", "家住", "如今", "自幼", "从小", "现年", "年方", "已是", "已有",
    "年仅", "刚满", "刚刚", "小学", "初中", "高中", "大学", "喜欢", "修炼",
];

/// 姓名窗口后紧跟的常见谓语；与姓名连成 4 字窗口时需剥离，避免把
/// 「白虹吃饭」「白虹买药」之类动作句拼成假名。
const INTRO_FOLLOWING_PREDICATES: &[&str] = &[
    "吃饭", "买药", "回家", "离开", "睡觉", "练功", "打坐", "洗澡", "动手",
    "说话", "喝茶", "喝酒", "看书", "写字", "出去", "进来", "过来", "回去",
    "起来", "坐下", "站起", "走开", "打架", "干活", "做事", "帮忙", "休息",
    "思考", "练剑", "练武", "上学", "读书", "念书", "工作", "生活", "学习", "修炼",
    "思考问题", "学习问题", "休息问题", "看书问题", "打架问题",
];

fn trim_name_span_trailing_predicate(mut span: NameSpan) -> NameSpan {
    loop {
        let Some(word) = INTRO_FOLLOWING_PREDICATES
            .iter()
            .copied()
            .filter(|word| span.name.len() > word.len() && span.name.ends_with(word))
            .max_by_key(|word| word.len())
        else {
            break;
        };
        let prefix = &span.name[..span.name.len() - word.len()];
        if prefix.chars().count() < MIN_NAME_CHARS
            || !intro_name_is_structured(prefix)
            || !is_person_name_candidate_with(prefix, false)
        {
            break;
        }
        let prefix = prefix.to_string();
        span.end = span.start + prefix.len();
        span.name = prefix;
    }
    span
}

fn question_noun_action_is_object(text: &str, span_start: usize) -> bool {
    const QUESTION_OBJECT_VERBS: &[&str] = &[
        "询问", "追问", "质问", "反问", "盘问", "审问", "逼问", "发问", "问到", "问起",
        "问道", "问了", "讯问", "责问", "拷问", "慰问", "访问", "问",
    ];
    const QUESTION_NOUN_SUFFIXES: &[&str] = &["顾问", "学问", "疑问"];
    let before = text[..span_start]
        .trim_end_matches(|character: char| character.is_whitespace() || is_wrapping_quote(character));
    if QUESTION_NOUN_SUFFIXES
        .iter()
        .any(|noun| before.ends_with(noun))
    {
        return false;
    }
    QUESTION_OBJECT_VERBS
        .iter()
        .any(|verb| before.ends_with(verb))
}

fn trim_question_object_predicate_suffix(mut span: NameSpan) -> NameSpan {
    const QUESTION_OBJECT_PREDICATES: &[&str] = &[
        "问他们", "问她们", "问我们", "问你们", "问你", "问他", "问她", "问它", "问您",
        "问起", "问好", "问诊", "问道", "问到", "问了", "问",
    ];
    loop {
        let Some(suffix) = QUESTION_OBJECT_PREDICATES
            .iter()
            .copied()
            .filter(|suffix| span.name.len() > suffix.len() && span.name.ends_with(suffix))
            .max_by_key(|suffix| suffix.len())
        else {
            break;
        };
        let prefix = &span.name[..span.name.len() - suffix.len()];
        if prefix.chars().count() < MIN_NAME_CHARS
            || !intro_name_is_structured(prefix)
            || !is_person_name_candidate_with(prefix, false)
        {
            break;
        }
        let prefix = prefix.to_string();
        span.end = span.start + prefix.len();
        span.name = prefix;
    }
    span
}

fn trim_question_span_non_question_tail(mut span: NameSpan) -> NameSpan {
    loop {
        let suffix = if span.name.ends_with("没想") {
            "没想"
        } else if span.name.ends_with('没') {
            "没"
        } else {
            break;
        };
        let prefix = &span.name[..span.name.len() - suffix.len()];
        if prefix.chars().count() < MIN_NAME_CHARS
            || !intro_name_is_structured(prefix)
            || !is_person_name_candidate_with(prefix, false)
        {
            break;
        }
        let prefix = prefix.to_string();
        span.end = span.start + prefix.len();
        span.name = prefix;
    }
    span
}

fn trim_question_span_trailing_verb_tail(mut span: NameSpan) -> NameSpan {
    loop {
        let Some(last) = span.name.chars().next_back() else {
            break;
        };
        if !matches!(last, '想' | '问') {
            break;
        }
        let prefix = &span.name[..span.name.len() - last.len_utf8()];
        if prefix.chars().count() < MIN_NAME_CHARS
            || !intro_name_is_structured(prefix)
            || !is_person_name_candidate_with(prefix, false)
        {
            break;
        }
        let prefix = prefix.to_string();
        span.end = span.start + prefix.len();
        span.name = prefix;
    }
    span
}

fn normalize_question_noun_action_span(mut span: NameSpan, text: &str) -> NameSpan {
    span = trim_name_span_trailing_predicate(span);
    // 「他问王理想问题」中的「王理想」是问的宾语，本身就是合法完整姓名。
    // 此时禁止把姓名内部的「问」当作动作；但姓名后的第二个问谓词仍要剥离。
    if question_noun_action_is_object(text, span.start) {
        span = trim_question_object_predicate_suffix(span);
        return trim_question_span_non_question_tail(span);
    }
    // 「白虹问师父问题」的动作锚点会把「白虹问师」整体当候选；若候选内部
    // 仍带有前一个「问」动作，优先保留其前的完整主语，避免吞入宾语片段。
    let mut trimmed_inner_question = false;
    if let Some(verb_index) = span.name.rfind('问') {
        let prefix = &span.name[..verb_index];
        if prefix.chars().count() >= MIN_NAME_CHARS
            && intro_name_is_structured(prefix)
            && is_person_name_candidate_with(prefix, false)
        {
            let prefix = prefix.to_string();
            span.end = span.start + prefix.len();
            span.name = prefix;
            trimmed_inner_question = true;
        }
    }
    span = trim_question_span_non_question_tail(span);
    if trimmed_inner_question {
        span = trim_question_span_trailing_verb_tail(span);
    }
    span
}

fn trim_intro_trailing_words(
    name: &str,
    after: usize,
    text: &str,
    min_remaining_chars: usize,
) -> String {
    let mut trimmed = name;
    loop {
        let Some(word) = INTRO_TRAILING_WORDS
            .iter()
            .copied()
            .find(|word| {
                trimmed.len() > word.len()
                    && trimmed.ends_with(word)
                    && (!matches!(*word, "喜欢" | "修炼")
                        || has_following_clause_content(text, after))
            })
        else {
            break;
        };
        trimmed = &trimmed[..trimmed.len() - word.len()];
    }
    if let Some(prefix) = trim_trailing_age(trimmed, after, text, min_remaining_chars) {
        return prefix;
    }
    if let Some(prefix) =
        trim_common_predicate_suffix(trimmed, after, text, min_remaining_chars)
    {
        return prefix;
    }
    // 三字名 + 两字后续词时，4 字窗口只会截到后续词的首字；此时用正文
    // 中紧随其后的字补全该词，再剥离首字。
    for word in INTRO_TRAILING_WORDS {
        for (prefix_len, _) in word.char_indices().skip(1) {
            let prefix = &word[..prefix_len];
            let remainder = &word[prefix_len..];
            if trimmed.len() > prefix.len()
                && trimmed.ends_with(prefix)
                && text[after..].starts_with(remainder)
            {
                return trimmed[..trimmed.len() - prefix.len()].to_string();
            }
        }
    }
    trimmed.to_string()
}

fn trim_trailing_age(
    name: &str,
    after: usize,
    text: &str,
    min_remaining_chars: usize,
) -> Option<String> {
    const AGE_DIGITS: &str = "一二三四五六七八九十百千万零〇两";
    let mut combined = name.to_string();
    let cursor = after.min(text.len());
    for character in text[cursor..].chars().take(6) {
        if character == '岁' {
            combined.push(character);
            break;
        }
        if !AGE_DIGITS.contains(character) {
            break;
        }
        combined.push(character);
    }
    let characters: Vec<(usize, char)> = combined.char_indices().collect();
    if characters.last().map(|(_, character)| *character) != Some('岁') {
        return None;
    }
    let mut digit_start = characters.len() - 1;
    while digit_start > 0 && AGE_DIGITS.contains(characters[digit_start - 1].1) {
        digit_start -= 1;
    }
    if digit_start == characters.len() - 1 {
        return None;
    }
    let cut = characters[digit_start].0;
    if cut > name.len() {
        return Some(String::new());
    }
    let prefix = &name[..cut];
    if prefix.chars().count() >= min_remaining_chars {
        Some(prefix.to_string())
    } else {
        // 已确认是「数字 + 岁」的年龄后缀，但前缀不足一个完整姓名
        // （如「我叫陈十八岁」），明确拒绝而不是回退保留含「岁」的窗口。
        Some(String::new())
    }
}

fn has_following_clause_content(text: &str, after: usize) -> bool {
    let mut cursor = after.min(text.len());
    while cursor < text.len() {
        let character = text[cursor..].chars().next().unwrap();
        if character.is_whitespace() || is_wrapping_quote(character) {
            cursor += character.len_utf8();
            continue;
        }
        return !is_clause_punctuation(character);
    }
    false
}

fn trim_common_predicate_suffix(
    name: &str,
    after: usize,
    text: &str,
    min_remaining_chars: usize,
) -> Option<String> {
    const BOUNDARY_WORDS: &[&str] = &[
        "喜欢", "修炼", "练剑", "练武", "学习", "上学", "读书", "念书", "工作", "生活", "毕业",
        "住在", "今年", "今日", "今天", "明天", "昨天", "明年", "去年", "现在", "已经", "乃是",
        "来自", "本是", "原是", "生于", "家住", "如今", "自幼", "从小", "现年", "年方", "已是",
        "已有", "年仅", "刚满", "刚刚", "小学", "初中", "高中", "大学", "在", "是", "有", "要",
        "想", "去", "上", "学", "做", "当", "住", "读", "念",
    ];
    const SINGLE_CHAR_SPEECH_FOLLOWERS: &[&str] = &[
        "说道", "问道", "答道", "笑道", "喝道", "叫道", "喊道", "骂道", "叹道", "回答", "开口",
        "说", "道", "问", "答", "喊", "叫", "喝", "骂", "叹", "笑", "哭",
    ];
    let mut combined = name.to_string();
    let cursor = after.min(text.len());
    let mut following_chars = 0;
    for character in text[cursor..].chars() {
        if following_chars >= 8
            || character.is_whitespace()
            || is_clause_punctuation(character)
            || is_wrapping_quote(character)
        {
            break;
        }
        combined.push(character);
        following_chars += 1;
    }
    // 三字/四字名以「学/念」结尾、后面紧接多字动作/谓语词时（王文学点了点头、
    // 陈思念喜欢练剑、欧阳青学站在门口），4 字窗口会截成「王文学点」。
    // 先找回以「学/念」结尾的最长合法姓名；不含「学/念」的常见谓语边界
    // （林凡去上学、林凡想练剑）仍交给下面的单字边界逻辑，避免误截两字名。
    let mut longest_xue_nian_name: Option<&str> = None;
    for boundary in name
        .char_indices()
        .map(|(index, _)| index)
        .skip(1)
        .chain(std::iter::once(name.len()))
    {
        let prefix = &name[..boundary];
        if prefix.chars().count() < min_remaining_chars
            || !matches!(prefix.chars().last(), Some('学' | '念'))
        {
            continue;
        }
        if min_remaining_chars >= MIN_NAME_CHARS
            && (!intro_name_is_structured(prefix)
                || !is_person_name_candidate_with(prefix, false))
        {
            continue;
        }
        let rest = &combined[boundary..];
        let multi_char_boundary = BOUNDARY_WORDS
            .iter()
            .chain(INTRO_FOLLOWING_PREDICATES.iter())
            .any(|word| word.chars().count() >= 2 && rest.starts_with(word))
            || INTRO_TRAILING_WORDS.iter().any(|word| rest.starts_with(word))
            || ACTION_WORDS.iter().any(|word| {
                word.chars().count() >= 2 && rest.starts_with(word)
            });
        if multi_char_boundary {
            longest_xue_nian_name = Some(prefix);
        }
    }
    if let Some(prefix) = longest_xue_nian_name {
        return Some(prefix.to_string());
    }
    for (boundary, _) in name.char_indices().skip(1) {
        let prefix = &name[..boundary];
        if prefix.chars().count() < min_remaining_chars {
            continue;
        }
        if min_remaining_chars >= MIN_NAME_CHARS
            && (!intro_name_is_structured(prefix)
                || !is_person_name_candidate_with(prefix, false))
        {
            continue;
        }
        let Some(word) = BOUNDARY_WORDS
            .iter()
            .chain(INTRO_FOLLOWING_PREDICATES.iter())
            .copied()
            .find(|word| combined[boundary..].starts_with(word))
        else {
            continue;
        };
        if word.chars().count() == 1 {
            let after_word = boundary + word.len();
            // 单字边界词只在后面确实还有谓语/宾语时才裁剪；姓名末字命中
            // （「王文学。」的「学」）或紧接言语动作（「王文学说道」）时保留完整姓名。
            if after_word >= combined.len()
                || SINGLE_CHAR_SPEECH_FOLLOWERS
                    .iter()
                    .any(|follower| combined[after_word..].starts_with(follower))
            {
                continue;
            }
        }
        return Some(prefix.to_string());
    }
    None
}

fn collect_non_person_named_keys(text: &str) -> HashSet<String> {
    const MARKERS: &[&str] = &["名叫", "名为", "叫做", "叫作"];
    let mut keys = HashSet::new();
    for marker in MARKERS {
        for (start, _) in text.match_indices(marker) {
            let Some(span) = intro_name_span(text, start + marker.len()) else {
                continue;
            };
            if !non_person_naming_with_postfix(text, start, span.end) {
                continue;
            }
            let key = person_key(&span.name);
            if !key.is_empty() {
                keys.insert(key);
            }
        }
    }
    for (start, _) in text.match_indices('叫') {
        if text[..start].ends_with('名') {
            continue;
        }
        let after_call = start + '叫'.len_utf8();
        if text[after_call..].starts_with('做') || text[after_call..].starts_with('作') {
            continue;
        }
        let Some(span) = intro_name_span(text, after_call) else {
            continue;
        };
        if !non_person_naming_with_postfix(text, start, span.end) {
            continue;
        }
        let key = person_key(&span.name);
        if !key.is_empty() {
            keys.insert(key);
        }
    }
    keys
}

/// 先看 `名叫 X 的 + 后置名词` 的三态判定：人物后置名词优先于指示词物件规则，
/// 物件后置名词直接判非人物，未知时回退到主语结构规则。
fn non_person_naming_with_postfix(text: &str, marker_start: usize, name_end: usize) -> bool {
    match naming_object_postfix(text, name_end) {
        NamingPostfixKind::Person => false,
        NamingPostfixKind::Object => true,
        NamingPostfixKind::Unknown => non_person_naming_subject(text, marker_start),
    }
}

fn previous_content_char(text: &str, mut end: usize) -> Option<(usize, char)> {
    while end > 0 {
        let character = text[..end].chars().next_back()?;
        let start = end - character.len_utf8();
        if character.is_whitespace()
            || is_wrapping_quote(character)
            || is_clause_punctuation(character)
        {
            end = start;
            continue;
        }
        return Some((start, character));
    }
    None
}

fn non_person_naming_subject(text: &str, marker_start: usize) -> bool {
    let mut end = trim_trailing_non_content(text, marker_start);
    for _ in 0..4 {
        let Some(connector) = NAMING_SUBJECT_CONNECTORS
            .iter()
            .copied()
            .filter(|connector| text[..end].ends_with(connector))
            .max_by_key(|connector| connector.len())
        else {
            break;
        };
        end = trim_trailing_non_content(text, end - connector.len());
    }
    let Some((start, character)) = previous_content_char(text, end) else {
        return false;
    };
    let subject_end = start + character.len_utf8();
    let mut context_start = subject_end;
    for _ in 0..12 {
        match text[..context_start].chars().next_back() {
            Some(previous) => context_start -= previous.len_utf8(),
            None => break,
        }
    }
    let context = &text[context_start..subject_end];
    if GENERIC_PERSON_WORDS
        .iter()
        .any(|word| context.ends_with(word))
    {
        return false;
    }
    if DEMONSTRATIVE_PERSON_WORDS
        .iter()
        .any(|word| context.ends_with(word))
    {
        return false;
    }
    if PERSON_SUBJECT_WORDS
        .iter()
        .any(|word| context.ends_with(word))
    {
        return false;
    }
    if demonstrative_object_subject(context) {
        return true;
    }
    NON_PERSON_NAMING_SUBJECT_CHARS.contains(character)
        || NON_PERSON_NAMING_OBJECTS
            .iter()
            .any(|word| context.ends_with(word))
        || NON_PERSON_OBJECTS.iter().any(|word| context.ends_with(word))
        || OBJECT_SUFFIXES.iter().any(|word| context.ends_with(word))
        || POSTFIX_NON_PERSON_OBJECT_WORDS
            .iter()
            .any(|word| context.ends_with(word))
        || POSTFIX_OBJECT_SUFFIX_WORDS
            .iter()
            .any(|word| context.ends_with(word))
}

/// 指示词「这/那/此」之后、命名标记之前的主语若不含量词人物词（人/女/男、
/// 少年/少女/掌门/士兵…），按结构性规则判为物件/地点/功法等非人物主语。
/// 排除「从此/因此/此时/此处…」固定副词搭配与「从这以后/在这时」时间状语，
/// 且指示词前若已有人物代词/人物词（他/她/此人/那人…）则判为人物。
fn demonstrative_object_subject(context: &str) -> bool {
    let mut marker: Option<(usize, char)> = None;
    for (index, character) in context.char_indices().rev() {
        match character {
            '这' | '那' => {
                if !is_adverbial_demonstrative(context, index, character) {
                    marker = Some((index, character));
                    break;
                }
            }
            '此' => {
                if !is_fixed_non_demonstrative_phrase(context, index) {
                    marker = Some((index, character));
                    break;
                }
                // 「它此后/此前/此次/此番…」「此后…」跳过固定搭配后，
                // 若其前没有人物主语（空或「它」/物件），仍按非人物主语处理。
                if prefix_is_non_person_subject(&context[..index]) {
                    return true;
                }
            }
            _ => {}
        }
    }
    let Some((marker_index, marker)) = marker else {
        return false;
    };
    let tail = &context[marker_index + marker.len_utf8()..];
    if tail.is_empty() {
        return false;
    }
    let noun = strip_leading_measure_word(tail);
    match classify_naming_postfix_noun(noun) {
        NamingPostfixKind::Person => false,
        NamingPostfixKind::Object => true,
        NamingPostfixKind::Unknown => {
            if DEMONSTRATIVE_OBJECT_OVERRIDES
                .iter()
                .any(|word| noun.starts_with(word))
            {
                true
            } else {
                !contains_person_indicator(tail)
            }
        }
    }
}

/// 去掉指示词后紧邻的量词（把/面/条/头/匹/枚/本/座/个/位…），返回中心名词，
/// 便于复用后置名词的三态人物/物件判定。
fn strip_leading_measure_word(tail: &str) -> &str {
    const MEASURE_WORDS: &[&str] = &[
        "个", "位", "名", "只", "头", "匹", "条", "根", "块", "双", "顶", "支", "枚", "本",
        "座", "件", "柄", "台", "部", "册", "卷", "株", "棵", "朵", "颗", "粒", "滴", "阵",
        "道", "缕", "门", "份", "堆", "群", "束", "串", "排", "列", "片", "层", "重", "堵",
        "面", "扇", "尊", "具", "辆", "艘", "杯", "壶", "套", "招", "首", "幅", "张", "间",
        "家", "所", "处", "方", "股", "团", "把", "口", "碗", "盘", "碟", "对", "副", "服",
        "贴", "剂", "味", "坛", "瓶", "罐", "箱", "筐", "篮", "袋", "包", "捆", "担", "挑",
    ];
    MEASURE_WORDS
        .iter()
        .find(|word| tail.starts_with(*word))
        .map(|word| &tail[word.len()..])
        .unwrap_or(tail)
}

fn is_fixed_non_demonstrative_phrase(context: &str, index: usize) -> bool {
    let end = index + '此'.len_utf8();
    if let Some(previous) = context[..index].chars().next_back() {
        let start = index - previous.len_utf8();
        if NON_DEMONSTRATIVE_PHRASES.contains(&&context[start..end]) {
            return true;
        }
    }
    if let Some(next) = context[end..].chars().next() {
        let end_with_next = end + next.len_utf8();
        if NON_DEMONSTRATIVE_PHRASES.contains(&&context[index..end_with_next]) {
            return true;
        }
    }
    false
}

fn is_adverbial_demonstrative(context: &str, index: usize, marker: char) -> bool {
    let end = index + marker.len_utf8();
    let tail = &context[end..];
    const TIME_SUFFIXES: &[&str] = &["以后", "之后", "以前", "之前", "时候", "会儿", "时", "刻"];
    if !TIME_SUFFIXES.iter().any(|suffix| tail.starts_with(suffix)) {
        return false;
    }
    context[..index]
        .chars()
        .next_back()
        .is_some_and(|previous| "从自到在于至当由趁".contains(previous))
}

/// 固定搭配（此后/此前/此次/此番…）之前的成分是否明确为非人物主语
/// （空、它、物件/地点名词）；人物代词/称谓或未知成分返回 false，避免误杀真名。
fn prefix_is_non_person_subject(prefix: &str) -> bool {
    let trimmed = prefix.trim_end_matches(|character: char| {
        character.is_whitespace() || is_clause_punctuation(character)
    });
    if trimmed.is_empty() {
        return true;
    }
    if trimmed
        .chars()
        .any(|character| "我你他她咱谁人".contains(character))
    {
        return false;
    }
    if GENERIC_PERSON_WORDS
        .iter()
        .any(|word| *word != "它" && trimmed.ends_with(word))
        || PERSON_SUFFIXES.iter().any(|word| trimmed.ends_with(word))
        || TITLE_SUFFIXES.iter().any(|word| trimmed.ends_with(word))
        || DEMONSTRATIVE_PERSON_WORDS
            .iter()
            .any(|word| trimmed.ends_with(word))
    {
        return false;
    }
    trimmed.ends_with('它')
        || trimmed
            .chars()
            .last()
            .is_some_and(|character| NON_PERSON_NAMING_SUBJECT_CHARS.contains(character))
        || NON_PERSON_NAMING_OBJECTS
            .iter()
            .any(|word| trimmed.ends_with(word))
        || NON_PERSON_OBJECTS.iter().any(|word| trimmed.ends_with(word))
        || OBJECT_SUFFIXES.iter().any(|word| trimmed.ends_with(word))
        || POSTFIX_OBJECT_SUFFIX_WORDS
            .iter()
            .any(|word| trimmed.ends_with(word))
}

/// `名叫 X 的 + 后置名词` 的三态判定：人物/物件/未知。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NamingPostfixKind {
    Person,
    Object,
    Unknown,
}

fn naming_object_postfix(text: &str, name_end: usize) -> NamingPostfixKind {
    let mut cursor = skip_spaces(text, name_end.min(text.len()));
    if !text[cursor..].starts_with('的') {
        return NamingPostfixKind::Unknown;
    }
    cursor += '的'.len_utf8();
    cursor = skip_spaces(text, cursor);
    let noun_end = naming_postfix_noun_end(text, cursor);
    if noun_end == cursor {
        return NamingPostfixKind::Unknown;
    }
    classify_naming_postfix_noun(&text[cursor..noun_end])
}

/// 从 `start` 起取后置名词的结束位置：遇到标点/空白/语法边界（`之` 除外，
/// 避免把「玄铁之剑」「王者之剑」截短），或体貌助词前紧邻的动作动词即截断，
/// 避免动作/宗门修饰把人物职业误判成物件；动作词本身在分类阶段按前缀判定剥离。
fn naming_postfix_noun_end(text: &str, start: usize) -> usize {
    const MAX_POSTFIX_NOUN_CHARS: usize = 32;
    // 体貌助词（了/着/过）前的单字动作动词（「剑士走了进来」「剑士站着」）。
    const ASPECT_VERB_CHARS: &str =
        "走跑冲站坐躺靠转回来看望盯笑哭点摇抬低伸握抓推拉拿放递接取翻打开关拍挥摆招哼愣怔停叹问说喊叫喝骂答奔迈踏跨扫穿戴披挂佩悬端背抱牵骑踩踢跃跳爬滚倒跪蹲趴卧睡醒起落升降进出退归到达离";
    let mut segment_end = start;
    let mut count = 0;
    for (offset, character) in text[start..].char_indices() {
        if count >= MAX_POSTFIX_NOUN_CHARS
            || character.is_whitespace()
            || is_clause_punctuation(character)
            || is_wrapping_quote(character)
            || !is_name_character(character)
        {
            break;
        }
        segment_end = start + offset + character.len_utf8();
        count += 1;
    }
    if segment_end == start {
        return start;
    }
    let segment = &text[start..segment_end];
    let mut noun_end = segment_end;
    for (offset, character) in segment.char_indices() {
        if character == '之' {
            let after_zhi = start + offset + character.len_utf8();
            let rest = &text[after_zhi..segment_end];
            if is_postfix_object_after_zhi(rest) || is_postfix_person_after_zhi(rest) {
                continue;
            }
        }
        if is_grammar_boundary(character) {
            // 已知人物中心词内部的语法字（如「扫地僧」的「地」）不是边界。
            if POSTFIX_PERSON_CENTER_WORDS
                .iter()
                .any(|word| segment.starts_with(word) && offset < word.len())
            {
                continue;
            }
            // 词首的「和」以及「和尚」等人物词内部的「和」不是连词边界。
            if character == '和'
                && (offset == 0 || is_postfix_person_after_he(&text[start + offset..segment_end]))
            {
                continue;
            }
            let mut cut = start + offset;
            if matches!(
                character,
                '了' | '着' | '过' | '地' | '得' | '在' | '向' | '从' | '与' | '和' | '跟'
                    | '对' | '把' | '被' | '给' | '让' | '使' | '为'
            ) {
                while cut > start {
                    let previous = text[..cut].chars().next_back().unwrap();
                    if ASPECT_VERB_CHARS.contains(previous) {
                        cut -= previous.len_utf8();
                    } else {
                        break;
                    }
                }
            }
            noun_end = cut;
            break;
        }
    }
    noun_end
}

fn is_postfix_object_after_zhi(rest: &str) -> bool {
    let Some(next) = rest.chars().next() else {
        return false;
    };
    POSTFIX_OBJECT_SUFFIX_WORDS
        .iter()
        .any(|word| rest.starts_with(word))
        || NON_PERSON_NAMING_SUBJECT_CHARS.contains(next)
}

fn is_postfix_person_after_zhi(rest: &str) -> bool {
    POSTFIX_PERSON_CENTER_WORDS
        .iter()
        .filter_map(|word| word.strip_prefix('之'))
        .any(|suffix| rest.starts_with(suffix))
}

fn is_postfix_person_after_he(rest: &str) -> bool {
    GENERIC_PERSON_WORDS
        .iter()
        .chain(TITLE_SUFFIXES.iter())
        .chain(DEMONSTRATIVE_PERSON_WORDS.iter())
        .filter(|word| word.starts_with('和'))
        .any(|word| rest.starts_with(word))
}

fn classify_naming_postfix_noun(noun: &str) -> NamingPostfixKind {
    let noun_end = naming_postfix_noun_end(noun, 0);
    let segment = &noun[..noun_end];
    if segment.is_empty() {
        return NamingPostfixKind::Unknown;
    }
    let mut action_matches: Vec<(usize, usize)> = Vec::new();
    for word in ACTION_WORDS.iter().chain(POSTFIX_ACTION_PHRASES.iter()) {
        if word.chars().count() < 2 {
            continue;
        }
        for (relative, _) in segment.match_indices(word) {
            if relative > 0 {
                action_matches.push((relative, word.chars().count()));
            }
        }
    }
    action_matches.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| right.1.cmp(&left.1))
    });
    for (relative, _) in action_matches {
        match classify_naming_postfix_core(&segment[..relative]) {
            NamingPostfixKind::Unknown => {}
            kind => return kind,
        }
    }
    if let Some(last) = segment.chars().next_back() {
        if ACTION_WORDS
            .iter()
            .any(|word| word.chars().count() == 1 && word.starts_with(last))
        {
            let prefix = &segment[..segment.len() - last.len_utf8()];
            if !prefix.is_empty() {
                match classify_naming_postfix_core(prefix) {
                    NamingPostfixKind::Unknown => {}
                    kind => return kind,
                }
            }
        }
    }
    classify_naming_postfix_core(segment)
}

fn classify_naming_postfix_core(noun: &str) -> NamingPostfixKind {
    if is_person_role_noun(noun) {
        return NamingPostfixKind::Person;
    }
    if is_object_postfix_noun(noun) {
        return NamingPostfixKind::Object;
    }
    if contains_person_indicator(noun) {
        return NamingPostfixKind::Person;
    }
    NamingPostfixKind::Unknown
}

/// 先判人物职业/身份（剑士/店主/书童/傀儡师…），再判物件首字表。
fn is_person_role_noun(noun: &str) -> bool {
    if POSTFIX_OBJECT_OVERRIDE_WORDS
        .iter()
        .any(|word| noun.ends_with(word))
    {
        return false;
    }
    noun.chars()
        .last()
        .is_some_and(|character| PERSON_ROLE_SUFFIX_CHARS.contains(character))
        || POSTFIX_PERSON_CENTER_WORDS
            .iter()
            .any(|word| noun.ends_with(word))
        || PERSON_SUFFIXES.iter().any(|word| noun.ends_with(word))
        || GENERIC_PERSON_WORDS
            .iter()
            .any(|word| *word != "它" && noun.ends_with(word))
        || TITLE_SUFFIXES.iter().any(|word| noun.ends_with(word))
        || DEMONSTRATIVE_PERSON_WORDS
            .iter()
            .any(|word| noun.ends_with(word))
}

fn is_object_postfix_noun(noun: &str) -> bool {
    if DEMONSTRATIVE_OBJECT_OVERRIDES
        .iter()
        .any(|word| noun.starts_with(word))
        || POSTFIX_OBJECT_OVERRIDE_WORDS
            .iter()
            .any(|word| noun.ends_with(word))
    {
        return true;
    }
    POSTFIX_NON_PERSON_OBJECT_WORDS
        .iter()
        .any(|word| noun.starts_with(word))
        || POSTFIX_OBJECT_SUFFIX_WORDS
            .iter()
            .any(|word| noun.ends_with(word))
        || noun
            .chars()
            .next()
            .is_some_and(|character| NON_PERSON_NAMING_SUBJECT_CHARS.contains(character))
        || noun
            .chars()
            .last()
            .is_some_and(|character| NON_PERSON_NAMING_SUBJECT_CHARS.contains(character))
        || NON_PERSON_NAMING_OBJECTS
            .iter()
            .any(|word| noun.starts_with(word))
        || NON_PERSON_OBJECTS.iter().any(|word| noun.starts_with(word))
        || OBJECT_SUFFIXES.iter().any(|word| noun.starts_with(word))
}

/// 「一个名叫白虹的剑士，又名阿青」中别名主语是职业后置名词「剑士」时，
/// 回溯到 `名叫/名为/叫做…` 后、`的` 前的真实姓名作为别名主名。
fn named_person_before_postfix(
    text: &str,
    run_start: usize,
    existing: &ExistingIndex,
) -> Option<NameSpan> {
    let before_end = trim_trailing_non_content(text, run_start);
    let before = &text[..before_end];
    let de_index = before.rfind('的')?;
    named_person_before_postfix_at(text, de_index, existing)
}

fn named_person_before_postfix_at(
    text: &str,
    de_index: usize,
    existing: &ExistingIndex,
) -> Option<NameSpan> {
    let boundary = text[..de_index].trim_end().len();
    let span = left_name_span(text, boundary, existing, true)?;
    let before_name = text[..span.start].trim_end();
    const NAMING_MARKERS: &[&str] = &["名叫", "名为", "叫做", "叫作", "叫"];
    NAMING_MARKERS
        .iter()
        .any(|marker| before_name.ends_with(marker))
        .then_some(span)
}

/// 别名标记前若存在 `…的 + 后置名词`（如「名叫白虹的剑士，又名阿青」），
/// 返回最后一个「的」的位置与其后的后置名词短语，供三态人物/物件判定。
fn alias_postfix_phrase(text: &str, alias_start: usize) -> Option<(usize, &str)> {
    let before_end = trim_trailing_non_content(text, alias_start);
    if before_end == 0 {
        return None;
    }
    let mut clause_start = before_end;
    while clause_start > 0 {
        let character = text[..clause_start].chars().next_back().unwrap();
        if is_clause_punctuation(character) || is_wrapping_quote(character) {
            break;
        }
        clause_start -= character.len_utf8();
    }
    let clause = &text[clause_start..before_end];
    let de_index_relative = clause.rfind('的')?;
    let phrase = &clause[de_index_relative + '的'.len_utf8()..];
    if phrase.is_empty() || phrase.chars().count() > 32 {
        return None;
    }
    Some((clause_start + de_index_relative, phrase))
}

fn contains_person_indicator(value: &str) -> bool {
    // 机构/地点/服饰后缀优先排除（执事堂/子弟营/公主殿/道士观/和尚庙）。
    if value
        .chars()
        .last()
        .is_some_and(|character| INSTITUTION_OR_PLACE_SUFFIX_CHARS.contains(character))
    {
        return false;
    }
    value.starts_with('位')
        || value
            .chars()
            .any(|character| matches!(character, '人' | '女' | '男'))
        || GENERIC_PERSON_WORDS
            .iter()
            .any(|word| value.contains(word))
        || PERSON_SUFFIXES.iter().any(|word| value.contains(word))
        || TITLE_SUFFIXES.iter().any(|word| value.contains(word))
        || DEMONSTRATIVE_PERSON_WORDS
            .iter()
            .filter(|word| !DEMONSTRATIVE_IDENTITY_SUFFIX_WORDS.contains(word))
            .any(|word| person_word_not_in_institution(value, word))
        || DEMONSTRATIVE_IDENTITY_SUFFIX_WORDS
            .iter()
            .any(|word| value.ends_with(word))
}

/// `value` 中的人物词后面紧跟机构/场所/服饰后缀（如「公主殿里」「和尚庙中」
/// 「道士观里」）时，该词属于机构名而非人物指示词。
fn person_word_not_in_institution(value: &str, word: &str) -> bool {
    value.match_indices(word).any(|(start, _)| {
        let end = start + word.len();
        !value[end..]
            .chars()
            .next()
            .is_some_and(|next| INSTITUTION_OR_PLACE_SUFFIX_CHARS.contains(next))
    })
}

fn trim_trailing_non_content(text: &str, mut end: usize) -> usize {
    while end > 0 {
        let character = text[..end].chars().next_back().unwrap();
        if character.is_whitespace()
            || is_wrapping_quote(character)
            || is_clause_punctuation(character)
        {
            end -= character.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn collect_surname_given_candidates(
    text: &str,
    existing: &ExistingIndex,
    claimed_alias_keys: &HashSet<String>,
    candidates: &mut HashMap<String, CandidateState>,
) {
    for (start, _) in text.match_indices('姓') {
        let cursor = start + '姓'.len_utf8();
        let surname_len = COMPOUND_SURNAMES
            .iter()
            .filter(|surname| text[cursor..].starts_with(**surname))
            .map(|surname| surname.len())
            .max()
            .or_else(|| {
                text[cursor..]
                    .chars()
                    .next()
                    .filter(|character| common_surname_set().contains(character))
                    .map(char::len_utf8)
            });
        let Some(surname_len) = surname_len else {
            continue;
        };
        let given_marker = cursor + surname_len;
        if !text[given_marker..].starts_with('名') {
            continue;
        }
        let given_start = given_marker + '名'.len_utf8();
        let Some((mut given, after)) = read_name_span(text, given_start, 2) else {
            continue;
        };
        let trimmed = trim_intro_trailing_words(&given.name, after, text, 1);
        if trimmed != given.name {
            given.end = given.start + trimmed.len();
            given.name = trimmed;
        }
        let full_name = format!("{}{}", &text[cursor..given_marker], given.name);
        let key = person_key(&full_name);
        if claimed_alias_keys.contains(&key)
            || existing.by_key.contains_key(&key)
            || !is_person_name_candidate_with(&full_name, false)
        {
            continue;
        }
        record_candidate(candidates, existing, full_name, cursor, given.end);
    }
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

fn compare_candidate_order(left: &CandidateState, right: &CandidateState) -> std::cmp::Ordering {
    left.first_start
        .cmp(&right.first_start)
        .then_with(|| right.name.chars().count().cmp(&left.name.chars().count()))
        .then_with(|| left.name.cmp(&right.name))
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
    if COMPOUND_SURNAMES.contains(&name) || is_material_or_color_object(name) {
        return false;
    }
    if generic_person_word(name).is_some()
        || NON_PERSON_OBJECTS.iter().any(|word| name.contains(word))
        || ends_with_any(name, PERSON_SUFFIXES)
        || ends_with_any(name, TITLE_SUFFIXES)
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
            .is_some_and(|character| "他她它我你这那某众一两几每各此".contains(character))
    {
        return false;
    }
    true
}

fn is_material_or_color_object(name: &str) -> bool {
    if name.chars().count() < 2 {
        return false;
    }
    let Some(first) = name.chars().next() else {
        return false;
    };
    let Some(last) = name.chars().next_back() else {
        return false;
    };
    NON_PERSON_MATERIAL_PREFIXES.contains(first)
        && (NON_PERSON_MATERIAL_OBJECT_SUFFIX_CHARS.contains(last)
            || NON_PERSON_DOMESTIC_ANIMAL_SUFFIX_CHARS.contains(last))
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

/// 紧贴 `end` 前的副词/方式词或称谓（如「低声」「道长」）；用于在完整 run
/// 不合法时逐级回退，使「陈默低声说」收束为「陈默」、「陈默道长」收束为「陈默」，
/// 同时保留「陈微微」这类姓名。
fn trailing_decorator(text: &str, run_start: usize, end: usize) -> Option<&'static str> {
    ADVERB_WORDS
        .iter()
        .chain(TITLE_SUFFIXES.iter())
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

fn is_name_preposition(character: char) -> bool {
    "从向朝往对给把将被和与跟替为".contains(character)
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

    fn assert_names(text: &str, expected: &[&str]) {
        let result = scan_characters(text, &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, expected, "{text}");
    }

    fn assert_names_with_alias(text: &str, expected_name: &str, expected_alias: &str) {
        let result = scan_characters(text, &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec![expected_name], "{text}");
        assert!(
            result.entities[0]
                .aliases
                .iter()
                .any(|alias| alias == expected_alias),
            "{text}: {:?}",
            result.entities
        );
    }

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
            "道长",
            "大师兄",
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
            "少年站在山崖边，黑衣人从松林里走出。那人冷笑。女朋友拉着他。",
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

    #[test]
    fn realistic_narration_recognizes_spec_b1_examples() {
        assert_names("陈默推开门", &["陈默"]);
        assert_names("林疏站在廊下", &["林疏"]);
        assert_names("欧阳青递来一封信", &["欧阳青"]);
        assert_names(
            "陈默推开门。林疏站在廊下。欧阳青递来一封信。",
            &["陈默", "林疏", "欧阳青"],
        );
    }

    #[test]
    fn realistic_narration_strips_manner_adverbs_and_titles() {
        for text in [
            "陈默淡淡道：“走吧。”",
            "陈默冷冷道：“走吧。”",
            "陈默苦笑道：“罢了。”",
            "陈默冷哼道：“就凭你？”",
            "陈默微笑道：“好。”",
            "陈默轻笑道：“有趣。”",
            "陈默微微笑道：“好。”",
            "陈默轻轻笑道：“好。”",
            "陈默淡淡说道：“走吧。”",
            "陈默淡淡地说道：“走吧。”",
            "陈默冷冷地看着她。",
            "陈默缓缓地开口。",
            "陈默低声地说：“走。”",
            "陈默微笑着说：“好。”",
            "陈默冷哼着说：“走。”",
            "陈默面无表情地说道：“走。”",
            "陈默不动声色地说道：“走。”",
            "陈默似笑非笑地看着她。",
            "陈默不紧不慢地开口。",
            "陈默若无其事地说道：“走。”",
            "陈默漫不经心地说道：“走。”",
            "陈默低声说：“走。”",
            "陈默缓缓开口。",
            "陈默微微点头。",
        ] {
            assert_names(text, &["陈默"]);
        }

        assert_names("陈默道长点了点头。", &["陈默"]);
        assert_names("陈默道长说道：“走。”", &["陈默"]);
        assert_names("欧阳青道长点了点头。", &["欧阳青"]);
        assert_names("陈默老先生点了点头。", &["陈默"]);
        assert_names("陈默老师傅说道：“好。”", &["陈默"]);
        assert_names("陈默大师兄点了点头。", &["陈默"]);
        assert_names("陈默大师姐说道：“走。”", &["陈默"]);
        assert_names("陈默二师兄点了点头。", &["陈默"]);
        assert_names("陈默小师妹说道：“好。”", &["陈默"]);
        assert_names("陈默四师姐点了点头。", &["陈默"]);
        assert_names("陈默十师弟说道：“好。”", &["陈默"]);
        assert_names("陈默二长老点了点头。", &["陈默"]);
        assert_names("陈默太上长老说道：“好。”", &["陈默"]);
    }

    #[test]
    fn realistic_narration_recognizes_common_actions_and_intros() {
        let cases: &[(&str, &[&str])] = &[
            ("萧炎站在广场中央，望着那巨大的黑色石碑。", &["萧炎"]),
            ("萧炎站在广场中央", &["萧炎"]),
            ("萧炎握紧了拳头，眼中闪过一丝倔强。", &["萧炎"]),
            (
                "萧薰儿从人群中走出，轻声说道：“萧炎哥哥，我相信你。”",
                &["萧薰儿"],
            ),
            ("萧薰儿从人群中走出", &["萧薰儿"]),
            ("林凡坐在床边，看着窗外的雨。", &["林凡"]),
            ("苏清雪抬起头，看了他一眼。", &["苏清雪"]),
            ("林婉推开门，走了进来。", &["林婉"]),
            ("他叫林凡，是青山村人。", &["林凡"]),
            ("此人名叫林凡，乃是青云宗弟子。", &["林凡"]),
            ("此人名叫林凡乃是青云宗弟子", &["林凡"]),
            ("我叫欧阳青来自青山村", &["欧阳青"]),
            (
                "“你来了。”林凡看着她。“嗯。”苏清雪低下了头。",
                &["林凡", "苏清雪"],
            ),
            ("“我叫林凡。”少年说道。", &["林凡"]),
            ("我叫林凡", &["林凡"]),
            ("此人名叫林凡", &["林凡"]),
            ("林凡看着她", &["林凡"]),
            ("苏清雪低下了头", &["苏清雪"]),
            ("林婉推开门", &["林婉"]),
            ("陈默把门推开", &["陈默"]),
            ("陈默从怀里取出一封信", &["陈默"]),
            ("陈默拿出玉佩", &["陈默"]),
            ("陈默打开门", &["陈默"]),
            ("陈默点点头", &["陈默"]),
            ("陈默摇摇头", &["陈默"]),
            ("陈默挥了挥手", &["陈默"]),
            ("陈默想了想", &["陈默"]),
            ("陈默坐了下来", &["陈默"]),
            ("陈默跑了进来", &["陈默"]),
            ("陈默哼了一声", &["陈默"]),
            ("陈默会心一笑", &["陈默"]),
            ("陈默喃喃", &["陈默"]),
            ("陈默微微一愣", &["陈默"]),
            ("陈默一愣", &["陈默"]),
            ("萧炎将戒指戴在手上", &["萧炎"]),
            ("萧炎戴上戒指", &["萧炎"]),
            ("我叫林凡今年十八岁", &["林凡"]),
            ("我叫苏清雪今年十八岁", &["苏清雪"]),
            ("我叫林凡生于青山村", &["林凡"]),
            ("我叫林凡家住青山村", &["林凡"]),
            ("我叫欧阳青今年十八岁", &["欧阳青"]),
            ("我叫苏清雪现在十八岁", &["苏清雪"]),
            ("此人名为林凡", &["林凡"]),
            ("他名为林凡", &["林凡"]),
            ("此人叫做林凡", &["林凡"]),
            ("他叫做林凡", &["林凡"]),
            ("此人改名为林凡", &["林凡"]),
            ("他取名为林凡", &["林凡"]),
            ("他叫欧阳青", &["欧阳青"]),
            ("我叫Bob", &["Bob"]),
            ("我叫小凡", &["小凡"]),
            ("小炎站在广场中央", &["小炎"]),
            ("姓林名凡", &["林凡"]),
            ("姓欧阳名青", &["欧阳青"]),
        ];
        for &(text, expected) in cases {
            assert_names(text, expected);
        }
    }

    #[test]
    fn realistic_narration_rejects_generic_places_and_objects() {
        for text in [
            "少年推开门",
            "掌柜点了点头",
            "白衣少年抬起头",
            "中年人坐在椅子上",
            "老者站在窗边",
            "黑衣人从暗处走出",
            "玄毒山脉",
            "青云客栈",
            "青山村",
            "巨石",
            "狗尾巴草",
            "长剑",
            "玉佩",
            "黑马",
            "灵力",
            "真气",
            "剑气",
            "天劫",
            "境界",
            "阵法",
            "老头儿摇了摇头",
            "少年抬头看了看天",
            "白衣公子点了点头",
            "白衣道长点了点头",
            "中年男子说道",
            "黑马跑进院子",
            "白马站在河边",
            "马车来到客栈",
            "石桌立在院子中央",
            "高墙立在院中",
            "白杨站在路旁",
            "少年们推开门",
            "老树摇头",
            "小猫点头",
            "小猫走了进来",
            "他叫了一声",
            "名叫小黑",
            "名叫少年",
            "名叫老者",
            "我叫苦不迭",
            "百姓姓名",
            "陈默冷静地说。",
            "少年淡淡地说。",
            "老树缓缓地抬起头。",
            "此剑名为白虹",
            "此刀叫做青霜",
            "此剑取名为白虹",
            "此剑被命名为白虹",
            "此剑改名为白虹",
            "此剑名为白虹，又名青霜",
            "此刀又叫做青霜",
            "这把剑名叫白虹",
            "这把刀被叫做青霜",
            "这门功法名为九转玄功",
            "这门功法叫作九转玄功",
            "这门功法名为九转玄功，又叫做玄天功",
            "功法叫做九转玄功",
            "此剑，名为白虹",
            "他面无表情地说道",
            "少年面无表情地抬起头",
            "他微微一愣",
            "少年微微一愣",
            "他戴上帽子",
        ] {
            assert_names(text, &[]);
        }
    }

    #[test]
    fn realistic_narration_recognizes_round_twenty_two_appellation_subjects() {
        let chapter = "玄毒山脉前一个小少年坐在一个巨石上，嘴里面叼着一根狗尾巴草，左手撑着下颚。“不知道爷爷他们什么时候回来”小少年囔囔的的自言自语看着日落的火烧云，因为往日这个时间他的爷爷早就回来了，他也是每天傍晚来到这块巨石上等待。";
        assert_names(chapter, &["小少年", "爷爷"]);

        let result = scan_characters("爷爷说道。", &[]);
        assert_eq!(result.entities.len(), 1);
        assert_eq!(result.entities[0].name, "爷爷");
        assert_eq!(result.entities[0].description, "爷爷说道。");
        assert!(result.entities[0].aliases.is_empty());

        let positives: &[(&str, &[&str])] = &[
            ("小少年坐在巨石上", &["小少年"]),
            ("爷爷说道", &["爷爷"]),
            ("他的爷爷早就回来了", &["爷爷"]),
            ("爷爷回来了", &["爷爷"]),
            ("小少年回来了", &["小少年"]),
            ("小姑娘抬起头", &["小姑娘"]),
            ("小伙子点了点头", &["小伙子"]),
            ("小家伙跑了过来", &["小家伙"]),
            ("小丫头笑了", &["小丫头"]),
            ("小道士点了点头", &["小道士"]),
            ("小乞丐走了过来", &["小乞丐"]),
            ("小丫鬟说道", &["小丫鬟"]),
            ("小师妹说道", &["小师妹"]),
            ("奶奶说道", &["奶奶"]),
            ("哥哥推开门", &["哥哥"]),
            ("妹妹笑了", &["妹妹"]),
            ("叔叔走了进来", &["叔叔"]),
            ("外公说道", &["外公"]),
            ("外婆叹了口气", &["外婆"]),
            ("爸爸点了点头", &["爸爸"]),
            ("妈妈说道", &["妈妈"]),
            ("太奶奶说道", &["太奶奶"]),
            ("老爷子说道", &["老爷子"]),
            ("老太太点了点头", &["老太太"]),
            ("陈默的爷爷说道", &["爷爷"]),
            ("陈默和爷爷说道", &["陈默", "爷爷"]),
            ("陈默说道。小少年说道。", &["陈默", "小少年"]),
            ("小少年坐在巨石上，爷爷站在旁边。", &["小少年", "爷爷"]),
            (
                "陈默的爷爷陈北山皱眉走来，爷爷看了他一眼。陈北山低声道：“走吧。”",
                &["陈北山", "爷爷"],
            ),
        ];
        for &(text, expected) in positives {
            assert_names(text, expected);
        }

        for text in [
            "小少年囔囔的的自言自语看着日落的火烧云",
            "少年推开门",
            "白衣少年抬起头",
            "黑衣人从暗处走出",
            "掌柜点了点头",
            "师父说道",
            "少女抬起头",
            "老者站在窗边",
            "中年人坐在椅子上",
            "中年男子说道",
            "少年们推开门",
            "小少年们推开门",
            "爷爷奶奶说道",
            "爷爷们说道",
            "老爷爷坐在门口",
            "小小少年坐在门口",
            "爷爷他们说道",
            "“不知道爷爷他们什么时候回来”",
        ] {
            assert_names(text, &[]);
        }
        assert_names("陈默小师妹说道：“好。”", &["陈默"]);
        assert_names("他的爷爷叫白虹", &["白虹"]);
        assert_names("他的奶奶叫白虹", &["白虹"]);
        assert_names("他的爷爷叫白虹吃饭", &["白虹"]);
        assert_names("他的小沙弥叫白虹", &["白虹"]);
        assert_names("一个名叫白虹的少年", &["白虹"]);

        let existing_name = [ExistingCharacter {
            name: "爷爷".to_string(),
            aliases: Vec::new(),
        }];
        let result = scan_characters(chapter, &existing_name);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["小少年"]);

        let existing_alias = [ExistingCharacter {
            name: "陈默".to_string(),
            aliases: vec!["小少年".to_string()],
        }];
        let result = scan_characters(chapter, &existing_alias);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["爷爷"]);
    }

    #[test]
    fn realistic_narration_keeps_round_twenty_three_appellation_action_words_scoped() {
        // 「回来 / 走了过来 / 走了进来」只作称谓动作证据，不得让普通姓名截出半截假名。
        for text in [
            "陈默快回来",
            "陈默明天回来",
            "陈默刚刚回来",
            "陈默要回来",
            "老陈快回来",
            "陈默明天走了过来",
            "陈默快走了过来",
            "老陈快走了过来",
            "陈默快走了进来",
            "陈默要走了过来",
            "陈默回来了",
        ] {
            assert_names(text, &[]);
        }

        // 称谓侧的动作证据保持。
        let positives: &[(&str, &[&str])] = &[
            ("他的爷爷早就回来了", &["爷爷"]),
            ("爷爷回来了", &["爷爷"]),
            ("小少年回来了", &["小少年"]),
            ("小乞丐走了过来", &["小乞丐"]),
            ("叔叔走了进来", &["叔叔"]),
            ("小姑娘抬起头", &["小姑娘"]),
        ];
        for &(text, expected) in positives {
            assert_names(text, expected);
        }

        let chapter = "玄毒山脉前一个小少年坐在一个巨石上，嘴里面叼着一根狗尾巴草，左手撑着下颚。“不知道爷爷他们什么时候回来”小少年囔囔的的自言自语看着日落的火烧云，因为往日这个时间他的爷爷早就回来了，他也是每天傍晚来到这块巨石上等待。";
        assert_names(chapter, &["小少年", "爷爷"]);
    }

    #[test]
    fn realistic_narration_caps_round_twenty_two_appellations_after_named() {
        let named = [
            "陈默", "林疏", "苏清雪", "欧阳青", "林凡", "萧炎", "萧薰儿", "林婉", "沈青",
            "白虹", "阿青", "小婉", "老陈", "阿福", "陈星", "李长风", "王五", "李四", "张三",
            "赵六",
        ];

        let mut text: String = named
            .iter()
            .map(|name| format!("{name}说道。"))
            .collect::<String>();
        text.push_str("小少年说道。");
        let result = scan_characters(&text, &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, named.to_vec());

        let mut text: String = named[1..]
            .iter()
            .map(|name| format!("{name}说道。"))
            .collect::<String>();
        text.push_str("小少年说道。");
        let result = scan_characters(&text, &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        let mut expected = named[1..].to_vec();
        expected.push("小少年");
        assert_eq!(names, expected);
    }

    #[test]
    fn realistic_narration_rejects_measure_word_object_naming() {
        for text in [
            "这枚玉佩名为白虹",
            "这柄神兵名为白虹",
            "这座石碑名为白虹",
            "那口棺材名为白虹",
            "这面铜镜名为白虹",
            "这一招名为白虹",
            "那座客栈名为林凡",
            "这件披风名为林凡",
            "这枚玉佩名叫白虹",
            "他的玉佩名为白虹",
            "他的这柄神兵名为白虹",
            "这枚玉佩叫做白虹",
        ] {
            assert_names(text, &[]);
        }
        let result = scan_characters("这枚玉佩名为白虹，又名青霜", &[]);
        assert!(result.entities.is_empty(), "{:?}", result.entities);
        assert!(result.alias_matches.is_empty(), "{:?}", result.alias_matches);

        assert_names("此人名为林凡", &["林凡"]);
        assert_names("他名为林凡", &["林凡"]);
        assert_names("此人名叫林凡", &["林凡"]);
        assert_names("此人改名为林凡", &["林凡"]);
        assert_names("这名士兵名为林凡", &["林凡"]);
        assert_names("这位掌门名为林凡", &["林凡"]);
    }

    #[test]
    fn realistic_narration_rejects_animal_and_material_action_subjects() {
        for text in [
            "黄狗站在门口",
            "白猫跑进房间",
            "白兔站在树下",
            "黄狗跑了过来",
            "石墙立在院中",
            "石屋坐在山脚",
            "石人站在门口",
            "石狮站在门口",
            "金人站在门口",
            "金盒打开",
            "石窗打开",
            "石盒打开",
            "石门轰然打开",
            "石壁骤然打开",
            "石室轰然打开",
            "石门猛然打开",
            "石壁悄然打开",
            "石室陡然打开",
            "黑狗站在门口",
            "铁门打开",
            "木屋立在路旁",
        ] {
            assert_names(text, &[]);
        }
        assert_names("黄蓉说道", &["黄蓉"]);
        assert_names("石破天说道", &["石破天"]);
        assert_names("金庸说道", &["金庸"]);
    }

    #[test]
    fn realistic_narration_trims_unpunctuated_intro_suffixes() {
        let cases: &[(&str, &[&str])] = &[
            ("我叫林凡今天去上学", &["林凡"]),
            ("我叫林凡明天十八岁", &["林凡"]),
            ("我叫林凡昨天十八岁", &["林凡"]),
            ("我叫林凡刚满十八岁", &["林凡"]),
            ("我叫林凡小学毕业", &["林凡"]),
            ("我叫林凡初中毕业", &["林凡"]),
            ("我叫林凡高中毕业", &["林凡"]),
            ("我叫林凡大学毕业", &["林凡"]),
            ("我叫欧阳青今天十八岁", &["欧阳青"]),
            ("我叫欧阳青明天十八岁", &["欧阳青"]),
            ("我叫欧阳青昨天十八岁", &["欧阳青"]),
            ("我叫欧阳青初中毕业", &["欧阳青"]),
            ("我叫欧阳青高中毕业", &["欧阳青"]),
            ("我叫欧阳青大学毕业", &["欧阳青"]),
            ("我叫欧阳青刚满十八岁", &["欧阳青"]),
            ("我叫欧阳青小学毕业", &["欧阳青"]),
            ("他叫陈默道", &["陈默"]),
            ("我叫林凡道", &["林凡"]),
            ("我叫林凡问", &["林凡"]),
            ("我叫林凡说", &["林凡"]),
            ("他叫陈默问道", &["陈默"]),
            ("我叫林凡今年十八岁", &["林凡"]),
            ("我叫欧阳青今年十八岁", &["欧阳青"]),
            ("我叫林凡", &["林凡"]),
            ("“我叫林凡。”少年说道。", &["林凡"]),
            ("他叫林凡，是青山村人。", &["林凡"]),
            ("此人名叫林凡，乃是青云宗弟子。", &["林凡"]),
        ];
        for &(text, expected) in cases {
            assert_names(text, expected);
        }
    }

    #[test]
    fn realistic_narration_trims_surname_given_trailing_words() {
        let cases: &[(&str, &[&str])] = &[
            ("他姓林名凡今年十八岁", &["林凡"]),
            ("他姓林名凡家住青山村", &["林凡"]),
            ("他姓林名凡今天去上学", &["林凡"]),
            ("他姓林名凡明天十八岁", &["林凡"]),
            ("他姓林名凡刚满十八岁", &["林凡"]),
            ("他姓林名凡小学毕业", &["林凡"]),
            ("她姓欧阳名青今年十八岁", &["欧阳青"]),
            ("她姓欧阳名青生于江南", &["欧阳青"]),
            ("她姓欧阳名青来自江南", &["欧阳青"]),
            ("她姓欧阳名青今天十八岁", &["欧阳青"]),
            ("她姓欧阳名青刚满十八岁", &["欧阳青"]),
            ("她姓欧阳名青初中毕业", &["欧阳青"]),
            ("他姓林名凡", &["林凡"]),
            ("她姓欧阳名青", &["欧阳青"]),
            ("姓林名凡", &["林凡"]),
            ("姓欧阳名青", &["欧阳青"]),
        ];
        for &(text, expected) in cases {
            assert_names(text, expected);
        }
    }

    #[test]
    fn realistic_narration_rejects_compound_surname_and_clothing_fragments() {
        for text in [
            "欧阳先生说道",
            "欧阳公子说道",
            "欧阳长老说道",
            "欧阳先生点了点头",
            "司马先生说道",
            "上官老师说道",
            "东方先生说道",
            "诸葛道长说道",
            "白袍公子说道",
            "金衣姑娘说道",
            "白袍道长说道",
            "黄袍公子说道",
            "黑袍道长说道",
            "青衫公子说道",
            "红裙姑娘说道",
            "白衣道长点了点头",
            "白衣公子",
        ] {
            assert_names(text, &[]);
        }
        assert_names("欧阳青道长点了点头", &["欧阳青"]);
        assert_names("陈默道长点了点头", &["陈默"]);
        assert_names("陈默大师兄点了点头", &["陈默"]);
        assert_names("欧阳青先生说道", &["欧阳青"]);
        assert_names("司马青先生说道", &["司马青"]);
    }

    #[test]
    fn realistic_narration_rejects_round_four_object_naming_edges() {
        for text in [
            "这头狮子名为白虹",
            "这只兔子名为白虹",
            "这枚铜钱名为白虹",
            "这口井名为白虹",
            "这座庙名为白虹",
            "这艘船名为白虹",
            "这件衣服名为白虹",
            "这坛酒名为白虹",
            "这壶茶名为白虹",
            "这座桥名为白虹",
            "这间房名为白虹",
            "这座小镇名为白虹",
            "这个村子名为白虹",
            "这座宅院名为白虹",
            "这个国家名为白虹",
            "这座城池名为白虹",
            "这个部落名为白虹",
            "这座府邸名为白虹",
            "这家店铺名为白虹",
            "这座寺庙名为白虹",
            "这座道观名为白虹",
            "这座书院名为白虹",
            "这座山庄名为白虹",
            "这座城池名为林凡",
            "这座小镇名为林凡",
            "这个村子名为林凡",
            "这枚玉佩又叫做白虹",
            "这枚玉佩也叫做白虹",
            "这枚玉佩还叫做白虹",
            "这枚玉佩又名叫白虹",
            "这枚玉佩又名为白虹",
            "这枚玉佩别名为白虹",
            "这枚玉佩名字叫做白虹",
            "这枚玉佩的名字叫做白虹",
            "这把剑名字叫做白虹",
            "这只狗的名字叫做白虹",
            "这头狮子的名字叫做白虹",
            "这枚玉佩名为白虹。白虹推开门。",
            "这枚玉佩名为白虹，又名青霜。白虹推开门。",
        ] {
            assert_names(text, &[]);
        }
        let result = scan_characters("这枚玉佩又叫做白虹，又名青霜", &[]);
        assert!(result.entities.is_empty(), "{:?}", result.entities);
        assert!(result.alias_matches.is_empty(), "{:?}", result.alias_matches);

        for text in [
            "此人名为林凡",
            "他名为林凡",
            "此人名叫林凡",
            "此人改名为林凡",
            "这名士兵名为林凡",
            "这位掌门名为林凡",
        ] {
            assert_names(text, &["林凡"]);
        }
    }

    #[test]
    fn realistic_narration_trims_round_four_intro_and_surname_suffixes() {
        let cases: &[(&str, &[&str])] = &[
            ("我叫林凡十八岁", &["林凡"]),
            ("我叫林凡十六岁", &["林凡"]),
            ("我叫林凡二十岁", &["林凡"]),
            ("我叫林凡喜欢练剑", &["林凡"]),
            ("我叫林凡修炼了三年", &["林凡"]),
            ("我叫欧阳青十八岁", &["欧阳青"]),
            ("我叫欧阳青喜欢练剑", &["欧阳青"]),
            ("我叫苏清雪十八岁", &["苏清雪"]),
            ("他姓林名凡十八岁", &["林凡"]),
            ("他姓林名凡喜欢练剑", &["林凡"]),
            ("他姓林名凡修炼了三年", &["林凡"]),
            ("她姓欧阳名青十八岁", &["欧阳青"]),
            ("她姓欧阳名青喜欢练剑", &["欧阳青"]),
            ("我叫林凡十八岁，家住青山村", &["林凡"]),
            ("他姓林名凡十八岁，家住青山村", &["林凡"]),
            ("她姓欧阳名青十八岁，生于江南", &["欧阳青"]),
            ("我叫林凡在青山村", &["林凡"]),
            ("我叫林凡去上学", &["林凡"]),
            ("我叫林凡是个少年", &["林凡"]),
            ("我叫林凡想练剑", &["林凡"]),
            ("他姓林名凡在青山村", &["林凡"]),
            ("她姓欧阳名青是青云宗弟子", &["欧阳青"]),
            ("我叫林凡今年十八岁", &["林凡"]),
            ("我叫欧阳青今年十八岁", &["欧阳青"]),
            ("我叫林凡", &["林凡"]),
            ("“我叫林凡。”少年说道", &["林凡"]),
            ("我叫林凡今天去上学", &["林凡"]),
            ("我叫林凡明天十八岁", &["林凡"]),
            ("我叫林凡昨天十八岁", &["林凡"]),
            ("我叫林凡刚满十八岁", &["林凡"]),
            ("我叫林凡小学毕业", &["林凡"]),
            ("我叫欧阳青今天十八岁", &["欧阳青"]),
            ("我叫欧阳青初中毕业", &["欧阳青"]),
            ("我叫欧阳青刚满十八岁", &["欧阳青"]),
            ("他叫陈默道", &["陈默"]),
            ("我叫林凡道", &["林凡"]),
            ("我叫林凡问", &["林凡"]),
            ("他姓林名凡", &["林凡"]),
            ("她姓欧阳名青", &["欧阳青"]),
        ];
        for &(text, expected) in cases {
            assert_names(text, expected);
        }
    }

    #[test]
    fn realistic_narration_preserves_wild_names_and_rejects_domestic_animals() {
        for (text, expected) in [
            ("白狼说道", "白狼"),
            ("白狼点了点头", "白狼"),
            ("白狐说道", "白狐"),
            ("白豹说道", "白豹"),
            ("白熊说道", "白熊"),
            ("白象说道", "白象"),
            ("石猴说道", "石猴"),
            ("石龟说道", "石龟"),
            ("金狮说道", "金狮"),
            ("黄蜂说道", "黄蜂"),
            ("白鹰说道", "白鹰"),
            ("白鹤说道", "白鹤"),
            ("白鹿说道", "白鹿"),
            ("白龙说道", "白龙"),
            ("金龙说道", "金龙"),
        ] {
            assert_names(text, &[expected]);
        }
        for text in [
            "黄狗站在门口",
            "白猫跑进房间",
            "白兔站在树下",
            "黄狗跑了过来",
            "黑狗站在门口",
            "黑马跑进院子",
            "白马站在河边",
            "黄牛站在田边",
            "水牛站在河边",
            "石狮站在门口",
            "石兽站在门口",
            "石鸟站在枝头",
        ] {
            assert_names(text, &[]);
        }
    }

    #[test]
    fn realistic_narration_rejects_round_four_material_action_subjects() {
        for text in [
            "石灯站在门口",
            "金钟立在殿中",
            "石兽站在门口",
            "石鸟站在枝头",
            "石灯笼立在门口",
            "石磨盘立在院中",
        ] {
            assert_names(text, &[]);
        }
    }

    #[test]
    fn realistic_narration_preserves_round_five_predicate_tail_names() {
        let cases: &[(&str, &[&str])] = &[
            ("我叫王文学。", &["王文学"]),
            ("我叫陈文学。", &["陈文学"]),
            ("我叫陈思念。", &["陈思念"]),
            ("我叫陈梦想。", &["陈梦想"]),
            ("我叫陈想念。", &["陈想念"]),
            ("我叫林默学。", &["林默学"]),
            ("我叫陈默学", &["陈默学"]),
            ("我叫欧阳青学。", &["欧阳青学"]),
            ("我叫欧阳青念。", &["欧阳青念"]),
            ("此人名为王文学", &["王文学"]),
            ("此人名叫陈思念", &["陈思念"]),
            ("他叫王文学", &["王文学"]),
            ("此人名为欧阳青学", &["欧阳青学"]),
            ("他姓林名文学", &["林文学"]),
            ("他姓林名思念", &["林思念"]),
            ("她姓欧阳名文学", &["欧阳文学"]),
            ("我叫王文学说道", &["王文学"]),
            ("此人名为王文学，字子安", &["王文学"]),
            ("我叫陈喜欢。", &["陈喜欢"]),
            ("我叫林凡十八岁", &["林凡"]),
            ("我叫林凡喜欢练剑", &["林凡"]),
            ("我叫林凡修炼了三年", &["林凡"]),
            ("我叫欧阳青十八岁", &["欧阳青"]),
            ("我叫欧阳青喜欢练剑", &["欧阳青"]),
            ("我叫苏清雪十八岁", &["苏清雪"]),
            ("他姓林名凡十八岁", &["林凡"]),
            ("他姓林名凡喜欢练剑", &["林凡"]),
            ("他姓林名凡修炼了三年", &["林凡"]),
            ("她姓欧阳名青十八岁", &["欧阳青"]),
            ("她姓欧阳名青喜欢练剑", &["欧阳青"]),
            ("我叫林凡今年十八岁", &["林凡"]),
            ("我叫林凡今天去上学", &["林凡"]),
            ("他叫陈默道", &["陈默"]),
            ("我叫林凡道", &["林凡"]),
            ("我叫林凡问", &["林凡"]),
        ];
        for &(text, expected) in cases {
            assert_names(text, expected);
        }
    }

    #[test]
    fn realistic_narration_rejects_round_five_object_naming_and_surname_ages() {
        for text in [
            "这处秘境名为白虹",
            "这片大陆名为白虹",
            "这个王朝名为白虹",
            "这个家族名为白虹",
            "这个组织名为白虹",
            "这家公司名为白虹",
            "这家商店名为白虹",
            "这股势力名为白虹",
            "这方世界名为白虹",
            "这个修仙界名为白虹",
            "这个联盟名为白虹",
            "这个城市名为白虹",
            "这所学校名为白虹",
            "这家旅馆名为白虹",
            "这家茶馆名为白虹",
            "这家饭店名为白虹",
            "这个帮会名为白虹",
            "这面旗帜名为白虹",
            "这把伞名为白虹",
            "这面鼓名为白虹",
            "这口锅名为白虹",
            "这门绝学名为白虹",
            "这门神通名为白虹",
            "这门武学名为白虹",
            "这面令旗名为白虹",
            "此剑名叫做白虹",
            "这枚玉佩名叫做白虹",
            "这枚玉佩名称叫做白虹",
            "这把剑名叫做白虹",
            "此剑名叫做白虹，又名青霜",
            "这枚玉佩名叫做白虹，又名青霜",
            "这枚玉佩名叫做白虹。白虹推开门。",
            "我叫陈十八岁",
            "我叫林十八岁",
            "我叫王十八岁",
            "我叫陈十六岁",
            "我叫陈二十岁",
            "我叫陈一岁",
            "我叫陈万岁",
            "我叫陈十八岁，家住青山村",
        ] {
            assert_names(text, &[]);
        }
        for text in [
            "此剑名叫做白虹，又名青霜",
            "这枚玉佩名叫做白虹，又名青霜",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for text in [
            "这个人名叫做林凡",
            "此人名叫做林凡",
            "这少年名叫做林凡",
            "此人名为林凡",
            "他名为林凡",
            "此人名叫林凡",
            "此人改名为林凡",
            "这名士兵名为林凡",
            "这位掌门名为林凡",
        ] {
            assert_names(text, &["林凡"]);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_six_demonstrative_person_subjects() {
        for (text, expected) in [
            ("此人从此以后改名为林凡", "林凡"),
            ("此人从此以后名为林凡", "林凡"),
            ("此人从此以后名叫王文学", "王文学"),
            ("那人从此以后改名为欧阳青", "欧阳青"),
            ("他从此以后名叫林凡", "林凡"),
            ("他因此事改名为林凡", "林凡"),
            ("她在此时名为林凡", "林凡"),
            ("那道士名为林凡", "林凡"),
            ("那道士名叫林凡", "林凡"),
            ("这和尚名叫林凡", "林凡"),
            ("那修士名叫林凡", "林凡"),
            ("那教主名叫林凡", "林凡"),
            ("那宫主名叫林凡", "林凡"),
            ("那厮名叫林凡", "林凡"),
            ("那樵夫名叫林凡", "林凡"),
            ("那木匠名叫林凡", "林凡"),
            ("那画师名叫林凡", "林凡"),
            ("那琴师名叫林凡", "林凡"),
            ("那药师名叫林凡", "林凡"),
            ("那医师名叫林凡", "林凡"),
            ("那厨师名叫林凡", "林凡"),
            ("那裁缝名叫林凡", "林凡"),
            ("那少年名为林凡", "林凡"),
            ("这姑娘名为林凡", "林凡"),
        ] {
            assert_names(text, &[expected]);
        }
        for text in [
            "这处秘境名为白虹",
            "这门绝学名为白虹",
            "这把伞名为白虹",
            "这口锅名为白虹",
            "这面令旗名为白虹",
        ] {
            assert_names(text, &[]);
        }
    }

    #[test]
    fn realistic_narration_rejects_round_six_indefinite_object_naming() {
        for text in [
            "他有一把名叫白虹的剑",
            "一把名叫白虹的剑",
            "一柄叫做白虹的剑",
            "一件名叫白虹的法宝",
            "一头名叫白泽的灵兽",
            "一只名叫白虹的灵兽",
            "一枚名叫白虹的玉佩",
            "一本名叫白虹的秘籍",
            "一个名叫白虹的宗门",
            "一座名叫白虹的城池",
            "一把名叫白虹的剑。白虹推开门。",
        ] {
            assert_names(text, &[]);
        }
        for text in [
            "一把名叫白虹的剑，又名青霜",
            "一个名叫白虹的宗门，又名青霜",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for text in [
            "一个名叫白虹的少年",
            "一位名叫白虹的剑客",
            "一名名叫白虹的弟子",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names("名叫林凡的时候", &["林凡"]);
    }

    #[test]
    fn realistic_narration_handles_round_six_predicate_and_object_edges() {
        for (text, expected) in [
            ("我叫王文学点了点头。", "王文学"),
            ("我叫林默学点了点头。", "林默学"),
            ("我叫陈思念推开门。", "陈思念"),
            ("我叫欧阳青学站在门口。", "欧阳青学"),
            ("我叫陈思念喜欢练剑。", "陈思念"),
            ("我叫王文学修炼。", "王文学"),
            ("我叫王文学上学", "王文学"),
            ("我叫林凡去上学", "林凡"),
            ("我叫林凡想练剑", "林凡"),
        ] {
            assert_names(text, &[expected]);
        }
        for text in [
            "这具人偶名为白虹",
            "这尊铜人名为白虹",
            "这尊铁人名为白虹",
            "店名为白虹",
        ] {
            assert_names(text, &[]);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_seven_role_postfix_nouns() {
        for (text, expected) in [
            ("一个名叫林凡的剑士", "林凡"),
            ("一个名叫白虹的剑士", "白虹"),
            ("一个名叫林凡的店主", "林凡"),
            ("一个名叫林凡的书童", "林凡"),
            ("一个名叫林凡的药童", "林凡"),
            ("一个名叫林凡的马夫", "林凡"),
            ("一个名叫林凡的石匠", "林凡"),
            ("一个名叫林凡的船工", "林凡"),
            ("一个名叫林凡的弓箭手", "林凡"),
            ("一个名叫林凡的术士", "林凡"),
            ("一个名叫林凡的符师", "林凡"),
            ("一个名叫林凡的剑侍", "林凡"),
            ("一个名叫林凡的枪客", "林凡"),
            ("一个名叫林凡的琴童", "林凡"),
            ("一个名叫林凡的棋童", "林凡"),
            ("一个名叫林凡的画匠", "林凡"),
            ("一个名叫白虹的傀儡师", "白虹"),
            ("一个名叫白虹的人偶师", "白虹"),
            ("一个名叫林凡的剑士。林凡推开门。", "林凡"),
        ] {
            assert_names(text, &[expected]);
        }
        let result = scan_characters("一个名叫白虹的剑士，又名阿青。", &[]);
        let names: Vec<&str> = result
            .entities
            .iter()
            .map(|entity| entity.name.as_str())
            .collect();
        assert_eq!(names, vec!["白虹"]);
        assert!(
            result.entities[0]
                .aliases
                .iter()
                .any(|alias| alias == "阿青"),
            "{:?}",
            result.entities
        );
        for text in [
            "一个名叫白虹的少年",
            "一位名叫白虹的剑客",
            "一名名叫白虹的弟子",
        ] {
            assert_names(text, &["白虹"]);
        }
        for text in [
            "一把名叫白虹的剑",
            "一件名叫白虹的法宝",
            "一头名叫白泽的灵兽",
            "一个名叫白虹的宗门",
            "一座名叫白虹的城池",
        ] {
            assert_names(text, &[]);
        }
    }

    #[test]
    fn realistic_narration_rejects_round_seven_possessive_objects_and_sequence_phrases() {
        for text in [
            "他这把扇子名为白虹",
            "他那把伞名为白虹",
            "她这面鼓名为白虹",
            "我那口锅名为白虹",
            "你这把伞名为白虹",
            "他这支笛子名为白虹",
            "他这面琵琶名为白虹",
            "她这条丝带名为白虹",
            "他这根绳子名为白虹",
            "他这块布名为白虹",
            "他这双鞋子名为白虹",
            "他这顶帽子名为白虹",
            "他这双袜子名为白虹",
            "他这条裙子名为白虹",
            "他这条腰带名为白虹",
            "他这双靴子名为白虹",
            "他这道剑意名为白虹",
            "他这缕剑意名为白虹",
            "他这门剑道名为白虹",
            "它此后名为白虹",
            "它此前名为白虹",
            "它此次名为白虹",
            "它此番名为白虹",
            "它此后改名为白虹",
            "此后名为白虹",
            "此前名为白虹",
            "此次名为白虹",
            "此番名为白虹",
        ] {
            assert_names(text, &[]);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_seven_demonstrative_postfix_people() {
        for (text, expected) in [
            ("这个名叫林凡的少年", "林凡"),
            ("那个名叫林凡的少年", "林凡"),
            ("这个叫做林凡的少年", "林凡"),
            ("这个名为林凡的少年", "林凡"),
            ("这个名叫白虹的少年", "白虹"),
            ("这个名叫白虹的剑客", "白虹"),
            ("这个名叫白虹的修士", "白虹"),
            ("这个名叫林凡的少年。林凡推开门。", "林凡"),
        ] {
            assert_names(text, &[expected]);
        }
        for text in [
            "这个名叫白虹的宗门",
            "这个名叫白虹的剑",
            "一把名叫白虹的杀人剑",
            "一把名叫白虹的人骨剑",
            "一件名叫白虹的人皮大衣",
            "一座名叫白虹的人骨塔",
            "一件名叫白虹的女装",
            "一件名叫白虹的男装",
        ] {
            assert_names(text, &[]);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_eight_postfix_roles_and_actions() {
        for (text, expected) in [
            ("一个名叫白虹的剑士说道", "白虹"),
            ("一个名叫白虹的剑士走了进来", "白虹"),
            ("一个名叫白虹的剑士点了点头", "白虹"),
            ("一个名叫白虹的剑客说道", "白虹"),
            ("一个名叫白虹的店主说道", "白虹"),
            ("一个名叫白虹的掌柜说道", "白虹"),
            ("一个名叫白虹的剑士推开门", "白虹"),
            ("一个名叫白虹的剑士站在那里", "白虹"),
            ("一个名叫白虹的剑士身穿白衣", "白虹"),
            ("一个名叫白虹的剑士手持长剑", "白虹"),
            ("一个名叫白虹的剑士笑了笑", "白虹"),
            ("一个名叫白虹的剑士走在路上", "白虹"),
            ("一个名叫白虹的青云宗外门剑士", "白虹"),
            ("这个名叫白虹的青云宗外门剑士", "白虹"),
            ("一个名叫白虹的青云宗外门弟子", "白虹"),
            ("一个名叫白虹的剑士说道。白虹推开门。", "白虹"),
            ("一个名叫白虹的青云宗外门弟子。白虹推开门。", "白虹"),
            ("一个名叫白虹的画家", "白虹"),
            ("一个名叫白虹的书法家", "白虹"),
            ("一个名叫白虹的琴家", "白虹"),
            ("一个名叫白虹的店家", "白虹"),
            ("一个名叫白虹的船长", "白虹"),
            ("一个名叫白虹的船员", "白虹"),
            ("一个名叫白虹的店长", "白虹"),
            ("一个名叫白虹的院长", "白虹"),
            ("一个名叫白虹的镇长", "白虹"),
            ("一个名叫白虹的法官", "白虹"),
            ("一个名叫白虹的法医", "白虹"),
            ("一个名叫白虹的法王", "白虹"),
            ("一个名叫白虹的兽医", "白虹"),
            ("一个名叫白虹的门生", "白虹"),
            ("一个名叫白虹的剑侠", "白虹"),
            ("一个名叫白虹的刀侠", "白虹"),
            ("一个名叫白虹的剑豪", "白虹"),
            ("一个名叫白虹的剑魔", "白虹"),
            ("一个名叫白虹的剑痴", "白虹"),
            ("一个名叫白虹的酒鬼", "白虹"),
            ("一个名叫白虹的剑灵", "白虹"),
            ("一个名叫白虹的剑魂", "白虹"),
            ("一个名叫白虹的少年", "白虹"),
            ("一位名叫白虹的剑客", "白虹"),
            ("一名名叫白虹的弟子", "白虹"),
            ("一个名叫白虹的剑士，说道", "白虹"),
            ("一个名叫白虹的剑士 说道", "白虹"),
        ] {
            assert_names(text, &[expected]);
        }
        for text in [
            "一把名叫白虹的剑",
            "一件名叫白虹的法宝",
            "一头名叫白泽的灵兽",
            "一个名叫白虹的宗门",
            "一座名叫白虹的城池",
            "一个名叫白虹的国家",
            "一个名叫白虹的家族",
        ] {
            assert_names(text, &[]);
        }
        assert_names_with_alias("一个名叫白虹的青云宗外门剑士，又名阿青", "白虹", "阿青");
    }

    #[test]
    fn realistic_narration_rejects_round_eight_object_alias_chains() {
        for text in [
            "一个名叫白虹的法宝，又名青霜",
            "一个名叫白虹的灵兽，又名白泽",
            "一座名叫白虹的城池，又名青霜",
            "一个名叫白虹的宗门，又名青霜",
            "一个名叫白虹的玉佩，又名青霜",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        assert_names_with_alias("一个名叫白虹的剑士，又名阿青。", "白虹", "阿青");
    }

    #[test]
    fn realistic_narration_handles_round_eight_sequence_and_demonstrative_people() {
        for (text, expected) in [
            ("自此以后改名为林凡", "林凡"),
            ("自此以后名为林凡", "林凡"),
            ("他自此以后名为林凡", "林凡"),
            ("他自此以后改名为林凡", "林凡"),
            ("此人自此以后改名为林凡", "林凡"),
            ("从此以后改名为林凡", "林凡"),
            ("从此以后名为林凡", "林凡"),
            ("他从此以后名为林凡", "林凡"),
            ("他因此事改名为林凡", "林凡"),
            ("她在此时名为林凡", "林凡"),
            ("这个仙子名为林凡", "林凡"),
            ("这个道友名为林凡", "林凡"),
            ("这个兄台名为林凡", "林凡"),
            ("这个老祖名为林凡", "林凡"),
            ("这个仙子名叫林凡", "林凡"),
            ("这个老祖名叫林凡", "林凡"),
            ("这位仙子名为林凡", "林凡"),
            ("这位道友名为林凡", "林凡"),
            ("这位兄台名为林凡", "林凡"),
            ("这个傀儡师名为白虹", "白虹"),
            ("这个傀儡师名叫白虹", "白虹"),
            ("那个傀儡师名为白虹", "白虹"),
            ("这个剑士名为白虹", "白虹"),
            ("一个名叫白虹的傀儡师", "白虹"),
            ("这个名叫白虹的傀儡师", "白虹"),
        ] {
            assert_names(text, &[expected]);
        }
    }

    #[test]
    fn realistic_narration_backtracks_round_eight_generic_postfix_aliases() {
        for text in [
            "一个名叫白虹的少年，又名阿青。",
            "一个名叫白虹的弟子，又名阿青。",
            "一个名叫白虹的魔教圣女，又名阿青。",
            "一个名叫白虹的宗门弟子，又名阿青。",
            "一个名叫白虹的剑士，又名阿青。",
            "一个名叫白虹的剑客，又名阿青。",
            "一个名叫白虹的年轻剑士，又名阿青。",
        ] {
            assert_names_with_alias(text, "白虹", "阿青");
        }
    }

    #[test]
    fn realistic_narration_keeps_round_nine_cultivation_titles() {
        for (text, expected) in [
            ("一个名叫白虹的剑道宗师", "白虹"),
            ("一个名叫白虹的丹道大师", "白虹"),
            ("一个名叫白虹的刀道宗师", "白虹"),
            ("一个名叫白虹的剑道传人", "白虹"),
            ("一个名叫白虹的布道者", "白虹"),
            ("一个名叫白虹的剑道者", "白虹"),
            ("一个名叫白虹的刀道者", "白虹"),
            ("这个剑道宗师名为白虹", "白虹"),
            ("一个名叫白虹的剑士说道", "白虹"),
            ("一个名叫白虹的剑士走了进来", "白虹"),
            ("一个名叫白虹的剑士身穿白衣", "白虹"),
            ("一个名叫白虹的青云宗外门剑士", "白虹"),
            ("一个名叫白虹的青云宗外门弟子", "白虹"),
            ("一个名叫白虹的剑士，说道", "白虹"),
            ("一个名叫白虹的剑士。白虹推开门。", "白虹"),
        ] {
            assert_names(text, &[expected]);
        }
        assert_names_with_alias("一个名叫白虹的剑道宗师，又名青霜", "白虹", "青霜");
        assert_names_with_alias("一个名叫白虹的青云宗外门剑士，又名阿青", "白虹", "阿青");
        assert_names_with_alias("一个名叫白虹的剑士，又名阿青。", "白虹", "阿青");
    }

    #[test]
    fn realistic_narration_rejects_round_nine_compound_object_names() {
        for text in [
            "一把名叫白虹的玄铁之剑",
            "一柄名叫白虹的斩道剑",
            "一把名叫白虹的含笑剑",
            "一枚名叫白虹的悟道丹",
            "一块名叫白虹的悟道石",
            "一本名叫白虹的悟道经",
            "一座名叫白虹的悟道台",
            "一株名叫白虹的悟道茶",
            "一把名叫白虹的王者之剑",
            "一把名叫白虹的剑",
            "一件名叫白虹的法宝",
            "一个名叫白虹的宗门",
            "一座名叫白虹的城池",
            "一个名叫白虹的家族",
            "一个名叫白虹的国家",
        ] {
            assert_names(text, &[]);
        }
        for text in [
            "一把名叫白虹的玄铁之剑，又名青霜",
            "一把名叫白虹的王者之剑，又名青霜",
            "一柄名叫白虹的斩道剑，又名青霜",
            "一枚名叫白虹的悟道丹，又名青霜",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
    }

    #[test]
    fn realistic_narration_keeps_round_nine_sect_roles_and_long_titles() {
        for text in [
            "一个名叫白虹的青云宗外门客卿",
            "一个名叫白虹的青云宗外门执事",
            "一个名叫白虹的青云宗外门管事",
            "一个名叫白虹的青云宗外门供奉",
            "一个名叫白虹的家族执事",
            "一个名叫白虹的家族客卿",
            "一个名叫白虹的家族子弟",
            "一个名叫白虹的宗门执事",
            "一个名叫白虹的宗门管事",
            "一个名叫白虹的宗门供奉",
            "一个名叫白虹的宗门客卿",
            "一个名叫白虹的宗门子弟",
            "一个名叫白虹的魔教执事",
            "一个名叫白虹的魔教供奉",
            "一个名叫白虹的魔教客卿",
            "一个名叫白虹的青云宗外门执法堂首席大弟子兼传功长老",
            "一个名叫白虹的青云宗外门执法堂首席大弟子兼传功长老说道",
            "一个名叫白虹的青云宗外门执法堂首席大弟子",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names_with_alias("他的老爸叫白虹，又名阿青", "白虹", "阿青");
    }

    #[test]
    fn realistic_narration_handles_round_ten_zhi_suffixes() {
        for text in [
            "一个名叫白虹的剑士之一",
            "一个名叫白虹的剑士之子",
            "一个名叫白虹的剑士之女",
            "一个名叫白虹的剑士之流",
            "一个名叫白虹的剑士之前",
            "一个名叫白虹的剑士之后",
            "一个名叫白虹的剑客之一",
            "一个名叫白虹的店主之一",
            "一个名叫白虹的掌柜之一",
            "一个名叫白虹的掌门之一",
            "一个名叫白虹的青云宗外门弟子之一",
            "这个名叫白虹的剑士之一",
            "一个名叫白虹的剑士之一说道",
            "一个名叫白虹的剑士之一。白虹推开门。",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names_with_alias("一个名叫白虹的剑士之一，又名青霜", "白虹", "青霜");
        for text in [
            "一把名叫白虹的玄铁之剑",
            "一把名叫白虹的王者之剑",
            "一把名叫白虹的王者之剑，又名青霜",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
    }

    #[test]
    fn realistic_narration_keeps_round_ten_action_order() {
        for text in [
            "一个名叫白虹的剑士走进大堂说道",
            "一个名叫白虹的青云宗外门剑士走进大殿说道",
            "一个名叫白虹的剑士推开门笑道",
            "一个名叫白虹的剑士转身离开说道",
            "一个名叫白虹的店主走进大堂说道",
            "一个名叫白虹的剑客走进大堂说道",
            "一个名叫白虹的剑士走进大堂",
            "一个名叫白虹的剑士推开门",
            "一个名叫白虹的剑士转身离开",
            "一个名叫白虹的店主走进大堂",
        ] {
            assert_names(text, &["白虹"]);
        }
    }

    #[test]
    fn realistic_narration_rejects_round_ten_institution_names() {
        for demonstrative in ["这个", "这座", "这间", "这处"] {
            for institution in [
                "执事堂", "供奉堂", "管事堂", "客卿堂", "子弟营", "子弟服", "子弟堂", "执事处",
                "供奉处", "管事处", "客卿处", "子弟处",
            ] {
                let text = format!("{demonstrative}{institution}名为白虹");
                let result = scan_characters(&text, &[]);
                assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
                assert!(
                    result.alias_matches.is_empty(),
                    "{text}: {:?}",
                    result.alias_matches
                );
            }
        }
        for text in [
            "这个执事堂叫做白虹",
            "这个执事堂名为白虹，又名青霜",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for text in [
            "这个执事名为白虹",
            "这个客卿名为白虹",
            "这个供奉名为白虹",
            "这个管事名为白虹",
            "这个子弟名为白虹",
            "一个名叫白虹的青云宗外门执事",
            "一个名叫白虹的青云宗外门客卿",
            "一个名叫白虹的青云宗外门供奉",
            "一个名叫白虹的青云宗外门管事",
        ] {
            assert_names(text, &["白虹"]);
        }
    }

    #[test]
    fn realistic_narration_backtracks_round_ten_long_title_alias() {
        assert_names_with_alias(
            "一个名叫白虹的青云宗外门执法堂首席大弟子兼传功长老，又名阿青",
            "白虹",
            "阿青",
        );
        assert_names_with_alias(
            "一个名叫白虹的青云宗外门执法堂首席大弟子，又名阿青",
            "白虹",
            "阿青",
        );
    }

    #[test]
    fn realistic_narration_keeps_round_eleven_kinship_people() {
        for text in [
            "这个和尚的儿子名为白虹",
            "这个和尚之子名为白虹",
            "这个和尚的儿子名叫白虹",
            "这个和尚之父名为白虹",
            "这个和尚之母名为白虹",
            "这个和尚的祖父名为白虹",
            "这个和尚的祖母名为白虹",
            "这个和尚的侄子名为白虹",
            "这个和尚的外甥名为白虹",
            "那个和尚的儿子名为白虹",
            "这个和尚的儿子叫做白虹",
            "这个道士的儿子名为白虹",
            "这个尼姑的徒弟名为白虹",
            "这个修士的师父名为白虹",
            "这个王子的母亲名为白虹",
            "这个公主的哥哥名为白虹",
            "这个和尚的孙子名为白虹",
            "这个和尚的孙子名叫白虹",
            "这个和尚的孙女名叫白虹",
            "这个和尚的孙子叫白虹",
            "他的孙子名叫白虹",
            "这个道士的孙子名叫白虹",
            "这个少年的孙子名叫白虹",
            "这个和尚的儿子又叫做白虹",
            "这个和尚的儿子也叫白虹",
            "这个和尚的儿子被叫做白虹",
            "这个和尚的儿子也叫做白虹",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names_with_alias("这个和尚的儿子名为白虹，又名阿青", "白虹", "阿青");
        assert_names_with_alias("这个道士的儿子名为白虹，又名阿青", "白虹", "阿青");
    }

    #[test]
    fn realistic_narration_keeps_round_eleven_appearance_descriptions() {
        for text in [
            "这个道士模样名为白虹",
            "这个和尚模样名为白虹",
            "这个尼姑模样名为白虹",
            "这个公主模样名为白虹",
            "这个王子模样名为白虹",
            "这个修士模样名为白虹",
            "这个道士打扮名为白虹",
            "这个少年模样名为白虹",
        ] {
            assert_names(text, &["白虹"]);
        }
    }

    #[test]
    fn realistic_narration_rejects_round_eleven_institution_names() {
        for demonstrative in ["这个", "这座", "这间", "这处"] {
            for institution in [
                "执事堂", "供奉堂", "管事堂", "客卿堂", "子弟营", "子弟服", "子弟堂", "执事处",
                "供奉处", "管事处", "客卿处", "子弟处",
            ] {
                let text = format!("{demonstrative}{institution}名为白虹");
                let result = scan_characters(&text, &[]);
                assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
                assert!(
                    result.alias_matches.is_empty(),
                    "{text}: {:?}",
                    result.alias_matches
                );
            }
        }
        for text in [
            "这个执事堂叫做白虹",
            "这个执事堂名为白虹，又名青霜",
            "这个公主殿名为白虹",
            "这个道士观名为白虹",
            "这个和尚庙名为白虹",
            "这个公主殿里名为白虹",
            "这个公主殿中名为白虹",
            "这个和尚庙里名为白虹",
            "这个道士观中名为白虹",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for text in [
            "这个和尚名为白虹",
            "这个知府名为白虹",
            "这个执事名为白虹",
            "这个客卿名为白虹",
            "这个供奉名为白虹",
            "这个管事名为白虹",
            "这个子弟名为白虹",
            "一个名叫白虹的青云宗外门执事",
            "一个名叫白虹的青云宗外门客卿",
            "一个名叫白虹的青云宗外门供奉",
            "一个名叫白虹的青云宗外门管事",
        ] {
            assert_names(text, &["白虹"]);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_eleven_round_ten_regressions() {
        for text in [
            "一个名叫白虹的剑士之一",
            "一个名叫白虹的剑士走进大堂说道",
            "一个名叫白虹的剑道宗师",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names_with_alias("一个名叫白虹的剑士之一，又名青霜", "白虹", "青霜");
        assert_names_with_alias(
            "一个名叫白虹的青云宗外门执法堂首席大弟子兼传功长老，又名阿青",
            "白虹",
            "阿青",
        );
        for text in ["一把名叫白虹的玄铁之剑", "一把名叫白虹的王者之剑"] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
    }

    #[test]
    fn realistic_narration_rejects_round_twelve_object_call_names() {
        for text in [
            "他的坐骑叫白虹",
            "他的灵宠叫白虹",
            "他的战宠叫白虹",
            "他的帽子叫白虹",
            "他戴的帽子叫白虹",
            "他穿的鞋子叫白虹",
            "他穿的铠甲叫白虹",
            "他的笛子叫白虹",
            "他的扇子叫白虹",
            "她唱的歌叫白虹",
            "他写的诗叫白虹",
            "他做的梦叫白虹",
            "他的琴声叫白虹",
            "他的声音叫白虹",
            "他的佛珠叫白虹",
            "他的袈裟叫白虹",
            "他的手帕叫白虹",
            "他的镜子叫白虹",
            "他的裙子叫白虹",
            "他的腰带叫白虹",
            "他的曲子叫白虹",
            "他的灵根叫白虹",
            "他的簪子叫白虹",
            "他的玉佩叫白虹",
            "他的剑叫白虹",
            "他的刀叫白虹",
            "他的法宝叫白虹",
            "他的丹药叫白虹",
            "他的酒叫白虹",
            "他的茶叫白虹",
            "他的琴叫白虹",
            "他的棋叫白虹",
            "他的马车叫白虹",
            "他的宗门叫白虹",
            "他的城池叫白虹",
            "他的客栈叫白虹",
            "他的房子叫白虹",
            "他的院子叫白虹",
            "他的府邸叫白虹",
            "他的洞府叫白虹",
            "他的国家叫白虹",
            "他的村子叫白虹",
            "他的小镇叫白虹",
            "他的小店叫白虹",
            "他的木偶叫白虹",
            "他的机器人叫白虹",
            "他的雪人叫白虹",
            "他的稻草人叫白虹",
            "他的假人叫白虹",
            "他的手链叫白虹",
            "他的手套叫白虹",
            "他的布鞋叫白虹",
            "他的草帽叫白虹",
            "他的长笛叫白虹",
            "他的禅杖叫白虹",
            "他的拂尘叫白虹",
            "他的坐骑叫白虹，又名青霜",
            "他的帽子叫白虹，人称青霜",
            "他的帽子叫白虹，外号青霜",
            "这个和尚的佛珠叫白虹，又名青霜",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for text in [
            "他闻名叫苦",
            "他出名叫苦",
            "他叫了一声",
            "我叫苦不迭",
            "她叫来一辆马车",
            "那人叫道",
            "他叫阵",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
    }

    #[test]
    fn realistic_narration_keeps_round_twelve_bare_call_people() {
        for text in [
            "他的朋友叫白虹",
            "他的师父叫白虹",
            "他的儿子叫白虹",
            "他的妹妹叫白虹",
            "他的姐姐叫白虹",
            "他的哥哥叫白虹",
            "他的爷爷叫白虹",
            "他的奶奶叫白虹",
            "他的父亲叫白虹",
            "他的母亲叫白虹",
            "他的妻子叫白虹",
            "他的丈夫叫白虹",
            "他的徒弟叫白虹",
            "他的师妹叫白虹",
            "我的名字叫白虹",
            "他的名字叫白虹",
            "穿白衣的少年叫白虹",
            "他的弟弟叫白虹",
            "这个和尚的孙子叫白虹",
            "这个和尚的孙女叫白虹",
            "他的孙子叫白虹",
            "他的朋友也叫白虹",
            "他的朋友又叫白虹",
            "他的朋友还叫白虹",
            "我的名字也叫白虹",
            "他的姓名叫白虹",
            "他的学生叫白虹",
            "他的同事叫白虹",
            "他的歌姬叫白虹",
            "他的女仆叫白虹",
            "他的未婚妻叫白虹",
            "他的老婆叫白虹",
            "他的发小叫白虹",
            "他的青梅竹马叫白虹",
            "他的白马王子叫白虹",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names_with_alias("他的朋友叫白虹，又名阿青", "白虹", "阿青");
    }

    #[test]
    fn realistic_narration_rejects_round_twelve_object_named_after_people() {
        let objects = [
            "佛珠", "袈裟", "坐骑", "帽子", "笛子", "扇子", "鞋子", "腰带", "手帕", "镜子",
            "裙子", "铠甲", "灵宠", "战宠", "歌", "曲子", "诗", "梦", "琴声", "声音",
        ];
        for person in ["和尚", "道士", "尼姑", "修士", "公主", "王子", "少年"] {
            for object in objects {
                let text = format!("这个{person}的{object}名叫白虹");
                let result = scan_characters(&text, &[]);
                assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
                assert!(
                    result.alias_matches.is_empty(),
                    "{text}: {:?}",
                    result.alias_matches
                );
            }
        }
        for text in [
            "这个和尚的佛珠叫做白虹",
            "这个和尚的佛珠名为白虹",
            "这个和尚的佛珠也叫白虹",
            "这个和尚的假人名叫白虹",
            "她的歌名叫白虹",
            "他写的诗名叫白虹",
            "他做的梦名叫白虹",
            "这个和尚的布鞋名叫白虹",
            "这个和尚的草帽名叫白虹",
            "这个和尚的长笛名叫白虹",
            "这个和尚的禅杖名叫白虹",
            "这个和尚的手套名叫白虹",
            "这个道士的拂尘名叫白虹",
            "这个道士的葫芦名叫白虹",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for text in [
            "这个和尚名为白虹",
            "这个和尚的儿子名为白虹",
            "这个公主的哥哥名为白虹",
            "这个道士的孙子名叫白虹",
            "这个少年的孙子名叫白虹",
            "他的朋友叫白虹",
        ] {
            assert_names(text, &["白虹"]);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_thirteen_bare_call_people() {
        for person in [
            "老爸", "老妈", "小姨子", "小舅子", "小姑子", "小叔子", "董事长", "主任", "老大",
            "老二", "老三", "小三", "老乡", "孙媳", "小沙弥", "后妈", "干妈", "姑妈", "姨妈",
            "奶妈", "大妈", "大舅子", "大姨子", "大姑子", "校长", "厂长", "会长", "部长",
            "县长", "市长", "科长", "经理", "主管", "总监", "总裁", "战友", "笔友", "网友",
            "校友", "挚友", "同乡", "同僚", "乡邻", "邻里", "知音", "红颜", "初恋", "偶像",
            "前任", "发妻", "爱妻", "娇妻", "贤妻", "亡妻", "正妻", "小妾", "相好", "姘头",
            "东家", "二当家", "大当家", "镖头", "总镖头", "首领", "头领", "跟班", "弟媳",
            "连襟", "妯娌", "亲家", "师祖", "道侣", "剑仆", "沙弥", "学子", "老伴儿", "媳妇儿",
        ] {
            let text = format!("他的{person}叫白虹");
            assert_names(&text, &["白虹"]);
        }
        for text in [
            "他的老爸的名字叫白虹",
            "他的小姨子的名字叫白虹",
            "他的战友的名字叫白虹",
            "他的朋友叫白虹",
            "他的师父叫白虹",
            "他的儿子叫白虹",
            "我的名字叫白虹",
            "他的名字叫白虹",
            "穿白衣的少年叫白虹",
            "这个和尚的孙子叫白虹",
            "他的学生叫白虹",
            "他的同事叫白虹",
            "他的歌姬叫白虹",
            "他的女仆叫白虹",
            "他的未婚妻叫白虹",
            "他的青梅竹马叫白虹",
            "他的白马王子叫白虹",
        ] {
            assert_names(text, &["白虹"]);
        }
    }

    #[test]
    fn realistic_narration_rejects_round_thirteen_bare_call_non_people() {
        for object in [
            "剑", "刀", "玉佩", "法宝", "丹药", "酒", "茶", "琴", "棋", "马车", "宗门", "城池",
            "客栈", "房子", "院子", "府邸", "洞府", "国家", "村子", "小镇", "小店", "坐骑",
            "帽子", "笛子", "佛珠", "袈裟", "手帕", "裙子", "腰带",
        ] {
            let text = format!("他的{object}叫白虹");
            let result = scan_characters(&text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for text in [
            "他叫了一声",
            "我叫苦不迭",
            "她叫来一辆马车",
            "那人叫道",
            "他叫阵",
            "一把名叫白虹的玄铁之剑",
            "这个和尚的佛珠名叫白虹",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
    }

    #[test]
    fn realistic_narration_keeps_round_thirteen_postfix_people() {
        for noun in [
            "拳法奇才", "拳法天才", "灵根天才", "灵脉天才", "灵脉奇才", "根骨奇才",
            "命格奇才", "气运之子", "拳意天才", "灵根妖孽", "袈裟老僧", "袈裟和尚",
            "袈裟僧人", "佛珠高僧", "佛珠和尚", "禅杖武僧", "禅杖老僧", "念珠老僧",
            "剑道宗师", "拳法宗师", "灵根修士",
        ] {
            let text = format!("一个名叫白虹的{noun}");
            assert_names(&text, &["白虹"]);
        }
        assert_names_with_alias("一个名叫白虹的袈裟和尚，又名阿青", "白虹", "阿青");
    }

    #[test]
    fn realistic_narration_strips_round_fourteen_bare_call_predicates() {
        for text in [
            "他的老爸叫白虹吃饭",
            "他的老爸叫白虹买药",
            "他的老爸叫白虹回家",
            "他的老爸叫白虹离开",
            "他的师父叫白虹睡觉",
            "他的师父叫白虹练功",
            "他的师父叫白虹打坐",
            "他的师父叫白虹洗澡",
            "他的师父叫白虹买药",
            "他的师父叫白虹动手",
            "他的师父叫白虹吃饭",
            "他的朋友叫白虹吃饭",
            "他的朋友叫白虹回家",
            "他的朋友叫白虹离开",
            "他的后妈叫白虹吃饭",
            "他的校长叫白虹吃饭",
            "他的经理叫白虹吃饭",
            "他的战友叫白虹吃饭",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names_with_alias("他的老爸叫白虹吃饭，又名阿青", "白虹", "阿青");
        for text in [
            "他的老爸叫白虹",
            "他的师父叫白虹",
            "他的朋友叫白虹",
            "他的后妈叫白虹",
            "他的校长叫白虹",
            "他的经理叫白虹",
            "他的战友叫白虹",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names_with_alias("他的老爸叫白虹，又名阿青", "白虹", "阿青");
    }

    #[test]
    fn realistic_narration_rejects_round_fourteen_attribute_subjects() {
        for text in [
            "他的专长叫白虹",
            "他的特长叫白虹",
            "他的擅长叫白虹",
            "他的增长叫白虹",
            "他的特长名字叫白虹",
            "他的专长名字叫白虹",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for role in [
            "校长", "厂长", "会长", "部长", "县长", "市长", "科长", "董事长", "经理",
            "院长", "局长", "队长", "团长", "班长",
        ] {
            let text = format!("他的{role}叫白虹");
            assert_names(&text, &["白虹"]);
        }
    }

    #[test]
    fn realistic_narration_rejects_round_fourteen_material_monks() {
        for text in [
            "一尊名叫白虹的石僧",
            "一尊名叫白虹的铜僧",
            "一尊名叫白虹的玉僧",
            "一尊名叫白虹的石僧，又名青霜",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
        for noun in [
            "袈裟老僧", "佛珠高僧", "拳法奇才", "灵根天才", "气运之子", "禅杖武僧",
            "剑道宗师", "僧人",
        ] {
            let text = format!("一个名叫白虹的{noun}");
            assert_names(&text, &["白虹"]);
        }
        assert_names_with_alias("一个名叫白虹的袈裟老僧，又名阿青", "白虹", "阿青");
        for text in [
            "一个名叫白虹的拳法秘籍",
            "一把名叫白虹的灵根法宝",
            "一个名叫白虹的袈裟",
            "一个名叫白虹的佛珠",
            "一个名叫白虹的禅杖",
            "一个名叫白虹的念珠",
            "他叫了一声",
            "我叫苦不迭",
            "她叫来一辆马车",
            "那人叫道",
            "他叫阵",
            "他的剑叫白虹",
            "他的坐骑叫白虹",
            "他的帽子叫白虹",
            "他的佛珠叫白虹",
            "这个和尚的佛珠名叫白虹",
            "一把名叫白虹的玄铁之剑",
        ] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
            assert!(
                result.alias_matches.is_empty(),
                "{text}: {:?}",
                result.alias_matches
            );
        }
    }

    #[test]
    fn realistic_narration_keeps_round_fifteen_alias_primary_names() {
        for (text, name, alias) in [
            ("陈思念又名阿青", "陈思念", "阿青"),
            ("王文学又名阿青", "王文学", "阿青"),
            ("欧阳文学又名阿青", "欧阳文学", "阿青"),
            ("张小念人称阿念", "张小念", "阿念"),
            ("陈思念，又名阿青", "陈思念", "阿青"),
            ("王文学，又名阿青", "王文学", "阿青"),
            ("欧阳文学，又名阿青", "欧阳文学", "阿青"),
            ("张小念，人称阿念", "张小念", "阿念"),
            ("王文学外号阿青", "王文学", "阿青"),
            ("陈思念外号阿念", "陈思念", "阿念"),
            ("陈思念人称阿念", "陈思念", "阿念"),
            ("欧阳文学人称阿文", "欧阳文学", "阿文"),
            ("张小念又名阿念", "张小念", "阿念"),
            ("陈思念又名阿青。", "陈思念", "阿青"),
            ("他的老爸叫白虹吃饭，又名阿青", "白虹", "阿青"),
            ("他的老爸叫白虹，又名阿青", "白虹", "阿青"),
        ] {
            assert_names_with_alias(text, name, alias);
        }
        let result = scan_characters("王文学又名阿青，人称阿文", &[]);
        assert_eq!(
            result
                .entities
                .iter()
                .map(|entity| entity.name.as_str())
                .collect::<Vec<_>>(),
            vec!["王文学"]
        );
        assert_eq!(result.entities[0].aliases, vec!["阿青", "阿文"]);
    }

    #[test]
    fn realistic_narration_keeps_round_fifteen_bureau_roles() {
        for role in [
            "行长", "检察长", "首长", "议长", "园长", "股长", "副行长", "副校长",
            "所长", "校长", "厂长",
        ] {
            let text = format!("他的{role}叫白虹");
            assert_names(&text, &["白虹"]);
        }
        for text in ["他的专长叫白虹", "他的特长叫白虹", "他的增长叫白虹"] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
        }
    }

    #[test]
    fn realistic_narration_strips_round_fifteen_question_predicates() {
        for predicate in ["思考问题", "学习问题", "休息问题", "看书问题", "打架问题"] {
            let text = format!("他的师父叫白虹{predicate}");
            assert_names(&text, &["白虹"]);
        }
        assert_names("他的师父叫白虹思考", &["白虹"]);
        for monk in ["行脚僧", "游方僧", "苦行僧", "扫地僧"] {
            let text = format!("他的{monk}叫白虹");
            assert_names(&text, &["白虹"]);
        }
        for text in [
            "一个名叫白虹的行脚僧",
            "一个名叫白虹的僧人",
            "这个和尚的孙子叫白虹",
            "他的老爸叫白虹吃饭",
        ] {
            assert_names(text, &["白虹"]);
        }
        for text in ["他叫了一声"] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_sixteen_problem_anchor_names() {
        for text in [
            "他问白虹问题",
            "我问白虹问题",
            "他们问白虹问题",
            "白虹问题很大",
            "白虹被问到问题",
            "白虹被问起问题",
            "白虹被问问题",
            "白虹没问题",
            "白虹问道",
            "白虹问路",
            "白虹问好",
            "白虹问道：“问题在哪？”",
            "白虹问了一个问题",
            "白虹回答问题了",
            "白虹问问题",
            "白虹问他问题",
            "白虹问师父问题",
            "他的师父叫白虹思考问题",
            "他的师父叫白虹学习问题",
            "他的师父叫白虹休息问题",
            "他的师父叫白虹看书问题",
            "他的师父叫白虹打架问题",
            "他的师父叫白虹思考",
        ] {
            assert_names(text, &["白虹"]);
        }
        assert_names("陈默问题很多", &["陈默"]);
        assert_names("陈默问问题", &["陈默"]);
        assert_names("陈默问白虹问题", &["陈默", "白虹"]);
        assert_names("白虹问陈默问题", &["白虹", "陈默"]);
        for text in ["问白虹", "他问白虹", "他问了白虹"] {
            let result = scan_characters(text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_sixteen_monk_aliases() {
        for monk in ["行脚僧", "游方僧", "苦行僧", "扫地僧"] {
            let text = format!("一个名叫白虹的{monk}，又名阿青");
            assert_names_with_alias(&text, "白虹", "阿青");
        }
        for noun in ["行脚僧袍", "行脚僧服", "行脚僧鞋", "行脚僧剑", "行脚僧杖"] {
            let text = format!("一个名叫白虹的{noun}");
            let result = scan_characters(&text, &[]);
            assert!(result.entities.is_empty(), "{text}: {:?}", result.entities);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_seventeen_claimed_alias_mentions() {
        for (text, alias) in [
            ("白虹，又名白霜。白霜问师父问题。", "白霜"),
            ("白虹又名白霜。白霜问师父问题。", "白霜"),
            ("白虹，人称白霜。白霜问问题。", "白霜"),
            ("白虹，又名陈青。陈青问问题。", "陈青"),
        ] {
            assert_names_with_alias(text, "白虹", alias);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_seventeen_question_object_names() {
        for (text, names) in [
            ("他问王理想问题", vec!["王理想"]),
            ("我问王理想问题", vec!["王理想"]),
            ("陈默问王理想问题", vec!["陈默", "王理想"]),
            ("他问李梦想问题", vec!["李梦想"]),
            ("他问白小问天问题", vec!["白小问天"]),
            ("王理想问题很多", vec!["王理想"]),
            ("他问白虹问题", vec!["白虹"]),
            ("陈默问白虹问题", vec!["陈默", "白虹"]),
            ("白虹问陈默问题", vec!["白虹", "陈默"]),
            ("白虹问题很大", vec!["白虹"]),
            ("白虹没问题", vec!["白虹"]),
            ("白虹问道", vec!["白虹"]),
            ("白虹问路", vec!["白虹"]),
            ("白虹问了一个问题", vec!["白虹"]),
            ("白虹问问题", vec!["白虹"]),
            ("陈默问问题", vec!["陈默"]),
            ("他的师父叫白虹思考问题", vec!["白虹"]),
            ("他的师父叫白虹学习问题", vec!["白虹"]),
        ] {
            assert_names(text, &names);
        }
        assert!(scan_characters("他问白虹", &[]).entities.is_empty());
    }

    #[test]
    fn realistic_narration_keeps_round_eighteen_question_prefix_names() {
        for (text, names) in [
            ("白虹想问问题", vec!["白虹想", "白虹"]),
            ("陈默想问问题", vec!["陈默想", "陈默"]),
            ("阿青问问题", vec!["阿青问", "阿青"]),
            ("小青问问题", vec!["小青问", "小青"]),
            ("小柱子问问题", vec!["小柱子问", "小柱子"]),
            ("阿青问问题，阿青站在门口。", vec!["阿青问", "阿青"]),
        ] {
            assert_names(text, &names);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_eighteen_question_subjects() {
        for (text, names) in [
            ("白虹的顾问白霜问师父问题", vec!["顾问白霜", "白霜"]),
            ("白虹的顾问王理想问师父问题", vec!["王理想", "王理"]),
            ("白虹的学问王理想问师父问题", vec!["王理想", "王理"]),
            ("顾问白虹问师父问题", vec!["顾问白虹", "白虹"]),
            ("疑问白虹问师父问题", vec!["白虹"]),
            ("他问白虹问问题", vec!["白虹"]),
            ("他问白虹问你问题", vec!["白虹"]),
            ("他问白虹问起问题", vec!["白虹"]),
            ("他询问白虹问问题", vec!["白虹"]),
            ("他问白虹问好问题", vec!["白虹"]),
            ("他问白虹问诊问题", vec!["白虹"]),
            ("白虹没想问题", vec!["白虹"]),
            ("陈默没想问题", vec!["陈默"]),
            ("白虹没想问题很多", vec!["白虹"]),
            ("白虹没想问题怎么办", vec!["白虹"]),
        ] {
            assert_names(text, &names);
        }
    }

    #[test]
    fn realistic_narration_keeps_round_nineteen_interrogation_verbs() {
        for (text, names) in [
            ("讯问白小问天问题", vec!["白小问天"]),
            ("访问白小问天问题", vec!["白小问天"]),
            ("他的讯问白小问天问题", vec!["白小问天"]),
            ("警方的讯问白小问天问题", vec!["白小问天"]),
            ("白虹的访问白小问天问题", vec!["白小问天"]),
            ("责问白小问天问题", vec!["白小问天"]),
            ("拷问白小问天问题", vec!["白小问天"]),
            ("慰问白小问天问题", vec!["白小问天"]),
            ("他的责问白小问天问题", vec!["白小问天"]),
            ("他的慰问白小问天问题", vec!["白小问天"]),
            ("白虹的讯问白小问天问题", vec!["白小问天"]),
            ("他的访问白小问天问题", vec!["白小问天"]),
            ("他讯问白小问天问题", vec!["白小问天"]),
            ("他责问白小问天问题", vec!["白小问天"]),
            ("他拷问白小问天问题", vec!["白小问天"]),
            ("他慰问白小问天问题", vec!["白小问天"]),
            ("他访问白小问天问题", vec!["白小问天"]),
            ("他讯问王理想问题", vec!["王理想"]),
            ("他责问王理想问题", vec!["王理想"]),
            ("他拷问王理想问题", vec!["王理想"]),
            ("他慰问王理想问题", vec!["王理想"]),
            ("他访问王理想问题", vec!["王理想"]),
            ("白虹的顾问白霜问师父问题", vec!["顾问白霜", "白霜"]),
            ("白虹的顾问王理想问师父问题", vec!["王理想", "王理"]),
            ("白虹的学问王理想问师父问题", vec!["王理想", "王理"]),
            ("顾问白虹问师父问题", vec!["顾问白虹", "白虹"]),
            ("疑问白虹问师父问题", vec!["白虹"]),
        ] {
            assert_names(text, &names);
        }
    }

    #[test]
    fn realistic_narration_records_round_nineteen_question_tail_limitations() {
        for (text, names) in [
            ("他问白小问问题", vec!["白小"]),
            ("他问白小问你问题", vec!["白小"]),
            ("他问白小问他问题", vec!["白小"]),
            ("他问白小问她问题", vec!["白小"]),
            ("他问白小问它问题", vec!["白小"]),
            ("他问白小问您问题", vec!["白小"]),
            ("他问白小问起问题", vec!["白小"]),
            ("他问白小问好问题", vec!["白小"]),
            ("他问白小问诊问题", vec!["白小"]),
            ("他问白小问天问题", vec!["白小问天"]),
            ("他问白虹问问题", vec!["白虹"]),
            ("他问白虹问你问题", vec!["白虹"]),
            ("他问白虹问起问题", vec!["白虹"]),
            ("他询问白虹问问题", vec!["白虹"]),
            ("他问白虹问好问题", vec!["白虹"]),
            ("他问白虹问诊问题", vec!["白虹"]),
            ("白虹想问问题", vec!["白虹想", "白虹"]),
            ("阿青问问题", vec!["阿青问", "阿青"]),
            ("小柱子问问题", vec!["小柱子问", "小柱子"]),
            ("白虹没想问题", vec!["白虹"]),
            ("陈默没想问题", vec!["陈默"]),
            ("他问王理想问题", vec!["王理想"]),
            ("陈默问王理想问题", vec!["陈默", "王理想"]),
            ("他问李梦想问题", vec!["李梦想"]),
            ("王理想问题很多", vec!["王理想"]),
            ("他问白虹问题", vec!["白虹"]),
            ("陈默问白虹问题", vec!["陈默", "白虹"]),
            ("白虹问陈默问题", vec!["白虹", "陈默"]),
            ("白虹问题很大", vec!["白虹"]),
            ("白虹没问题", vec!["白虹"]),
            ("白虹问道", vec!["白虹"]),
            ("白虹问路", vec!["白虹"]),
            ("白虹问了一个问题", vec!["白虹"]),
            ("白虹问问题", vec!["白虹"]),
            ("陈默问问题", vec!["陈默"]),
            ("他的师父叫白虹思考问题", vec!["白虹"]),
        ] {
            assert_names(text, &names);
        }
        assert!(scan_characters("他问白虹", &[]).entities.is_empty());
    }

    #[test]
    fn realistic_narration_unifies_round_twenty_short_question_names() {
        for (text, names) in [
            ("他问白大问问题", vec!["白大"]),
            ("他问李四问问题", vec!["李四"]),
            ("他问王五问好问题", vec!["王五"]),
            ("他问陈默问问题", vec!["陈默"]),
            ("他问张三问起问题", vec!["张三"]),
            ("他问李小雨问问题", vec!["李小雨"]),
            ("他问白虹问问题", vec!["白虹"]),
            ("他问白小问问题", vec!["白小"]),
            ("他问白小问天问题", vec!["白小问天"]),
        ] {
            assert_names(text, &names);
        }
        for text in [
            "白小问问题",
            "白小问题很多",
            "白小没问题",
            "白小问道",
        ] {
            assert_names(text, &["白小"]);
        }
    }

    #[test]
    fn realistic_narration_cleans_round_twenty_one_object_negations() {
        for (text, names) in [
            ("访问白虹没问题", vec!["白虹"]),
            ("慰问白虹没问题", vec!["白虹"]),
            ("责问白虹没问题", vec!["白虹"]),
            ("讯问白虹没问题", vec!["白虹"]),
            ("访问陈默没问题", vec!["陈默"]),
            ("访问白虹没想问题", vec!["白虹"]),
            ("讯问白虹没想问题", vec!["白虹"]),
            ("他的讯问陈默没想问题", vec!["陈默"]),
            ("拷问白虹没问题", vec!["白虹"]),
            ("慰问白虹没想问题", vec!["白虹"]),
            ("责问陈默没想问题", vec!["陈默"]),
            ("他的慰问白虹没问题", vec!["白虹"]),
            ("警方的讯问白虹没问题", vec!["白虹"]),
            ("访问白小没想问题", vec!["白小"]),
            ("讯问白小没想问题", vec!["白小"]),
            ("慰问白小没想问题", vec!["白小"]),
            ("责问白小没想问题", vec!["白小"]),
            ("拷问白小没想问题", vec!["白小"]),
        ] {
            assert_names(text, &names);
        }
    }

    #[test]
    fn realistic_narration_stays_within_performance_budget() {
        let existing: Vec<ExistingCharacter> = (0..50)
            .map(|index| ExistingCharacter {
                name: format!("角色{index}"),
                aliases: vec![format!("别名{index}")],
            })
            .collect();
        let sentence = "陈默站在广场中央，望着远方的群山。林疏推开门，走了进来。";
        let chapter = sentence.repeat(10_000 / sentence.chars().count() + 1);
        assert!(chapter.chars().count() >= 10_000);

        let started = std::time::Instant::now();
        let result = scan_characters(&chapter, &existing);
        let elapsed = started.elapsed();

        assert!(!result.entities.is_empty());
        assert!(
            elapsed < std::time::Duration::from_secs(1),
            "10k scan took {elapsed:?}"
        );
    }

}
