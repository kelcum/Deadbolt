use serde_json::{Value, json};

use crate::api::settings_model;
use crate::components::settings::tabs::backup_restore::{self, Scope};
use crate::components::settings::tabs::cloud;

pub fn request(op: &str, quiet: bool, force: bool, done: impl FnOnce(Value) + Send + 'static) {
    match op {
        "authorization" => cloud::authorization(move |found| done(json!(found.map(|(secret, _)| secret)))),
        "cloudAuth" => cloud::authorization(move |found| {
            done(json!(
                found.map(|(secret, id)| cloud::encode(format!("{secret}:{id}").as_bytes()))
            ));
        }),
        _ => cloud::run(op, quiet, force, move |applied| done(json!(applied))),
    }
}

pub fn dispatch(op: &str, payload: &Value) -> Result<Value, String> {
    let scope = || match payload["type"].as_str() {
        Some("all") => Ok(Scope::All),
        Some("plugins") => Ok(Scope::Plugins),
        Some("css") => Ok(Scope::Css),
        Some("datastore") => Ok(Scope::DataStore),
        _ => Err("the backup type is all, plugins, css or datastore".to_owned()),
    };
    match op {
        "status" => return Ok(cloud::status()),
        "export" => {
            settings_model::known()?;
            let mut exported: Value =
                serde_json::from_str(&backup_restore::build_export(scope()?)).map_err(|err| err.to_string())?;
            if payload["syncDataStore"] == false
                && let Some(exported) = exported.as_object_mut()
            {
                exported.remove("dataStore");
            }
            let text = match payload["minify"] == true {
                true => serde_json::to_string(&exported),
                false => serde_json::to_string_pretty(&exported),
            };
            return Ok(Value::from(text.map_err(|err| err.to_string())?));
        }
        "import" => {
            let data = payload["data"].as_str().unwrap_or_default();
            if data.len() as u64 > backup_restore::IMPORT_LIMIT {
                return Err("that backup is too large".to_owned());
            }
            let json = serde_json::from_str(data).map_err(|err| format!("Failed to parse JSON: {err}"))?;
            backup_restore::import_json(json, scope()?)?;
        }
        "download" => backup_restore::export_settings(scope()?),
        "upload" => backup_restore::import_settings(scope()?),
        "direction" => cloud::set_direction(payload["direction"].as_str().unwrap_or_default())?,
        _ => return Err(format!("unknown settings sync op: {op}")),
    }
    Ok(json!(true))
}
