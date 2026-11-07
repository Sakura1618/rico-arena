// Throwaway binding: batches the kernel spike so PyTorch can drive it.
// Observations and rewards are written straight into NumPy buffers owned by Python.
#![allow(dead_code)]

include!("../../kernel-fixed-point/sim.rs");

use numpy::{PyReadonlyArray2, PyReadwriteArray1, PyReadwriteArray2};
use pyo3::prelude::*;
use rayon::prelude::*;

const PLAYERS: usize = 2;
const TICKS_PER_STEP: usize = 2;

impl World {
    fn apply(&mut self, i: usize, mv: i32, tn: i32, fire: bool) {
        self.tanks[i].mv = mv;
        self.tanks[i].tn = tn;
        self.tanks[i].fire = fire;
    }
}

#[pyclass]
struct VecEnv {
    envs: Vec<World>,
}

#[pymethods]
impl VecEnv {
    #[new]
    fn new(num_envs: usize, seed: u64) -> Self {
        let trig = make_trig();
        VecEnv { envs: (0..num_envs).map(|i| World::new(seed + i as u64 + 1, PLAYERS, trig)).collect() }
    }

    #[getter]
    fn obs_size(&self) -> usize {
        OBS
    }

    // actions: [envs * players, 3] of int32 (move, turn, fire), in kernel units.
    // obs: [envs * players, OBS] float32, reward and done: [envs * players] float32.
    fn step(
        &mut self,
        py: Python<'_>,
        actions: PyReadonlyArray2<'_, i32>,
        mut obs: PyReadwriteArray2<'_, f32>,
        mut reward: PyReadwriteArray1<'_, f32>,
        mut done: PyReadwriteArray1<'_, f32>,
    ) -> PyResult<()> {
        let acts = actions.as_slice()?;
        let o = obs.as_slice_mut()?;
        let r = reward.as_slice_mut()?;
        let d = done.as_slice_mut()?;
        let envs = &mut self.envs;
        py.detach(|| {
            envs.par_iter_mut()
                .zip(o.par_chunks_mut(PLAYERS * OBS))
                .zip(r.par_chunks_mut(PLAYERS))
                .zip(d.par_chunks_mut(PLAYERS))
                .zip(acts.par_chunks(PLAYERS * 3))
                .for_each(|((((w, ob), rw), dn), ac)| {
                    for i in 0..PLAYERS {
                        w.apply(i, ac[i * 3], ac[i * 3 + 1], ac[i * 3 + 2] != 0);
                    }
                    rw.fill(0.0);
                    dn.fill(0.0);
                    for _ in 0..TICKS_PER_STEP {
                        let before = [w.tanks[0].alive, w.tanks[1].alive];
                        let survivors = [before[0], before[1]];
                        if w.step() {
                            // Episode ended: the world has already reset, so score from the last alive flags.
                            let alive_after = survivors;
                            for i in 0..PLAYERS {
                                dn[i] = 1.0;
                                rw[i] = if alive_after[i] && !alive_after[1 - i] { 1.0 } else { 0.0 };
                            }
                            break;
                        }
                        let now = [w.tanks[0].alive, w.tanks[1].alive];
                        for i in 0..PLAYERS {
                            if before[i] && !now[i] {
                                rw[i] -= 1.0;
                                rw[1 - i] += 1.0;
                            }
                        }
                    }
                    for i in 0..PLAYERS {
                        w.observe(i, &mut ob[i * OBS..(i + 1) * OBS]);
                    }
                });
        });
        Ok(())
    }
}

#[pymodule]
fn rl_spike(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<VecEnv>()?;
    Ok(())
}
