use manka_core::ipset;
use tauri::State;

use crate::state::CoreState;

#[tauri::command]
pub fn ipset_get(state: State<'_, CoreState>) -> String {
    ipset::load(&state.paths)
}

#[tauri::command]
pub fn ipset_save(state: State<'_, CoreState>, text: String) -> Result<usize, String> {
    ipset::save(&state.paths, &text)
}

/// Resolve the built-in Discord/YouTube domain sets through the system DNS and
/// replace the list. User comments are not preserved when rebuilding; the UI
/// warns about that.
#[tauri::command]
pub async fn ipset_build(state: State<'_, CoreState>, kind: String) -> Result<String, String> {
    let ips = ipset::build_for(&kind).await?;
    if ips.is_empty() {
        return Err("DNS не вернул ни одного IPv4-адреса".into());
    }
    let body = format!(
        "# Собрано Manka через DNS: {kind}\n# {}\n{}",
        ips.len(),
        ips.join("\n")
    );
    ipset::save(&state.paths, &body)?;
    Ok(body)
}
