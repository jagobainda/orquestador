use std::process::ExitStatus;

use crate::providers::{QUOTA_CAUSE, WorkerExit, WorkerOutcome};
use crate::supervisor::process::StopReason;

pub(super) const INFRASTRUCTURE_CAUSE: &str = "infraestructura";
const WINDOWS_MINUS_ONE: i64 = 0xFFFF_FFFF;
const STATUS_CONTROL_C_EXIT: i64 = 0xC000_013A;

pub(super) fn exit_state(reason: StopReason, exit_code: Option<i64>) -> WorkerExit {
    match reason {
        StopReason::TimedOut => WorkerExit::Timeout,
        StopReason::Cancelled => WorkerExit::Cancelado,
        StopReason::Exited if exit_code == Some(0) => WorkerExit::Terminado,
        StopReason::Exited => WorkerExit::Fallido,
    }
}

pub(super) fn classify(
    state: WorkerExit,
    exit_code: Option<i64>,
    verdict: Option<WorkerOutcome>,
    delivered: bool,
) -> (WorkerOutcome, Option<&'static str>) {
    let mut outcome = WorkerOutcome { state, cause: None };
    if !matches!(state, WorkerExit::Timeout | WorkerExit::Cancelado)
        && let Some(verdict) = verdict
    {
        outcome = verdict;
    }
    if matches!(outcome.state, WorkerExit::Timeout | WorkerExit::Cancelado)
        && outcome.cause.is_none()
    {
        outcome.cause = Some(INFRASTRUCTURE_CAUSE.into());
    }
    if outcome.state == WorkerExit::Fallido
        && outcome.cause.is_none()
        && is_external_termination(exit_code)
    {
        outcome.cause = Some(INFRASTRUCTURE_CAUSE.into());
    }
    if outcome.state == WorkerExit::Fallido
        && outcome.cause.as_deref() == Some(QUOTA_CAUSE)
        && delivered
    {
        let completed = WorkerOutcome {
            state: WorkerExit::Terminado,
            cause: None,
        };
        return (completed, Some(QUOTA_CAUSE));
    }
    (outcome, None)
}

fn is_external_termination(exit_code: Option<i64>) -> bool {
    matches!(
        exit_code,
        Some(i64::MIN..0 | WINDOWS_MINUS_ONE | STATUS_CONTROL_C_EXIT)
    )
}

#[cfg(windows)]
pub(super) fn exit_code(status: ExitStatus) -> Option<i64> {
    status.code().map(|code| code.cast_unsigned().into())
}

#[cfg(unix)]
pub(super) fn exit_code(status: ExitStatus) -> Option<i64> {
    use std::os::unix::process::ExitStatusExt;

    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(cause: &str) -> WorkerOutcome {
        WorkerOutcome {
            state: WorkerExit::Fallido,
            cause: Some(cause.into()),
        }
    }

    fn plain(state: WorkerExit) -> WorkerOutcome {
        WorkerOutcome { state, cause: None }
    }

    #[test]
    fn the_stop_reason_and_exit_code_choose_the_state() {
        for (reason, code, state) in [
            (StopReason::Exited, Some(0), WorkerExit::Terminado),
            (StopReason::Exited, Some(3), WorkerExit::Fallido),
            (StopReason::Exited, None, WorkerExit::Fallido),
            (StopReason::TimedOut, Some(0), WorkerExit::Timeout),
            (StopReason::Cancelled, Some(0), WorkerExit::Cancelado),
        ] {
            assert_eq!(exit_state(reason, code), state, "{reason:?} {code:?}");
        }
    }

    #[test]
    fn timeouts_and_cancellations_ignore_the_adapter_and_blame_infrastructure() {
        for state in [WorkerExit::Timeout, WorkerExit::Cancelado] {
            assert_eq!(
                classify(state, Some(1), Some(failed(QUOTA_CAUSE)), true),
                (
                    WorkerOutcome {
                        state,
                        cause: Some(INFRASTRUCTURE_CAUSE.into()),
                    },
                    None
                )
            );
        }
    }

    #[test]
    fn the_adapter_verdict_replaces_a_plain_exit() {
        assert_eq!(
            classify(
                WorkerExit::Terminado,
                Some(0),
                Some(failed("permisos")),
                false
            ),
            (failed("permisos"), None)
        );
        assert_eq!(
            classify(WorkerExit::Fallido, Some(3), None, false),
            (plain(WorkerExit::Fallido), None)
        );
    }

    #[test]
    fn only_an_external_termination_makes_a_failure_infrastructure() {
        for code in [-9, WINDOWS_MINUS_ONE, STATUS_CONTROL_C_EXIT] {
            assert_eq!(
                classify(WorkerExit::Fallido, Some(code), None, false),
                (failed(INFRASTRUCTURE_CAUSE), None),
                "{code}"
            );
        }
        assert_eq!(
            classify(
                WorkerExit::Fallido,
                Some(STATUS_CONTROL_C_EXIT),
                Some(failed("permisos")),
                false
            ),
            (failed("permisos"), None)
        );
    }

    #[test]
    fn a_delivered_quota_failure_completes_with_a_warning() {
        assert_eq!(
            classify(
                WorkerExit::Fallido,
                Some(1),
                Some(failed(QUOTA_CAUSE)),
                true
            ),
            (plain(WorkerExit::Terminado), Some(QUOTA_CAUSE))
        );
        assert_eq!(
            classify(
                WorkerExit::Fallido,
                Some(1),
                Some(failed(QUOTA_CAUSE)),
                false
            ),
            (failed(QUOTA_CAUSE), None)
        );
    }
}
