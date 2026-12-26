//! Service startup/running state snapshots and trim/restore policy for rust-explorer.

// The original DWORDs are saved in the installer's HKLM state key before changing them.
const RX_SVCS: [(&str, u32); 5] = [("PcaSvc", 4), ("InventorySvc", 4), ("lfsvc", 4), ("cbdhsvc", 4), ("DoSvc", 3)];

/// Still restored on uninstall (older versions turned them off), never turned off any more: cbdhsvc is the clipboard history
/// (Win+V), PcaSvc the compatibility assistant older games lean on (#102), lfsvc the location Windows 11 24H2 needs to list
/// Wi-Fi networks (#279), DoSvc is PPL-protected on Windows 10/11 and rejects config/stop changes (#2832).
pub(crate) const NO_LONGER_TRIMMED: [&str; 4] = ["cbdhsvc", "PcaSvc", "lfsvc", "DoSvc"];

const PROTECTED_SERVICES: [&str; 1] = ["DoSvc"];
const DISABLED_START: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ServiceState {
    Stopped = 1,
    Running = 4,
}

impl ServiceState {
    pub(crate) fn from_status(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::Stopped),
            4 => Some(Self::Running),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServiceError {
    pub(crate) access_denied: bool,
    pub(crate) message: String,
}

impl ServiceError {
    pub(crate) fn new(access_denied: bool, message: impl Into<String>) -> Self {
        Self { access_denied, message: message.into() }
    }

    pub(crate) fn other(message: impl Into<String>) -> Self {
        Self::new(false, message)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RestoreOutcome {
    NoBackup,
    Restored,
    ProtectedWarning(String),
}

pub(crate) trait ServiceOps {
    fn read_service_dword(&self, name: &str, value: &str) -> Result<Option<u32>, ServiceError>;
    fn read_backup(&self, name: &str) -> Result<Option<u32>, ServiceError>;
    fn write_backup(&self, name: &str, value: u32) -> Result<(), ServiceError>;
    fn remove_backup(&self, name: &str) -> Result<(), ServiceError>;
    fn current_state(&self, name: &str) -> Result<ServiceState, ServiceError>;
    fn is_stopped(&self, name: &str) -> Result<bool, ServiceError>;
    fn set_start(&self, name: &str, start: u32) -> Result<(), ServiceError>;
    fn set_state(&self, name: &str, state: ServiceState) -> Result<(), ServiceError>;
    fn invalid_saved_state(&self, name: &str, value: u32) -> String;
    fn protected_service_skipped(&self, name: &str) -> String;
}

pub(crate) fn restore_start_and_state(
    start: u32,
    state: ServiceState,
    needs_temporary_enable: impl FnOnce() -> Result<bool, ServiceError>,
    set_start: impl Fn(u32) -> Result<(), ServiceError>,
    set_state: impl FnOnce(ServiceState) -> Result<(), ServiceError>,
) -> Result<(), ServiceError> {
    // Changing a running service to disabled does not stop it, but a disabled
    // service cannot be started. This can occur when someone disabled a service
    // without stopping it before installing rust-explorer.
    if start == DISABLED_START && state == ServiceState::Running {
        let started = needs_temporary_enable().and_then(|enable| {
            if enable {
                const MANUAL: u32 = 3;
                set_start(MANUAL)?;
            }
            set_state(state)
        });
        let disabled = set_start(DISABLED_START);
        return match (started, disabled) {
            (Err(start), Err(mode)) => Err(ServiceError::new(
                start.access_denied && mode.access_denied,
                format!("{}; {}", start.message, mode.message),
            )),
            (result, mode) => result.and(mode),
        };
    }

    set_start(start)?;
    set_state(state)
}

fn is_launch_protected(ops: &impl ServiceOps, name: &str) -> Result<bool, ServiceError> {
    Ok(ops.read_service_dword(name, "LaunchProtected")?.is_some_and(|v| v != 0))
}

fn saved_service_state(ops: &impl ServiceOps, name: &str) -> Result<Option<ServiceState>, ServiceError> {
    let Some(value) = ops.read_backup(&format!("{name}State"))? else { return Ok(None) };
    ServiceState::from_status(value)
        .map(Some)
        .ok_or_else(|| ServiceError::other(ops.invalid_saved_state(name, value)))
}

fn is_soft_protected(name: &str, err: &ServiceError) -> bool {
    err.access_denied && PROTECTED_SERVICES.contains(&name)
}

pub(crate) fn apply_service_setting(ops: &impl ServiceOps, name: &str, start: u32) -> Result<bool, ServiceError> {
    if is_launch_protected(ops, name)? {
        return Ok(false);
    }
    let Some(old) = ops.read_service_dword(name, "Start")? else { return Ok(false) };
    if old == start {
        return Ok(false);
    }
    let created_start_backup = ops.read_backup(name)?.is_none();
    if created_start_backup {
        ops.write_backup(name, old)?;
    }
    let state_key = format!("{name}State");
    let mut created_state_backup = false;
    let applied = (|| -> Result<(), ServiceError> {
        if start == DISABLED_START && saved_service_state(ops, name)?.is_none() {
            let original = ops.current_state(name)?;
            created_state_backup = true;
            ops.write_backup(&state_key, original as u32)?;
        }
        ops.set_start(name, start)
    })();
    if let Err(err) = applied {
        if created_state_backup {
            let _ = ops.remove_backup(&state_key);
        }
        if created_start_backup {
            let _ = ops.remove_backup(name);
        }
        return Err(err);
    }
    if start == DISABLED_START {
        ops.set_state(name, ServiceState::Stopped)?;
    }
    Ok(true)
}

pub(crate) fn restore_service_setting(ops: &impl ServiceOps, name: &str) -> Result<RestoreOutcome, ServiceError> {
    let Some(start) = ops.read_backup(name)? else { return Ok(RestoreOutcome::NoBackup) };
    match is_launch_protected(ops, name) {
        Ok(true) => return Ok(RestoreOutcome::ProtectedWarning(ops.protected_service_skipped(name))),
        Ok(false) => {}
        Err(err) if is_soft_protected(name, &err) => return Ok(RestoreOutcome::ProtectedWarning(err.message)),
        Err(err) => return Err(err),
    }
    let state = saved_service_state(ops, name)?;
    let restored = (|| -> Result<(), ServiceError> {
        let Some(state) = state else {
            if ops.read_service_dword(name, "Start")? != Some(start) {
                ops.set_start(name, start)?;
            }
            return Ok(());
        };
        let needs_temporary_enable = || {
            if ops.read_service_dword(name, "Start")? == Some(DISABLED_START) {
                return ops.is_stopped(name);
            }
            Ok(false)
        };
        restore_start_and_state(
            start,
            state,
            needs_temporary_enable,
            |mode| {
                if ops.read_service_dword(name, "Start")? != Some(mode) {
                    ops.set_start(name, mode)?;
                }
                Ok(())
            },
            |service_state| ops.set_state(name, service_state),
        )
    })();
    match restored {
        Ok(()) => Ok(RestoreOutcome::Restored),
        Err(err) if is_soft_protected(name, &err) => Ok(RestoreOutcome::ProtectedWarning(err.message)),
        Err(err) => Err(err),
    }
}

pub(crate) fn apply_service_trim_services(ops: &impl ServiceOps, mut warn: impl FnMut(&str, String)) {
    for (name, start) in RX_SVCS.into_iter().filter(|(name, _)| !NO_LONGER_TRIMMED.contains(name)) {
        if let Err(err) = apply_service_setting(ops, name, start) {
            warn(name, err.message);
        }
    }
}

pub(crate) fn restore_service_trim_services(
    ops: &impl ServiceOps,
    mut warn: impl FnMut(&str, String),
) -> Result<bool, Vec<String>> {
    let mut restored = false;
    let mut errors = Vec::new();
    for (name, _) in RX_SVCS {
        match restore_service_setting(ops, name) {
            Ok(RestoreOutcome::NoBackup) => {}
            Ok(RestoreOutcome::Restored) => restored = true,
            Ok(RestoreOutcome::ProtectedWarning(msg)) => {
                restored = true;
                warn(name, msg);
            }
            Err(err) => errors.push(err.message),
        }
    }
    if errors.is_empty() { Ok(restored) } else { Err(errors) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::{Cell, RefCell}, collections::HashMap};

    #[derive(Default)]
    struct FakeOps {
        dwords: RefCell<HashMap<(String, String), u32>>,
        backups: RefCell<HashMap<String, u32>>,
        states: RefCell<HashMap<String, ServiceState>>,
        state_queries: Cell<usize>,
        set_start_errors: RefCell<HashMap<String, ServiceError>>,
        set_state_errors: RefCell<HashMap<String, ServiceError>>,
        current_state_error: RefCell<Option<ServiceError>>,
    }

    impl FakeOps {
        fn set_svc(&self, name: &str, value_name: &str, value: u32) {
            self.dwords.borrow_mut().insert((name.into(), value_name.into()), value);
        }

        fn svc(&self, name: &str, value_name: &str) -> Option<u32> {
            self.dwords.borrow().get(&(name.into(), value_name.into())).copied()
        }

        fn set_backup(&self, name: &str, value: u32) {
            self.backups.borrow_mut().insert(name.into(), value);
        }

        fn backup(&self, name: &str) -> Option<u32> {
            self.backups.borrow().get(name).copied()
        }

        fn set_runtime(&self, name: &str, state: ServiceState) {
            self.states.borrow_mut().insert(name.into(), state);
        }

        fn runtime(&self, name: &str) -> Option<ServiceState> {
            self.states.borrow().get(name).copied()
        }

        fn fail_start(&self, name: &str, access_denied: bool, message: &str) {
            self.set_start_errors.borrow_mut().insert(name.into(), ServiceError::new(access_denied, message));
        }

        fn fail_state(&self, name: &str, access_denied: bool, message: &str) {
            self.set_state_errors.borrow_mut().insert(name.into(), ServiceError::new(access_denied, message));
        }
    }

    impl ServiceOps for FakeOps {
        fn read_service_dword(&self, name: &str, value: &str) -> Result<Option<u32>, ServiceError> {
            Ok(self.svc(name, value))
        }

        fn read_backup(&self, name: &str) -> Result<Option<u32>, ServiceError> {
            Ok(self.backup(name))
        }

        fn write_backup(&self, name: &str, value: u32) -> Result<(), ServiceError> {
            self.set_backup(name, value);
            Ok(())
        }

        fn remove_backup(&self, name: &str) -> Result<(), ServiceError> {
            self.backups.borrow_mut().remove(name);
            Ok(())
        }

        fn current_state(&self, name: &str) -> Result<ServiceState, ServiceError> {
            self.state_queries.set(self.state_queries.get() + 1);
            if let Some(err) = self.current_state_error.borrow().clone() {
                return Err(err);
            }
            self.runtime(name).ok_or_else(|| ServiceError::other(format!("{name}: missing runtime state")))
        }

        fn is_stopped(&self, name: &str) -> Result<bool, ServiceError> {
            Ok(self.runtime(name) == Some(ServiceState::Stopped))
        }

        fn set_start(&self, name: &str, start: u32) -> Result<(), ServiceError> {
            if let Some(err) = self.set_start_errors.borrow().get(name).cloned() {
                return Err(err);
            }
            self.set_svc(name, "Start", start);
            Ok(())
        }

        fn set_state(&self, name: &str, state: ServiceState) -> Result<(), ServiceError> {
            if let Some(err) = self.set_state_errors.borrow().get(name).cloned() {
                return Err(err);
            }
            self.set_runtime(name, state);
            Ok(())
        }

        fn invalid_saved_state(&self, name: &str, value: u32) -> String {
            format!("{name}: invalid saved service state {value}")
        }

        fn protected_service_skipped(&self, name: &str) -> String {
            format!("{name}: protected service was skipped")
        }
    }

    fn restore_steps(start: u32, state: ServiceState) -> Vec<String> {
        let steps = RefCell::new(Vec::new());
        restore_start_and_state(start, state, || Ok(false), |m| {
            steps.borrow_mut().push(format!("start mode {m}"));
            Ok(())
        }, |s| {
            steps.borrow_mut().push(format!("{s:?}"));
            Ok(())
        }).unwrap();
        steps.into_inner()
    }

    #[test]
    fn restores_startup_mode_before_most_runtime_changes() {
        assert_eq!(restore_steps(3, ServiceState::Running), ["start mode 3", "Running"]);
        assert_eq!(restore_steps(2, ServiceState::Stopped), ["start mode 2", "Stopped"]);
    }

    #[test]
    fn starts_a_previously_running_service_before_disabling_it() {
        assert_eq!(restore_steps(4, ServiceState::Running), ["Running", "start mode 4"]);
    }

    #[test]
    fn failed_startup_restore_prevents_runtime_change() {
        let failed = restore_start_and_state(3, ServiceState::Running, || Ok(false),
            |_| Err(ServiceError::other("cannot restore startup mode")), |_| panic!("service state changed"));
        assert_eq!(failed, Err(ServiceError::other("cannot restore startup mode")));
    }

    #[test]
    fn restores_disabled_mode_when_start_fails_without_temporary_enable() {
        let start = Cell::new(3);
        let failed = restore_start_and_state(4, ServiceState::Running, || Ok(false),
            |mode| { start.set(mode); Ok(()) }, |_| Err(ServiceError::other("cannot start service")));
        assert_eq!(failed, Err(ServiceError::other("cannot start service")));
        assert_eq!(start.get(), 4);
    }

    #[test]
    fn enables_a_disabled_stopped_service_until_it_is_running() {
        let start = Cell::new(4);
        let state = Cell::new(ServiceState::Stopped);
        restore_start_and_state(4, ServiceState::Running, || Ok(true),
            |mode| { start.set(mode); Ok(()) },
            |service_state| {
                assert_eq!(start.get(), 3);
                state.set(service_state);
                Ok(())
            }).unwrap();
        assert_eq!(start.get(), 4);
        assert_eq!(state.get(), ServiceState::Running);
    }

    #[test]
    fn restores_the_disabled_mode_even_if_start_fails() {
        let start = Cell::new(4);
        let result = restore_start_and_state(4, ServiceState::Running, || Ok(true),
            |mode| { start.set(mode); Ok(()) },
            |_| {
                assert_eq!(start.get(), 3);
                Err(ServiceError::other("cannot start service"))
            });
        assert_eq!(result, Err(ServiceError::other("cannot start service")));
        assert_eq!(start.get(), 4);
    }

    #[test]
    fn only_running_and_stopped_are_valid_snapshots() {
        assert_eq!(ServiceState::from_status(1), Some(ServiceState::Stopped));
        assert_eq!(ServiceState::from_status(4), Some(ServiceState::Running));
        assert_eq!(ServiceState::from_status(2), None);
        assert_eq!(ServiceState::from_status(7), None);
    }

    #[test]
    fn failed_start_write_rolls_back_newly_created_backups() {
        let ops = FakeOps::default();
        ops.set_svc("ManualSvc", "Start", 2);
        ops.set_runtime("ManualSvc", ServiceState::Running);
        ops.fail_start("ManualSvc", true, "access denied");
        assert!(apply_service_setting(&ops, "ManualSvc", 3).is_err());
        assert_eq!(ops.backup("ManualSvc"), None);
        assert_eq!(ops.backup("ManualSvcState"), None);

        ops.set_svc("DisableSvc", "Start", 3);
        ops.set_runtime("DisableSvc", ServiceState::Running);
        ops.fail_start("DisableSvc", true, "access denied");
        assert!(apply_service_setting(&ops, "DisableSvc", 4).is_err());
        assert_eq!(ops.backup("DisableSvc"), None);
        assert_eq!(ops.backup("DisableSvcState"), None);
    }

    #[test]
    fn failed_start_write_preserves_preexisting_backups() {
        let ops = FakeOps::default();
        ops.set_svc("PartialSvc", "Start", 3);
        ops.set_backup("PartialSvc", 2);
        ops.set_runtime("PartialSvc", ServiceState::Running);
        ops.fail_start("PartialSvc", true, "access denied");
        assert!(apply_service_setting(&ops, "PartialSvc", 4).is_err());
        assert_eq!(ops.backup("PartialSvc"), Some(2));
        assert_eq!(ops.backup("PartialSvcState"), None);

        ops.set_svc("BothSvc", "Start", 3);
        ops.set_backup("BothSvc", 2);
        ops.set_backup("BothSvcState", ServiceState::Stopped as u32);
        ops.set_runtime("BothSvc", ServiceState::Running);
        ops.fail_start("BothSvc", true, "access denied");
        assert!(apply_service_setting(&ops, "BothSvc", 4).is_err());
        assert_eq!(ops.backup("BothSvc"), Some(2));
        assert_eq!(ops.backup("BothSvcState"), Some(ServiceState::Stopped as u32));
    }

    #[test]
    fn failed_state_query_rolls_back_new_start_backup_and_failed_stop_keeps_backups() {
        let ops = FakeOps::default();
        ops.set_svc("QueryFail", "Start", 3);
        *ops.current_state_error.borrow_mut() = Some(ServiceError::other("cannot query state"));
        assert!(apply_service_setting(&ops, "QueryFail", 4).is_err());
        assert_eq!(ops.backup("QueryFail"), None);
        assert_eq!(ops.backup("QueryFailState"), None);

        *ops.current_state_error.borrow_mut() = None;
        ops.set_svc("StopFail", "Start", 3);
        ops.set_runtime("StopFail", ServiceState::Running);
        ops.fail_state("StopFail", false, "stop timed out");
        assert!(apply_service_setting(&ops, "StopFail", 4).is_err());
        assert_eq!(ops.svc("StopFail", "Start"), Some(4));
        assert_eq!(ops.backup("StopFail"), Some(3));
        assert_eq!(ops.backup("StopFailState"), Some(ServiceState::Running as u32));
    }

    #[test]
    fn manual_start_does_not_write_state_backup_and_disabled_start_does() {
        let ops = FakeOps::default();
        ops.set_svc("ManualSvc", "Start", 2);
        ops.set_runtime("ManualSvc", ServiceState::Running);
        assert!(apply_service_setting(&ops, "ManualSvc", 3).unwrap());
        assert_eq!(ops.svc("ManualSvc", "Start"), Some(3));
        assert_eq!(ops.backup("ManualSvc"), Some(2));
        assert_eq!(ops.backup("ManualSvcState"), None);
        assert_eq!(ops.runtime("ManualSvc"), Some(ServiceState::Running));
        assert_eq!(ops.state_queries.get(), 0);

        ops.set_svc("DisableSvc", "Start", 3);
        ops.set_runtime("DisableSvc", ServiceState::Running);
        assert!(apply_service_setting(&ops, "DisableSvc", 4).unwrap());
        assert_eq!(ops.svc("DisableSvc", "Start"), Some(4));
        assert_eq!(ops.backup("DisableSvc"), Some(3));
        assert_eq!(ops.backup("DisableSvcState"), Some(ServiceState::Running as u32));
        assert_eq!(ops.runtime("DisableSvc"), Some(ServiceState::Stopped));
        assert_eq!(ops.state_queries.get(), 1);
    }

    #[test]
    fn protected_dosvc_is_skipped_on_install() {
        let ops = FakeOps::default();
        ops.set_svc("DoSvc", "Start", 2);
        ops.set_svc("DoSvc", "LaunchProtected", 2);
        ops.set_runtime("DoSvc", ServiceState::Running);
        ops.fail_start("DoSvc", true, "access denied");

        ops.set_svc("InventorySvc", "Start", 3);
        ops.set_runtime("InventorySvc", ServiceState::Running);

        let mut warnings = Vec::new();
        apply_service_trim_services(&ops, |name, msg| warnings.push((name.to_string(), msg)));
        assert!(warnings.is_empty());
        assert_eq!(ops.svc("DoSvc", "Start"), Some(2));
        assert_eq!(ops.backup("DoSvc"), None);
        assert_eq!(ops.backup("DoSvcState"), None);
        assert_eq!(ops.svc("InventorySvc", "Start"), Some(4));
        assert_eq!(ops.backup("InventorySvc"), Some(3));
        assert_eq!(ops.backup("InventorySvcState"), Some(ServiceState::Running as u32));

        // Direct calls also skip any service with LaunchProtected != 0.
        assert!(!apply_service_setting(&ops, "DoSvc", 3).unwrap());
        assert_eq!(ops.backup("DoSvc"), None);
        ops.set_svc("OtherProtected", "Start", 3);
        ops.set_svc("OtherProtected", "LaunchProtected", 2);
        ops.fail_start("OtherProtected", true, "access denied");
        assert!(!apply_service_setting(&ops, "OtherProtected", 4).unwrap());
        assert_eq!(ops.backup("OtherProtected"), None);
    }

    #[test]
    fn protected_or_access_denied_dosvc_restore_warns_without_blocking_trim_restore() {
        // Case 1: LaunchProtected = 2 on DoSvc with phantom backups from an older install.
        let ops = FakeOps::default();
        ops.set_svc("DoSvc", "Start", 2);
        ops.set_svc("DoSvc", "LaunchProtected", 2);
        ops.set_backup("DoSvc", 2);
        ops.set_backup("DoSvcState", ServiceState::Running as u32);
        ops.set_runtime("DoSvc", ServiceState::Stopped);
        ops.fail_start("DoSvc", true, "access denied");
        ops.fail_state("DoSvc", true, "access denied");

        ops.set_svc("InventorySvc", "Start", 4);
        ops.set_backup("InventorySvc", 3);
        ops.set_backup("InventorySvcState", ServiceState::Running as u32);
        ops.set_runtime("InventorySvc", ServiceState::Stopped);

        let mut warnings = Vec::new();
        assert_eq!(restore_service_trim_services(&ops, |name, msg| warnings.push((name.to_string(), msg))), Ok(true));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0, "DoSvc");
        assert_eq!(ops.svc("InventorySvc", "Start"), Some(3));
        assert_eq!(ops.runtime("InventorySvc"), Some(ServiceState::Running));

        // Case 2: Access denied on DoSvc even without LaunchProtected set.
        let ops = FakeOps::default();
        ops.set_svc("DoSvc", "Start", 2);
        ops.set_backup("DoSvc", 2);
        ops.set_backup("DoSvcState", ServiceState::Running as u32);
        ops.set_runtime("DoSvc", ServiceState::Stopped);
        ops.fail_state("DoSvc", true, "sc.exe start DoSvc: access denied");

        let mut warnings = Vec::new();
        assert_eq!(restore_service_trim_services(&ops, |name, msg| warnings.push((name.to_string(), msg))), Ok(true));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0, "DoSvc");

        // Case 3: No DoSvc backup -> no warning.
        let ops = FakeOps::default();
        ops.set_svc("DoSvc", "Start", 2);
        ops.set_svc("DoSvc", "LaunchProtected", 2);
        let mut warnings = Vec::new();
        assert_eq!(restore_service_trim_services(&ops, |name, msg| warnings.push((name.to_string(), msg))), Ok(false));
        assert!(warnings.is_empty());

        // Case 4: Unprotected service failing with access denied still blocks restore.
        let ops = FakeOps::default();
        ops.set_svc("InventorySvc", "Start", 4);
        ops.set_backup("InventorySvc", 3);
        ops.fail_start("InventorySvc", true, "access denied");
        let mut warnings = Vec::new();
        assert!(restore_service_trim_services(&ops, |name, msg| warnings.push((name.to_string(), msg))).is_err());
        assert!(warnings.is_empty());
    }
}
