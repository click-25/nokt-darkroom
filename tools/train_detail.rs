#![forbid(unsafe_code)]
// Offline training only. rustc -O tools/train_detail.rs && ./train_detail
// Predict how far to move from the edge-aware estimate toward the patch mean.
struct Samples(u64);
impl Samples {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as f64 / 4294967296.
    }
    fn noise(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.
    }
    fn patch(&mut self) -> ([f64; 4], f64, f64, f64) {
        let angle = self.unit() * std::f64::consts::TAU;
        let offset = self.unit() * 4. - 2.;
        let amplitude = self.unit() * 7.;
        let kind = (self.unit() * 5.) as i32;
        let sigma = 0.08 + self.unit() * 0.55;
        let signal = |d: f64| {
            amplitude
                * match kind {
                    0 => {
                        if d > offset {
                            1.
                        } else {
                            0.
                        }
                    }
                    1 => (d * 2. + offset).sin() * 0.45,
                    2 => d * 0.15,
                    _ => 0.,
                }
        };
        let center = signal(0.) + sigma * self.noise();
        let (mut sum, mut sq, mut weighted, mut mass) = (0., 0., 0., 1.);
        let (mut old, mut norm) = (0., 1.);
        for y in -2..=2 {
            for x in -2..=2 {
                if x == 0 && y == 0 {
                    continue;
                }
                let d = angle.cos() * x as f64 + angle.sin() * y as f64;
                let delta = signal(d) + sigma * self.noise() - center;
                let w = (-0.45 * ((x * x + y * y) as f64)).exp2() / (1. + delta * delta);
                old += w * delta;
                norm += w;
                let w = w * (1. + delta * delta) / (1. + 4. * delta * delta);
                sum += delta;
                sq += delta * delta;
                weighted += w * delta;
                mass += w;
            }
        }
        let mean = sum / 25.;
        let base = weighted / mass;
        (
            [
                mean.abs().min(4.),
                (sq / 25.).sqrt().min(4.),
                base.abs(),
                1.,
            ],
            mean - base,
            center + base - signal(0.),
            center + old / norm - signal(0.),
        )
    }
}
fn main() {
    let mut rng = Samples(489);
    let mut w: [f64; 21] = std::array::from_fn(|_| rng.unit() - 0.5);
    let mut m = [0.; 21];
    let mut v = [0.; 21];
    let mut loss = [0.; 2];
    for step in 0..5100 {
        let mut grad = [0.; 21];
        for _ in 0..256 {
            let (x, delta, err, baseline) = rng.patch();
            let h: [f64; 4] =
                std::array::from_fn(|i| (0..4).map(|j| x[j] * w[i * 4 + j]).sum::<f64>().max(0.));
            let z = w[20] + (0..4).map(|i| h[i] * w[16 + i]).sum::<f64>();
            let p = 1. / (1. + (-z).exp());
            let residual = err + p * delta;
            if step >= 5000 {
                loss[0] += baseline * baseline;
                loss[1] += residual * residual;
                continue;
            }
            let g = residual * delta * p * (1. - p);
            grad[20] += g;
            for i in 0..4 {
                grad[16 + i] += g * h[i];
                if h[i] > 0. {
                    for j in 0..4 {
                        grad[4 * i + j] += g * w[16 + i] * x[j];
                    }
                }
            }
        }
        if step >= 5000 {
            continue;
        }
        for i in 0..21 {
            m[i] = 0.9 * m[i] + 0.1 * grad[i];
            v[i] = 0.999 * v[i] + 0.001 * grad[i] * grad[i];
            w[i] -= 0.008 * m[i] / (v[i].sqrt() + 1e-8);
        }
    }
    println!("Held-out normalized MSE {:?}", loss.map(|x| x / 25600.));
    for row in w.chunks(4) {
        println!("{row:.7?}");
    }
}
