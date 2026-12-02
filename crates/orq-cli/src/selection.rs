use crate::args::Cli;
use crate::error::CliError;

pub fn run(_cli: &Cli) -> Result<(), CliError> {
    Err(CliError::not_implemented())
}
