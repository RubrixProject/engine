//! Quantise once per changed field. A delta carries absolute values, so it remains
//! valid even when newer receipts crossed it in flight.
use game_interface::description::{Column, Kind, Role};
use glam::{Vec2, Vec3};
use network::{Action, take};
use runtime::Input;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

pub fn number(out: &mut Vec<u8>, mut n: u64) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}
fn yaw(v: f32) -> i16 {
    let wrapped = if (-PI..=PI).contains(&v) { v } else { (v + PI).rem_euclid(TAU) - PI };
    (wrapped * 10000.).round() as i16
}
pub fn action(input: Input) -> Action {
    let [x, y, a, b] = input.axes;
    Action {
        buttons: input.buttons as u16 & 511,
        right: (x.clamp(-1., 1.) * 127.).round() as i8,
        forward: (y.clamp(-1., 1.) * 127.).round() as i8,
        yaw: yaw(a),
        pitch: (b.clamp(-FRAC_PI_2, FRAC_PI_2) * 10000.).round() as i16,
    }
}
pub fn input(player: u32, a: Action) -> Input {
    let walk = Vec2::new(a.right as f32, a.forward as f32).clamp_length_max(127.) / 127.;
    Input {
        player,
        buttons: u32::from(a.buttons),
        axes: [walk.x, walk.y, a.yaw as f32 / 10000., (a.pitch as f32 / 10000.).clamp(-FRAC_PI_2, FRAC_PI_2)],
    }
}
pub fn width(c: &Column) -> usize {
    match c.role {
        Some(Role::Position) => 9,
        Some(Role::Velocity | Role::Walk | Role::Spin) => 6,
        Some(Role::Rotation) => c.size as usize / 2,
        _ => c.size as usize,
    }
}
pub fn encode(c: &Column, src: &[u8], dst: &mut [u8]) {
    let narrow = |chunks: &mut [u8], scale: f32| {
        for (f, d) in src.as_chunks::<4>().0.iter().zip(chunks.as_chunks_mut::<2>().0) {
            d.copy_from_slice(
                &((bytemuck::pod_read_unaligned::<f32>(f) * scale).round().clamp(-32767., 32767.) as i16).to_le_bytes(),
            );
        }
    };
    match c.role {
        Some(Role::Position) => {
            let v: Vec3 = bytemuck::pod_read_unaligned(src);
            for (f, d) in v.to_array().into_iter().zip(dst.as_chunks_mut::<3>().0) {
                d.copy_from_slice(&((f * 512.).round() as i32).clamp(-8388608, 8388607).to_le_bytes()[..3]);
            }
        }
        Some(Role::Velocity | Role::Walk | Role::Spin) => narrow(dst, 64.),
        Some(Role::Rotation) if c.kind == Kind::F32 => {
            dst.copy_from_slice(&yaw(bytemuck::pod_read_unaligned(src)).to_le_bytes())
        }
        Some(Role::Rotation) => narrow(dst, 32767.),
        _ => dst.copy_from_slice(src),
    }
}
pub fn decode(c: &Column, src: &mut &[u8], dst: &mut [u8]) -> Option<()> {
    match c.role {
        Some(Role::Position) => {
            for d in dst.as_chunks_mut::<4>().0 {
                let [a, b, c] = take(src)?;
                let steps = i32::from_le_bytes([0, a, b, c]) >> 8;
                d.copy_from_slice(&(steps as f32 / 512.).to_le_bytes());
            }
        }
        Some(Role::Rotation | Role::Velocity | Role::Walk | Role::Spin) => {
            let scale = if c.kind == Kind::Quat {
                32767.
            } else if c.kind == Kind::F32 {
                10000.
            } else {
                64.
            };
            for d in dst.as_chunks_mut::<4>().0 {
                let n = i16::from_le_bytes(take(src)?);
                d.copy_from_slice(&(n as f32 / scale).to_le_bytes());
            }
        }
        _ => {
            let (value, more) = src.split_at_checked(dst.len())?;
            dst.copy_from_slice(value);
            *src = more;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn positions_cover_the_controller_range_in_both_directions() {
        let c =
            Column { name: "place".into(), number: 1, kind: Kind::Vec3, size: 12, role: Some(Role::Position), of: 0 };
        let mut packed = [0; 9];
        let mut restored = Vec3::ZERO;
        let original = Vec3::new(-physics::FAR, 1.001, physics::FAR);
        encode(&c, bytemuck::bytes_of(&original), &mut packed);
        assert!(decode(&c, &mut &packed[..8], bytemuck::bytes_of_mut(&mut restored)).is_none());
        assert!(decode(&c, &mut &packed[..], bytemuck::bytes_of_mut(&mut restored)).is_some());
        assert!((original - restored).abs().max_element() <= 1. / 1024.);
    }
}
