import numpy as np
import pytest

import rico_arena as ra
from rico_arena import CONTROL_BOT, CONTROL_IDLE, OBS_DIM, VecArena


def random_actions(rng, agents):
    a = np.zeros((agents, 3), np.int16)
    a[:, 0] = rng.choice([-1024, 0, 1024], agents)
    a[:, 1] = rng.choice([-1024, -384, 0, 384, 1024], agents)
    a[:, 2] = rng.random(agents) < 0.1
    return a


def test_versions_and_layout():
    v = ra.versions()
    assert v["api"] == 2 and v["obs"] == 2 and v["bot"] == 2 and v["kernel"] == 3
    assert len(v["rules_hash"]) == 16
    layout = ra.obs_layout()
    at = 0
    for _, offset, slots, width in layout:
        assert offset == at
        at += slots * width
    assert at == OBS_DIM


@pytest.mark.parametrize("mode", ["duel", "ffa", "teams", "deathmatch"])
def test_same_seed_same_game_any_thread_count(mode):
    rng = np.random.default_rng(0)
    plans = None
    results = []
    for threads in (1, 4):
        env = VecArena(mode, num_envs=12, seed=3, threads=threads)
        env.reset()
        if plans is None:
            plans = [random_actions(rng, env.agents) for _ in range(300)]
        total = np.zeros(env.agents)
        for a in plans:
            _, r, _, _ = env.step(a)
            total += r
        results.append((env.hashes(), total, env.obs.copy()))
    assert results[0][0] == results[1][0]
    np.testing.assert_array_equal(results[0][1], results[1][1])
    np.testing.assert_array_equal(results[0][2], results[1][2])


def test_async_step_matches_sync_step():
    a, b = VecArena("duel", 8, seed=1), VecArena("duel", 8, seed=1)
    rng = np.random.default_rng(1)
    for _ in range(200):
        act = random_actions(rng, a.agents)
        a.step(act)
        b.step_async(act)
        b.step_wait()
    assert a.hashes() == b.hashes()
    np.testing.assert_array_equal(a.obs, b.obs)


def test_observations_stay_in_bounds():
    env = VecArena("ffa", 16, seed=5)
    env.use_bots(np.arange(env.agents))
    for _ in range(400):
        obs, *_ = env.step()
        assert np.isfinite(obs).all()
        assert np.abs(obs).max() <= 4.0


def play(env, decisions):
    wins, rounds, total = np.zeros(env.players), 0, np.zeros(env.agents)
    for _ in range(decisions):
        _, r, _, info = env.step()
        total += r
        for i in np.flatnonzero(info[:, 0]):
            rounds += 1
            if info[i, 1] >= 0:
                wins[info[i, 1]] += 1
    return wins, rounds, total


def test_bot_beats_an_idle_tank():
    env = VecArena("duel", 64, seed=2)
    env.control[0::2] = CONTROL_BOT
    env.control[1::2] = CONTROL_IDLE
    wins, rounds, total = play(env, 3000)
    assert rounds >= 64
    assert wins[0] / rounds > 0.9, (wins, rounds)
    assert total.sum() == pytest.approx(0.0)


def test_bot_mirror_match_is_even_on_symmetric_maps():
    env = VecArena("duel", 128, seed=4, symmetric=True)
    env.use_bots(np.arange(env.agents))
    wins, rounds, _ = play(env, 4000)
    assert rounds > 300
    share = wins[0] / max(1, wins.sum())
    assert 0.4 < share < 0.6, (wins, rounds)


def test_gymnasium_api():
    gym = pytest.importorskip("gymnasium")
    from gymnasium.utils.env_checker import check_env

    from rico_arena.gym_env import ArenaEnv

    env = ArenaEnv("duel", render_mode="ansi")
    check_env(env, skip_render_check=False)
    obs, info = env.reset(seed=7)
    assert obs.shape == (OBS_DIM,) and info["seat"] in (0, 1)
    assert isinstance(env.render(), str)
    steps, done = 0, False
    while not done and steps < 5000:
        obs, r, done, trunc, info = env.step(env.action_space.sample())
        steps += 1
    assert done and "outcome" in info
    assert gym.spaces.Box(-4, 4, (OBS_DIM,)).contains(obs)


@pytest.mark.parametrize("mode,bots", [("duel", ()), ("ffa", (3,)), ("teams", ())])
def test_pettingzoo_parallel_api(mode, bots):
    pytest.importorskip("pettingzoo")
    from pettingzoo.test import parallel_api_test

    from rico_arena.pz_env import ArenaParallelEnv

    env = ArenaParallelEnv(mode, bots=bots)
    parallel_api_test(env, num_cycles=3000)


def test_sides_name_the_outcome_codes():
    assert list(VecArena("duel", 1).sides) == [0, 1]
    assert list(VecArena("ffa", 1).sides) == [0, 1, 2, 3]
    assert list(VecArena("teams", 1).sides) == [0, 1, 0, 1]


def test_invalid_arguments_raise_value_error():
    with pytest.raises(ValueError):
        VecArena("deathmatch", 1, players=5)
    with pytest.raises(ValueError):
        VecArena("deathmatch", 1, players=1)
    env = VecArena("duel", 2)
    fortran = np.asfortranarray(np.zeros((env.agents, OBS_DIM), np.float32))
    with pytest.raises(ValueError, match="C-contiguous"):
        env.env.observe(fortran)
    with pytest.raises(ValueError, match="C-contiguous"):
        env.env.step(env.actions, env.control, fortran, env.rewards, env.dones, env.info)


def test_async_worker_stops_on_close_and_on_drop():
    import gc
    import threading

    env = VecArena("duel", 4, seed=1)
    env.step_async()
    worker = env._worker
    env.close()
    assert not worker.is_alive()
    with pytest.raises(RuntimeError):
        env.step_async()

    env = VecArena("duel", 4, seed=1)
    env.step_async()
    env.step_wait()
    worker = env._worker
    del env
    gc.collect()
    worker.join(timeout=5)
    assert not worker.is_alive()
    assert all(t is not worker for t in threading.enumerate())


def test_gym_reset_rejects_a_bad_seat():
    pytest.importorskip("gymnasium")
    from rico_arena.gym_env import ArenaEnv

    env = ArenaEnv("duel")
    with pytest.raises(ValueError):
        env.reset(options={"seat": 2})


@pytest.mark.parametrize("mode", ["duel", "teams"])
def test_ppo_runs_on_cpu(tmp_path, mode):
    pytest.importorskip("torch")
    from rico_arena.train import ppo

    args = ppo.parser().parse_args(
        ["--run", str(tmp_path), "--mode", mode, "--device", "cpu", "--no-compile",
         "--envs", "8", "--horizon", "8", "--iters", "2", "--hidden", "64", "--layers", "1",
         "--pool-size", "0", "--pool-every", "1", "--eval-every", "0", "--print-every", "100"]
    )
    summary = ppo.train(args)
    assert summary["iterations"] == 2 and summary["samples"] > 0
    with pytest.raises(ValueError):
        ppo.train(ppo.parser().parse_args(["--run", str(tmp_path), "--device", "cpu"]))


def test_teams_evaluation_runs():
    torch = pytest.importorskip("torch")
    from rico_arena.train.evaluate import play_vs_bot
    from rico_arena.train.policy import Policy

    # Scores compare the outcome with the learner seat's side (test_sides_... covers sides).
    policy = Policy(hidden=32, layers=1)
    r = play_vs_bot(policy, torch.device("cpu"), "teams", rounds=64, envs=16, seed=3)
    assert r["rounds"] >= 64
    assert abs(r["win"] + r["draw"] + r["loss"] - 1.0) < 1e-3


def test_weapons_switch_on_crates():
    env = VecArena("duel", 4, seed=9, weapons=True)
    assert env.env.weapons
    env.reset()
    # Crates appear within the first 16 s of play (R-CRATE-002): the crate section fills.
    _, offset, slots, width = [s for s in ra.obs_layout() if s[0] == "crates"][0]
    seen = False
    for _ in range(600):
        env.step()
        seen |= bool(env.obs[:, offset].any())
    assert seen
