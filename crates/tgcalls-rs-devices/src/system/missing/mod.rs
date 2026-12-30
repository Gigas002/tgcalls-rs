//! A system whose devices can't be used yet.

use super::System;
use crate::cushion::Cushion;
use crate::device::{Device, Direction};
use crate::{Error, Result};

#[derive(Debug, Default)]
pub(crate) struct Missing {}

impl System for Missing {
    async fn devices(&self, _direction: Direction) -> Result<Vec<Device>> {
        Err(Error::Unsupported)
    }

    async fn run(
        &self,
        _direction: Direction,
        _id: Option<&str>,
        _cushion: Cushion,
        _opened: impl FnOnce() + Send,
    ) -> Error {
        Error::Unsupported
    }
}
