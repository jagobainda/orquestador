use crate::args::{Cli, MigrateArgs};
use crate::error::CliError;

pub fn run(_cli: &Cli, _args: &MigrateArgs) -> Result<(), CliError> {
    Err(CliError::not_implemented())
}
