//! Уся логіка менеджера, яка не залежить від Windows: її перевіряють тести.

pub mod api;
pub mod automation;
pub mod backup;
pub mod cancel;
pub mod client_finder;
pub mod client_log;
pub mod discord;
pub mod feather;
pub mod graphics;
pub mod history;
pub mod lang;
pub mod layout;
pub mod macros;
pub mod memory;
pub mod models;
pub mod report;
pub mod roblox_settings;
pub mod selection;
pub mod squad;
pub mod states;
pub mod storage;
pub mod target;
pub mod text;
pub mod updates;

pub use api::{ApiError, RobloxApi};
pub use cancel::Cancel;
pub use models::*;
pub use target::LaunchTarget;
