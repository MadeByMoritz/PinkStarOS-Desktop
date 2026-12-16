// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Data core of the PinkStarOS system monitor, without any user interface.
//!
//! Everything comes from the stable kernel interfaces `/proc` and `/sys`:
//!
//! - [`Sampler`]: reads the requested [`Sections`] once per call and
//!   computes usage and rates against the previous call. There is no timer;
//!   the caller decides the pace, and nothing is read between calls.
//!   Buffers and process entries are reused, so a steady state allocates
//!   only for new processes.
//! - [`view`]: sorting, filtering, the process tree and per-group totals.
//! - [`AppResolver`]: process to application (name, icon) through the
//!   cgroup unit and the desktop entries.
//! - [`control`]: signals and nice values with clear permission errors.
//! - [`History`]: fixed-size ring buffer for graphs.
//!
//! Both roots are injectable ([`Sampler::with_roots`]) so tests run against
//! fixture trees.

mod apps;
mod cgroup;
pub mod control;
mod cpu;
mod disks;
mod hardware;
mod history;
mod memory;
mod net;
mod parse;
mod process;
mod read;
mod sampler;
mod sensors;
mod services;
pub mod view;

pub use apps::{AppInfo, AppResolver};
pub use cgroup::{app_id_of_unit, classify as classify_cgroup, Group};
pub use control::{ControlError, Signal};
pub use cpu::{CpuTimes, CpuUsage};
pub use disks::{Disk, DiskIo};
pub use hardware::{DriveInfo, LinkInfo, Processor};
pub use history::History;
pub use memory::{Load, Memory};
pub use net::NetInterface;
pub use pinkstar_files::OwnerCache;
pub use process::{Process, ProcessIo, ProcessState};
pub use sampler::{raise_fd_limit, Sampler, Sections, Snapshot};
pub use sensors::{Gpu, Sensor, SensorKind};
pub use services::{Service, ServiceAction, ServiceState, Services};

#[cfg(test)]
mod tests {
    #[test]
    fn sampler_moves_to_worker_threads() {
        fn assert_send<T: Send>() {}
        assert_send::<super::Sampler>();
        assert_send::<super::Snapshot>();
        assert_send::<super::AppResolver>();
    }
}
/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

#[cfg(test)]
mod catalog_tests {
    #[test]
    fn english_catalog_is_complete() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        pinkstar_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
