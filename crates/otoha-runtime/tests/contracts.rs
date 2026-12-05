use otoha_runtime::{
    inference::{Engram, hashes, merge_multi_path_hypotheses},
    protocol::{Hypothesis, PredictRequest, Span, validate},
};
#[test]
fn spans_and_versions_are_checked() {
    let mut r = PredictRequest {
        version: 1,
        session: 1,
        request: 1,
        pinyin: vec!["wo".into(), "ai".into()],
        spans: vec![Span { start: 0, end: 2 }, Span { start: 2, end: 4 }],
        prefix: None,
        alternatives: vec![],
        scheme: None,
        app: None,
        client_config_version: 0,
        context_before_cursor: None,
    };
    assert!(validate(&r, 64).is_ok());
    r.alternatives = vec![vec!["wo".into(), "ai".into()]];
    assert!(validate(&r, 64).is_ok());
    r.alternatives = vec![vec!["wo".into(), "123".into()]];
    assert!(validate(&r, 64).is_err());
    r.alternatives = vec![vec!["wo".into()]; 4];
    assert!(validate(&r, 64).is_err());
    r.alternatives = vec![];
    r.prefix = Some("我".into());
    assert!(validate(&r, 64).is_ok());
    r.alternatives = vec![vec!["wo".into()]];
    assert!(validate(&r, 64).is_err());
    r.alternatives = vec![];
    r.prefix = Some("".into());
    assert!(validate(&r, 64).is_err());
    r.prefix = Some("我爱".into());
    assert!(validate(&r, 64).is_err());
    r.prefix = None;
    r.spans[1].start = 1;
    assert!(validate(&r, 64).is_err());
    r.spans[1].start = 2;
    r.version = 2;
    assert!(validate(&r, 64).is_err());
}

#[test]
fn multi_path_merge_prefers_fewer_syllables_on_tie_and_splits_on_real_gain() {
    // Tie case (`woxianzoule`): fewer-syllable primary path beats split path.
    let tie = merge_multi_path_hypotheses(
        vec![
            (
                0,
                4,
                vec![Hypothesis {
                    text: "我先走了".into(),
                    score: -0.006,
                    path_index: 0,
                }],
            ),
            (
                1,
                5,
                vec![Hypothesis {
                    text: "我西安走了".into(),
                    score: -0.006,
                    path_index: 0,
                }],
            ),
        ],
        5,
    );
    assert_eq!(tie[0].text, "我先走了");
    assert_eq!(tie[0].path_index, 0);
    assert_eq!(tie[1].text, "我西安走了");
    assert_eq!(tie[1].path_index, 1);

    // Clear semantic win (`woquxianwan`): split path overcomes 0.25 extra-syllable penalty.
    let split = merge_multi_path_hypotheses(
        vec![
            (
                0,
                4,
                vec![Hypothesis {
                    text: "我去先玩".into(),
                    score: -0.535,
                    path_index: 0,
                }],
            ),
            (
                1,
                5,
                vec![Hypothesis {
                    text: "我去西安玩".into(),
                    score: -0.004,
                    path_index: 0,
                }],
            ),
        ],
        5,
    );
    assert_eq!(split[0].text, "我去西安玩");
    assert_eq!(split[0].path_index, 1);
}
#[test]
fn engram_uses_bos_and_left_padding() {
    let e = Engram {
        mode: "hanzi".into(),
        bucket_sizes: vec![65521, 65519, 65497, 65479],
        offsets: vec![0, 65521, 131040, 196537],
        coefficients: vec![vec![1009, 66546, 132083], vec![10185, 75722, 141259]],
    };
    assert_eq!(hashes(&[], 1, &e, 3, 2), vec![1009, 75706, 132049, 206722]);
    let h = hashes(&[1], 42, &e, 3, 2);
    assert_eq!(h, hashes(&[0, 1], 42, &e, 3, 2));
    assert_ne!(h, hashes(&[], 42, &e, 3, 2));
    assert_eq!(
        hashes(&[123, 1, 42], 7, &e, 3, 2),
        hashes(&[1, 42], 7, &e, 3, 2)
    );
}
