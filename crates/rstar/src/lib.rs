//! Empty on purpose.
//!
//! `parry3d`, the geometry of Rapier, always asks for `rstar`, but uses it only to cut meshes with each other (feature
//! `spade`), which we never do. The real one brings `heapless` 0.8, which has known vulnerabilities. So nobody gets
//! either of them. Whoever turns that feature on sees here why it does not compile.
