use arena_ai::obs::OBS_DIM;
use arena_policy::{encode, Policy, Scratch};

/// A two-layer policy whose logits are set by hand: the trunk passes observation
/// entries 0..4 through (identity on the first four units), and each head's logits read
/// those units, so the chosen action follows the observation.
fn tiny() -> Vec<u8> {
    let hidden = 4;
    let mut w1 = vec![0.0f32; hidden * OBS_DIM];
    for k in 0..4 {
        w1[k * OBS_DIM + k] = 1.0;
    }
    let b1 = vec![0.0f32; hidden];
    let mut w2 = vec![0.0f32; hidden * hidden];
    for k in 0..4 {
        w2[k * hidden + k] = 1.0;
    }
    let b2 = vec![0.0f32; hidden];
    // logits: move 3 (unit 0 picks bin 2), turn 7 (unit 1 picks bin 0), fire 2 (unit 2 fires)
    let outs = 12;
    let mut w3 = vec![0.0f32; outs * hidden];
    w3[2 * hidden] = 1.0; // move bin 2 <- unit 0
    w3[3 * hidden + 1] = 1.0; // turn bin 0 <- unit 1
    w3[11 * hidden + 2] = 1.0; // fire yes <- unit 2
    let mut b3 = vec![0.0f32; outs];
    b3[1] = 0.5; // move defaults to bin 1 (stand still)
    b3[6] = 0.5; // turn defaults to bin 3 (straight)
    encode(
        hidden,
        &[(&w1, &b1), (&w2, &b2)],
        (&w3, &b3),
        [3, 7, 2],
        &[-1024, 0, 1024],
        &[-1024, -512, -192, 0, 192, 512, 1024],
        "{\"run\":\"tiny\"}",
    )
}

#[test]
fn decodes_and_acts_on_the_largest_logits() {
    let p = Policy::decode(&tiny()).unwrap();
    assert_eq!(p.meta, "{\"run\":\"tiny\"}");
    let mut s = Scratch::default();
    let mut obs = vec![0.0f32; OBS_DIM];
    let idle = p.act_on(&obs, &mut s);
    assert_eq!((idle.mv, idle.turn, idle.fire), (0, 0, false));
    obs[0] = 1.0;
    obs[1] = 2.0;
    obs[2] = 3.0;
    let a = p.act_on(&obs, &mut s);
    assert_eq!((a.mv, a.turn, a.fire), (1024, -1024, true));
    // negative units are cut by the ReLU
    obs[0] = -1.0;
    assert_eq!(p.act_on(&obs, &mut s).mv, 0);
}

#[test]
fn rejects_damaged_files() {
    let good = tiny();
    assert!(Policy::decode(&good[..good.len() - 1]).is_err());
    let mut longer = good.clone();
    longer.push(0);
    assert!(Policy::decode(&longer).is_err());
    let mut wrong_dim = good.clone();
    wrong_dim[16] ^= 1; // obs_dim
    assert!(Policy::decode(&wrong_dim).is_err());
    let mut nan = good.clone();
    let n = nan.len();
    nan[n - 4..].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(Policy::decode(&nan).is_err());
}
