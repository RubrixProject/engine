use crate::GameError;

/// A game between two ticks, complete enough to continue exactly.
///
/// Nothing runs while a checkpoint is made, so the memory of the module is its whole state. Use
/// one value again and again: then making one is a single copy without a new allocation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checkpoint {
    /// Module this memory belongs to.
    pub(crate) module: [u8; 32],
    pub(crate) tick: u64,
    pub(crate) seed: u64,
    /// Address of the outbox in the memory.
    pub(crate) outbox: u32,
    /// Whole u64, so that tables can be read from here without copying.
    pub(crate) memory: Vec<u64>,
}

const FORMAT: u32 = 2;
const HEAD: usize = 64;

impl Checkpoint {
    /// The last tick that was completed.
    pub fn tick(&self) -> u64 {
        self.tick
    }
    /// BLAKE3 of the module that wrote the memory.
    pub fn module(&self) -> [u8; 32] {
        self.module
    }
    pub(crate) fn memory(&self) -> &[u8] {
        bytemuck::cast_slice(&self.memory)
    }
    pub(crate) fn set_memory(&mut self, memory: &[u8]) {
        let words = memory.len().div_ceil(8);
        // The memory of a game grows in steps of its own. Room for even more would never be used.
        self.memory.reserve_exact(words.saturating_sub(self.memory.len()));
        self.memory.resize(words, 0);
        bytemuck::cast_slice_mut(&mut self.memory)[..memory.len()].copy_from_slice(memory);
    }

    /// Length of what [`write_to`](Checkpoint::write_to) writes.
    pub fn byte_len(&self) -> usize {
        HEAD + self.memory.len() * 8
    }
    /// For another process on the same computer. Not a format for files.
    pub fn write_to(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        let mut head = [0u8; HEAD];
        head[0..4].copy_from_slice(&FORMAT.to_le_bytes());
        head[4..8].copy_from_slice(&self.outbox.to_le_bytes());
        head[8..16].copy_from_slice(&self.tick.to_le_bytes());
        head[16..24].copy_from_slice(&self.seed.to_le_bytes());
        head[32..64].copy_from_slice(&self.module);
        out.write_all(&head)?;
        out.write_all(self.memory())
    }
    /// Reads what [`write_to`](Checkpoint::write_to) wrote. The content is checked when it is used.
    pub fn from_bytes(bytes: &[u8]) -> Result<Checkpoint, GameError> {
        let bad = || GameError::refused("the checkpoint is damaged");
        let (head, memory) = bytes.split_first_chunk::<HEAD>().ok_or_else(bad)?;
        let u32_at = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let u64_at = |i: usize| u64::from(u32_at(i)) | u64::from(u32_at(i + 4)) << 32;
        if u32_at(0) != FORMAT || !memory.len().is_multiple_of(0x10000) {
            return Err(bad());
        }
        let mut module = [0; 32];
        module.copy_from_slice(&head[32..64]);
        let mut c = Checkpoint { module, tick: u64_at(8), seed: u64_at(16), outbox: u32_at(4), memory: Vec::new() };
        c.set_memory(memory);
        Ok(c)
    }
}
