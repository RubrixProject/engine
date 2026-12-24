# Import

Turns models (glTF 2.0) and images (PNG, JPEG) into our own meshes, materials and textures. **State: works, built in Phase 2.** Crate `import`. To look at a model: `dev render chair.glb`.

Compressing textures is a crate of its own, `compress`. Scenes made by code need it as well, and the [measurement program](graphics-check.md) should not contain readers for files.

**For tools only.** A player, a server and a game get the result and never the file. So parsers of foreign files and libraries in C++ stay out of them. This is why `import` is not a part of `assets`.

## What becomes of a model

1. **Text and buffers** are read and checked. Other files are read only from the folder of the model or below it: never another folder, a device or another computer.
2. **The front** of a model points to +z in glTF and to -z here, as cameras look and figures walk. So everything is turned by half a circle.
3. **The tree of nodes** disappears. Every copy of a mesh is put in its place, mirrored copies get their triangles turned round. The result is one shape for each material.
4. **Directions for normal maps** are calculated as MikkTSpace does it, because programs that make normal maps rely on exactly that. Those in the file are used if there are any.
5. **Vertices** that are the same become one. All materials together become as few meshes as possible: up to 65,535 vertices and 16 materials each.
6. **Levels of detail:** each has half the triangles of the one before, down to about 64. Each knows how wrong it is in metres, and the renderer chooses by that. Where two parts of a split model meet, all levels keep every vertex, so there is never a gap.
7. **Textures** get smaller versions and become BC7, normal maps BC5. Dark corners, roughness and metal move into one texture. Images larger than 2048 pixels are halved until they fit (`Settings::largest_texture`).

`Model::notes` says in sentences what the file has and we leave out: skeletons, animations, colours of vertices, points and lines, textures that end at their edge or turn around there, different coordinates for the textures of one material. Real transparency becomes holes. A file that demands an extension we do not know is refused.

## Limits

| What | At most |
|---|---|
| Each file, all buffers and image files together | 512 MB |
| Describing text | 32 MB, 250,000 objects |
| Triangles after all copies are in place | 8 million |
| Side of an image, pixels of all images together | 8,192, about a billion |
| Textures | 1,024 |

## Files are hostile

- Every number is checked before it is used, and sizes before memory is taken for them. A damaged file is an `Error` in words, never a panic.
- **We do not use the readers of the crate `gltf`, only its data types.** Its check of a file panics on damaged ones, and so does its reader for binary files. `file.rs` and `numbers.rs` do that work.
- `zune-jpeg` without its features for processors contains no unsafe code. It decodes 2048x2048 pixels in 26 ms, so nobody misses them.
- `meshopt` and `intel_tex_2` run C++ and compiled kernels, and do not check what they get. Whoever calls them does.
- The tests damage 8,000 files each time. `ROUNDS=100000 cargo test --workspace --test models --release` looks longer.

## Time and quality

A model with 15,452 triangles and textures of 2048x2048 pixels takes one second on the reference PC.

BC7 on two photographs, one core. We use "very fast" for opaque images and "fast" for those with holes: a quarter of the time of "basic", and only 0.8 dB worse.

| Setting of the kernel | Megapixels per second | Quality |
|---|---|---|
| ultra fast | 95 | 45.5 and 39.9 dB |
| **very fast** | 6.1 | 47.8 and 43.9 dB |
| fast | 3.3 | 48.1 and 44.0 dB |
| basic | 1.4 | 48.4 and 44.7 dB |

## Tests

- Models written by the tests themselves (`import::testing::Writer`), with known shapes, mirrors, exceptions and mistakes.
- Three backends decode our blocks and compare them with the image.
- The scene `imported` was a glTF file before. Its picture test notices textures and normal maps that are upside down.
- Models from Khronos were used to look at, once. They are not in this repository.

## Later

Skeletons and animation, clamped textures and supercompression for downloads. Phase 5 provides the [local asset cache](README.md#authored-levels).
