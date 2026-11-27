//! `update_settings` rules (contracts.md §13). Moved from the Tauri adapter in E6.

use crate::api::{EngineError, Settings, SettingsPatch};

fn invalid(field: &'static str, reason: &str) -> EngineError {
    EngineError::InvalidInput {
        field,
        reason: reason.into(),
    }
}

/// Applies `patch` to `current`. Returns the new settings and the changed settings that only
/// apply on the next start. Validates everything before changing anything.
pub(super) fn apply_patch(
    current: &Settings,
    patch: SettingsPatch,
) -> Result<(Settings, Vec<&'static str>), EngineError> {
    if let Some(v) = patch.listen_port
        && v != 0
        && v < 1024
    {
        return Err(invalid(
            "listenPort",
            "use 0 (any) or a port from 1024 to 65535",
        ));
    }
    if let Some(d) = &patch.download_dir {
        if !d.is_absolute() {
            return Err(invalid("downloadDir", "must be an absolute path"));
        }
        if d.to_str().is_none() {
            return Err(invalid("downloadDir", "path is not valid Unicode"));
        }
    }
    if let Some(r) = patch.seeding.as_ref().and_then(|s| s.ratio)
        && !(r.is_finite() && r >= 0.0)
    {
        return Err(invalid("seeding.ratio", "must be a number of at least 0"));
    }
    let mut s = current.clone();
    let mut restart = Vec::new();
    if let Some(v) = patch.download_dir {
        s.download_dir = v;
    }
    if let Some(v) = patch.language {
        s.language = v;
    }
    if let Some(v) = patch.theme {
        s.theme = v;
    }
    // Limits, seeding goals, queue slots and DeepGuard apply immediately (the engine re-reads them).
    if let Some(v) = patch.limits {
        s.limits = v;
    }
    if let Some(v) = patch.seeding {
        s.seeding = v;
    }
    if let Some(v) = patch.deepguard {
        s.deepguard = v;
    }
    if let Some(v) = patch.queue {
        s.queue = v;
    }
    // Read only when the session is created (§13).
    if let Some(v) = patch.listen_port.filter(|v| *v != s.listen_port) {
        s.listen_port = v;
        restart.push("listenPort");
    }
    if let Some(v) = patch.dht.filter(|v| *v != s.dht) {
        s.dht = v;
        restart.push("dht");
    }
    if let Some(v) = patch.upnp.filter(|v| *v != s.upnp) {
        s.upnp = v;
        restart.push("upnp");
    }
    if let Some(v) = patch.network.filter(|v| *v != s.network) {
        s.network = v;
        restart.push("network");
    }
    Ok((s, restart))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Language, Limits};

    fn base() -> Settings {
        Settings::with_download_dir(std::env::temp_dir().join("lt-dl"))
    }

    #[test]
    fn port_rule() {
        for bad in [1, 80, 1023] {
            let p = SettingsPatch {
                listen_port: Some(bad),
                ..Default::default()
            };
            assert_eq!(apply_patch(&base(), p).unwrap_err().code(), "input.invalid");
        }
        for ok in [0, 1024, 65535] {
            let p = SettingsPatch {
                listen_port: Some(ok),
                ..Default::default()
            };
            assert_eq!(apply_patch(&base(), p).unwrap().0.listen_port, ok);
        }
    }

    #[test]
    fn restart_required_only_for_changed_session_settings() {
        let b = base();
        let same = SettingsPatch {
            listen_port: Some(b.listen_port),
            dht: Some(b.dht),
            upnp: Some(b.upnp),
            language: Some(Language::Pl),
            limits: Some(Limits {
                down_kibps: Some(10),
                up_kibps: None,
            }),
            ..Default::default()
        };
        let (s, restart) = apply_patch(&b, same).unwrap();
        assert!(restart.is_empty());
        assert_eq!(s.language, Language::Pl);
        assert_eq!(s.limits.down_kibps, Some(10));
        let changed = SettingsPatch {
            listen_port: Some(40000),
            dht: Some(!b.dht),
            upnp: Some(!b.upnp),
            ..Default::default()
        };
        let (_, restart) = apply_patch(&b, changed).unwrap();
        assert_eq!(restart, ["listenPort", "dht", "upnp"]);
    }

    #[test]
    fn e7_groups() {
        use crate::api::{Network, Queue, Seeding};
        let bad = SettingsPatch {
            seeding: Some(Seeding {
                ratio: Some(-1.0),
                minutes: None,
            }),
            ..Default::default()
        };
        assert_eq!(
            apply_patch(&base(), bad).unwrap_err().code(),
            "input.invalid"
        );
        let p = SettingsPatch {
            seeding: Some(Seeding {
                ratio: Some(2.0),
                minutes: Some(30),
            }),
            queue: Some(Queue {
                max_active_downloads: 1,
                max_active_seeds: 0,
            }),
            network: Some(Network {
                bind_interface: Some("VPN".into()),
                kill_switch: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let (s, restart) = apply_patch(&base(), p).unwrap();
        assert_eq!(restart, ["network"]);
        assert_eq!(s.queue.max_active_downloads, 1);
        assert_eq!(s.seeding.minutes, Some(30));
    }

    #[test]
    fn unknown_fields_and_relative_dirs_are_rejected() {
        assert!(serde_json::from_str::<SettingsPatch>(r#"{"bogus": 1}"#).is_err());
        let p: SettingsPatch = serde_json::from_str(r#"{"downloadDir": "relative"}"#).unwrap();
        assert_eq!(apply_patch(&base(), p).unwrap_err().code(), "input.invalid");
    }

    #[test]
    fn deepguard_applies_immediately_and_round_trips_json() {
        let p: SettingsPatch = serde_json::from_str(
            r#"{"deepguard": {"enabled": true, "autoScan": false, "useAntivirus": false}}"#,
        )
        .unwrap();
        let (s, restart) = apply_patch(&base(), p).unwrap();
        assert!(restart.is_empty());
        assert!(!s.deepguard.auto_scan && !s.deepguard.use_antivirus);
        let back: Settings = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        // Settings saved before E8 have no `deepguard`: defaults (all on).
        let mut v = serde_json::to_value(base()).unwrap();
        v.as_object_mut().unwrap().remove("deepguard");
        let old: Settings = serde_json::from_value(v).unwrap();
        assert!(old.deepguard.enabled && old.deepguard.auto_scan && old.deepguard.use_antivirus);
    }
}
