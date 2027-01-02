#![forbid(unsafe_code)]

pub mod dmx;
pub mod editor;
pub mod environment;
pub mod model;
pub mod model_render;
mod parameters;
pub mod random;
pub mod rope;
pub mod screen_velocity;
pub mod sheet;
pub mod sim;
pub mod trail;

pub use model::{Child, Operator, SystemDef};
pub use sheet::{Sheet, sheet_from_vtf};
pub use sim::{Effect, Particle, Plan, Points, Render, RenderKind, Sim};

pub const MAX_FILE_SIZE: usize = 64 << 20;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum PcfError {
    #[error("not a binary DMX particle file")]
    NotDmx,
    #[error("unsupported DMX encoding version {0}")]
    Unsupported(u32),
    #[error("damaged particle file")]
    Corrupt,
    #[error("the particle file is too large")]
    TooLarge,
}

pub fn parse_file(data: &[u8]) -> Result<Vec<SystemDef>, PcfError> {
    if data.len() > MAX_FILE_SIZE {
        return Err(PcfError::TooLarge);
    }
    let dmx = dmx::parse(data)?;
    Ok(model::systems(&dmx))
}

/// Whether this processor approximates 1/x like the one the samples of the game were taken on, an Intel one. An AMD one
/// gives other last digits, in the game too: there, what is compared bit for bit with the samples says nothing.
#[cfg(test)]
pub(crate) fn processor_of_the_samples() -> bool {
    let sum = (1..=64).fold(0u32, |sum, i| {
        let inverse = wide::f32x4::splat(i as f32 * 0.37).recip().to_array()[0];
        sum.rotate_left(5) ^ inverse.to_bits()
    });
    sum == 0x3fde_cd53
}
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_ops;
