pub mod discovery;
pub mod serial_link;

pub use discovery::{DiscoveredDevice, discover_device, list_candidate_ports, probe_mon_ver};
pub use serial_link::{OutboundWrite, SerialEvent, run_io_session, run_serial_supervisor};

/// Open/Closed receiver configuration profile implemented by Base and Rover roles.
pub trait ReceiverProfile: Send + Sync {
    fn role_name(&self) -> &'static str;
    /// Build idempotent `UBX-CFG-VALSET` packets to apply when the serial link connects.
    fn build_init_packets(&self) -> Vec<Vec<u8>>;
}
