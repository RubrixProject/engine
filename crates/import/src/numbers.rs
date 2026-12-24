//! Numbers in the buffers of a model, read one by one and never outside of their buffer.

use gltf::json::accessor::{ComponentType, Type};
use gltf::json::validation::Checked;

use crate::file::File;
use crate::{Error, error};

/// More of anything than this is a mistake or an attack.
const MAX_COUNT: u64 = 1 << 28;

/// What glTF calls an accessor: groups of up to four numbers.
pub(crate) struct Numbers<'a> {
    /// Begins with the first group. Without bytes everything is 0.
    bytes: Option<&'a [u8]>,
    stride: usize,
    count: usize,
    width: usize,
    kind: ComponentType,
    normalized: bool,
    /// Groups that are different from what `bytes` says, in order.
    exceptions: Vec<(u32, [f64; 4])>,
}

fn size(kind: ComponentType) -> usize {
    match kind {
        ComponentType::I8 | ComponentType::U8 => 1,
        ComponentType::I16 | ComponentType::U16 => 2,
        ComponentType::U32 | ComponentType::F32 => 4,
    }
}

/// `bytes` holds at least `width` numbers.
fn group(bytes: &[u8], width: usize, kind: ComponentType, normalized: bool) -> [f64; 4] {
    let mut numbers = [0.0; 4];
    for (number, b) in numbers.iter_mut().zip(bytes.chunks_exact(size(kind))).take(width) {
        let (value, most) = match kind {
            ComponentType::I8 => (f64::from(b[0] as i8), 127.0),
            ComponentType::U8 => (f64::from(b[0]), 255.0),
            ComponentType::I16 => (f64::from(i16::from_le_bytes([b[0], b[1]])), 32767.0),
            ComponentType::U16 => (f64::from(u16::from_le_bytes([b[0], b[1]])), 65535.0),
            ComponentType::U32 => (f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])), 4294967295.0),
            ComponentType::F32 => (f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])), 1.0),
        };
        *number = if normalized { (value / most).max(-1.0) } else { value };
    }
    numbers
}

impl<'a> File<'a> {
    /// Finds a group of numbers and checks that all of them exist. `widths` are the allowed sizes of a group.
    pub fn numbers(&self, n: usize, widths: &[usize]) -> Result<Numbers<'_>, Error> {
        let Some(accessor) = self.root.accessors.get(n) else {
            return error(format!("the model uses numbers {n} and has only {}", self.root.accessors.len()));
        };
        let (Checked::Valid(kind), Checked::Valid(shape)) = (accessor.component_type, accessor.type_) else {
            return error(format!("numbers {n} are of an unknown type"));
        };
        let width = match shape {
            Type::Scalar => 1,
            Type::Vec2 => 2,
            Type::Vec3 => 3,
            Type::Vec4 => 4,
            _ => 0,
        };
        if !widths.contains(&width) {
            return error(format!("numbers {n} come in groups that do not fit their purpose"));
        }
        let count = accessor.count.0;
        if count == 0 || count > MAX_COUNT {
            return error(format!("there are {count} numbers {n}, allowed is 1 to {MAX_COUNT}"));
        }
        // 1 << 28 fits on every computer we support.
        let (count, kind) = (count as usize, kind.0);
        let wide = width * size(kind);

        let place = |view: usize, offset: u64, count: usize, wide: usize| {
            let (bytes, stride) = self.view(view)?;
            let stride = stride.unwrap_or(wide);
            let rest = usize::try_from(offset).ok().and_then(|start| bytes.get(start..));
            match rest {
                Some(rest) if (wide..=252).contains(&stride) && (count - 1) * stride + wide <= rest.len() => {
                    Ok((rest, stride))
                }
                _ => error(format!("numbers {n} lie outside of their buffer")),
            }
        };
        let (bytes, stride) = match accessor.buffer_view {
            Some(view) => {
                let (bytes, stride) = place(view.value(), accessor.byte_offset.unwrap_or_default().0, count, wide)?;
                (Some(bytes), stride)
            }
            None => (None, wide),
        };
        let mut exceptions = Vec::new();
        if let Some(sparse) = &accessor.sparse {
            let Checked::Valid(index) = sparse.indices.component_type else {
                return error(format!("numbers {n} are of an unknown type"));
            };
            let many = sparse.count.0;
            if many == 0 || many > count as u64 {
                return error(format!("numbers {n} have {many} exceptions"));
            }
            let (indices, values) = (&sparse.indices, &sparse.values);
            let wide_index = size(index.0);
            let at = place(indices.buffer_view.value(), indices.byte_offset.0, many as usize, wide_index)?;
            let new = place(values.buffer_view.value(), values.byte_offset.0, many as usize, wide)?;
            for e in 0..many as usize {
                let index = group(&at.0[e * at.1..], 1, index.0, false)[0] as u32;
                if index as usize >= count || exceptions.last().is_some_and(|(last, _)| *last >= index) {
                    return error(format!("numbers {n} have an exception in the wrong place"));
                }
                exceptions.push((index, group(&new.0[e * new.1..], width, kind, accessor.normalized)));
            }
        }
        Ok(Numbers { bytes, stride, count, width, kind, normalized: accessor.normalized, exceptions })
    }
}

impl Numbers<'_> {
    pub fn len(&self) -> usize {
        self.count
    }

    /// One group. The numbers it does not have are 0. Zeros if the group does not exist.
    pub fn get(&self, n: usize) -> [f64; 4] {
        if let Ok(e) = self.exceptions.binary_search_by_key(&n, |(index, _)| *index as usize) {
            return self.exceptions[e].1;
        }
        let bytes = self.bytes.filter(|_| n < self.count).and_then(|b| b.get(n * self.stride..));
        bytes.map_or([0.0; 4], |b| group(b, self.width, self.kind, self.normalized))
    }

    /// Three of them as short numbers.
    pub fn three(&self, n: usize) -> [f32; 3] {
        let [x, y, z, _] = self.get(n);
        [x as f32, y as f32, z as f32]
    }

    /// Whole numbers without a sign, for corners of triangles.
    pub fn is_whole(&self) -> bool {
        matches!(self.kind, ComponentType::U8 | ComponentType::U16 | ComponentType::U32) && !self.normalized
    }
}
