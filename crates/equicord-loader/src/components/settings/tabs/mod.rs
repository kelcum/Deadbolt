pub mod backup_restore;
pub mod changelog;
pub mod cloud;
pub mod equicord;
mod github;
pub mod plugins;
pub mod startup_timings;
pub mod themes;
pub mod updater;

const TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const MUTED: [f32; 4] = [0.0, 0.0, 0.86, 1.0];
const SURFACE: [f32; 4] = [0.65, 0.08, 0.52, 0.05];
const LINK: [f32; 4] = [0.6, 0.85, 0.62, 1.0];
const RED: [f32; 4] = [0.0, 0.8, 0.65, 1.0];
const YELLOW: [f32; 4] = [0.11, 0.9, 0.55, 1.0];

// Writes a tab's own state file under settings/, whole or not at all. The
// caller holds its file's lock from its read to here.
fn store(name: &str, state: &serde_json::Value) -> std::io::Result<()> {
    crate::utils::files::replace(&crate::home().join("settings").join(name), state.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_state_file_that_cannot_be_written_keeps_its_old_content() {
        let home = crate::api::settings_model::tests::Home::new("state");
        let file = home.join("settings").join("made-up.json");

        super::store("made-up.json", &json!({ "written": 1 })).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"written":1}"#);
        assert!(!home.join("settings").join("made-up.json.tmp").exists());

        std::fs::create_dir_all(home.join("settings").join("made-up.json.tmp")).unwrap();
        assert!(super::store("made-up.json", &json!({ "written": 2 })).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"written":1}"#);
    }
}
