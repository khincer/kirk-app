//! Local reminder notifications.
//!
//! - [`plan`]: pure scheduling core (what is due, what was missed, when to
//!   wake next, what to hand to a platform scheduler).
//! - [`scheduler`]: desktop. The worker thread that runs the core against
//!   the store and shows notifications through the [`Notifier`] port.
//! - [`alarms`]: Android. Registers upcoming occurrences with the OS alarm
//!   scheduler through the [`Alarms`] port, so they fire while the app is
//!   not running.
//! - `desktop`, `android`: Tauri adapters for the ports.

pub mod alarms;
#[cfg(target_os = "android")]
pub mod android;
#[cfg(desktop)]
pub mod desktop;
pub mod plan;
pub mod scheduler;
#[cfg(test)]
pub mod testing;

pub use alarms::{Alarm, Alarms, Registrar, RegistrarConfig};
pub use plan::{Notice, Occurrence, Plan, Policy, Upcoming, Window};
pub use scheduler::{
    FixedZone, NotificationState, NotificationStatus, Notifier, Permission, Scheduler,
    SchedulerConfig, SystemZone, ZoneSource,
};

/// What the commands and the sync worker need from the reminder side,
/// whichever platform mechanism delivers them.
pub trait Reminders: Send + Sync {
    /// Recompute after a local edit or a sync round.
    fn wake(&self);
    fn status(&self) -> NotificationStatus;
}

impl Reminders for Scheduler {
    fn wake(&self) {
        Scheduler::wake(self);
    }

    fn status(&self) -> NotificationStatus {
        Scheduler::status(self)
    }
}

impl Reminders for Registrar {
    fn wake(&self) {
        Registrar::wake(self);
    }

    fn status(&self) -> NotificationStatus {
        Registrar::status(self)
    }
}
