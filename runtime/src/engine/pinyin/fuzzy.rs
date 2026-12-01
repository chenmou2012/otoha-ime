//! 11 组常用汉语模糊音合法音节扩展器。
//!
//! 许可证：GPL-3.0-or-later

use super::split_initial_final;
use crate::{engine::lexicon::Lexicon, storage::config::FuzzyPinyinConfig};

/// 根据开启的 11 组模糊音规则，将单个合法音节扩展为所有等价合法音节列表（首项恒为原音节）。
pub fn expand_fuzzy_syllables(
    syl: &str,
    fuzzy: &FuzzyPinyinConfig,
    lex: &Lexicon,
) -> Vec<String> {
    let mut out = vec![syl.to_owned()];
    if !fuzzy.is_active() {
        return out;
    }
    let (init, fin) = split_initial_final(syl);

    let mut init_alts = vec![init];
    if fuzzy.z_zh {
        if init == "z" {
            init_alts.push("zh");
        } else if init == "zh" {
            init_alts.push("z");
        }
    }
    if fuzzy.c_ch {
        if init == "c" {
            init_alts.push("ch");
        } else if init == "ch" {
            init_alts.push("c");
        }
    }
    if fuzzy.s_sh {
        if init == "s" {
            init_alts.push("sh");
        } else if init == "sh" {
            init_alts.push("s");
        }
    }
    if fuzzy.n_l {
        if init == "n" {
            init_alts.push("l");
        } else if init == "l" {
            init_alts.push("n");
        }
    }
    if fuzzy.r_l {
        if init == "r" {
            init_alts.push("l");
        } else if init == "l" {
            init_alts.push("r");
        }
    }
    if fuzzy.f_h {
        if init == "f" {
            init_alts.push("h");
        } else if init == "h" {
            init_alts.push("f");
        }
    }

    let mut fin_alts = vec![fin];
    if fuzzy.an_ang {
        if fin == "an" {
            fin_alts.push("ang");
        } else if fin == "ang" {
            fin_alts.push("an");
        }
    }
    if fuzzy.en_eng {
        if fin == "en" {
            fin_alts.push("eng");
        } else if fin == "eng" {
            fin_alts.push("en");
        }
    }
    if fuzzy.in_ing {
        if fin == "in" {
            fin_alts.push("ing");
        } else if fin == "ing" {
            fin_alts.push("in");
        }
    }
    if fuzzy.ian_iang {
        if fin == "ian" {
            fin_alts.push("iang");
        } else if fin == "iang" {
            fin_alts.push("ian");
        }
    }
    if fuzzy.uan_uang {
        if fin == "uan" {
            fin_alts.push("uang");
        } else if fin == "uang" {
            fin_alts.push("uan");
        }
    }

    for &ia in &init_alts {
        for &fa in &fin_alts {
            let cand = format!("{ia}{fa}");
            if cand != syl && lex.syllable_id(&cand).is_some() && !out.contains(&cand) {
                out.push(cand);
            }
        }
    }
    out
}

