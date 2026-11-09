//! `rico_arena._native`: the batched environment for Python.
//!
//! The caller owns every buffer (NumPy arrays, possibly views of pinned PyTorch tensors);
//! `step` fills them in place with the GIL released, so nothing is copied or allocated per
//! step. Buffers must be C-contiguous with the documented element type and size; their
//! shape is free (flat or `[agents, ...]`).

use arena_ai::obs::{self, LAYOUT, OBS_DIM};
use arena_batch::{BatchEnv as Inner, Reward, ACTION_DIM, INFO_DIM};
use arena_core::world::{Phase, MAX_TANKS};
use arena_core::{Config, KERNEL_VERSION, RULES_HASH};
use numpy::{PyReadonlyArrayDyn, PyReadwriteArrayDyn, PyUntypedArrayMethods};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

fn config(mode: &str, players: Option<u8>, symmetric: bool, weapons: bool) -> PyResult<Config> {
    let c = match mode {
        "duel" => Config::duel(symmetric),
        "ffa" => Config::free_for_all(symmetric),
        "teams" => Config::teams(symmetric),
        "deathmatch" => Config::deathmatch(players.unwrap_or(4), symmetric),
        _ => {
            return Err(PyValueError::new_err(format!(
                "unknown mode {mode:?}: use duel, ffa, teams or deathmatch"
            )))
        }
    }
    .with_weapons(weapons);
    if let Some(p) = players {
        if p != c.players {
            return Err(PyValueError::new_err(format!(
                "mode {mode} plays with {} seats, not {p}",
                c.players
            )));
        }
    }
    if !c.is_valid() {
        return Err(PyValueError::new_err(format!(
            "mode {mode} cannot play with {} seats",
            c.players
        )));
    }
    Ok(c)
}

fn check_len(name: &str, got: usize, want: usize) -> PyResult<()> {
    if got == want {
        Ok(())
    } else {
        Err(PyValueError::new_err(format!(
            "{name} has {got} elements, expected {want}"
        )))
    }
}

/// The buffer as a flat slice. `as_slice` alone also accepts Fortran-ordered arrays, whose
/// flat order is not the documented `[agents, ...]` layout, so C order is checked first.
fn contiguous<T>(name: &str, c_order: bool, r: Result<T, numpy::AsSliceError>) -> PyResult<T> {
    match r {
        Ok(s) if c_order => Ok(s),
        _ => Err(PyValueError::new_err(format!(
            "{name} must be C-contiguous"
        ))),
    }
}

/// Many worlds of one mode, stepped in parallel; one step is one AI decision (2 ticks).
#[pyclass(name = "BatchEnv", module = "rico_arena._native")]
struct BatchEnv {
    inner: Inner,
    mode: String,
}

#[pymethods]
impl BatchEnv {
    #[new]
    #[pyo3(signature = (mode, num_envs, seed=0, symmetric=false, players=None, threads=0, weapons=false))]
    fn new(
        mode: &str,
        num_envs: usize,
        seed: u64,
        symmetric: bool,
        players: Option<u8>,
        threads: usize,
        weapons: bool,
    ) -> PyResult<Self> {
        if num_envs == 0 {
            return Err(PyValueError::new_err("num_envs must be positive"));
        }
        let c = config(mode, players, symmetric, weapons)?;
        Ok(BatchEnv {
            inner: Inner::new(c, num_envs, seed, threads),
            mode: mode.to_string(),
        })
    }

    #[getter]
    fn mode(&self) -> &str {
        &self.mode
    }
    #[getter]
    fn num_envs(&self) -> usize {
        self.inner.num_envs()
    }
    #[getter]
    fn players(&self) -> usize {
        self.inner.players()
    }
    #[getter]
    fn agents(&self) -> usize {
        self.inner.agents()
    }
    #[getter]
    fn symmetric(&self) -> bool {
        self.inner.config().symmetric
    }
    /// Crates and weapons are on (R-CRATE-001).
    #[getter]
    fn weapons(&self) -> bool {
        self.inner.config().weapons
    }
    #[getter]
    fn threads(&self) -> usize {
        self.inner.threads()
    }
    /// Side of each seat: outcome codes name a side (the seat, or the team in teams mode).
    #[getter]
    fn sides(&self) -> Vec<i64> {
        // Vec<u8> would convert to `bytes`; a list of ints is what callers index with.
        let n = self.inner.players();
        let tanks = &self.inner.world(0).tanks()[..n];
        tanks.iter().map(|t| i64::from(t.side)).collect()
    }

    /// Reward weights; see `rico_arena.REWARDS` for the named presets.
    #[pyo3(signature = (win, loss, draw, enemy_down=0.0, ally_down=0.0, self_down=0.0))]
    fn set_reward(
        &mut self,
        win: f32,
        loss: f32,
        draw: f32,
        enemy_down: f32,
        ally_down: f32,
        self_down: f32,
    ) {
        self.inner.set_reward(Reward {
            win,
            loss,
            draw,
            enemy_down,
            ally_down,
            self_down,
        });
    }

    /// Whether a finished round starts the next one of its match right away (default).
    fn set_auto_reset(&mut self, on: bool) {
        self.inner.set_auto_reset(on);
    }

    fn is_over(&self, index: usize) -> PyResult<bool> {
        self.index(index)?;
        Ok(self.inner.is_over(index))
    }

    /// Restarts env `index` at round 0 of the match seeded with `seed`.
    fn reset_env(&mut self, index: usize, seed: u64) -> PyResult<()> {
        self.index(index)?;
        self.inner.reset_slot(index, seed);
        Ok(())
    }

    /// Writes every seat's current observation into `obs` (float32, agents * OBS_DIM).
    fn observe(&mut self, py: Python<'_>, mut obs: PyReadwriteArrayDyn<'_, f32>) -> PyResult<()> {
        let c_order = obs.is_c_contiguous();
        let o = contiguous("obs", c_order, obs.as_slice_mut())?;
        check_len("obs", o.len(), self.inner.agents() * OBS_DIM)?;
        let inner = &mut self.inner;
        py.detach(|| inner.observe(o));
        Ok(())
    }

    /// One decision for every env. `actions` int16 agents * 3 (move, turn in -1024..1024,
    /// fire 0/1); `control` uint8 agents (0 external, 1 built-in bot, 2 idle); outputs
    /// `obs` float32 agents * OBS_DIM, `rewards` and `dones` float32 agents, `info` int32
    /// envs * 4 (finished, outcome code, decisions in the round, round index).
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        py: Python<'_>,
        actions: PyReadonlyArrayDyn<'_, i16>,
        control: PyReadonlyArrayDyn<'_, u8>,
        mut obs: PyReadwriteArrayDyn<'_, f32>,
        mut rewards: PyReadwriteArrayDyn<'_, f32>,
        mut dones: PyReadwriteArrayDyn<'_, f32>,
        mut info: PyReadwriteArrayDyn<'_, i32>,
    ) -> PyResult<()> {
        let agents = self.inner.agents();
        let order = [
            obs.is_c_contiguous(),
            rewards.is_c_contiguous(),
            dones.is_c_contiguous(),
            info.is_c_contiguous(),
        ];
        let a = contiguous("actions", actions.is_c_contiguous(), actions.as_slice())?;
        let c = contiguous("control", control.is_c_contiguous(), control.as_slice())?;
        let o = contiguous("obs", order[0], obs.as_slice_mut())?;
        let r = contiguous("rewards", order[1], rewards.as_slice_mut())?;
        let d = contiguous("dones", order[2], dones.as_slice_mut())?;
        let i = contiguous("info", order[3], info.as_slice_mut())?;
        check_len("actions", a.len(), agents * ACTION_DIM)?;
        check_len("control", c.len(), agents)?;
        check_len("obs", o.len(), agents * OBS_DIM)?;
        check_len("rewards", r.len(), agents)?;
        check_len("dones", d.len(), agents)?;
        check_len("info", i.len(), self.inner.num_envs() * INFO_DIM)?;
        let inner = &mut self.inner;
        py.detach(|| inner.step(a, c, o, r, d, i));
        Ok(())
    }

    /// Kernel state hash of every env (R-TICK-003).
    fn hashes(&self) -> Vec<u64> {
        self.inner.hashes()
    }

    /// Totals since construction: play ticks, skipped countdown ticks, decisions, rounds.
    fn stats<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let s = self.inner.stats();
        let d = PyDict::new(py);
        d.set_item("play_ticks", s.play_ticks)?;
        d.set_item("countdown_ticks", s.countdown_ticks)?;
        d.set_item("decisions", s.decisions)?;
        d.set_item("rounds", s.rounds)?;
        Ok(d)
    }

    /// The full state of env `index` in kernel units, for rendering and debugging.
    fn snapshot<'py>(&self, py: Python<'py>, index: usize) -> PyResult<Bound<'py, PyDict>> {
        self.index(index)?;
        let w = self.inner.world(index);
        let map = w.map();
        let d = PyDict::new(py);
        d.set_item("tick", w.tick())?;
        d.set_item(
            "phase",
            match w.phase() {
                Phase::Countdown => "countdown",
                Phase::Playing => "playing",
                Phase::EndDelay => "end_delay",
                Phase::Overtime => "overtime",
                Phase::Over => "over",
            },
        )?;
        d.set_item("outcome", w.outcome().code())?;
        d.set_item("round", self.inner.round(index))?;
        d.set_item("hash", w.state_hash())?;
        let m = PyDict::new(py);
        m.set_item("cols", map.cols)?;
        m.set_item("rows", map.rows)?;
        m.set_item("active", map.active[..map.rows as usize].to_vec())?;
        m.set_item("hwall", map.hwall[..=map.rows as usize].to_vec())?;
        m.set_item("vwall", map.vwall[..map.rows as usize].to_vec())?;
        d.set_item("map", m)?;
        let tanks = PyList::empty(py);
        for t in w.tanks() {
            let e = PyDict::new(py);
            e.set_item("x", t.x)?;
            e.set_item("y", t.y)?;
            e.set_item("angle", t.angle)?;
            e.set_item("alive", t.alive)?;
            e.set_item("side", t.side)?;
            e.set_item("respawn", t.respawn)?;
            e.set_item("score", t.score)?;
            tanks.append(e)?;
        }
        d.set_item("tanks", tanks)?;
        let bullets = PyList::empty(py);
        for b in w.bullets() {
            let e = PyDict::new(py);
            e.set_item("x", b.x)?;
            e.set_item("y", b.y)?;
            e.set_item("vx", b.vx)?;
            e.set_item("vy", b.vy)?;
            e.set_item("life", b.life)?;
            e.set_item("owner", b.owner)?;
            e.set_item("armed", b.armed)?;
            bullets.append(e)?;
        }
        d.set_item("bullets", bullets)?;
        Ok(d)
    }
}

impl BatchEnv {
    fn index(&self, index: usize) -> PyResult<()> {
        if index < self.inner.num_envs() {
            Ok(())
        } else {
            Err(PyValueError::new_err(format!(
                "env index {index} out of range 0..{}",
                self.inner.num_envs()
            )))
        }
    }
}

/// The observation layout: (section, offset, slots, slot width) per section.
#[pyfunction]
fn obs_layout() -> Vec<(&'static str, usize, usize, usize)> {
    LAYOUT.to_vec()
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<BatchEnv>()?;
    m.add_function(wrap_pyfunction!(obs_layout, m)?)?;
    m.add("API_VERSION", arena_ai::API_VERSION)?;
    m.add("OBS_VERSION", obs::OBS_VERSION)?;
    m.add("OBS_DIM", OBS_DIM)?;
    m.add("BOT_VERSION", arena_ai::bot::BOT_VERSION)?;
    m.add("KERNEL_VERSION", KERNEL_VERSION)?;
    m.add("RULES_HASH", RULES_HASH)?;
    m.add("MAX_PLAYERS", MAX_TANKS)?;
    m.add("ACTION_DIM", ACTION_DIM)?;
    m.add("INFO_DIM", INFO_DIM)?;
    m.add("CONTROL_EXTERNAL", arena_batch::CONTROL_EXTERNAL)?;
    m.add("CONTROL_BOT", arena_batch::CONTROL_BOT)?;
    m.add("CONTROL_IDLE", arena_batch::CONTROL_IDLE)?;
    m.add("INPUT_LEVELS", arena_core::params::INPUT_LEVELS)?;
    m.add("DECISION_TICKS", arena_core::params::AI_DECISION_TICKS)?;
    m.add("CELL", arena_core::params::CELL)?;
    Ok(())
}
