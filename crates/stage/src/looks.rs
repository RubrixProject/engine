use assets::{Material, Srgb, shapes};
use game_interface::looks;
use renderer::{Error, MaterialId, MeshId, Scene};

/// What a look consists of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    pub mesh: MeshId,
    pub material: MaterialId,
}

/// The models that games can use, by the number of their look. For now only those that every engine has.
pub struct Looks {
    /// Sorted by number.
    all: Vec<(u64, Look)>,
    pub(crate) figure: crate::figure::Model,
}

impl Looks {
    pub fn new(scene: &mut Scene) -> Result<Looks, Error> {
        // The dark parts of a figure. Colours are multiplied, so they are dark in every colour.
        let parts = [Srgb::WHITE, Srgb::hex(0x5A_5A_62)].map(|colour| Material::plain(colour, 0.7));
        let parts = scene.add_materials(&parts)?;
        let mut all = Vec::new();
        for (number, name) in looks::ALL {
            let (shape, material) = match number {
                looks::BLOCK => (shapes::block(), MaterialId::PLAIN),
                looks::WEDGE => (shapes::wedge(), MaterialId::PLAIN),
                looks::BALL => (shapes::ball(), MaterialId::PLAIN),
                looks::CYLINDER => (shapes::cylinder(), MaterialId::PLAIN),
                looks::CAPSULE => (shapes::capsule(), MaterialId::PLAIN),
                looks::CONE => (shapes::cone(), MaterialId::PLAIN),
                looks::PLANE => (shapes::plane(), MaterialId::PLAIN),
                looks::FIGURE => (shapes::figure(), parts),
                _ => return Err(Error::Refused(format!("nobody has made the look {number}, '{name}'"))),
            };
            all.push((number, Look { mesh: scene.add_mesh(shape.pack()?)?, material }));
        }
        all.sort_by_key(|(number, _)| *number);
        Ok(Looks { all, figure: crate::figure::Model::new(scene)? })
    }

    pub(crate) fn get(&self, number: u64) -> Option<Look> {
        let place = self.all.binary_search_by_key(&number, |(n, _)| *n).ok()?;
        Some(self.all[place].1)
    }
}
