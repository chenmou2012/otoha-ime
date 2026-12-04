//! 常驻内存的用户习惯热索引：两阶段（观察态/正式态）新词索引、简拼索引与防复活墓碑。
//!
//! 许可证：GPL-3.0-or-later

use super::types::{
    APP_MODE_EN_ENTER_RATIO, APP_MODE_EN_EXIT_RATIO, APP_MODE_HALF_LIFE_DAYS, APP_MODE_MAX_SCORE,
    APP_MODE_MIN_TOTAL_WEIGHT, APP_MODE_NORMAL_WEIGHT, APP_MODE_STALE_EXPIRY_SECS,
    APP_MODE_STRONG_WEIGHT, AUTO_FORGET_CONSECUTIVE_REJECTS, AUTO_FORGET_TOTAL_REJECTS,
    MAX_APP_MODE_RECORDS, MAX_EXPLICIT_COUNT, MAX_FUZZY_LOOKUP_COMBOS, MAX_LEARNED_WORD_CHARS,
    MAX_PICK_PAIRS, MIN_LEARNED_WORD_CHARS, OBSERVATION_EXPIRY_SECS, STALE_ACTIVE_EXPIRY_SECS,
    compute_abbr_key, join_pinyin_key, recency_decay_factor, unix_now_secs,
};
use crate::{
    engine::{lexicon::Lexicon, pinyin::expand_fuzzy_syllables},
    storage::config::FuzzyPinyinConfig,
};
use otoha_protocol::types::{AppModeEntry, LearnedEntry};
use std::collections::{BTreeMap, HashMap, HashSet};
use zeroize::Zeroize;

/// 按当前模糊音配置与小预算上限，将音节序列展开为规范拼音键列表（首项恒为原精确键）。
pub fn expand_fuzzy_pinyin_keys(
    syls: &[String],
    fuzzy: Option<&FuzzyPinyinConfig>,
    lex: Option<&Lexicon>,
) -> Vec<String> {
    if syls.is_empty() {
        return Vec::new();
    }
    let exact = join_pinyin_key(syls);
    let mut keys = vec![exact.clone()];
    let (Some(f), Some(lex)) = (fuzzy.filter(|f| f.is_active()), lex) else {
        return keys;
    };
    if syls.len() > MAX_LEARNED_WORD_CHARS {
        return keys;
    }

    let groups: Vec<Vec<String>> = syls
        .iter()
        .map(|s| expand_fuzzy_syllables(s, f, lex))
        .collect();
    if !groups.iter().any(|g| g.len() > 1) {
        return keys;
    }

    let mut combos: Vec<Vec<&str>> = vec![Vec::with_capacity(syls.len())];
    for group in &groups {
        let mut next: Vec<Vec<&str>> = Vec::new();
        'outer: for prefix in &combos {
            for cand in group {
                let mut item = prefix.clone();
                item.push(cand.as_str());
                next.push(item);
                if next.len() >= MAX_FUZZY_LOOKUP_COMBOS {
                    break 'outer;
                }
            }
        }
        combos = next;
    }

    for combo in combos {
        let k = combo.join(" ");
        if k != exact && !keys.contains(&k) {
            keys.push(k);
        }
    }
    keys
}

/// 已生效词条在首选位置被用户改选后的降权结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RejectOutcome {
    /// 未命中活跃记录，无需处理。
    NotFound,
    /// 已降权保留（连续犯错未达自动遗忘阈值）。
    Demoted(LearnedPhraseRecord),
    /// 犯错次数达标，已从内存自动遗忘。
    AutoForgotten,
}

/// 内存中的单条自动学习词条记录（仅允许 2–6 字词）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearnedPhraseRecord {
    pub pinyin_key: String,
    pub word: String,
    pub abbr_key: String,
    pub explicit_count: u64,
    pub default_count: u64,
    pub required_count: u64,
    pub reject_count: u64,
    pub consecutive_rejects: u64,
    pub origin: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl LearnedPhraseRecord {
    /// 判断词条是否已毕业为正式生效词（可参与神经 Beam-5 融合与次选简拼召回）。
    pub fn is_active(&self) -> bool {
        let len = self.word.chars().count();
        (MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&len)
            && self.explicit_count >= self.required_count.max(2)
    }

    /// 判断词条是否处于观察态（待二次/三次确认，仅在精确输入该词拼音时温和露出）。
    pub fn is_observing(&self) -> bool {
        let len = self.word.chars().count();
        (MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&len)
            && self.explicit_count >= 1
            && self.explicit_count < self.required_count.max(2)
    }

    /// 判断词条是否已超过观察态或长期闲置过期阈值。
    pub fn is_expired(&self, now_ts: i64) -> bool {
        if self.updated_at <= 0 || now_ts <= self.updated_at {
            return false;
        }
        let age = now_ts - self.updated_at;
        if self.is_observing() {
            age > OBSERVATION_EXPIRY_SECS
        } else if self.is_active() {
            age > STALE_ACTIVE_EXPIRY_SECS
        } else {
            true
        }
    }

    /// 计算用于神经 Beam-5 势能浅融合的有效证据强度（叠加 45 天半衰期与单次犯错退让）。
    pub fn effective_strength(&self, now_ts: i64) -> f64 {
        if !self.is_active() || self.is_expired(now_ts) {
            return 0.0;
        }
        if self.consecutive_rejects >= AUTO_FORGET_CONSECUTIVE_REJECTS {
            return 0.0;
        }
        let capped = self.explicit_count.min(MAX_EXPLICIT_COUNT) as f64;
        let net = capped - 0.8 * self.reject_count as f64;
        if net <= 0.0 {
            return 0.0;
        }
        let mut strength = net * recency_decay_factor(self.updated_at, now_ts);
        if self.consecutive_rejects == 1 {
            // 发生一次首选犯错后立即衰减，避免继续压制强语境候选
            strength *= 0.45;
        }
        strength
    }

    /// 计算词条在精确词列表排序中的个人偏好分（观察态固定为 0，不抢占正式词或 OLEX 首选）。
    pub fn lexicon_score(&self, now_ts: i64) -> f64 {
        let eff = self.effective_strength(now_ts);
        if eff <= 0.0 {
            return 0.0;
        }
        (1.0 + 1.5 * eff).ln()
    }

    pub fn to_entry(&self) -> LearnedEntry {
        let stage = if self.is_active() {
            "active"
        } else {
            "observing"
        };
        LearnedEntry {
            pinyin_key: self.pinyin_key.clone(),
            word: self.word.clone(),
            abbr_key: self.abbr_key.clone(),
            explicit_count: self.explicit_count,
            default_count: self.default_count,
            required_count: self.required_count.max(2),
            reject_count: self.reject_count,
            consecutive_rejects: self.consecutive_rejects,
            stage: stage.to_owned(),
            origin: self.origin.clone(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }

    fn zeroize_strings(&mut self) {
        self.pinyin_key.zeroize();
        self.word.zeroize();
        self.abbr_key.zeroize();
        self.origin.zeroize();
    }
}

/// 内存中的单条按应用初始中英文模式学习统计（零明文纯数值）。
#[derive(Debug, Clone, PartialEq)]
pub struct AppModeRecord {
    pub app: String,
    pub zh_score: f64,
    pub en_score: f64,
    /// 当前迟滞判定结果：`"en"`、`"zh"` 或 `"neutral"`（样本不足）。
    pub learned_mode: String,
    pub updated_at: i64,
}

impl AppModeRecord {
    pub fn is_expired(&self, now_ts: i64) -> bool {
        self.updated_at > 0
            && now_ts > self.updated_at
            && (now_ts - self.updated_at) > APP_MODE_STALE_EXPIRY_SECS
    }

    /// 返回按 21 天指数半衰期衰减到 `now_ts` 时刻后的 `(zh_score, en_score)`。
    pub fn decayed_scores(&self, now_ts: i64) -> (f64, f64) {
        let decay = if self.updated_at > 0 && now_ts > self.updated_at {
            let age_days = (now_ts - self.updated_at) as f64 / 86_400.0;
            0.5_f64.powf(age_days / APP_MODE_HALF_LIFE_DAYS)
        } else {
            1.0
        };
        (
            (self.zh_score * decay).clamp(0.0, APP_MODE_MAX_SCORE),
            (self.en_score * decay).clamp(0.0, APP_MODE_MAX_SCORE),
        )
    }

    /// 结合当前衰减分与既有迟滞状态，返回有效自动模式（`"en"` / `"zh"` / `"neutral"`）。
    pub fn current_learned_mode(&self, now_ts: i64) -> &'static str {
        if self.is_expired(now_ts) {
            return "neutral";
        }
        let (zh, en) = self.decayed_scores(now_ts);
        let total = zh + en;
        if total < APP_MODE_MIN_TOTAL_WEIGHT {
            return "neutral";
        }
        let ratio = en / total;
        if self.learned_mode == "en" {
            if ratio <= APP_MODE_EN_EXIT_RATIO {
                "zh"
            } else {
                "en"
            }
        } else if ratio >= APP_MODE_EN_ENTER_RATIO {
            "en"
        } else {
            "zh"
        }
    }

    /// 吸收一次输入回合或强纠偏信号，应用指数衰减并刷新双阈值迟滞判定。
    pub fn apply_signal(&mut self, is_en: bool, strong: bool, now_ts: i64) {
        let (mut zh, mut en) = self.decayed_scores(now_ts);
        let weight = if strong {
            APP_MODE_STRONG_WEIGHT
        } else {
            APP_MODE_NORMAL_WEIGHT
        };
        if is_en {
            en = (en + weight).min(APP_MODE_MAX_SCORE);
        } else {
            zh = (zh + weight).min(APP_MODE_MAX_SCORE);
        }
        self.zh_score = zh;
        self.en_score = en;
        self.updated_at = self.updated_at.max(now_ts);
        let total = zh + en;
        if total < APP_MODE_MIN_TOTAL_WEIGHT {
            self.learned_mode = "neutral".to_owned();
        } else {
            let ratio = en / total;
            if self.learned_mode == "en" {
                self.learned_mode = if ratio <= APP_MODE_EN_EXIT_RATIO {
                    "zh".to_owned()
                } else {
                    "en".to_owned()
                };
            } else {
                self.learned_mode = if ratio >= APP_MODE_EN_ENTER_RATIO {
                    "en".to_owned()
                } else {
                    "zh".to_owned()
                };
            }
        }
    }

    pub fn to_entry(
        &self,
        override_mode: Option<String>,
        auto_enabled: bool,
        now_ts: i64,
    ) -> AppModeEntry {
        let (zh, en) = self.decayed_scores(now_ts);
        let total = zh + en;
        let en_ratio = if total > 0.0 { en / total } else { 0.0 };
        let learned = self.current_learned_mode(now_ts);
        let effective = if let Some(ref ov) = override_mode {
            ov.clone()
        } else if auto_enabled && learned == "en" {
            "en".to_owned()
        } else {
            "zh".to_owned()
        };
        AppModeEntry {
            app: self.app.clone(),
            zh_score: (zh * 100.0).round() / 100.0,
            en_score: (en * 100.0).round() / 100.0,
            en_ratio: (en_ratio * 1000.0).round() / 1000.0,
            learned_mode: learned.to_owned(),
            override_mode,
            effective_mode: effective,
            updated_at: self.updated_at,
        }
    }

    fn zeroize_strings(&mut self) {
        self.app.zeroize();
        self.learned_mode.zeroize();
    }
}

/// 常驻内存的用户习惯总索引（只保存 2–6 字 OOV/冷门词条与零明文应用模式倾向，不保存单字与 Bigram）。
#[derive(Debug, Default)]
pub struct LearningIndex {
    /// `pinyin_key -> 词条列表`（列表内按正式态优先、偏好分降序、更新时间降序保持有序）。
    pub(crate) by_pinyin: HashMap<String, Vec<LearnedPhraseRecord>>,
    /// `abbr_key -> (pinyin_key, word)` 索引，供已生效词条做次选简拼召回。
    pub(crate) by_abbr: HashMap<String, Vec<(String, String)>>,
    /// 已被用户显式遗忘的 `(pinyin_key, word)` 永久墓碑集合（阻止自动学回）。
    pub(crate) tombstones: HashSet<(String, String)>,
    /// 跨组字连续选词暂存计数器 `(prev_py, prev_w, curr_py, curr_w) -> (count, updated_at)`。
    pub(crate) pick_pairs: HashMap<(String, String, String, String), (u64, i64)>,
    /// 按应用初始中英文模式自动学习表（`app_id -> AppModeRecord`，零明文纯数值）。
    pub(crate) app_modes: HashMap<String, AppModeRecord>,
}

impl LearningIndex {
    pub fn is_empty(&self) -> bool {
        self.by_pinyin.is_empty()
    }

    /// 返回 `(总词条数, 已生效数, 观察态数, 墓碑数)`（排除已过期项）。
    pub fn counts(&self) -> (u64, u64, u64, u64) {
        let now_ts = unix_now_secs();
        let mut total = 0u64;
        let mut active = 0u64;
        let mut observing = 0u64;
        for list in self.by_pinyin.values() {
            for rec in list {
                if rec.is_expired(now_ts) {
                    continue;
                }
                total += 1;
                if rec.is_active() {
                    active += 1;
                } else if rec.is_observing() {
                    observing += 1;
                }
            }
        }
        (total, active, observing, self.tombstones.len() as u64)
    }

    pub fn is_tombstoned(&self, pinyin_key: &str, word: &str) -> bool {
        self.tombstones
            .contains(&(pinyin_key.to_owned(), word.to_owned()))
    }

    /// 检查词条在精确键或模糊等价拼音键下是否已被手动遗忘（阻止跨模糊音复活）。
    pub fn is_tombstoned_fuzzy(
        &self,
        syls: &[String],
        word: &str,
        fuzzy: Option<&FuzzyPinyinConfig>,
        lex: Option<&Lexicon>,
    ) -> bool {
        if self.tombstones.is_empty() {
            return false;
        }
        for key in expand_fuzzy_pinyin_keys(syls, fuzzy, lex) {
            if self.is_tombstoned(&key, word) {
                return true;
            }
        }
        false
    }

    /// 若相同汉字词条已在精确键或模糊等价键下存在（含观察态/正式态），返回其原始存储 `pinyin_key`，
    /// 供跨模糊音确认毕业时复用到同一条记录而避免产生重复词条。
    pub fn resolve_existing_fuzzy_key(
        &self,
        syls: &[String],
        word: &str,
        fuzzy: Option<&FuzzyPinyinConfig>,
        lex: Option<&Lexicon>,
        now_ts: i64,
    ) -> Option<String> {
        for key in expand_fuzzy_pinyin_keys(syls, fuzzy, lex) {
            if let Some(list) = self.by_pinyin.get(&key)
                && list.iter().any(|r| r.word == word && !r.is_expired(now_ts))
            {
                return Some(key);
            }
        }
        None
    }

    /// 精确查询指定规范全拼键下的全部记录（含观察态与正式态）。
    pub fn lookup_exact(&self, pinyin_key: &str) -> &[LearnedPhraseRecord] {
        self.by_pinyin
            .get(pinyin_key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// 精确查询指定规范全拼键下已毕业且未过期的正式词条。
    pub fn lookup_exact_active(&self, pinyin_key: &str, now_ts: i64) -> Vec<&LearnedPhraseRecord> {
        self.lookup_exact(pinyin_key)
            .iter()
            .filter(|r| r.is_active() && !r.is_expired(now_ts))
            .collect()
    }

    /// 在精确键及小预算模糊等价键下查询已毕业且未过期的正式词条（精确键优先，按词文本去重）。
    pub fn lookup_exact_active_fuzzy(
        &self,
        syls: &[String],
        fuzzy: Option<&FuzzyPinyinConfig>,
        lex: Option<&Lexicon>,
        now_ts: i64,
    ) -> Vec<&LearnedPhraseRecord> {
        if self.by_pinyin.is_empty() || syls.is_empty() {
            return Vec::new();
        }
        let keys = expand_fuzzy_pinyin_keys(syls, fuzzy, lex);
        let mut out: Vec<&LearnedPhraseRecord> = Vec::new();
        let mut seen_words: HashSet<&str> = HashSet::new();
        for key in &keys {
            for rec in self.lookup_exact_active(key, now_ts) {
                if seen_words.insert(rec.word.as_str()) {
                    out.push(rec);
                }
            }
        }
        out
    }

    /// 精确查询指定规范全拼键下处于观察态且未过期的待确认词条。
    pub fn lookup_exact_observing(
        &self,
        pinyin_key: &str,
        now_ts: i64,
    ) -> Vec<&LearnedPhraseRecord> {
        self.lookup_exact(pinyin_key)
            .iter()
            .filter(|r| r.is_observing() && !r.is_expired(now_ts))
            .collect()
    }

    /// 在精确键及小预算模糊等价键下查询观察态且未过期的待确认词条（精确键优先，按词文本去重）。
    pub fn lookup_exact_observing_fuzzy(
        &self,
        syls: &[String],
        fuzzy: Option<&FuzzyPinyinConfig>,
        lex: Option<&Lexicon>,
        now_ts: i64,
    ) -> Vec<&LearnedPhraseRecord> {
        if self.by_pinyin.is_empty() || syls.is_empty() {
            return Vec::new();
        }
        let keys = expand_fuzzy_pinyin_keys(syls, fuzzy, lex);
        let mut out: Vec<&LearnedPhraseRecord> = Vec::new();
        let mut seen_words: HashSet<&str> = HashSet::new();
        for key in &keys {
            for rec in self.lookup_exact_observing(key, now_ts) {
                if seen_words.insert(rec.word.as_str()) {
                    out.push(rec);
                }
            }
        }
        out
    }

    /// 简拼或混合前缀召回（仅返回已毕业且未过期的正式词条，观察态绝不介入简拼）。
    pub fn lookup_abbr_or_prefix(
        &self,
        tokens: &[&str],
        limit: usize,
        now_ts: i64,
    ) -> Vec<LearnedPhraseRecord> {
        if tokens.len() < MIN_LEARNED_WORD_CHARS
            || tokens.len() > MAX_LEARNED_WORD_CHARS
            || limit == 0
        {
            return Vec::new();
        }
        let mut abbr = String::with_capacity(tokens.len());
        for t in tokens {
            let Some(&b) = t.as_bytes().first() else {
                return Vec::new();
            };
            if !b.is_ascii_lowercase() {
                return Vec::new();
            }
            abbr.push(b as char);
        }
        let Some(refs) = self.by_abbr.get(&abbr) else {
            return Vec::new();
        };
        let mut matched: Vec<LearnedPhraseRecord> = Vec::new();
        for (py_key, word) in refs {
            let Some(list) = self.by_pinyin.get(py_key) else {
                continue;
            };
            let Some(rec) = list
                .iter()
                .find(|r| &r.word == word && r.is_active() && !r.is_expired(now_ts))
            else {
                continue;
            };
            let mut syl_iter = py_key.split(' ');
            let mut ok = true;
            for tok in tokens {
                match syl_iter.next() {
                    Some(syl) if syl.starts_with(tok) => {}
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && syl_iter.next().is_none() {
                matched.push(rec.clone());
            }
        }
        matched.sort_by(|a, b| {
            b.lexicon_score(now_ts)
                .total_cmp(&a.lexicon_score(now_ts))
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.word.cmp(&b.word))
        });
        matched.truncate(limit);
        matched
    }

    /// 直接载入一条完整记录（用于从磁盘恢复或单元测试）。
    pub fn insert_record(&mut self, mut rec: LearnedPhraseRecord, now_ts: i64) {
        let len = rec.word.chars().count();
        if !(MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&len)
            || rec.explicit_count == 0
        {
            return;
        }
        rec.required_count = rec.required_count.max(2);
        rec.explicit_count = rec.explicit_count.min(MAX_EXPLICIT_COUNT);
        if rec.is_expired(now_ts) {
            return;
        }
        let py_key = rec.pinyin_key.clone();
        let word = rec.word.clone();
        let abbr_key = if rec.abbr_key.is_empty() {
            let syls: Vec<String> = py_key.split(' ').map(ToOwned::to_owned).collect();
            compute_abbr_key(&syls)
        } else {
            rec.abbr_key.clone()
        };
        rec.abbr_key = abbr_key.clone();

        let list = self.by_pinyin.entry(py_key.clone()).or_default();
        if let Some(existing) = list.iter_mut().find(|r| r.word == word) {
            *existing = rec;
        } else {
            list.push(rec);
            self.by_abbr
                .entry(abbr_key)
                .or_default()
                .push((py_key, word));
        }
        sort_phrase_list(list, now_ts);
    }

    /// 记录一次纠错确认（累计 `explicit_count`，清零连续犯错，未毕业则留在观察态，达标即毕业）。
    #[allow(clippy::too_many_arguments)]
    pub fn confirm_phrase(
        &mut self,
        pinyin_key: &str,
        word: &str,
        required_count: u64,
        origin: &str,
        now_ts: i64,
        force_graduate: bool,
    ) -> Option<LearnedPhraseRecord> {
        let len = word.chars().count();
        if !(MIN_LEARNED_WORD_CHARS..=MAX_LEARNED_WORD_CHARS).contains(&len) {
            return None;
        }
        let req_cnt = required_count.max(2);
        let syls: Vec<String> = pinyin_key.split(' ').map(ToOwned::to_owned).collect();
        let abbr_key = compute_abbr_key(&syls);

        let list = self.by_pinyin.entry(pinyin_key.to_owned()).or_default();
        let updated_rec = if let Some(existing) = list.iter_mut().find(|r| r.word == word) {
            existing.required_count = existing.required_count.min(req_cnt).max(2);
            let next_exp = if force_graduate {
                existing.explicit_count.max(existing.required_count)
            } else {
                existing.explicit_count.saturating_add(1)
            };
            existing.explicit_count = next_exp.min(MAX_EXPLICIT_COUNT);
            existing.consecutive_rejects = 0;
            existing.updated_at = existing.updated_at.max(now_ts);
            if origin != "rare_lex" && existing.origin == "rare_lex" {
                existing.origin = origin.to_owned();
            }
            existing.clone()
        } else {
            let init_exp = if force_graduate { req_cnt } else { 1 };
            let rec = LearnedPhraseRecord {
                pinyin_key: pinyin_key.to_owned(),
                word: word.to_owned(),
                abbr_key: abbr_key.clone(),
                explicit_count: init_exp.min(MAX_EXPLICIT_COUNT),
                default_count: 0,
                required_count: req_cnt,
                reject_count: 0,
                consecutive_rejects: 0,
                origin: origin.to_owned(),
                created_at: now_ts,
                updated_at: now_ts,
            };
            list.push(rec.clone());
            self.by_abbr
                .entry(abbr_key)
                .or_default()
                .push((pinyin_key.to_owned(), word.to_owned()));
            rec
        };
        sort_phrase_list(list, now_ts);
        Some(updated_rec)
    }

    /// 当用户按默认首位接受了包含某条已生效词条的结果时，刷新活跃时间并清零连续犯错，不累加权重。
    pub fn touch_accepted_active(
        &mut self,
        pinyin_key: &str,
        word: &str,
        now_ts: i64,
    ) -> Option<LearnedPhraseRecord> {
        let list = self.by_pinyin.get_mut(pinyin_key)?;
        let rec = list.iter_mut().find(|r| r.word == word && r.is_active())?;
        let changed = rec.consecutive_rejects > 0 || now_ts.saturating_sub(rec.updated_at) >= 3_600;
        rec.consecutive_rejects = 0;
        rec.updated_at = rec.updated_at.max(now_ts);
        let snap = rec.clone();
        if changed {
            sort_phrase_list(list, now_ts);
            Some(snap)
        } else {
            None
        }
    }

    /// 当已生效词条出现在首选却被用户主动改选他词时，执行自动降权或自动遗忘。
    pub fn penalize_rejected_active(
        &mut self,
        pinyin_key: &str,
        word: &str,
        now_ts: i64,
    ) -> RejectOutcome {
        let Some(list) = self.by_pinyin.get_mut(pinyin_key) else {
            return RejectOutcome::NotFound;
        };
        let Some(pos) = list.iter().position(|r| r.word == word && r.is_active()) else {
            return RejectOutcome::NotFound;
        };

        let should_auto_forget = {
            let rec = &mut list[pos];
            rec.reject_count = rec.reject_count.saturating_add(1);
            rec.consecutive_rejects = rec.consecutive_rejects.saturating_add(1);
            rec.updated_at = rec.updated_at.max(now_ts);
            rec.consecutive_rejects >= AUTO_FORGET_CONSECUTIVE_REJECTS
                || (rec.reject_count >= AUTO_FORGET_TOTAL_REJECTS
                    && rec.reject_count >= rec.explicit_count)
                || rec.effective_strength(now_ts) <= 0.0
        };

        if should_auto_forget {
            let mut removed = list.remove(pos);
            let abbr_key = removed.abbr_key.clone();
            removed.zeroize_strings();
            if list.is_empty() {
                self.by_pinyin.remove(pinyin_key);
            }
            if let Some(abbr_list) = self.by_abbr.get_mut(&abbr_key) {
                abbr_list.retain(|(py, w)| !(py == pinyin_key && w == word));
                if abbr_list.is_empty() {
                    self.by_abbr.remove(&abbr_key);
                }
            }
            RejectOutcome::AutoForgotten
        } else {
            let snap = list[pos].clone();
            sort_phrase_list(list, now_ts);
            RejectOutcome::Demoted(snap)
        }
    }

    /// 清理已过期的观察态与长期闲置词条，返回被清理的 `(pinyin_key, word)` 列表。
    pub fn prune_expired(&mut self, now_ts: i64) -> Vec<(String, String)> {
        let mut removed = Vec::new();
        let keys: Vec<String> = self.by_pinyin.keys().cloned().collect();
        for py in keys {
            if let Some(list) = self.by_pinyin.get_mut(&py) {
                let mut i = 0;
                while i < list.len() {
                    if list[i].is_expired(now_ts) {
                        let mut rec = list.remove(i);
                        let word = rec.word.clone();
                        let abbr = rec.abbr_key.clone();
                        rec.zeroize_strings();
                        if let Some(abbr_list) = self.by_abbr.get_mut(&abbr) {
                            abbr_list.retain(|(k, w)| !(k == &py && w == &word));
                            if abbr_list.is_empty() {
                                self.by_abbr.remove(&abbr);
                            }
                        }
                        removed.push((py.clone(), word));
                    } else {
                        i += 1;
                    }
                }
                if list.is_empty() {
                    self.by_pinyin.remove(&py);
                }
            }
        }
        removed
    }

    /// 累加一条跨组字选词对计数并返回最新计数值；超上限时淘汰最旧项。
    pub fn inc_pick_pair(
        &mut self,
        prev_py: &str,
        prev_word: &str,
        curr_py: &str,
        curr_word: &str,
        now: i64,
    ) -> u64 {
        let key = (
            prev_py.to_owned(),
            prev_word.to_owned(),
            curr_py.to_owned(),
            curr_word.to_owned(),
        );
        let is_new = !self.pick_pairs.contains_key(&key);
        let entry = self.pick_pairs.entry(key).or_insert((0, now));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = now;
        let count = entry.0;
        if is_new
            && self.pick_pairs.len() > MAX_PICK_PAIRS
            && let Some(oldest_key) = self
                .pick_pairs
                .iter()
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(k, _)| k.clone())
        {
            self.pick_pairs.remove(&oldest_key);
        }
        count
    }

    pub fn remove_pick_pair(
        &mut self,
        prev_py: &str,
        prev_word: &str,
        curr_py: &str,
        curr_word: &str,
    ) {
        self.pick_pairs.remove(&(
            prev_py.to_owned(),
            prev_word.to_owned(),
            curr_py.to_owned(),
            curr_word.to_owned(),
        ));
    }

    /// 用户手动遗忘单条已学词：删除记录并写入永久防复活墓碑。
    pub fn forget_phrase(&mut self, pinyin_key: &str, word: &str) -> bool {
        let mut removed = false;
        let mut abbr_to_clean: Option<String> = None;
        if let Some(list) = self.by_pinyin.get_mut(pinyin_key) {
            let before = list.len();
            for rec in list.iter_mut() {
                if rec.word == word {
                    abbr_to_clean = Some(rec.abbr_key.clone());
                    rec.zeroize_strings();
                }
            }
            list.retain(|r| !r.word.is_empty() && r.word != word);
            if list.len() < before {
                removed = true;
            }
            if list.is_empty() {
                self.by_pinyin.remove(pinyin_key);
            }
        }
        if let Some(abbr) = abbr_to_clean
            && let Some(refs) = self.by_abbr.get_mut(&abbr)
        {
            refs.retain(|(py, w)| !(py == pinyin_key && w == word));
            if refs.is_empty() {
                self.by_abbr.remove(&abbr);
            }
        }
        self.tombstones
            .insert((pinyin_key.to_owned(), word.to_owned()));
        removed
    }

    /// 按可选关键字筛选并分页列出已学习词条（同时展示已生效与待确认观察态，已生效排前）。
    pub fn list_entries(
        &self,
        query: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> (usize, Vec<LearnedEntry>) {
        let now_ts = unix_now_secs();
        let q = query
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let q_compact: String = q
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '\'')
            .collect();

        let mut all: Vec<&LearnedPhraseRecord> = Vec::new();
        for list in self.by_pinyin.values() {
            for rec in list {
                if rec.is_expired(now_ts) {
                    continue;
                }
                if !q.is_empty() {
                    let py_compact = rec.pinyin_key.replace(' ', "");
                    let hit = rec.word.to_lowercase().contains(&q)
                        || rec.pinyin_key.contains(&q)
                        || py_compact.contains(&q_compact)
                        || rec.abbr_key.contains(&q_compact);
                    if !hit {
                        continue;
                    }
                }
                all.push(rec);
            }
        }
        all.sort_by(|a, b| {
            b.is_active()
                .cmp(&a.is_active())
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| b.explicit_count.cmp(&a.explicit_count))
                .then_with(|| a.word.cmp(&b.word))
        });
        let total = all.len();
        let page = all
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(LearnedPhraseRecord::to_entry)
            .collect();
        (total, page)
    }

    /// 直接载入一条按应用模式统计记录（磁盘恢复或单元测试用）。
    pub fn insert_app_mode(&mut self, rec: AppModeRecord, now_ts: i64) {
        if rec.app.trim().is_empty() || rec.app.len() > 128 || rec.is_expired(now_ts) {
            return;
        }
        self.app_modes.insert(rec.app.clone(), rec);
    }

    /// 吸收一次按应用的中英文回合或强纠偏信号并返回最新快照，超上限时淘汰最旧记录。
    pub fn record_app_mode_signal(
        &mut self,
        app: &str,
        is_en: bool,
        strong: bool,
        now_ts: i64,
    ) -> Option<AppModeRecord> {
        let app_trimmed = app.trim();
        if app_trimmed.is_empty() || app_trimmed.len() > 128 {
            return None;
        }
        let is_new = !self.app_modes.contains_key(app_trimmed);
        let rec = self
            .app_modes
            .entry(app_trimmed.to_owned())
            .or_insert_with(|| AppModeRecord {
                app: app_trimmed.to_owned(),
                zh_score: 0.0,
                en_score: 0.0,
                learned_mode: "neutral".to_owned(),
                updated_at: now_ts,
            });
        rec.apply_signal(is_en, strong, now_ts);
        let snap = rec.clone();
        if is_new
            && self.app_modes.len() > MAX_APP_MODE_RECORDS
            && let Some(oldest) = self
                .app_modes
                .iter()
                .filter(|(k, _)| k.as_str() != app_trimmed)
                .min_by_key(|(_, r)| r.updated_at)
                .map(|(k, _)| k.clone())
            && let Some(mut old) = self.app_modes.remove(&oldest)
        {
            old.zeroize_strings();
        }
        Some(snap)
    }

    /// 查询某应用经自动学习得出的初始模式（仅返回 `"en"` 或 `"zh"`，样本不足返回 `None`）。
    pub fn query_learned_app_mode(&self, app: &str, now_ts: i64) -> Option<&'static str> {
        let rec = self.app_modes.get(app.trim())?;
        match rec.current_learned_mode(now_ts) {
            "en" => Some("en"),
            "zh" => Some("zh"),
            _ => None,
        }
    }

    /// 汇总自动学习统计与配置中手动钉选的应用模式列表（手动钉选或高活跃应用排前）。
    pub fn list_app_modes(
        &self,
        overrides: &BTreeMap<String, String>,
        auto_enabled: bool,
        now_ts: i64,
    ) -> Vec<AppModeEntry> {
        let mut all_apps: HashSet<&str> = HashSet::new();
        for (app, rec) in &self.app_modes {
            if !rec.is_expired(now_ts) {
                all_apps.insert(app.as_str());
            }
        }
        for app in overrides.keys() {
            all_apps.insert(app.as_str());
        }
        let mut entries: Vec<AppModeEntry> = all_apps
            .into_iter()
            .map(|app| {
                let ov = overrides.get(app).cloned();
                if let Some(rec) = self.app_modes.get(app)
                    && !rec.is_expired(now_ts)
                {
                    rec.to_entry(ov, auto_enabled, now_ts)
                } else {
                    let eff = ov.clone().unwrap_or_else(|| "zh".to_owned());
                    AppModeEntry {
                        app: app.to_owned(),
                        zh_score: 0.0,
                        en_score: 0.0,
                        en_ratio: 0.0,
                        learned_mode: "neutral".to_owned(),
                        override_mode: ov,
                        effective_mode: eff,
                        updated_at: 0,
                    }
                }
            })
            .collect();
        entries.sort_by(|a, b| {
            b.override_mode
                .is_some()
                .cmp(&a.override_mode.is_some())
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| (b.zh_score + b.en_score).total_cmp(&(a.zh_score + a.en_score)))
                .then_with(|| a.app.cmp(&b.app))
        });
        entries
    }

    /// 移除单个应用的自动学习统计。
    pub fn remove_app_mode(&mut self, app: &str) -> bool {
        if let Some(mut rec) = self.app_modes.remove(app.trim()) {
            rec.zeroize_strings();
            true
        } else {
            false
        }
    }

    /// 清空全部应用的自动学习统计。
    pub fn clear_app_modes(&mut self) -> bool {
        let had = !self.app_modes.is_empty();
        for (mut k, mut rec) in self.app_modes.drain() {
            k.zeroize();
            rec.zeroize_strings();
        }
        had
    }

    /// 彻底清空并覆写内存中的全部个人词条、墓碑、应用模式统计与暂存数据。
    pub fn clear_zeroize(&mut self) {
        for (mut k, mut list) in self.by_pinyin.drain() {
            k.zeroize();
            for rec in &mut list {
                rec.zeroize_strings();
            }
        }
        for (mut k, mut list) in self.by_abbr.drain() {
            k.zeroize();
            for (mut py, mut w) in list.drain(..) {
                py.zeroize();
                w.zeroize();
            }
        }
        for (mut py, mut w) in self.tombstones.drain() {
            py.zeroize();
            w.zeroize();
        }
        for ((mut a, mut b, mut c, mut d), _) in self.pick_pairs.drain() {
            a.zeroize();
            b.zeroize();
            c.zeroize();
            d.zeroize();
        }
        self.clear_app_modes();
    }
}

fn sort_phrase_list(list: &mut [LearnedPhraseRecord], now_ts: i64) {
    list.sort_by(|a, b| {
        b.is_active()
            .cmp(&a.is_active())
            .then_with(|| b.lexicon_score(now_ts).total_cmp(&a.lexicon_score(now_ts)))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.word.cmp(&b.word))
    });
}
