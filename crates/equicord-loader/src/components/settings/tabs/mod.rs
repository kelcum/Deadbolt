pub mod backup_restore;
pub mod changelog;
pub mod cloud;
pub mod equicord;
pub mod plugins;
pub mod startup_timings;
pub mod updater;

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
