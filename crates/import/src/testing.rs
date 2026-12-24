//! Writes small glTF files for tests, without any of the code that reads them.

use assets::{Image, Shape};
use serde_json::{Value, json};

/// A model under construction. Everything goes into one buffer.
#[derive(Default)]
pub struct Writer {
    views: Vec<Value>,
    accessors: Vec<Value>,
    images: Vec<Value>,
    pub textures: Vec<Value>,
    pub materials: Vec<Value>,
    pub meshes: Vec<Value>,
    pub nodes: Vec<Value>,
    pub buffer: Vec<u8>,
}

impl Writer {
    fn view(&mut self, bytes: &[u8]) -> usize {
        self.buffer.resize(self.buffer.len().next_multiple_of(4), 0);
        self.views.push(json!({ "buffer": 0, "byteOffset": self.buffer.len(), "byteLength": bytes.len() }));
        self.buffer.extend_from_slice(bytes);
        self.views.len() - 1
    }

    /// Groups of 32-bit numbers. Returns their name.
    pub fn floats<const N: usize>(&mut self, all: &[[f32; N]]) -> usize {
        let bytes: Vec<u8> = all.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let kind = ["SCALAR", "VEC2", "VEC3", "VEC4"][N - 1];
        let end = |pick: fn(f32, f32) -> f32| -> Vec<f32> {
            (0..N).map(|n| all.iter().map(|v| v[n]).reduce(pick).unwrap_or(0.0)).collect()
        };
        self.accessor(json!({ "bufferView": view, "componentType": 5126, "type": kind, "count": all.len(),
            "min": end(f32::min), "max": end(f32::max) }))
    }

    /// Corners of triangles with `size` bytes each: 1, 2 or 4.
    pub fn corners(&mut self, all: &[u32], size: usize) -> usize {
        let bytes: Vec<u8> = all.iter().flat_map(|v| v.to_le_bytes()[..size].to_vec()).collect();
        let view = self.view(&bytes);
        let kind = [5121, 5121, 5123, 5125, 5125][size];
        self.accessor(json!({ "bufferView": view, "componentType": kind, "type": "SCALAR", "count": all.len() }))
    }

    pub fn accessor(&mut self, accessor: Value) -> usize {
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    pub fn raw(&mut self, bytes: &[u8]) -> usize {
        self.view(bytes)
    }

    /// A texture from the bytes of an image file.
    pub fn texture(&mut self, image: &[u8]) -> usize {
        let view = self.view(image);
        let kind = if image.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" };
        self.images.push(json!({ "bufferView": view, "mimeType": kind }));
        self.textures.push(json!({ "source": self.images.len() - 1 }));
        self.textures.len() - 1
    }

    /// The finest level of a shape as a mesh, with `size` bytes for each corner. Returns its number.
    pub fn shape(&mut self, shape: &Shape, size: usize, material: Option<usize>) -> usize {
        let all = &shape.vertices;
        let places = self.floats(&all.iter().map(|v| v.place.to_array()).collect::<Vec<_>>());
        let normals = self.floats(&all.iter().map(|v| v.normal.to_array()).collect::<Vec<_>>());
        let uvs = self.floats(&all.iter().map(|v| v.uv.to_array()).collect::<Vec<_>>());
        let finest = shape.levels.first().map(|l| [l.solid.as_slice(), &l.thin].concat()).unwrap_or_default();
        let mut primitive = json!({
            "attributes": { "POSITION": places, "NORMAL": normals, "TEXCOORD_0": uvs },
            "indices": self.corners(&finest, size),
        });
        if let Some(material) = material {
            primitive["material"] = material.into();
        }
        self.meshes.push(json!({ "name": "a shape", "primitives": [primitive] }));
        self.meshes.len() - 1
    }

    /// The text, for a buffer that lies somewhere else or in the same file.
    pub fn text(&self, uri: Option<&str>) -> Value {
        let mut buffer = json!({ "byteLength": self.buffer.len() });
        if let Some(uri) = uri {
            buffer["uri"] = uri.into();
        }
        // A list of all nodes that are nobody's child.
        let child =
            |n: usize| self.nodes.iter().any(|node| node["children"].as_array().is_some_and(|c| c.contains(&n.into())));
        let top: Vec<usize> = (0..self.nodes.len()).filter(|n| !child(*n)).collect();
        json!({
            "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": top }], "nodes": self.nodes,
            "meshes": self.meshes, "materials": self.materials, "textures": self.textures, "images": self.images,
            "accessors": self.accessors, "bufferViews": self.views, "buffers": [buffer],
        })
    }

    /// One binary file.
    pub fn glb(&self) -> Vec<u8> {
        pack(self.text(None).to_string().as_bytes(), &self.buffer)
    }
}

/// Text and buffer as one binary file.
pub fn pack(text: &[u8], buffer: &[u8]) -> Vec<u8> {
    let (mut text, mut buffer) = (text.to_vec(), buffer.to_vec());
    text.resize(text.len().next_multiple_of(4), b' ');
    buffer.resize(buffer.len().next_multiple_of(4), 0);
    let mut bytes = b"glTF\x02\0\0\0".to_vec();
    bytes.extend((28 + text.len() as u32 + buffer.len() as u32).to_le_bytes());
    for (kind, content) in [(b"JSON", &text), (b"BIN\0", &buffer)] {
        bytes.extend((content.len() as u32).to_le_bytes());
        bytes.extend(kind);
        bytes.extend(content);
    }
    bytes
}

/// An image as a PNG file.
pub fn png(image: &Image) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, image.width(), image.height());
    encoder.set_color(png::ColorType::Rgba);
    let written = encoder.write_header().and_then(|mut w| w.write_image_data(image.pixels().as_flattened()));
    // Writing into memory does not fail. If it does, the test that reads this will say so.
    if written.is_err() {
        bytes.clear();
    }
    bytes
}
