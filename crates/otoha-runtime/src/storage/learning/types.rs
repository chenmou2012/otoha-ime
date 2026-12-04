//! 用户习惯学习模块的公共常量、边界过滤、时间衰减与规范化工具。
//!
//! 许可证：GPL-3.0-or-later

use std::time::{SystemTime, UNIX_EPOCH};

/// 词级习惯表最大条数上限；超出后按活动量减半衰减回落至 75% 水位。
pub const MAX_LEARNED_PHRASES: usize = 50_000;
/// 跨组字连续选词暂存表最大行数上限。
pub const MAX_PICK_PAIRS: usize = 8_000;
/// 单条遗忘防复活墓碑表最大行数上限。
pub const MAX_TOMBSTONES: usize = 10_000;

/// 跨组字连续选词晋升为正式词条所需的累计次数。
pub const PICK_PAIR_THRESHOLD: u64 = 3;
/// 跨组字连续选词允许的最大时间间隔（秒）。
pub const PICK_PAIR_MAX_GAP_SECS: u64 = 10;

/// 后台异步落盘延迟（毫秒）与单批触发条数。
pub const FLUSH_DELAY_MS: u64 = 2_000;
pub const FLUSH_BATCH_SIZE: usize = 32;

/// 自动词条最小与最大字数（彻底禁止单字入库，亦避免固化超长整句）。
pub const MIN_LEARNED_WORD_CHARS: usize = 2;
pub const MAX_LEARNED_WORD_CHARS: usize = 6;
/// 跨组字凑对自动造词允许的最大合并字数。
pub const MAX_PICK_PAIR_CHARS: usize = 4;

/// 内置 OLEX 词库前 N 位视为常见高频词，禁止进入自动学习库。
pub const OLEX_COMMON_TOP_RANK: usize = 10;
/// 纯词库外新词（OOV）从观察态毕业为正式词所需的显式纠错确认次数。
pub const OOV_REQUIRED_CONFIRMATIONS: u64 = 2;
/// 词库第 11 位及以后的冷门专名从观察态毕业所需的显式纠错确认次数。
pub const RARE_LEX_REQUIRED_CONFIRMATIONS: u64 = 3;
/// 单跨度模糊音等价查表组合上限，防止多组模糊音叠加导致组合膨胀。
pub const MAX_FUZZY_LOOKUP_COMBOS: usize = 16;
/// 单条词条显式确认次数封顶，防止历史旧词无限膨胀而无法被新反馈降权。
pub const MAX_EXPLICIT_COUNT: u64 = 8;

/// 已生效词条在首选位置连续犯错（被用户改选）达到此次数即自动遗忘。
pub const AUTO_FORGET_CONSECUTIVE_REJECTS: u64 = 2;
/// 累计犯错达到此次数且不少于确认次数时同样自动遗忘。
pub const AUTO_FORGET_TOTAL_REJECTS: u64 = 3;

/// 未毕业观察态词条自动过期时长（14 天）。
pub const OBSERVATION_EXPIRY_SECS: i64 = 14 * 86_400;
/// 长期完全未使用的已生效词条自动淘汰时长（180 天）。
pub const STALE_ACTIVE_EXPIRY_SECS: i64 = 180 * 86_400;
/// 有效强度时间衰减半衰期（45 天）。
pub const RECENCY_HALF_LIFE_DAYS: f64 = 45.0;

/// 按应用初始中英文模式学习的指数时间衰减半衰期（21 天）。
pub const APP_MODE_HALF_LIFE_DAYS: f64 = 21.0;
/// 按应用自动切换至默认英文所需的最小累计有效权重（6.0 ≈ 6 个正常回合，或 2 次刚切入即手动切英文）。
pub const APP_MODE_MIN_TOTAL_WEIGHT: f64 = 6.0;
/// 双阈值迟滞防抖：英文倾向占比达到此阈值才自动判为默认英文。
pub const APP_MODE_EN_ENTER_RATIO: f64 = 0.80;
/// 双阈值迟滞防抖：已判为默认英文的应用，仅当英文占比跌至此阈值及以下才自动切回默认中文。
pub const APP_MODE_EN_EXIT_RATIO: f64 = 0.50;
/// 正常单次中文上屏或英文输入回合权重。
pub const APP_MODE_NORMAL_WEIGHT: f64 = 1.0;
/// 切入应用 5 秒内未正式上屏即手动切换模式并开始输入时的强纠偏权重。
pub const APP_MODE_STRONG_WEIGHT: f64 = 3.0;
/// 单个应用的中/英文累计分封顶，防止远古记录无限固化。
pub const APP_MODE_MAX_SCORE: f64 = 200.0;
/// 长期未使用的应用倾向记录自动过期时长（180 天）。
pub const APP_MODE_STALE_EXPIRY_SECS: i64 = 180 * 86_400;
/// 按应用倾向统计表的最大记录数上限。
pub const MAX_APP_MODE_RECORDS: usize = 512;

/// 返回当前 Unix 秒级时间戳。
pub fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 按最近活跃时间计算平滑半衰期系数（下界 0.15，避免活跃旧专名突然归零）。
pub fn recency_decay_factor(updated_at: i64, now_ts: i64) -> f64 {
    if updated_at <= 0 || now_ts <= updated_at {
        return 1.0;
    }
    let age_days = (now_ts - updated_at) as f64 / 86_400.0;
    0.5_f64
        .powf(age_days / RECENCY_HALF_LIFE_DAYS)
        .clamp(0.15, 1.0)
}

/// 判断字符是否属于常见 CJK 汉字区间。
pub fn is_hanzi(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2CEAF
            | 0x2CEB0..=0x2EBEF
            | 0x30000..=0x323AF
    )
}

/// 判断非空字符串是否完全由汉字构成。
pub fn is_all_hanzi(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_hanzi)
}

/// 判断字符是否属于禁止作为自动新词首字的高频虚词/助词/功能字。
pub fn is_leading_stop_char(c: char) -> bool {
    matches!(
        c,
        '的' | '地'
            | '得'
            | '了'
            | '着'
            | '过'
            | '吗'
            | '呢'
            | '吧'
            | '啊'
            | '哦'
            | '呀'
            | '嘛'
            | '呐'
            | '啦'
            | '呗'
            | '把'
            | '被'
            | '让'
            | '给'
            | '也'
            | '都'
            | '就'
            | '才'
            | '很'
            | '挺'
            | '却'
            | '虽'
            | '若'
            | '并'
            | '且'
            | '而'
            | '但'
            | '没'
            | '不'
            | '别'
            | '莫'
            | '是'
            | '有'
            | '在'
            | '这'
            | '那'
            | '哪'
    )
}

/// 判断字符是否属于禁止作为自动新词尾字的高频虚词/助词/功能字。
pub fn is_trailing_stop_char(c: char) -> bool {
    matches!(
        c,
        '的' | '地'
            | '得'
            | '了'
            | '着'
            | '过'
            | '吗'
            | '呢'
            | '吧'
            | '啊'
            | '哦'
            | '呀'
            | '嘛'
            | '呐'
            | '啦'
            | '呗'
            | '把'
            | '被'
            | '让'
            | '给'
            | '也'
            | '都'
            | '就'
            | '才'
            | '很'
            | '挺'
            | '却'
            | '并'
            | '且'
            | '而'
            | '但'
            | '没'
            | '不'
            | '是'
            | '有'
            | '在'
    )
}

/// 检查候选词首尾是否粘连了常见虚词边界。
pub fn has_stop_char_boundary(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return true;
    };
    let last = chars.next_back().unwrap_or(first);
    is_leading_stop_char(first) || is_trailing_stop_char(last)
}

/// 归一化音节序列为规范小写全拼向量（支持空格或撇号分隔）。
///
/// 任一音节非纯 ASCII 小写字母或超长时返回 `None`。
pub fn normalize_pinyin_syllables(raw: &str) -> Option<Vec<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return None;
    }
    let mut out = Vec::new();
    for part in trimmed.split(|c: char| c.is_ascii_whitespace() || c == '\'') {
        if part.is_empty() {
            continue;
        }
        let lower = part.to_ascii_lowercase();
        let norm = if lower == "u:" {
            "v".to_owned()
        } else if let Some(prefix) = lower.strip_suffix("u:") {
            format!("{prefix}v")
        } else {
            lower
        };
        if norm.is_empty() || norm.len() > 6 || !norm.bytes().all(|b| b.is_ascii_lowercase()) {
            return None;
        }
        out.push(norm);
    }
    if out.is_empty() { None } else { Some(out) }
}

/// 将规范音节列表拼接为空格分隔的主键串。
pub fn join_pinyin_key(syls: &[String]) -> String {
    syls.join(" ")
}

/// 提取每个音节首字母组成简拼键（与 OLEX v1 简拼倒排保持一致）。
pub fn compute_abbr_key(syls: &[String]) -> String {
    let mut out = String::with_capacity(syls.len());
    for s in syls {
        if let Some(b) = s.as_bytes().first()
            && b.is_ascii_lowercase()
        {
            out.push(*b as char);
        }
    }
    out
}

/// 判断提交片段来源是否禁止参与本地习惯学习。
pub fn is_non_learnable_source(source: &str) -> bool {
    matches!(
        source,
        "otoha_tool" | "otoha_emoji" | "otoha_user" | "otoha_offline" | "otoha_no_model" | "punct"
    )
}
