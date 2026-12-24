//! Places in worlds of any size.

use glam::{DVec3, Quat, Vec3};

/// Side of a cell in metres. Cells are centred, so a game within 512 m around the origin never leaves the first one.
/// Within a cell, numbers with 32 bits are exact to a twentieth of a millimetre.
pub const CELL: f32 = 1024.0;

/// A cell of a grid, and metres from the middle of that cell. Everything on the card is stored like this, because
/// ordinary numbers would tremble visibly a few kilometres away from the origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    pub(crate) cell: [i16; 3],
    pub(crate) offset: Vec3,
}

impl Position {
    pub const ORIGIN: Position = Position { cell: [0; 3], offset: Vec3::ZERO };

    /// `None` for numbers that are not finite, and beyond 33,000 km from the origin.
    pub fn new(metres: DVec3) -> Option<Position> {
        let side = f64::from(CELL);
        let cell = (metres / side).round();
        let fits = cell.is_finite() && cell.abs().max_element() <= f64::from(i16::MAX);
        fits.then(|| Position { cell: cell.to_array().map(|c| c as i16), offset: (metres - cell * side).as_vec3() })
    }

    /// For places near the origin, where ordinary numbers are good enough.
    pub fn near(metres: Vec3) -> Option<Position> {
        // Exact: a cell is a power of two, and what is left has fewer digits than the number it came from.
        let cell = (metres / CELL).round();
        let fits = cell.is_finite() && cell.abs().max_element() <= f32::from(i16::MAX);
        fits.then(|| Position { cell: cell.to_array().map(|c| c as i16), offset: metres - cell * CELL })
    }

    pub fn metres(self) -> DVec3 {
        DVec3::from(self.cell.map(f64::from)) * f64::from(CELL) + self.offset.as_dvec3()
    }

    pub fn moved(self, by: Vec3) -> Option<Position> {
        Position::new(self.metres() + by.as_dvec3())
    }

    /// The way from `other` to here. Exact for things that are close to each other, wherever they are.
    pub fn from(self, other: Position) -> Vec3 {
        let cells = Vec3::from(std::array::from_fn::<f32, 3, _>(|n| {
            (i32::from(self.cell[n]) - i32::from(other.cell[n])) as f32
        }));
        cells * CELL + (self.offset - other.offset)
    }
}

/// Where something is, how it is turned and how large it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub position: Position,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Placement {
    pub fn at(position: Position) -> Placement {
        Placement { position, rotation: Quat::IDENTITY, scale: Vec3::ONE }
    }

    /// Is this something that can be drawn? Rotations must have length 1, and sizes must be greater than zero.
    pub fn is_possible(&self) -> bool {
        let good_size = |s: f32| (1e-6..=1e6).contains(&s);
        self.position.offset.is_finite()
            && (self.rotation.length_squared() - 1.0).abs() < 0.01
            && self.scale.to_array().into_iter().all(good_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_stay_exact_far_away() {
        for far in [0.0, 100_000.0, -12_345_678.9] {
            let a = Position::new(DVec3::new(far, 1.5, -far)).unwrap();
            let b = Position::new(DVec3::new(far + 0.001, 1.5, 700.0 - far)).unwrap();
            assert!((a.metres() - DVec3::new(far, 1.5, -far)).abs().max_element() < 4e-5);
            assert!(b.from(a).distance(Vec3::new(0.001, 0.0, 700.0)) < 1e-4, "{far}: {}", b.from(a));
        }
        let near = Position::near(Vec3::new(511.9, -513.0, 1535.0)).unwrap();
        assert_eq!((near.cell, near.offset), ([0, -1, 1], Vec3::new(511.9, 511.0, 511.0)));
        assert_eq!(near, Position::new(Vec3::new(511.9, -513.0, 1535.0).as_dvec3()).unwrap());
    }

    #[test]
    fn impossible_places_do_not_exist() {
        for wrong in [f64::NAN, f64::INFINITY, 4e7] {
            assert_eq!(Position::new(DVec3::new(0.0, wrong, 0.0)), None);
            assert_eq!(Position::near(Vec3::new(wrong as f32, 0.0, 0.0)), None);
        }
        let good = Placement::at(Position::ORIGIN);
        assert!(good.is_possible());
        for scale in [0.0, -1.0, f32::NAN, 1e9] {
            assert!(!Placement { scale: Vec3::new(1.0, scale, 1.0), ..good }.is_possible());
        }
        assert!(!Placement { rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), ..good }.is_possible());
    }
}
