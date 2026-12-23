//! The Fauxphone engine. It knows devices only through the traits of [`driver`].
//!
//! - [`rules`] checks a timeline,
//! - [`futures`] draws what may go wrong after a moment,
//! - [`lab`] runs futures in worlds and gives verdicts,
//! - [`shrink`] makes a failing sequence shorter,
//! - [`capsule`] keeps a failure in one file.

pub mod capsule;
pub mod driver;
pub mod futures;
pub mod lab;
pub mod redact;
pub mod rng;
pub mod rules;
pub mod shrink;

#[cfg(test)]
mod fake;
