//! The debug layer of DX12 watches while every scene is drawn, and must have nothing to say. The layer has to be there
//! before the first device of a process, so this is a test program of its own.

#![allow(clippy::unwrap_used)]

mod gpu {
    use ::gpu::{Backend, Gpu, Settings};
    use renderer::{Detail, Renderer, Shot};
    use scenes::Wish;

    #[test]
    #[ignore = "needs a graphics card, and Windows with the optional feature Graphics Tools: dev test --suite gpu"]
    fn debug_layer_has_nothing_to_say() {
        let gpu = Gpu::open(&Settings { validation: true, ..Settings::new(Backend::Dx12) }).unwrap();
        let mut renderer = Renderer::new(&gpu, &renderer::Settings { guides: true, ..Default::default() }).unwrap();
        let picture = Renderer::picture(&gpu, 256, 144).unwrap();
        for (name, _) in pictures::names() {
            let mut set = pictures::build(name, &Wish { count: Some(300), ..Wish::default() }).unwrap();
            for n in 0..3 {
                let camera = (set.camera)(n as f32);
                let shot = Shot { camera, detail: Detail::default(), picture: &picture, overlay: true };
                renderer.draw(&gpu, &mut set.scene, &[shot]).unwrap();
            }
            renderer.finish(&gpu).unwrap();
            let heard = gpu.complaints().expect("install the optional feature 'Graphics Tools' of Windows");
            assert!(heard.is_empty(), "{name}:\n{}", heard.join("\n"));
        }
    }
}
