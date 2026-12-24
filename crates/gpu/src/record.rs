//! Records that Rust writes and shaders read. Defined once, in Rust: the WGSL text is made from the same lines,
//! and a build fails if both languages would put a field at different places.

/// Something a shader can read as it lies in memory.
pub trait Shared: bytemuck::Pod {
    /// Where WGSL lets it begin.
    const ALIGN: usize;
    /// What it is called in WGSL.
    fn name() -> String;
    /// The text that defines it in WGSL. Empty for what WGSL knows already.
    fn declaration() -> String {
        String::new()
    }
}

/// What may be repeated in a record: only things that fill whole steps of 16 bytes, or of their own size.
pub trait Element: Shared {}

/// A matrix, column by column.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Mat4(pub [[f32; 4]; 4]);

macro_rules! known {
    ($($kind:ty => $name:literal, $align:literal;)+) => {$(
        impl Shared for $kind {
            const ALIGN: usize = $align;
            fn name() -> String {
                $name.to_owned()
            }
        }
    )+};
}
known! {
    u32 => "u32", 4;
    i32 => "i32", 4;
    f32 => "f32", 4;
    [f32; 2] => "vec2f", 8;
    [f32; 3] => "vec3f", 16;
    [f32; 4] => "vec4f", 16;
    [u32; 2] => "vec2u", 8;
    [u32; 4] => "vec4u", 16;
    [i32; 3] => "vec3i", 16;
    Mat4 => "mat4x4f", 16;
}
impl Element for [f32; 4] {}
impl Element for [u32; 4] {}
impl Element for Mat4 {}

impl<T: Element, const N: usize> Shared for [T; N]
where
    [T; N]: bytemuck::Pod,
{
    const ALIGN: usize = T::ALIGN;
    fn name() -> String {
        format!("array<{}, {N}>", T::name())
    }
}

pub const fn round_up(value: usize, step: usize) -> usize {
    value.div_ceil(step) * step
}

/// Defines records for both languages. The crate that uses it needs `bytemuck`.
///
/// ```
/// gpu::record! {
///     /// A lamp.
///     pub struct Lamp {
///         pub place: [f32; 3],
///         pub reach: f32,
///     }
/// }
/// assert_eq!(<Lamp as gpu::Shared>::declaration(), "struct Lamp { place: vec3f, reach: f32, }\n");
/// ```
#[macro_export]
macro_rules! record {
    ($($(#[$note:meta])* pub struct $name:ident { $($(#[$about:meta])* pub $field:ident: $kind:ty,)+ })+) => {$(
        $(#[$note])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
        pub struct $name { $($(#[$about])* pub $field: $kind,)+ }

        const _: () = {
            let mut at = 0;
            $(
                at = $crate::round_up(at, <$kind as $crate::Shared>::ALIGN);
                assert!(at == core::mem::offset_of!($name, $field), concat!(
                    stringify!($name), ".", stringify!($field), " has another place in WGSL: change the order or add filling"));
                at += size_of::<$kind>();
            )+
            assert!($crate::round_up(at, <$name as $crate::Shared>::ALIGN) == size_of::<$name>(),
                concat!(stringify!($name), " has another size in WGSL: add filling at the end"));
        };

        impl $crate::Shared for $name {
            const ALIGN: usize = {
                let mut largest = 4;
                $(if <$kind as $crate::Shared>::ALIGN > largest {
                    largest = <$kind as $crate::Shared>::ALIGN;
                })+
                largest
            };
            fn name() -> String {
                stringify!($name).to_owned()
            }
            fn declaration() -> String {
                let mut text = concat!("struct ", stringify!($name), " { ").to_owned();
                $(
                    text.push_str(concat!(stringify!($field), ": "));
                    text.push_str(&<$kind as $crate::Shared>::name());
                    text.push_str(", ");
                )+
                text.push_str("}\n");
                text
            }
        }
        impl $crate::Element for $name {}
    )+};
}
