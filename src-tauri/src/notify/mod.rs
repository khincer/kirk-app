//! Local reminder notifications.
//!
//! - [`plan`]: pure scheduling core (what is due, what was missed, when to
//!   wake next).
//! - [`scheduler`]: the worker thread that runs the core against the store
//!   and shows notifications through the [`Notifier`] port.
//! - [`desktop`]: Tauri adapters for the ports.

#[cfg(desktop)]
pub mod desktop;
pub mod plan;
pub mod scheduler;
#[cfg(test)]
pub mod testing;

pub use plan::{Notice, Occurrence, Plan, Policy};
pub use scheduler::{
    FixedZone, NotificationState, NotificationStatus, Notifier, Permission, Scheduler,
    SchedulerConfig, SystemZone, ZoneSource,
};
