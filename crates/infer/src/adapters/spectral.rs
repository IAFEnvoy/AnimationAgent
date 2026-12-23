use super::*;
use rustfft::{FftPlanner, num_complex::Complex32 as C};
// Both networks operate on one-sided spectra. MDX tiles overlap by 16 frames;
// only synthesize their interior. GTCRN instead carries state between frames.
pub(super) fn process(s: &mut Session, x: &[f32], mdx: bool) -> Result<Vec<f32>> {
    let (n, hop, f, t, ch, pad) = if mdx {
        (7680usize, 1024, 3072, 256, 2, 8)
    } else {
        (512, 256, 257, 1, 1, 0)
    };
    let mut planner = FftPlanner::new();
    let fft = planner.plan_fft_forward(n);
    let inv = planner.plan_fft_inverse(n);
    let win: Vec<_> = (0..n)
        .map(|i| {
            let z = (std::f32::consts::PI * i as f32 / n as f32).sin();
            if mdx { z * z } else { z }
        })
        .collect();
    let len = x.len() / ch;
    let frames = len.div_ceil(hop) + 1;
    let stride = t - 2 * pad;
    let mut buf = vec![C::default(); n];
    let mut y = vec![0.; x.len()];
    let mut weights = vec![0.; len];
    let mut conv = vec![0f32; 2 * 16 * 16 * 33];
    let mut tra = vec![0f32; 96];
    let mut inter = vec![0f32; 2 * 33 * 16];
    let index = |c: usize, k: usize, j: usize, im: usize| {
        if mdx {
            ((c * 2 + im) * f + k) * t + j
        } else {
            k * 2 + im
        }
    };
    for base in (0..frames).step_by(stride) {
        let mut input = vec![0f32; ch * 2 * f * t];
        let pos = |j: usize, i: usize| ((base + j) * hop + i).wrapping_sub(pad * hop + n / 2);
        for c in 0..ch {
            for j in 0..t {
                for i in 0..n {
                    let u = pos(j, i);
                    buf[i] = C::new(if u < len { x[u * ch + c] * win[i] } else { 0. }, 0.);
                }
                fft.process(&mut buf);
                for k in (if mdx { 3 } else { 0 })..f {
                    input[index(c, k, j, 0)] = buf[k].re;
                    input[index(c, k, j, 1)] = buf[k].im;
                }
            }
        }
        let out = if mdx {
            s.run(ort::inputs![Tensor::from_array(([1, 4, f, t], input))?])?
        } else {
            let out = s.run(ort::inputs![
                Tensor::from_array(([1, f, 1, 2], input))?,
                Tensor::from_array(([2, 1, 16, 16, 33], conv))?,
                Tensor::from_array(([2, 3, 1, 1, 16], tra))?,
                Tensor::from_array(([2, 1, 33, 16], inter))?
            ])?;
            conv = out[1].try_extract_tensor::<f32>()?.1.to_vec();
            tra = out[2].try_extract_tensor::<f32>()?.1.to_vec();
            inter = out[3].try_extract_tensor::<f32>()?.1.to_vec();
            out
        };
        let p = out[0].try_extract_tensor::<f32>()?.1;
        ensure!(p.len() == ch * 2 * f * t, "频谱尺寸错误");
        for c in 0..ch {
            for j in pad..pad + stride.min(frames - base) {
                buf.fill(C::default());
                for k in 0..f {
                    buf[k] = C::new(p[index(c, k, j, 0)], p[index(c, k, j, 1)]);
                    if k > 0 && k < n / 2 {
                        buf[n - k] = buf[k].conj()
                    }
                }
                inv.process(&mut buf);
                for i in 0..n {
                    let u = pos(j, i);
                    if u < len {
                        y[u * ch + c] += buf[i].re * win[i] / n as f32;
                        if c == 0 {
                            weights[u] += win[i] * win[i]
                        }
                    }
                }
            }
        }
    }
    for (i, v) in y.iter_mut().enumerate() {
        *v *= if mdx { 1.009 } else { 1. } / weights[i / ch].max(1e-6);
    }
    Ok(y)
}
