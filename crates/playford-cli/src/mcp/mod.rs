//! `playford mcp`: Playford as an MCP server over standard input and output
//! (DESIGN §7.7). [`protocol`] speaks MCP and knows nothing about scores; [`tools`]
//! is Playford's side. Replacing the protocol with the `rmcp` crate means
//! implementing its handler over [`protocol::Server`].

pub mod protocol;
pub mod tools;

use std::io;
use std::path::Path;

use crate::files::Failure;

/// Serves the tools for the files under `root` until standard input closes.
pub fn run(root: &Path) -> Result<(), Failure> {
    let mut server = tools::Playford::new(root)?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    protocol::serve(&mut server, stdin.lock(), stdout.lock())?;
    Ok(())
}
