//! Bounded, stateless postfix programs for per-track transform deltas.
use super::*;
use crate::timeline::n;
use manifest::Param;

#[derive(Clone, Copy)]
enum Op {
    Literal(f32),
    Param(usize),
    Time,
    Seconds,
    Progress,
    Phase,
    Sin,
    Cos,
    Abs,
    Exp,
    Neg,
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Min,
    Max,
}
pub struct Output {
    field: String,
    ops: Vec<Op>,
}
impl Output {
    pub fn parse(field: &str, expr: &str, params: &[Param]) -> Result<Self> {
        ensure!(
            matches!(
                field,
                "x" | "y" | "rotation" | "scaleX" | "scaleY" | "alpha"
            ),
            "无效变换通道 {field}"
        );
        let mut ops = vec![];
        let mut depth = 0;
        for token in expr.split_whitespace() {
            use Op::*;
            let op = match token {
                "ms" => Time,
                "seconds" => Seconds,
                "progress" => Progress,
                "phase" => Phase,
                "sin" => Sin,
                "cos" => Cos,
                "abs" => Abs,
                "exp" => Exp,
                "neg" => Neg,
                "+" => Add,
                "-" => Sub,
                "*" => Mul,
                "/" => Div,
                "eq" => Eq,
                "min" => Min,
                "max" => Max,
                t => {
                    if let Ok(v) = t.parse::<f32>() {
                        ensure!(v.is_finite(), "无效常数");
                        Literal(v)
                    } else {
                        Param(
                            params
                                .iter()
                                .find(|f| f.key == t)
                                .with_context(|| format!("未知参数 {t}"))?
                                .slot,
                        )
                    }
                }
            };
            let count = match op {
                Sin | Cos | Abs | Exp | Neg => 1,
                Add | Sub | Mul | Div | Eq | Min | Max => 2,
                _ => 0,
            };
            ensure!(depth >= count && ops.len() < 96, "变换表达式无效或过长");
            depth = depth + 1 - count;
            ensure!(depth <= 32, "变换栈过深");
            ops.push(op)
        }
        ensure!(depth == 1, "变换表达式缺少结果");
        Ok(Self {
            field: field.into(),
            ops,
        })
    }
    pub fn field(&self) -> &str {
        &self.field
    }
    fn eval(&self, values: &[f32], ms: f32, u: f32, phase: f32) -> Option<f32> {
        let mut stack = [0f32; 32];
        let mut i = 0usize;
        for &op in &self.ops {
            use Op::*;
            let value = match op {
                Literal(v) => v,
                Param(slot) => values[slot],
                Time => ms,
                Seconds => ms * 0.001,
                Progress => u,
                Phase => phase,
                Sin | Cos | Abs | Exp | Neg => {
                    i -= 1;
                    let a = stack[i];
                    match op {
                        Sin => a.sin(),
                        Cos => a.cos(),
                        Abs => a.abs(),
                        Exp => a.exp(),
                        _ => -a,
                    }
                }
                _ => {
                    i -= 2;
                    let (a, b) = (stack[i], stack[i + 1]);
                    match op {
                        Add => a + b,
                        Sub => a - b,
                        Mul => a * b,
                        Div => a / b,
                        Eq => (a == b) as u8 as f32,
                        Min => a.min(b),
                        Max => a.max(b),
                        _ => unreachable!(),
                    }
                }
            };
            if !value.is_finite() {
                return None;
            }
            stack[i] = value;
            i += 1;
        }
        Some(stack[0])
    }
}
impl Plugin {
    pub fn apply_transform(&self, o: &mut V, q: &V, ms: f32, u: f32) -> f32 {
        let mut values = [0.; 16];
        let legacy = q["type"] != PLUGIN;
        let params = if legacy { q } else { &q["values"] };
        let mut speed = 1.;
        for f in &self.fields {
            values[f.slot] = f.value(params, legacy);
            if f.key == "speed" {
                speed = values[f.slot]
            }
        }
        let mut opacity = 1.;
        for out in &self.outputs {
            let Some(value) = out.eval(&values, ms, u, ms * 0.006283185 * speed) else {
                continue;
            };
            let k = out.field();
            if k == "alpha" {
                opacity = value.clamp(0., 1.);
                continue;
            }
            let result = match k {
                "scaleX" | "scaleY" => n(o, k, 1.) * value,
                _ => n(o, k, 0.) + value,
            };
            if result.is_finite() {
                o[k] = json!(result)
            }
        }
        opacity
    }
}
