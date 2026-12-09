use std::path::PathBuf;
use std::sync::Arc;

use crate::{AGY, AgentAdapter, Agy, CLAUDE, ClaudeCode, PI, Pi};

pub type Adapter = Arc<dyn AgentAdapter + Send + Sync>;

pub const AGENTS: [&str; 3] = [CLAUDE, PI, AGY];

pub fn adapter_named(name: &str, binary: Option<&str>) -> Option<Adapter> {
    let program = |default: String| binary.map_or(default, String::from);
    match name {
        CLAUDE => Some(Arc::new(ClaudeCode {
            program: program(ClaudeCode::default().program),
        })),
        PI => Some(Arc::new(Pi {
            program: program(Pi::default().program),
        })),
        AGY => Some(Arc::new(Agy {
            program: program(Agy::default().program),
            home: std::env::var_os("HOME")
                .filter(|home| !home.is_empty())
                .map(PathBuf::from),
        })),
        _ => None,
    }
}

pub fn implied_agent() -> String {
    CLAUDE.into()
}
