//! A checked static level as things to see. A game gets it complete, with [`authored`]. An editor keeps an [`Authored`]
//! and brings only what somebody changed, so both show the same things in the same way.

use super::Set;
use asset_cache::Model;
use assets::{Light, Material, Srgb, shapes};
use glam::Quat;
use level_format::{Draw, Form, Level, Paint, Pose};
use renderer::{Camera, Error, Lamp, MaterialId, MeshId, Object, ObjectId, Placement, Position, Scene, TextureId};
use std::collections::BTreeMap;

fn at(point: [f32; 3]) -> Result<Position, Error> {
    Position::near(point.into()).ok_or_else(|| Error::Refused("invalid point in level".into()))
}
fn missing(what: &str, id: u64) -> Error {
    Error::Refused(format!("missing {what} {id} in level"))
}

/// A mesh, the materials that came with it, and how many of them it needs.
type Part = (MeshId, MaterialId, usize);

/// A scene that knows which of its meshes, textures and materials belong to which number of a level. Everything exists
/// once, however often it is used.
#[derive(Default)]
pub struct Authored {
    pub scene: Scene,
    models: BTreeMap<u64, Vec<Part>>,
    images: BTreeMap<u64, TextureId>,
    paints: BTreeMap<u64, Material<TextureId>>,
    /// A mesh with several materials needs several copies behind each other.
    runs: BTreeMap<(u64, usize), MaterialId>,
    forms: BTreeMap<Form, MeshId>,
}

impl Authored {
    /// Sun, sky, fog and lamps.
    pub fn surroundings(&mut self, level: &Level) -> Result<(), Error> {
        let mut lamps = Vec::with_capacity(level.lamps.len());
        for l in &level.lamps {
            lamps.push(Lamp { position: at(l.at)?, light: Light(l.light), reach: l.reach });
        }
        let sky = &mut self.scene.surroundings;
        sky.sun_direction = level.direction.into();
        sky.sun = Light(level.sun);
        sky.zenith = Light(level.zenith);
        sky.horizon = Light(level.horizon);
        sky.ground = Light(level.ground);
        sky.fog = level.fog;
        sky.exposure = level.exposure;
        sky.lamps = lamps;
        Ok(())
    }

    /// A model or an image. Things that show an older one with this number keep it until they are [`put`](Self::put)
    /// again, and materials until they are [`paint`](Self::paint)ed again.
    pub fn asset(&mut self, id: u64, model: Model) -> Result<(), Error> {
        let mut textures = Vec::new();
        for t in model.textures {
            textures.push(self.scene.add_texture(t)?);
        }
        if model.meshes.is_empty() {
            self.images.insert(id, *textures.first().ok_or_else(|| missing("image", id))?);
            return Ok(());
        }
        let mut parts = Vec::new();
        for (mesh, slots) in model.meshes {
            let mut run = Vec::new();
            for index in slots {
                let m = model.materials.get(index).ok_or_else(|| missing("model material", id))?;
                run.push(m.with_textures(|i| textures.get(*i).copied().ok_or_else(|| missing("model texture", id)))?);
            }
            parts.push((self.scene.add_mesh(mesh)?, self.scene.add_materials(&run)?, run.len()));
        }
        self.models.insert(id, parts);
        Ok(())
    }

    /// Is there a model or an image with this number?
    pub fn has_asset(&self, id: u64) -> bool {
        self.models.contains_key(&id) || self.images.contains_key(&id)
    }

    /// A material, new or changed. Everything that uses it changes at once.
    pub fn paint(&mut self, p: &Paint) -> Result<(), Error> {
        let mut m = Material::plain(Srgb::hex(p.colour), p.roughness).glowing(Light(p.glow));
        m.metal = p.metal;
        if p.texture != 0 {
            m.textures.base = Some(*self.images.get(&p.texture).ok_or_else(|| missing("texture", p.texture))?);
        }
        for (&(_, slots), &first) in self.runs.range((p.id, 0)..=(p.id, usize::MAX)) {
            self.scene.change_materials(first, &vec![m.clone(); slots])?;
        }
        self.paints.insert(p.id, m);
        Ok(())
    }

    /// Shows a thing, or gives it another place or look if it is there already. `objects` are its parts in the scene:
    /// none at first, and several for a model with several meshes. `moving` things change more often, see
    /// [`Object::moving`].
    pub fn put(&mut self, draw: &Draw, moving: bool, objects: &mut Vec<ObjectId>) -> Result<(), Error> {
        let placement = placement(&draw.pose)?;
        let form;
        let parts = if draw.mesh != 0 {
            self.models.get(&draw.mesh).ok_or_else(|| missing("model", draw.mesh))?.as_slice()
        } else {
            let mesh = match self.forms.get(&draw.form) {
                Some(mesh) => *mesh,
                None => {
                    let mesh = self.scene.add_mesh(shape(draw.form).pack()?)?;
                    self.forms.insert(draw.form, mesh);
                    mesh
                }
            };
            form = [(mesh, MaterialId::PLAIN, 1)];
            &form
        };
        for (n, &(mesh, own, slots)) in parts.iter().enumerate() {
            let material = if draw.material == 0 {
                own
            } else if let Some(first) = self.runs.get(&(draw.material, slots)) {
                *first
            } else {
                let paint = self.paints.get(&draw.material).ok_or_else(|| missing("material", draw.material))?;
                let first = self.scene.add_materials(&vec![paint.clone(); slots])?;
                self.runs.insert((draw.material, slots), first);
                first
            };
            let object = Object { placement, mesh, material, colour: Srgb::hex(draw.colour), moving };
            match objects.get(n) {
                Some(id) => self.scene.change(*id, &object)?,
                None => objects.push(self.scene.add(&object)?),
            }
        }
        for id in objects.drain(parts.len()..) {
            self.scene.remove(id)?;
        }
        Ok(())
    }

    /// Takes a thing away, with all its parts.
    pub fn take(&mut self, objects: &mut Vec<ObjectId>) -> Result<(), Error> {
        objects.drain(..).try_for_each(|id| self.scene.remove(id))
    }
}

/// What the simple forms of a level look like.
pub fn shape(form: Form) -> assets::Shape {
    match form {
        Form::Block => shapes::block(),
        Form::Wedge => shapes::wedge(),
        Form::Ball => shapes::ball(),
        Form::Cylinder => shapes::cylinder(),
        Form::Cone => shapes::cone(),
        Form::Capsule => shapes::capsule(),
        Form::Plane => shapes::plane(),
    }
}

/// Where the renderer has something of a level.
pub fn placement(pose: &Pose) -> Result<Placement, Error> {
    Ok(Placement { position: at(pose.at)?, rotation: Quat::from_array(pose.rotation), scale: pose.scale.into() })
}

/// What a camera of a level sees.
pub fn view(camera: &level_format::Camera) -> Result<Camera, Error> {
    let looking = Camera::new(at(camera.eye)?).looking_at(at(camera.target)?);
    Ok(Camera { field_of_view: camera.fov.to_radians(), ..looking })
}

pub fn authored(level: Level, camera: Option<u64>) -> Result<Set, Error> {
    level.check().map_err(Error::Refused)?;
    let mut all = Authored::default();
    all.surroundings(&level)?;
    for a in level.assets {
        all.asset(a.id, Model::read(&a.data).map_err(Error::Refused)?)?;
    }
    for paint in &level.materials {
        all.paint(paint)?;
    }
    let mut objects = Vec::new();
    for draw in &level.objects {
        objects.clear();
        all.put(draw, false, &mut objects)?;
    }
    let camera = match camera {
        Some(id) => level.cameras.iter().find(|c| c.id == id).copied().ok_or_else(|| missing("camera", id))?,
        None => level.cameras.first().copied().unwrap_or(level_format::Camera {
            id: 0,
            eye: [9., 7., 13.],
            target: [0., 0., 0.],
            fov: 55.,
        }),
    };
    let camera = view(&camera)?;
    Ok(Set { scene: all.scene, camera: Box::new(move |_| camera) })
}
