//! CPU adapter for edgetools/rife's rife49.onnx, installed as model.onnx.
use super::*;
use std::io::Read;

const MAX_PIXELS: usize = 1920 * 1080;

struct Frame {
    width: usize,
    height: usize,
    stride: usize,
    rows: usize,
    timestep: f32,
}

impl Frame {
    fn parse(header: [u8; 12], len: u64) -> Result<Self> {
        let width = u32::from_le_bytes(header[..4].try_into()?) as usize;
        let height = u32::from_le_bytes(header[4..8].try_into()?) as usize;
        let timestep = f32::from_le_bytes(header[8..].try_into()?);
        ensure!(
            width > 0 && height > 0 && width <= MAX_PIXELS / height,
            "RIFE 帧尺寸无效或超过 1080p 总像素"
        );
        ensure!(
            (0.0..=1.0).contains(&timestep),
            "RIFE timestep 必须在 0 到 1 之间"
        );
        ensure!(
            len == (12 + width * height * 6) as u64,
            "RIFE 输入须为帧头和两张 RGB24 帧"
        );
        let stride = width.next_multiple_of(32);
        let rows = height.next_multiple_of(32);
        // A one-pixel-wide strip can otherwise expand to 32 times the pixel budget.
        ensure!(stride * rows <= 2 * MAX_PIXELS, "RIFE 补齐后尺寸过大");
        Ok(Self {
            width,
            height,
            stride,
            rows,
            timestep,
        })
    }

    fn planar(&self, rgb: &[u8]) -> Vec<f32> {
        let plane = self.stride * self.rows;
        let mut data = vec![0.; 3 * plane];
        for y in 0..self.rows {
            let row = y.min(self.height - 1) * self.width;
            for x in 0..self.stride {
                let src = 3 * (row + x.min(self.width - 1));
                for c in 0..3 {
                    data[c * plane + y * self.stride + x] = rgb[src + c] as f32 / 255.;
                }
            }
        }
        data
    }

    fn crop(&self, data: &[f32]) -> Result<Vec<u8>> {
        let plane = self.stride * self.rows;
        ensure!(
            data.len() == plane * 3 && data.iter().all(|v| v.is_finite()),
            "RIFE 输出数据无效"
        );
        let mut rgb = Vec::with_capacity(self.width * self.height * 3);
        for y in 0..self.height {
            for x in 0..self.width {
                for c in 0..3 {
                    let v = data[c * plane + y * self.stride + x];
                    rgb.push((v.clamp(0., 1.) * 255.).round() as u8);
                }
            }
        }
        Ok(rgb)
    }
}

pub(super) fn run(session: &mut Session, input: &Path, output: &str) -> Result<()> {
    let mut file = fs::File::open(input)?;
    let mut header = [0; 12];
    file.read_exact(&mut header).context("RIFE 帧头不完整")?;
    let f = Frame::parse(header, file.metadata()?.len())?;
    let shape = [1, 3, f.rows, f.stride];
    let mut rgb = vec![0; f.width * f.height * 3];
    file.read_exact(&mut rgb)?;
    let img0 = Tensor::from_array((shape, f.planar(&rgb)))?;
    file.read_exact(&mut rgb)?;
    let img1 = Tensor::from_array((shape, f.planar(&rgb)))?;
    let timestep = Tensor::from_array(([1usize], vec![f.timestep]))?;
    let outputs =
        session.run(ort::inputs!["img0" => img0, "img1" => img1, "timestep" => timestep])?;
    let (dims, data) = outputs
        .get("output")
        .context("RIFE 缺少 output")?
        .try_extract_tensor::<f32>()?;
    ensure!(
        **dims == shape.map(|v| v as i64),
        "RIFE 输出形状无效: {dims:?}"
    );
    fs::write(output, f.crop(data)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn header(w: u32, h: u32, t: f32) -> [u8; 12] {
        [w.to_le_bytes(), h.to_le_bytes(), t.to_le_bytes()]
            .concat()
            .try_into()
            .unwrap()
    }
    #[test]
    fn validates_header_and_exact_payload() {
        let len = (12 + 6 * MAX_PIXELS) as u64;
        let f = Frame::parse(header(1920, 1080, 0.25), len).unwrap();
        assert_eq!((f.stride, f.rows, f.timestep), (1920, 1088, 0.25));
        for t in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            assert!(Frame::parse(header(1920, 1080, t), len).is_err());
        }
        for n in [len - 1, len + 1] {
            assert!(Frame::parse(header(1920, 1080, 0.5), n).is_err());
        }
        for (w, h) in [
            (0, 1),
            (1, 0),
            (u32::MAX, u32::MAX),
            (1920, 1081),
            (1, MAX_PIXELS as u32),
        ] {
            assert!(
                Frame::parse(
                    header(w, h, 0.5),
                    12u64.saturating_add((w as u64 * h as u64).saturating_mul(6))
                )
                .is_err()
            );
        }
    }
    #[test]
    fn replicated_edges_and_rgb_round_trip() {
        let f = Frame::parse(header(2, 2, 0.5), 36).unwrap();
        let rgb = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 255];
        let mut data = f.planar(&rgb);
        assert_eq!(data[31], 3. / 255.);
        assert_eq!(data[1024 + 31 * 32], 7. / 255.);
        assert_eq!(data[3071], 1.);
        assert_eq!(f.crop(&data).unwrap(), rgb);
        data[0] = f32::NAN;
        assert!(f.crop(&data).is_err());
    }
}
