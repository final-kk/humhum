pub mod server;
mod scripting;
pub mod tools;
mod phrase;
pub mod edits;

pub use server::run_mcp_io;
pub use tools::{McpToolSpec, dispatch_tool, list_tools};
